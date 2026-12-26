//! Shape optimisation: the stiffest part that can be cut out of a given one with so much of its
//! material, for one or several sets of supports and loads at once.
//!
//! The part is a grid of equal cells, and each gets a density between empty and full. A filter
//! with a radius in mm goes over them (see [`filter`]), so the design does not depend on the
//! cells and its members keep a smallest size. Half-full cells are made poor value (RAMP,
//! Stolpe and Svanberg 2001, which unlike a power law stays sound when the part's own weight
//! counts), and a step that gets sharper as the run goes on leaves nearly full and empty ones.
//!
//! What it does not do: look at stress, or at how the part will be made. The figures of the
//! finished shape have to come from a stress study of it.

mod filter;
mod join;
mod making;
mod lightest;
mod limits;
mod measure;
mod milling;
mod mma;
mod printing;
mod same;
mod smooth;
mod organic;
mod solid;
mod swing;
mod whole;

pub use making::{Build, Making, Milling};
pub use measure::{Measured, hanging, measure, measure_cells, measure_one, other_ways_up, places_hang, thinnest_place, with_places};
pub use milling::{all_round, round, unreached};
pub use printing::unheld;
pub use smooth::{Smoothing, Smooth, Judge, Thicker, smooth, smooth_mesh, stress_of};
pub use whole::{measure_part, smooth_part};
pub use organic::{ACROSS, Organic, organic};
pub use solid::{OTHERS, Solid, solid};
pub use join::{Clear, Join, JoinCase, Joined, Place, Push, Room, Spot, extent_of, join};
pub use lightest::{Checked, Light, Lightest, Most, lightest, onward};

use construct_fea::{GridCase, HOLD_ALL, Load, Material, Patch, SlidingSupport, TemperatureField, TopologyResult};
use construct_mesh::TriMesh;
use filter::{EVEN, Filter, THIN, step};
use same::Same;
use glam::DVec3;
use rayon::prelude::*;
use construct_fea::solver::{Shape, Solver};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

/// A set of supports and loads that act at one time.
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    pub name: String,
    /// How much it counts beside the others.
    pub weight: f64,
    pub fixed: Vec<Patch>,
    pub sliding: Vec<SlidingSupport>,
    /// Gravity is the weight of what is left of the part.
    pub loads: Vec<Load>,
    /// How warm the part is while they act; none: as it was made.
    pub heat: Option<Heat>,
}

/// A rise over the temperature the part is free of stress at. What is held cannot grow, and that loads it.
///
/// The heat's load is taken with the same share of a cell's density as its stiffness, as such a load that hangs on the
/// design needs an interpolation whose slope does not vanish where a cell is empty: Gao and Zhang, Topology optimization
/// involving thermo-elastic stress loads, Struct. Multidisc. Optim. 42 (2010), for the "thermal stress coefficient" and
/// for RAMP over SIMP. That it is limited by its stresses, and not made as stiff as can be, follows Deaton and Grandhi,
/// Stress-based design of thermal structures via topology optimization, Struct. Multidisc. Optim. 53 (2016).
#[derive(Debug, Clone, PartialEq)]
pub struct Heat {
    pub rise: TemperatureField,
    /// The yield stress at that temperature (MPa), if it is known; else the material's own is taken.
    pub yield_strength: Option<f64>,
}

impl Case {
    /// The stress this case yields at (MPa).
    pub fn yields(&self, m: &Material) -> f64 {
        self.heat.as_ref().and_then(|h| h.yield_strength).unwrap_or(m.yield_strength)
    }
}

#[derive(Debug, Clone)]
pub struct Problem {
    /// The room to design in.
    pub part: TriMesh,
    pub material: Material,
    /// Cell size (mm).
    pub cell: f64,
    pub cases: Vec<Case>,
    /// Closed meshes: what of the part lies in these stays.
    pub solid: Vec<TriMesh>,
    /// Those of them that exist already, as parts of their own: a print is made without them.
    pub apart: Vec<TriMesh>,
    /// And in these nothing is left.
    pub empty: Vec<TriMesh>,
    /// Cases that only keep the design together: it has to carry them, their figures are not told.
    pub together: Vec<Case>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Aim {
    /// The least of all cases' compliances added up, each times its weight.
    #[default]
    Sum,
    /// Mostly the worst of them: their 8-norm.
    Worst,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// How much of the part to keep (0..1].
    pub keep: f64,
    /// The smallest member (mm), to within a cell: the thickness of the thinnest plate; a rod
    /// comes out a tenth thicker, and one the optimiser leaves partly grey up to a cell thinner.
    /// Not less than one and a half cells. [`Outcome::thinnest`] measures what came out.
    pub member: f64,
    pub aim: Aim,
    /// It stops after so many steps, settled or not.
    pub steps: usize,
    /// Threads to work on; 0 for as many as the computer has.
    pub threads: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { keep: 0.3, member: 5.0, aim: Aim::Sum, steps: 120, threads: 0 }
    }
}

/// How far a run has come.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub step: usize,
    pub steps: usize,
    /// Of each case, of the thinned design it works with (N·mm).
    pub compliance: Vec<f64>,
    /// How much of the part is left.
    pub kept: f64,
    /// The largest change of a cell in this step.
    pub change: f64,
    /// Steps of the linear solver, over all cases.
    pub solves: usize,
    pub look: Look,
}

/// The design as it is at a step, to be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub origin: DVec3,
    pub cell: f64,
    pub dims: [usize; 3],
    pub density: Arc<Vec<f32>>,
    /// The cells that have to stay.
    pub kept: Arc<Vec<bool>>,
}

impl Look {
    fn new(m: &Model, origin: DVec3, cell: f64, density: &[f64], kept: &Arc<Vec<bool>>) -> Look {
        Look { origin, cell, dims: m.dims, density: Arc::new(density.iter().map(|d| *d as f32).collect()), kept: kept.clone() }
    }

    /// The outside of the fullest cells, as many as there is material for, without those that have to
    /// stay: in the first steps nothing is quite full yet. What only lies against those, and leads nowhere, is
    /// left out too.
    pub fn shape(&self) -> TriMesh {
        let mut free: Vec<f32> = self.density.iter().zip(self.kept.iter()).filter(|c| !c.1).map(|c| *c.0).collect();
        let many = free.iter().map(|d| *d as f64).sum::<f64>().round() as usize;
        let least = if many == 0 || many >= free.len() { 0.5 } else { *free.select_nth_unstable_by(many, |a, b| b.total_cmp(a)).1 };
        let mut solid: Vec<bool> = self.density.iter().zip(self.kept.iter()).map(|(d, k)| *d > least.clamp(1e-3, 0.5) && !k).collect();
        // (1.8 cells: also those that touch at an edge or a corner)
        let against = near(&self.kept, self.dims, 1.8, true);
        let away: Vec<bool> = solid.iter().zip(&against).map(|(s, a)| *s && !a).collect();
        let leads = near(&away, self.dims, 1.8, true);
        solid.iter_mut().zip(against.iter().zip(leads)).for_each(|(s, (a, l))| *s &= !a || l);
        shape_of(self.origin, self.cell, self.dims, &solid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// No cell changed by more than a hundredth any more, or ten steps gained less than a
    /// thousandth.
    Settled,
    /// It came to the last step allowed.
    StepLimit,
    /// It was told to stop; the design is what it had by then.
    Stopped,
}

#[derive(Debug, Clone)]
pub struct Outcome {
    pub origin: DVec3,
    pub cell: f64,
    pub dims: [usize; 3],
    /// Of each cell of the box; 0 outside the part.
    pub density: Vec<f64>,
    /// The cells of the finished design.
    pub solid: Vec<bool>,
    /// The smooth field they were cut from, 0 to 1: above a half in them and below it elsewhere.
    pub field: Vec<f32>,
    /// Those that had to stay: under supports and loads, half a member deep, and in the solid
    /// regions.
    pub kept_cells: Vec<bool>,
    /// Those of parts that exist already, which are not made with it; none where there are none.
    pub apart: Vec<bool>,
    /// Those that may be filled; none where that is not known.
    pub may: Vec<bool>,
    /// The cells of the part.
    pub part: Vec<bool>,
    /// The axis through the plate it is cut from, if it is.
    pub plate: Option<usize>,
    /// How much of what may be filled is.
    pub kept: f64,
    /// The compliance of the finished design with full and empty cells only, for each case
    /// (N·mm); none when the run was stopped.
    pub compliance: Vec<f64>,
    /// The same of the whole part; none when the run was stopped.
    pub whole: Vec<f64>,
    /// How far from full and empty the densities are: 0 not at all, 1 all half full.
    pub grey: f64,
    /// Parts that do not touch, side to side.
    pub pieces: usize,
    pub steps: usize,
    pub why: Why,
}

impl Outcome {
    /// Only the finished cells and the field they came from, to make a shape of.
    pub fn of_cells(origin: DVec3, cell: f64, dims: [usize; 3], solid: Vec<bool>, field: Vec<f32>) -> Outcome {
        let part = vec![true; solid.len()];
        Outcome { origin, cell, dims, density: vec![], field, kept_cells: vec![], apart: vec![], may: vec![], part, plate: None, kept: 0.0, compliance: vec![], whole: vec![], grey: 0.0, pieces: 0, steps: 0, why: Why::StepLimit, solid }
    }

    /// The cells that are made: those of parts that exist already are left out.
    pub fn made(&self) -> Vec<bool> {
        self.solid.iter().enumerate().map(|(e, s)| *s && !self.apart.get(e).is_some_and(|a| *a)).collect()
    }

    /// Whether the finished design carries every case. It does not when so little is kept that
    /// members of the size asked for do not reach: what is left holds together only by cells a
    /// millionth as stiff, and gives thousands of times as much as the whole part.
    pub fn carries(&self) -> bool {
        self.why != Why::Stopped && self.compliance.iter().zip(&self.whole).all(|(c, w)| *c < 1000.0 * w)
    }

    /// The temperatures of the room as a study of the finished shape alone counts its nodes: from where that begins.
    fn rise_in(&self, h: &Heat) -> TemperatureField {
        let TemperatureField::Nodes { nodes, temperature, reference } = &h.rise else { return h.rise.clone() };
        let mut first = self.dims;
        for e in (0..self.solid.len()).filter(|e| self.solid[*e]) {
            let at = [e % self.dims[0], e / self.dims[0] % self.dims[1], e / self.dims[0] / self.dims[1]];
            (0..3).for_each(|a| first[a] = first[a].min(at[a]));
        }
        let (nodes, temperature) = nodes.iter().zip(temperature).filter(|(n, _)| (0..3).all(|a| n[a] >= first[a])).map(|(n, t)| (std::array::from_fn(|a| n[a] - first[a]), *t)).unzip();
        TemperatureField::Nodes { nodes, temperature, reference: *reference }
    }

    /// The outside of the finished cells as a closed mesh.
    pub fn shape(&self) -> TriMesh {
        shape_of(self.origin, self.cell, self.dims, &self.solid)
    }

    /// How thick (mm) everything in the finished design is at least, measured up to `size` in
    /// quarters of a cell.
    pub fn thinnest(&self, size: f64) -> f64 {
        let quarter = self.cell / 4.0;
        (0..(size / quarter) as usize).map(|n| size - n as f64 * quarter).find(|s| self.thinner_than(*s).is_empty()).unwrap_or(0.0)
    }

    /// Cells in the middle of a ball of diameter `size` (mm) that is all solid, without what had to
    /// stay: places that are thicker.
    pub fn thicker_than(&self, size: f64) -> Vec<usize> {
        let own: Vec<bool> = self.solid.iter().zip(&self.kept_cells).map(|(s, k)| *s && !k).collect();
        let empty = near(&own, self.dims, size / 2.0 / self.cell, false);
        (0..own.len()).filter(|e| own[*e] && !empty[*e]).collect()
    }

    /// Finished cells that lie in something thinner than `size` (mm): those more than a cell's
    /// diagonal from every ball of that diameter that fits in the solid. What a support or a load
    /// is on counts as going on outside the part.
    pub fn thinner_than(&self, size: f64) -> Vec<usize> {
        let r = size / 2.0 / self.cell;
        let m = 2 * r.ceil() as usize + 1;
        let (n, wide) = (self.dims, self.dims.map(|n| n + 2 * m));
        let at = |e: usize| ((e / n[0] / n[1] + m) * wide[1] + e / n[0] % n[1] + m) * wide[0] + e % n[0] + m;
        let mut kept = vec![false; wide[0] * wide[1] * wide[2]];
        (0..self.solid.len()).filter(|e| self.kept_cells[*e]).for_each(|e| kept[at(e)] = true);
        let mut solid = near(&kept, wide, 2.0 * r + 1.0, true);
        (0..self.solid.len()).filter(|e| self.part[*e]).for_each(|e| solid[at(e)] = self.solid[e]);
        if let Some(a) = self.plate {
            // the faces of a plate are no edges of its members
            let step = [1, wide[0], wide[0] * wide[1]][a];
            for e in 0..solid.len() {
                let q = e / step % wide[a];
                let to = q.clamp(m, m + n[a] - 1);
                solid[e] = solid[e + to * step - q * step];
            }
        }
        let full = near(&solid, wide, r, false);
        let balls: Vec<bool> = solid.iter().zip(&full).map(|(s, n)| *s && !n).collect();
        let covered = near(&balls, wide, r + 3f64.sqrt(), true);
        (0..self.solid.len()).filter(|e| self.solid[*e] && !covered[at(*e)]).collect()
    }
}

/// The outside of some cells of a box as a closed mesh.
pub fn shape_of(origin: DVec3, cell: f64, dims: [usize; 3], cells: &[bool]) -> TriMesh {
    let elements: Vec<[usize; 3]> = (0..cells.len()).filter(|e| cells[*e]).map(|e| [e % dims[0], e / dims[0] % dims[1], e / dims[0] / dims[1]]).collect();
    TopologyResult { origin, cell, dims, density: vec![1.0; elements.len()], elements, compliance: vec![], solid_compliance: 0.0, solid_fraction: 1.0, iterations: 0, converged: true }.shape(0.5)
}

/// A filtered field with its step moved to a half, and brought to agree with the finished cells where
/// those were changed after they were cut from it.
fn field_of(soft: &[f64], solid: &[bool], at: f64) -> Vec<f32> {
    soft.iter().zip(solid).map(|(v, s)| { let v = (v - at + 0.5) as f32; if *s { v.clamp(0.52, 1.0) } else { v.clamp(0.0, 0.48) } }).collect()
}

/// The cells with one that is `what` nearer than `r` cells; outside the box all are not.
fn near(cells: &[bool], n: [usize; 3], r: f64, what: bool) -> Vec<bool> {
    let m = r.ceil() as i64;
    let ball: Vec<[i64; 3]> = (0..(2 * m + 1).pow(3)).map(|q| [q % (2 * m + 1) - m, q / (2 * m + 1) % (2 * m + 1) - m, q / (2 * m + 1).pow(2) - m]).filter(|d| ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as f64) < r * r).collect();
    (0..cells.len())
        .into_par_iter()
        .map(|e| {
            let at = [e % n[0], e / n[0] % n[1], e / n[0] / n[1]];
            ball.iter().any(|d| {
                let q = [0, 1, 2].map(|a| at[a] as i64 + d[a]);
                let inside = (0..3).all(|a| q[a] >= 0 && q[a] < n[a] as i64);
                (inside && cells[((q[2] as usize) * n[1] + q[1] as usize) * n[0] + q[0] as usize]) == what
            })
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    Off,
    Kept,
    Design,
}

/// The stiffness left in an empty cell, as a part of a full one.
const EMPTY: f64 = 1e-6;
/// How poor value a half-full cell is.
const RAMP: f64 = 8.0;
/// The thickness of the thinnest plate the filter leaves, as a part of its radius: a full plate
/// whose middle just reaches [`THIN`] is 0.896 of the radius thick, and comes out 0.875 thick.
/// The thinnest round rod comes out 0.975 thick and the smallest ball 1.007.
const PLATE: f64 = 0.875;
/// How sharp the step to full or empty is at the end.
const SHARP: f64 = 32.0;
/// Steps between making it sharper: at least so many, and until a step gains less than a
/// hundredth, but at most the second.
const PAUSE: [usize; 2] = [4, 15];
/// It gets at most so much sharper at once, and no more than makes the figure so much worse: a
/// member that falls below the step all at once has no slope left to come back by.
const SHARPER: f64 = 2.0;
const WORSE: f64 = 1.3;

/// The stiffness of a cell of density `v`, and its slope.
fn stiffness(v: f64) -> (f64, f64) {
    let d = 1.0 + RAMP * (1.0 - v);
    (EMPTY + (1.0 - EMPTY) * v / d, (1.0 - EMPTY) * (1.0 + RAMP) / (d * d))
}

struct Loaded {
    weight: f64,
    /// Which of the solvers has its supports.
    solver: usize,
    force: Vec<f64>,
    /// The weight each node of a full cell carries (N).
    own: DVec3,
    /// How much warmer each cell is (K), if the case has a temperature.
    warm: Option<Vec<f64>>,
    moved: Vec<f64>,
    /// The thinned design's movements, and what last answered the pull of the stresses: the next
    /// step's are near them.
    thinned: Vec<f64>,
    back: Vec<f64>,
}

struct Model {
    dims: [usize; 3],
    part: Vec<bool>,
    shape: Shape,
    cells: Vec<Cell>,
    design: Vec<bool>,
    /// The cells that can be filled.
    room: usize,
    filter: Filter,
    solvers: Vec<Solver>,
    cases: Vec<Loaded>,
    aim: Aim,
    keep: f64,
    /// The stress in a full cell from its corners' movements.
    stress: Box<[[f64; 24]; 6]>,
    /// The even pressure in a full cell that is 1 K warmer and cannot grow at all (MPa/K).
    press: f64,
    /// What a full cell pushes its corners with when it is 1 K warmer and cannot grow (N/K).
    grow: [f64; 24],
    /// The temperatures are left out for now: the design has to carry its loads without them as well.
    cold: bool,
    /// The group of each cell that has to be like others, if any do.
    groups: Option<Vec<u32>>,
    maker: Option<making::Maker>,
    /// Cells of parts that exist already.
    apart: Vec<bool>,
}

/// What a design is worth, and how each `x` changes that.
struct Worth {
    compliance: Vec<f64>,
    /// The figure to make small, and its slopes.
    value: f64,
    slope: Vec<f64>,
    /// How much is left over what may be, as a part of the room; and its slopes.
    over: f64,
    over_slope: Vec<f64>,
    density: Vec<f64>,
    solves: usize,
}

fn check(p: &Problem, s: &Settings) -> Result<(), String> {
    if p.cases.is_empty() {
        return Err("give at least one load case".into());
    }
    if !(s.keep > 0.0 && s.keep <= 1.0) {
        return Err("how much to keep must be more than 0 and at most 1".into());
    }
    if !(p.cell > 0.0 && p.cell.is_finite()) {
        return Err("the cell size must be positive".into());
    }
    if !(s.member.is_finite() && s.member >= 1.5 * p.cell * (1.0 - 1e-9)) {
        return Err(format!("the smallest member has to be at least one and a half cells: {} mm with cells of {} mm; use smaller cells or a larger member", 1.5 * p.cell, p.cell));
    }
    if s.steps == 0 {
        return Err("allow at least one step".into());
    }
    for c in &p.cases {
        if !(c.weight > 0.0 && c.weight.is_finite()) {
            return Err(format!("load case {}: its weight must be more than 0", c.name));
        }
        if c.loads.is_empty() && c.heat.is_none() {
            return Err(format!("load case {} has no load", c.name));
        }
        if let Some(h) = &c.heat {
            if !(p.material.expansion > 0.0 && p.material.expansion.is_finite()) {
                return Err("the material needs a thermal expansion for a load case with a temperature".into());
            }
            if h.yield_strength.is_some_and(|y| !(y > 0.0 && y.is_finite())) {
                return Err(format!("load case {}: the yield stress at its temperature must be more than 0", c.name));
            }
            if match &h.rise { TemperatureField::Uniform(t) => !t.is_finite(), TemperatureField::Nodes { nodes, temperature, reference } => nodes.len() != temperature.len() || !reference.is_finite() || temperature.iter().any(|t| !t.is_finite()) } {
                return Err(format!("load case {}: its temperatures are no numbers, or not one for each node", c.name));
            }
        }
        if c.loads.iter().any(|l| matches!(l, Load::Gravity { .. })) && !(p.material.density > 0.0) {
            return Err("the material needs a density for its own weight".into());
        }
    }
    Ok(())
}

impl Model {
    fn new(p: &Problem, s: &Settings) -> Result<(Model, DVec3), String> {
        Model::with(p, s, &[])
    }

    /// `places` are more nodes whose cells have to be there, each set as a support holds it.
    fn with(p: &Problem, s: &Settings, places: &[Vec<u8>]) -> Result<(Model, DVec3), String> {
        check(p, s)?;
        let grids: Vec<GridCase> = p.cases.iter().map(|c| construct_fea::grid_case(&p.part, &p.material, p.cell, &c.fixed, &c.sliding, &c.loads).map_err(|e| if p.cases.len() > 1 { format!("load case {}: {e}", c.name) } else { e })).collect::<Result<_, _>>()?;
        let g = &grids[0];
        let (dims, origin) = (g.dims, g.origin);
        let shape = Shape { cells: dims };
        let [nx, ny, nz] = dims;
        let inside = |all: &[TriMesh]| all.iter().fold(vec![false; g.solid.len()], |a, m| a.iter().zip(construct_fea::cells_inside(m, origin, p.cell, dims)).map(|(a, b)| *a || b).collect());
        let (stay, go) = (inside(&p.solid), inside(&p.empty));
        if stay.iter().zip(&go).zip(&g.solid).any(|((a, b), s)| *a && *b && *s) {
            return Err("a region that stays solid and one that stays empty overlap".into());
        }
        let node = |[i, j, k]: [usize; 3]| (k * (ny + 1) + j) * (nx + 1) + i;
        let place = |e: usize| [e % nx, e / nx % ny, e / nx / ny];
        let corners = |e: usize| -> [[usize; 3]; 8] { let [i, j, k] = place(e); std::array::from_fn(|q| [i + (q & 1), j + (q >> 1 & 1), k + (q >> 2)]) };
        // what is under a support or a load stays, half a member deep whatever the cells
        let touched: Vec<bool> = (0..g.solid.len()).map(|e| g.solid[e] && !go[e] && corners(e).iter().any(|c| grids.iter().any(|g| g.hold[node(*c)] != 0 || g.force[node(*c)] != DVec3::ZERO) || places.iter().any(|h| h[node(*c)] != 0))).collect();
        // where a region that stays is held or pushed itself, it has no need of more round it
        let mut own = vec![false; (nx + 1) * (ny + 1) * (nz + 1)];
        (0..stay.len()).filter(|e| stay[*e] && g.solid[*e]).for_each(|e| corners(e).iter().for_each(|c| own[node(*c)] = true));
        let bare: Vec<bool> = (0..touched.len()).map(|e| touched[e] && !stay[e] && corners(e).iter().any(|c| !own[node(*c)] && (grids.iter().any(|g| g.hold[node(*c)] != 0 || g.force[node(*c)] != DVec3::ZERO) || places.iter().any(|h| h[node(*c)] != 0)))).collect();
        let under = near(&bare, dims, (s.member / 2.0 / p.cell).round().max(1.0), true);
        let mut cells: Vec<Cell> = (0..g.solid.len())
            .map(|e| {
                if !g.solid[e] || go[e] {
                    Cell::Off
                } else if stay[e] || under[e] {
                    Cell::Kept
                } else {
                    Cell::Design
                }
            })
            .collect();
        let mut there = vec![false; (nx + 1) * (ny + 1) * (nz + 1)];
        (0..cells.len()).filter(|e| cells[*e] != Cell::Off).for_each(|e| corners(e).iter().for_each(|c| there[node(*c)] = true));
        if grids.iter().any(|g| g.force.iter().zip(&there).any(|(f, t)| *f != DVec3::ZERO && !t)) {
            return Err("a load acts on a region that stays empty".into());
        }
        if places.iter().any(|h| h.iter().zip(&there).all(|(h, t)| *h == 0 || !t)) {
            return Err("a limit on movement is on a region that stays empty".into());
        }
        // each piece has to be held; one that nothing needs is left out
        let (piece, count) = pieces(&cells.iter().map(|c| *c != Cell::Off).collect::<Vec<_>>(), dims);
        for n in 0..count {
            let its: Vec<usize> = (0..cells.len()).filter(|e| piece[*e] == n as u32).collect();
            if its.iter().all(|e| cells[*e] == Cell::Design) {
                its.iter().for_each(|e| cells[*e] = Cell::Off);
                continue;
            }
            let mut nodes: Vec<[usize; 3]> = its.iter().flat_map(|e| corners(*e)).collect();
            nodes.sort_unstable();
            nodes.dedup();
            for (c, g) in p.cases.iter().zip(&grids) {
                let held: Vec<(DVec3, usize)> = nodes.iter().flat_map(|n| (0..3).filter(|a| g.hold[node(*n)] >> a & 1 == 1).map(|a| (DVec3::from_array(n.map(|v| v as f64)), a))).collect();
                if let Some(free) = construct_fea::free_motion(&held) {
                    return Err(format!("with the empty regions taken out, load case {} leaves a piece of the part free to {free}: hold it, or leave a way to what is held", c.name));
                }
            }
        }
        let design: Vec<bool> = cells.iter().map(|c| *c == Cell::Design).collect();
        if !design.contains(&true) {
            return Err("every cell is on a support, a load or a region that stays: nothing to optimise".into());
        }
        let room = cells.iter().filter(|c| **c != Cell::Off).count();
        let kept = cells.iter().filter(|c| **c == Cell::Kept).count();
        if kept as f64 >= s.keep * room as f64 && s.keep < 1.0 {
            return Err(format!("what has to stay on supports, loads and solid regions is {:.1} % of the part already: keep more than that, or allow thinner members", 100.0 * kept as f64 / room as f64));
        }

        let radius = s.member / PLATE / p.cell;
        // beside a support or a load it goes on outside the part, or members would thin out there
        let r = radius.ceil() as i64;
        let wide = dims.map(|n| n as i64 + 2 * r);
        let at = |[i, j, k]: [i64; 3]| (((k + r) * wide[1] + j + r) * wide[0] + i + r) as usize;
        let within = |[i, j, k]: [i64; 3]| (i >= 0 && j >= 0 && k >= 0 && i < nx as i64 && j < ny as i64 && k < nz as i64).then(|| ((k as usize) * ny + j as usize) * nx + i as usize);
        let mut around = vec![false; (wide[0] * wide[1] * wide[2]) as usize];
        let ball: Vec<[i64; 3]> = (0..(2 * r + 1).pow(3)).map(|q| [q % (2 * r + 1) - r, q / (2 * r + 1) % (2 * r + 1) - r, q / (2 * r + 1).pow(2) - r]).filter(|d| ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as f64) < radius * radius).collect();
        for e in (0..cells.len()).filter(|e| touched[*e] && cells[*e] == Cell::Kept) {
            let c = place(e).map(|v| v as i64);
            ball.iter().for_each(|d| around[at([0, 1, 2].map(|a| c[a] + d[a]))] = true);
        }
        let filter = Filter::new(dims, radius, |q| match within(q) {
            Some(e) if g.solid[e] => (cells[e] == Cell::Kept) as u8 as f64,
            _ => around[at(q)] as u8 as f64,
        });

        let (mut solvers, mut holds): (Vec<Solver>, Vec<&[u8]>) = (vec![], vec![]);
        let mut cases = Vec::new();
        let own = p.material.density * 1e-9 * p.cell.powi(3) / 8.0;
        for (c, g) in p.cases.iter().zip(&grids) {
            let solver = holds.iter().position(|h| **h == g.hold[..]).unwrap_or_else(|| {
                let mut free = vec![0.0; shape.len()];
                all_nodes(dims).for_each(|n| (0..3).filter(|a| (HOLD_ALL & !g.hold[node(n)]) >> a & 1 == 1).for_each(|a| free[shape.at(a, n)] = 1.0));
                solvers.push(Solver::new(shape, &g.stiffness, free));
                holds.push(&g.hold);
                solvers.len() - 1
            });
            let mut force = vec![0.0; shape.len()];
            all_nodes(dims).for_each(|n| (0..3).for_each(|a| force[shape.at(a, n)] = g.force[node(n)][a]));
            if c.heat.is_none() && g.gravity == DVec3::ZERO && force.iter().all(|f| *f == 0.0) {
                return Err(format!("load case {} pulls nowhere: its loads are 0", c.name));
            }
            if c.heat.is_none() && g.gravity == DVec3::ZERO && g.hold.iter().zip(&g.force).all(|(h, f)| (0..3).all(|a| h >> a & 1 == 1 || f[a] == 0.0)) {
                return Err(format!("load case {}: its loads act only on what is held, so nothing has to carry them", c.name));
            }
            let warm = match c.heat.as_ref().map(|h| &h.rise) {
                None => None,
                Some(TemperatureField::Uniform(t)) => Some(vec![*t; cells.len()]),
                Some(TemperatureField::Nodes { nodes, temperature, reference }) => {
                    let at: std::collections::HashMap<[usize; 3], f64> = nodes.iter().copied().zip(temperature.iter().map(|t| t - reference)).collect();
                    let of = |e: usize| corners(e).iter().map(|n| at.get(n).copied()).sum::<Option<f64>>().map(|s| s / 8.0);
                    let warm: Option<Vec<f64>> = (0..cells.len()).map(|e| if cells[e] == Cell::Off { Some(0.0) } else { of(e) }).collect();
                    Some(warm.ok_or_else(|| format!("load case {}: its temperatures are those of another part or cell size", c.name))?)
                }
            };
            cases.push(Loaded { weight: c.weight, solver, force, own: g.gravity * own, warm, moved: vec![0.0; shape.len()], thinned: vec![], back: vec![] });
        }
        Ok((Model { dims, part: g.solid.clone(), shape, cells, design, room, filter, solvers, cases, aim: s.aim, keep: s.keep, stress: g.stress.clone(), grow: std::array::from_fn(|q| p.material.expansion * p.cell.powi(3) * (0..3).map(|r| g.stress[r][q]).sum::<f64>()), press: p.material.youngs * p.material.expansion / (1.0 - 2.0 * p.material.poisson), cold: false, groups: None, maker: None, apart: inside(&p.apart) }, origin))
    }

    fn corner_rows(&self, e: usize) -> [[usize; 3]; 8] {
        let [nx, ny, _] = self.dims;
        let [i, j, k] = [e % nx, e / nx % ny, e / nx / ny];
        std::array::from_fn(|q| [0, 1, 2].map(|a| self.shape.at(a, [i + (q & 1), j + (q >> 1 & 1), k + (q >> 2)])))
    }

    /// The density of each cell at a step from empty to full.
    fn density(&self, soft: &[f64], beta: f64, at: f64) -> (Vec<f64>, Vec<f64>) {
        soft.iter()
            .zip(&self.cells)
            .map(|(v, c)| match c {
                Cell::Off => (0.0, 0.0),
                Cell::Kept => (1.0, 0.0),
                Cell::Design => step(*v, beta, at),
            })
            .unzip()
    }

    /// Solves every case for a stiffness and a density of each cell. The movements stay with
    /// the cases. Gives the compliances and the solver's steps.
    fn carry(&mut self, scale: &[f64], density: &[f64], tolerance: f64, stop: &AtomicBool) -> Result<(Vec<f64>, usize), String> {
        self.solvers.iter_mut().for_each(|s| s.set(scale));
        let (mut out, mut steps) = (vec![], 0);
        for n in 0..self.cases.len() {
            let mut f = self.cases[n].force.clone();
            let own = self.cases[n].own;
            if own != DVec3::ZERO {
                for e in (0..density.len()).filter(|e| density[*e] != 0.0) {
                    self.corner_rows(e).iter().for_each(|r| (0..3).for_each(|a| f[r[a]] += density[e] * own[a]));
                }
            }
            if let Some(warm) = self.cases[n].warm.as_ref().filter(|_| !self.cold) {
                for e in (0..warm.len()).filter(|e| warm[*e] != 0.0 && scale[*e] != 0.0) {
                    self.corner_rows(e).iter().enumerate().for_each(|(q, r)| (0..3).for_each(|a| f[r[a]] += scale[e] * warm[e] * self.grow[3 * q + a]));
                }
            }
            let c = &mut self.cases[n];
            let (it, ok) = self.solvers[c.solver].solve(&f, &mut c.moved, tolerance, 2000, stop);
            steps += it;
            if !ok && !stop.load(Relaxed) {
                return Err("the solver did not converge; try a larger cell size".into());
            }
            out.push(f.iter().zip(&c.moved).map(|(f, u)| f * u).sum());
        }
        Ok((out, steps))
    }

    fn worth(&mut self, x: &[f64], beta: f64, tolerance: f64, stop: &AtomicBool) -> Result<Worth, String> {
        let soft = self.soft(x);
        let (thin, thin_slope) = self.density(&soft, beta, THIN);
        let (density, even_slope) = self.density(&soft, beta, EVEN);
        let (scale, scale_slope): (Vec<f64>, Vec<f64>) = thin.iter().zip(&self.cells).map(|(v, c)| if *c == Cell::Off { (0.0, 0.0) } else { stiffness(*v) }).unzip();
        let (compliance, solves) = self.carry(&scale, &thin, tolerance, stop)?;
        // what the cases come to, and how much each counts in that
        let (value, share): (f64, Vec<f64>) = match self.aim {
            Aim::Sum => (compliance.iter().zip(&self.cases).map(|(v, c)| v * c.weight).sum(), self.cases.iter().map(|c| c.weight).collect()),
            Aim::Worst => {
                let v: Vec<f64> = compliance.iter().zip(&self.cases).map(|(v, c)| v * c.weight).collect();
                let most = v.iter().copied().fold(0.0, f64::max);
                let norm = most * v.iter().map(|v| (v / most).powi(8)).sum::<f64>().same_powf(0.125);
                (norm, v.iter().zip(&self.cases).map(|(v, c)| c.weight * (v / norm).powi(7)).collect())
            }
        };
        let mut by = vec![0.0; x.len()];
        for (c, share) in self.cases.iter().zip(&share) {
            let e = self.solvers[c.solver].energies(&c.moved);
            by.iter_mut().zip(e).zip(&scale_slope).for_each(|((b, e), s)| *b -= share * s * e);
            if c.own != DVec3::ZERO {
                for e in (0..x.len()).filter(|e| self.design[*e]) {
                    by[e] += share * 2.0 * self.corner_rows(e).iter().map(|r| (0..3).map(|a| c.moved[r[a]] * c.own[a]).sum::<f64>()).sum::<f64>();
                }
            }
        }
        by.iter_mut().zip(&thin_slope).for_each(|(b, s)| *b *= s);
        let slope = self.back(&by);
        let room = self.room as f64;
        let over = density.iter().sum::<f64>() / room - self.keep;
        let over_slope = self.back(&even_slope.iter().map(|s| s / room).collect::<Vec<_>>());
        Ok(Worth { compliance, value, slope, over, over_slope, density, solves })
    }
}

fn all_nodes([nx, ny, nz]: [usize; 3]) -> impl Iterator<Item = [usize; 3]> {
    (0..=nz).flat_map(move |k| (0..=ny).flat_map(move |j| (0..=nx).map(move |i| [i, j, k])))
}

/// The piece each cell is in, joined side to side, and how many there are; `u32::MAX` for none.
fn pieces(there: &[bool], [nx, ny, nz]: [usize; 3]) -> (Vec<u32>, usize) {
    let mut of = vec![u32::MAX; there.len()];
    let mut count = 0;
    let mut open = Vec::new();
    for first in 0..there.len() {
        if !there[first] || of[first] != u32::MAX {
            continue;
        }
        of[first] = count;
        open.push(first);
        while let Some(e) = open.pop() {
            let [i, j, k] = [e % nx, e / nx % ny, e / nx / ny];
            for (ok, q) in [(i > 0, e.wrapping_sub(1)), (i + 1 < nx, e + 1), (j > 0, e.wrapping_sub(nx)), (j + 1 < ny, e + nx), (k > 0, e.wrapping_sub(nx * ny)), (k + 1 < nz, e + nx * ny)] {
                if ok && there[q] && of[q] == u32::MAX {
                    of[q] = count;
                    open.push(q);
                }
            }
        }
        count += 1;
    }
    (of, count as usize)
}

/// Finds the design. `on` hears of every step; it and `stop`, which may be set at any time, end
/// the run early, with the design as it is by then.
pub fn optimise(p: &Problem, s: &Settings, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Outcome, String> {
    if let Some(c) = p.cases.iter().find(|c| c.heat.is_some()) {
        // the stiffest part is not the one that bears heat best: it only gets pressed the harder
        return Err(format!("load case {}: a temperature needs a search with a safety factor; the stiffest shape for a share of the material does not take one", c.name));
    }
    let pool = rayon::ThreadPoolBuilder::new().num_threads(s.threads).build().map_err(|e| format!("no threads to work on: {e}"))?;
    pool.install(|| run(p, s, stop, on))
}

fn progress(w: &Worth, step: usize, steps: usize, change: f64, solves: usize, room: usize, look: Look) -> Progress {
    Progress { step, steps, compliance: w.compliance.clone(), kept: w.density.iter().sum::<f64>() / room as f64, change, solves, look }
}

fn run(p: &Problem, s: &Settings, stop: &AtomicBool, on: &mut (dyn FnMut(&Progress) -> bool + Send)) -> Result<Outcome, String> {
    let (mut m, origin) = Model::new(p, s)?;
    let kept = Arc::new(m.cells.iter().map(|c| *c == Cell::Kept).collect::<Vec<bool>>());
    let free: Vec<usize> = (0..m.design.len()).filter(|e| m.design[*e]).collect();
    let mut x: Vec<f64> = m.design.iter().map(|d| if *d { s.keep } else { 0.0 }).collect();
    let mut mma = mma::Mma::new(x.len());
    let (mut sharp, mut since, mut steps) = (1.0f64, 0, 0);
    let mut first = None;
    // the figure after each step at this sharpness
    let mut had: Vec<f64> = vec![];
    let mut w = m.worth(&x, sharp, 1e-5, stop)?;
    let mut why = loop {
        if stop.load(Relaxed) {
            break Why::Stopped;
        }
        let by = *first.get_or_insert(w.value);
        let next = mma.next(&x, &w.slope.iter().map(|v| v / by).collect::<Vec<_>>(), w.over, &w.over_slope, &free);
        let change = free.iter().map(|e| (next[*e] - x[*e]).abs()).fold(0.0, f64::max);
        x = next;
        (steps, since) = (steps + 1, since + 1);
        w = m.worth(&x, sharp, 1e-5, stop)?;
        let mut solves = w.solves;
        if stop.load(Relaxed) {
            break Why::Stopped;
        }
        had.push(w.value);
        let gain = |back: usize| if had.len() > back { had[had.len() - 1 - back] / w.value - 1.0 } else { f64::INFINITY };
        if sharp >= SHARP && w.over < 1e-3 && (change < 0.01 || gain(10).abs() < 1e-3) {
            on(&progress(&w, steps, s.steps, change, solves, m.room, Look::new(&m, origin, p.cell, &w.density, &kept)));
            break Why::Settled;
        }
        // the last steps have to be enough to come to full and empty
        let hurry = since >= PAUSE[0] && s.steps - steps.min(s.steps) <= PAUSE[0] * (1 + (SHARP / sharp).same_log2().ceil() as usize);
        if sharp < SHARP && (hurry || since >= PAUSE[1] || since >= PAUSE[0] && gain(1) < 0.01 && w.over < 1e-3 || change < 0.01) {
            let mut by = SHARPER;
            loop {
                let more = m.worth(&x, (sharp * by).min(SHARP), 1e-5, stop)?;
                solves += more.solves;
                if stop.load(Relaxed) || hurry || more.value <= WORSE * w.value || by < 1.05 {
                    (sharp, since, w) = ((sharp * by).min(SHARP), 0, more);
                    break;
                }
                by = by.sqrt();
            }
            mma.forget();
            had.clear();
        }
        if !on(&progress(&w, steps, s.steps, change, solves, m.room, Look::new(&m, origin, p.cell, &w.density, &kept))) {
            break Why::Stopped;
        }
        if steps >= s.steps {
            break Why::StepLimit;
        }
    };
    let soft = m.soft(&x);
    let (density, _) = m.density(&soft, sharp, EVEN);
    let solid: Vec<bool> = density.iter().map(|d| *d >= 0.5).collect();
    let full = |s: &bool, c: &Cell| if *c == Cell::Off { 0.0 } else if *s { 1.0 } else { EMPTY };
    let (mut whole, mut compliance) = if why == Why::Stopped {
        (vec![], vec![])
    } else {
        let all: Vec<f64> = m.cells.iter().map(|c| (*c != Cell::Off) as u8 as f64).collect();
        let whole = m.carry(&all, &all, 1e-6, stop)?.0;
        let scale: Vec<f64> = solid.iter().zip(&m.cells).map(|(s, c)| full(s, c)).collect();
        let weight: Vec<f64> = solid.iter().map(|s| *s as u8 as f64).collect();
        (whole, m.carry(&scale, &weight, 1e-8, stop)?.0)
    };
    if stop.load(Relaxed) {
        // told to while these were worked out: they are not
        (why, whole, compliance) = (Why::Stopped, vec![], vec![]);
    }
    let kept = solid.iter().filter(|s| **s).count() as f64 / m.room as f64;
    let grey = density.iter().map(|d| 4.0 * d * (1.0 - d)).sum::<f64>() / m.room as f64;
    let pieces = pieces(&solid, m.dims).1;
    let kept_cells = m.cells.iter().map(|c| *c == Cell::Kept).collect();
    Ok(Outcome { origin, cell: p.cell, dims: m.dims, density, field: field_of(&soft, &solid, 0.5), solid, kept_cells, apart: vec![], may: vec![], part: m.part, plate: None, kept, compliance, whole, grey, pieces, steps, why })
}

#[cfg(test)]
mod tests;
