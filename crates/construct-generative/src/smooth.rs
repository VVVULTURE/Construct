//! The new part between places as a smooth closed mesh.
//!
//! The surface is taken from the field the cells were cut from, not from the cells: that field is
//! smooth by itself and has the surface between two cells where it belongs. What has to be exact is
//! put in by exact distances: nothing comes into the ways through the places' holes or nearer to
//! what has to stay clear, and pads of points have their own shape.

use super::join::Cells;
use super::*;
use construct_mesh::cut::plane_cut;
use construct_mesh::lattice::{depth, from_field};
use glam::DVec2;

/// What the figures of a finished part come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Judge {
    /// A study whose elements follow its surface: on bodies with a known answer it is right to a few percent, on
    /// finished parts of the search it stays within a tenth as its elements get smaller. For each load case
    /// what is told of a place where the highest stress has no true value, and how high it shows there (MPa); the figures are those
    /// of the rest.
    Surface {
        apart: Vec<Option<(String, f64)>>,
        /// The part is so large for its members that the elements had to be larger than a third of one. On five parts they found up to a
        /// sixth too much strength then.
        coarse: bool,
    },
    /// A study with cubes, and why no other: on a round bar their stress is up to a fifth too low or a tenth too high, by how it
    /// lies; on finished parts of the search it was a quarter too low, and half of the true one in a wall one cube thick.
    Cubes(&'static str),
}

impl Judge {
    /// Whether it is the study whose elements follow the surface.
    pub fn on_surface(&self) -> bool {
        matches!(self, Judge::Surface { .. })
    }

    /// In plain words, to stand beside the figures of these cases.
    pub fn said(&self, checked: &[Checked]) -> String {
        match self {
            Judge::Surface { apart, coarse } => {
                let mut out = format!("The figures are from a study that follows its surface, right to about a {}.", if *coarse { "fifth" } else { "tenth" });
                for (c, (what, high)) in checked.iter().zip(apart).filter_map(|(c, a)| Some((c, a.as_ref()?))) {
                    let of = if checked.len() > 1 { format!("{}: ", c.name) } else { String::new() };
                    out += &format!(" {of}{high:.0} MPa show {what}, and more the closer one looks; what counts is the {:.0} MPa of the rest.", c.stress);
                }
                out
            }
            Judge::Cubes(why) => format!("The figures are from cubes, {why}. How far it moves is certain; its highest stress can be a third higher, and twice as high where a wall is only a cell or two thick."),
        }
    }
}

/// The new part, smooth.
#[derive(Debug, Clone)]
pub struct Smooth {
    /// It reaches a little into places that are bodies, so that both can be made one.
    pub mesh: TriMesh,
    /// How much fuller than the cells it had to be made to keep the limits (mm); at 0 the new part has
    /// the volume of its cells.
    pub fuller: f64,
    /// Where it was made thicker because the stress was too high there.
    pub thicker: Vec<Thicker>,
    /// Of the new part with the places (mm³, g).
    pub volume: f64,
    pub mass: f64,
    /// The furthest its surface is from that of the cells it was made from (mm), beside the places.
    pub off: f64,
    /// Closed hollows inside.
    pub hollows: usize,
    /// Places where the surface goes through itself; none, unless a crease could not be cleared up.
    pub crossings: usize,
    /// A study of the smooth part with the cells it was found with, by which it `holds`.
    pub checked: Vec<Checked>,
    /// The same with cells half as large, which see higher peaks in corners and also at the steps the
    /// cells themselves make; none where that would be too many.
    pub finer: Option<Vec<Checked>>,
    pub holds: bool,
    /// Whether the finer study keeps the limits as well.
    pub finer_holds: Option<bool>,
    /// What `checked` comes from. Where that is a study on its surface, there is no finer one with cubes.
    pub judge: Judge,
    /// The safety it had before all of it had to be made fuller, or that a study on its surface found: a design a little stronger is much lighter than that.
    pub short: Option<f64>,
}

/// Samples for each cell, along an edge.
pub(crate) const FINE: usize = 2;
/// The same for one that may only weigh so much: thinner, while it is too heavy.
pub(crate) const THINNER: [f64; 5] = [0.0, -0.05, -0.1, -0.2, -0.3];
/// So high over the bed a print stands straight on it (cells).
const FOOT: usize = 1;
/// The first sample within the room, see [`Grid::round`].
const ROOM: usize = 2 * FINE;
/// A place where a part is made thicker: by so much (mm) in its middle, and less round it, to nothing [`ROUND`] cells away.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thicker {
    pub at: DVec3,
    pub by: f64,
}

/// How far a thicker place reaches (cells).
const ROUND: f64 = 2.5;

impl Thicker {
    fn at(&self, p: DVec3, cell: f64) -> f64 {
        let r = (p - self.at).length_squared() / (ROUND * cell).powi(2);
        if r < 1.0 { self.by * (1.0 - r).powi(2) } else { 0.0 }
    }
}

/// How much thicker a part is made at a place (mm).
pub(crate) fn more_at(thicker: &[Thicker], p: DVec3, cell: f64) -> f64 {
    thicker.iter().map(|t| t.at(p, cell)).fold(0.0, f64::max)
}

/// So often places with too much stress are made thicker, one after the other, and by how much each time at least (cells). At
/// most so many at once, and none by more than this.
const TIMES: usize = 10;
const EACH: f64 = 0.12;
const MANY_PLACES: usize = 40;
const THICKEST: f64 = 1.0;

/// A part that was made as strong as asked, and what that took.
pub(crate) struct Strengthened<T> {
    pub part: T,
    pub fuller: f64,
    pub thicker: Vec<Thicker>,
    pub checked: Vec<Checked>,
    pub holds: bool,
    /// The best safety there was before all of it was made fuller, if it had to be.
    pub short: Option<f64>,
}

/// Makes a part thicker where its stress is too high: at the worst of those places, each with how many times too high it is, no two
/// close together. False where there is nothing more to be done.
pub(crate) fn thicken(thicker: &mut Vec<Thicker>, mut hot: Vec<(DVec3, f64)>, cell: f64) -> bool {
    hot.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.x.total_cmp(&b.0.x)).then(a.0.y.total_cmp(&b.0.y)).then(a.0.z.total_cmp(&b.0.z)));
    let mut chosen: Vec<(DVec3, f64)> = vec![];
    for h in hot {
        if chosen.len() < MANY_PLACES && chosen.iter().all(|c| c.0.distance(h.0) > 1.2 * cell) {
            chosen.push(h);
        }
    }
    let mut more = false;
    for (at, over) in chosen {
        let by = EACH * cell * (1.0 + 10.0 * (over - 1.0)).clamp(1.0, 3.0);
        match thicker.iter_mut().find(|t| t.at.distance(at) < 1.2 * cell) {
            Some(t) if t.by < THICKEST * cell => (t.by, more) = ((t.by + by).min(THICKEST * cell), true),
            Some(_) => {}
            None => {
                thicker.push(Thicker { at, by });
                more = true;
            }
        }
    }
    more
}

/// Makes a part, looks at it in a study, and makes it again until it keeps its limits. Where only the stress is too high, only
/// the places where it is get thicker: often they are few, and to make all of it fuller for them can double its weight. That
/// is done where nothing else helps. `look` gives the mesh of what was made, and its volume with its places.
#[allow(clippy::type_complexity)]
pub(crate) fn strengthen<T>(j: &Join, q: &Joined, l: &Light, o: &Outcome, make: &dyn Fn(f64, &[Thicker]) -> Result<T, String>, look: &dyn Fn(&T) -> (&TriMesh, f64), stop: &AtomicBool) -> Result<Strengthened<T>, String> {
    let full = o.part.iter().filter(|p| **p).count() as f64 * o.cell.powi(3);
    let fits = |volume: f64| l.weighs.is_none_or(|w| volume <= w.grams(full) * if matches!(w, Most::Grams(_)) { 1000.0 / j.material.density } else { 1.0 });
    // Made thinner a leg can go, and all it carries falls off with it. That is light enough then, and carries what is asked of it as
    // well where that is little: it has to be there. Asked are the cells with others on both sides, along two ways at least
    let n = o.dims;
    let deep: Vec<usize> = (0..o.solid.len())
        .filter(|e| {
            let at = [e % n[0], e / n[0] % n[1], e / n[0] / n[1]];
            let step = [1, n[0], n[0] * n[1]];
            o.solid[*e] && !q.places.iter().any(|p| p[*e]) && (0..3).filter(|a| at[*a] > 0 && at[*a] + 1 < n[*a] && o.solid[e - step[*a]] && o.solid[e + step[*a]]).count() >= 2
        })
        .collect();
    let whole = |mesh: &TriMesh| {
        let there = construct_fea::cells_inside(mesh, o.origin, o.cell, o.dims);
        deep.iter().filter(|e| !there[**e]).count() as f64 <= LOST * deep.len() as f64
    };
    let halt = || if stop.load(Relaxed) { Err(construct_fea::STOPPED.to_string()) } else { Ok(()) };
    let mut short: Option<f64> = None;
    // what the part as it is keeps of what is asked, once that is known
    let mut plain: Option<f64> = None;
    let kept = |c: &[Checked]| c.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min) / l.asks();
    if l.weighs.is_none() {
        let mut before = (0.0, usize::MAX);
        let mut thicker: Vec<Thicker> = vec![];
        let safety = |c: &[Checked]| c.iter().map(|c| c.safety).fold(f64::INFINITY, f64::min);
        for _ in 0..TIMES {
            halt()?;
            // (what cannot be made with these places is made fuller below)
            let Ok(part) = make(0.0, &thicker) else { break };
            let mut hot = vec![];
            let checked = study_where(j, q, l, o, look(&part).0, 1, &mut hot)?;
            let now = (kept(&checked), hot.len());
            if keeps(l, &checked) && whole(look(&part).0) {
                return Ok(Strengthened { part, fuller: 0.0, thicker, checked, holds: true, short: None });
            }
            let first = *plain.get_or_insert(now.0);
            if first < lightest::FAR && before.1 != usize::MAX && lightest::creeps(before.0, before.1, now.0, now.1) {
                break;
            }
            before = now;
            // it has to be the stress alone that is wrong, and in a part that is whole
            let other = Light { safety: 0.0, ..l.clone() };
            if keeps(&other, &checked) {
                short = Some(short.unwrap_or(0.0f64).max(safety(&checked)));
            }
            if !keeps(&other, &checked) || checked.iter().any(|c| !c.stress.is_finite()) || hot.is_empty() {
                break;
            }
            if !thicken(&mut thicker, hot, o.cell) {
                break;
            }
        }
    }
    let mut last: Option<Strengthened<T>> = None;
    let ways: &[f64] = if l.weighs.is_some() { &THINNER } else { &FULLER };
    // the plain one was looked at above. Where it is far off, and the fullest of all as well, none between the two holds
    let mut ways: Vec<f64> = ways[usize::from(plain.is_some())..].to_vec();
    if plain.is_some_and(|p| p < lightest::FAR) {
        ways.rotate_right(1);
    }
    let mut tried = 0;
    while let Some(by) = ways.get(tried).copied() {
        tried += 1;
        halt()?;
        let part = make(by * o.cell, &[])?;
        let (mesh, volume) = look(&part);
        let there = whole(mesh);
        if !there && last.is_some() {
            continue;
        }
        let checked = study(j, q, l, o, mesh, 1)?;
        let holds = keeps(l, &checked) && fits(volume) && there;
        if tried == 1 && plain.is_some_and(|p| p < lightest::FAR) {
            if kept(&checked) >= lightest::FAR {
                // the least full that holds, in their order
                ways.rotate_left(1);
                (tried, plain) = (0, None);
                continue;
            }
            ways.clear();
        }
        last = Some(Strengthened { part, fuller: by * o.cell, thicker: vec![], checked, holds, short });
        if holds {
            break;
        }
    }
    last.ok_or_else(|| "nothing is left of the part".into())
}

/// The share of its inner cells a finished part may lack.
const LOST: f64 = 0.1;

/// The field the smooth surface is drawn from, without the faint streaks a search leaves where nothing came to be: made fuller,
/// the surface would show them, as limbs that no study of the cells ever saw.
pub(crate) fn design_field(o: &Outcome) -> Vec<f32> {
    // (three cells off the surface knows nothing of it: closer, flat sides came out a little askew)
    let beside = near(&o.solid, o.dims, 3.0, true);
    o.field.iter().zip(&o.solid).zip(beside).map(|((v, s), b)| if *s || b { *v } else { 0.0 }).collect()
}

/// How much fuller it is made, one after the other, while it misses a limit (cells).
pub(crate) const FULLER: [f64; 7] = [0.0, 0.05, 0.1, 0.15, 0.2, 0.3, 0.45];
/// An edge between corners on a round surface may be this far off it (mm).
const TRUE: f64 = 0.004;
/// How far a corner taken from the samples may be off something exact it belongs on (steps).
const REACH: f64 = 0.35;
/// The most cells a finer study is made with.
pub(crate) const FINER: usize = 1_500_000;

/// The part of a value between samples 1 and 2 of four, smooth from one stretch to the next.
fn between_four(v: [f32; 4], t: f32) -> f32 {
    let [a, b, c, d] = v;
    b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))
}

/// Samples of a field given at the middles of cells, as [`Grid`] says; 0 outside.
#[derive(Clone)]
pub(crate) struct Grid {
    pub o: DVec3,
    pub step: f64,
    pub n: [usize; 3],
}

impl Grid {
    /// Two cells to spare all round.
    pub fn round(origin: DVec3, cell: f64, dims: [usize; 3]) -> Grid {
        let step = cell / FINE as f64;
        Grid { o: origin - 1.75 * cell, step, n: dims.map(|d| (d + 4) * FINE) }
    }

    pub fn count(&self) -> usize {
        self.n.iter().product()
    }

    pub fn sample(&self, field: &[f32], origin: DVec3, cell: f64, dims: [usize; 3]) -> Vec<f32> {
        let at = |i: i64, a: usize| (i >= 0 && i < dims[a] as i64).then_some(i as usize);
        // along each axis: the four cells round a sample and how far it is between the middle two
        let along: Vec<Vec<([Option<usize>; 4], f32)>> = (0..3)
            .map(|a| {
                (0..self.n[a])
                    .map(|i| {
                        let v = (self.o[a] + i as f64 * self.step - origin[a]) / cell - 0.5;
                        let b = v.floor();
                        ([-1, 0, 1, 2].map(|d| at(b as i64 + d, a)), (v - b) as f32)
                    })
                    .collect()
            })
            .collect();
        (0..self.count())
            .into_par_iter()
            .map(|e| {
                let [i, j, k] = [e % self.n[0], e / self.n[0] % self.n[1], e / self.n[0] / self.n[1]];
                let ((x, tx), (y, ty), (z, tz)) = (&along[0][i], &along[1][j], &along[2][k]);
                between_four(z.map(|z| z.map_or(0.0, |z| between_four(y.map(|y| y.map_or(0.0, |y| between_four(x.map(|x| x.map_or(0.0, |x| field[(z * dims[1] + y) * dims[0] + x])), *tx))), *ty))), *tz)
            })
            .collect()
    }

    pub fn cells(&self) -> Cells {
        Cells { origin: self.o - self.step / 2.0, cell: self.step, dims: self.n }
    }

    /// How far every sample is outside of a body, negative within; right up to `far`.
    pub fn outside(&self, m: &TriMesh, far: f64) -> Vec<f32> {
        depth(m, self.o, self.step, self.n, far).into_iter().map(|d| -d).collect()
    }
}

/// How far a sample is outside of a pad.
fn pad_distance(s: &Spot, p: DVec3) -> Option<f64> {
    match s {
        Spot::Ball { at, radius } => Some((p - *at).length() - radius),
        Spot::Disc { at, axis, radius, thick, hole } => {
            let n = axis.normalize();
            let d = p - *at;
            let (up, out) = (d.dot(n).abs() - thick / 2.0, (d - n * d.dot(n)).length());
            let side = if *hole > 0.0 { (out - radius).max(hole - out) } else { out - radius };
            Some(if up > 0.0 && side > 0.0 { up.same_hypot(side) } else { up.max(side) })
        }
        Spot::Body(_) | Spot::Faces(_) => None,
    }
}

/// How the smooth surface of a print is made. What was kept is made again the way it was made then, as its figures are of that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Smoothing {
    /// As up to version 0.1.0.245: dents in leaning sides are cut off, and arches end in a flat strip.
    First,
    /// In no release, only between 0.1.0.245 and 0.1.0.253: dents are filled from beneath, and arches close in a ridge.
    Ridged,
    /// In version 0.1.0.253. And what the search only left a faint trace of, away from the design, does not come out as a limb.
    Clean,
    /// And the steps of the grid are evened out.
    Even,
}

/// The smooth surface of what [`lightest`] found for a [`join`], made so many mm fuller than its cells.
pub fn smooth_mesh(j: &Join, q: &Joined, l: &Light, o: &Outcome, fuller: f64, thicker: &[Thicker], how: Smoothing) -> Result<TriMesh, String> {
    Ok(shaper(j, q, l, o, true, how)?(fuller, thicker)?.mesh)
}

/// The surface as it was found.
pub(crate) struct Shape {
    pub mesh: TriMesh,
    pub hollows: usize,
}

pub(crate) type Shaper<'a> = Box<dyn Fn(f64, &[Thicker]) -> Result<Shape, String> + 'a>;

/// Makes the smooth surface for any fullness in mm, with the pads of points in it or without them: then
/// it reaches into them as it does into bodies.
pub(crate) fn shaper<'a>(j: &'a Join, q: &'a Joined, l: &'a Light, o: &'a Outcome, with_pads: bool, how: Smoothing) -> Result<Shaper<'a>, String> {
    if o.field.len() != o.solid.len() {
        return Err("the design was kept without what a smooth shape is made from".into());
    }
    let g = Grid::round(o.origin, o.cell, o.dims);
    let mut exact = Exact::new(j, &g, o.cell);
    // a plate runs on past its two sides and is cut off there, so that their edges are sharp
    let mut long = None;
    if let Some(a) = l.making.plate {
        // flat where its cells end
        let new = q.new_cells(o);
        let c = Cells { origin: o.origin, cell: o.cell, dims: o.dims };
        let along = (0..new.len()).filter(|e| new[*e]).map(|e| c.at(e)[a]);
        if let Some((lo, hi)) = along.clone().min().zip(along.max()) {
            (exact.box_of.0[a], exact.box_of.1[a]) = (o.origin[a] + lo as f64 * o.cell, o.origin[a] + (hi + 1) as f64 * o.cell);
            let sides = [exact.box_of.0[a], exact.box_of.1[a]];
            // not through a pad that is thicker
            let within = j.places.iter().filter(|p| pad_distance(&p.spot, DVec3::ZERO).is_some()).all(|p| super::join::extent_of(&p.spot).iter().all(|e| e[a] > sides[0] - 1e-6 && e[a] < sides[1] + 1e-6));
            if within {
                let mut more = Exact::new(j, &g, o.cell);
                (more.box_of.0[a], more.box_of.1[a]) = (sides[0] - 1.5 * o.cell, sides[1] + 1.5 * o.cell);
                let hold = barriers(j, q, o, &g, &more, with_pads);
                long = Some((a, sides.map(Some), more, hold));
            }
        }
    }
    // and a print runs on into its bed, to stand flat on it
    if let (Some(b), Room::Round(_), None) = (l.making.print, &j.room, &long) {
        let mut more = Exact::new(j, &g, o.cell);
        let mut sides = [None; 2];
        if b.down {
            sides[1] = Some(exact.box_of.1[b.axis]);
            more.box_of.1[b.axis] += 1.5 * o.cell;
        } else {
            sides[0] = Some(exact.box_of.0[b.axis]);
            more.box_of.0[b.axis] -= 1.5 * o.cell;
        }
        let hold = barriers(j, q, o, &g, &more, with_pads);
        long = Some((b.axis, sides, more, hold));
    }
    let bodies = j.places.iter().fold(vec![f32::INFINITY; g.count()], |a, p| if let Spot::Body(m) = &p.spot { a.iter().zip(g.outside(m, 2.0 * o.cell)).map(|(a, b)| a.min(b)).collect() } else { a });
    let free = surface_field(j, q, l, o, &g, with_pads, how);
    let hold = barriers(j, q, o, &g, &exact, with_pads);
    let c = g.cells();
    // the cell each sample is in, if any
    let cell_of = |e: usize| {
        let at = ((c.middle(c.at(e)) - o.origin) / o.cell).floor();
        (0..3).all(|a| at[a] >= 0.0 && at[a] < o.dims[a] as f64).then(|| ((at.z as usize) * o.dims[1] + at.y as usize) * o.dims[0] + at.x as usize)
    };
    // so full that, places aside, there is as much of it as of the cells
    let placed: Vec<bool> = (0..o.solid.len()).map(|e| q.places.iter().any(|p| p[e])).collect();
    let counts: Vec<bool> = (0..g.count()).map(|e| cell_of(e).is_none_or(|e| !placed[e])).collect();
    let wanted = o.solid.iter().zip(&placed).filter(|(s, p)| **s && !**p).count() * FINE.pow(3);
    // summed in blocks of a fixed size, so that threads do not matter
    let much = |by: f32| (0..g.count()).collect::<Vec<_>>().par_chunks(4096).map(|b| b.iter().filter(|e| counts[**e]).map(|e| (0.5 - (free[*e] - by).max(hold[*e]) / g.step as f32).clamp(0.0, 1.0) as f64).sum::<f64>()).collect::<Vec<_>>().iter().sum::<f64>();
    let (mut lo, mut hi) = (-o.cell as f32, o.cell as f32);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if much(mid) < wanted as f64 { lo = mid } else { hi = mid }
    }
    let own = (lo + hi) / 2.0;
    let pads: Vec<f32> = (0..g.count()).into_par_iter().map(|e| exact.pad(c.middle(c.at(e))) as f32).collect();
    drop(counts);
    Ok(Box::new(move |fuller, thicker| {
        let level = own + fuller as f32;
        let there: Vec<f32> = (0..g.count()).into_par_iter().map(|e| { let p = c.middle(c.at(e)); level + more_at(thicker, p, o.cell) as f32 }).collect();
        // left out they are in the way of a tool and hold up all the same, as bodies do
        let (none, both) = if with_pads { (vec![], vec![]) } else { (vec![f32::INFINITY; g.count()], bodies.iter().zip(&pads).map(|(a, b)| a.min(*b)).collect::<Vec<f32>>()) };
        let (pads, bodies) = if with_pads { (&pads, &bodies) } else { (&none, &both) };
        let make = |exact: &Exact, hold: &[f32]| {
            let mut field: Vec<f32> = (0..g.count()).into_par_iter().map(|e| (free[e] - there[e]).min(pads[e]).max(hold[e])).collect();
            made(&mut field, l, &g, bodies, pads, hold, how);
            let (raw, _, hollows) = from_field(&field, g.o, g.step, g.n);
            // where corners put right would fold the surface, in the crease beside a pad, they are only
            // kept out of where nothing may be
            let mut folds: Vec<DVec3> = vec![];
            loop {
                let mut mesh = raw.clone();
                exact.correct(&mut mesh, g.step, &folds, with_pads);
                let found = crossings(&mesh, g.step);
                if found.is_empty() || folds.len() > 1000 || found.iter().all(|p| folds.contains(p)) {
                    if let (Some(b), true) = (l.making.print, found.is_empty() && how >= Smoothing::Ridged) {
                        let fixed = |p| placed_near(q, o, p);
                        let leans = Leans::new(b, o, &fixed);
                        if how >= Smoothing::Even {
                            // (if that would fold it, it stays as rough as it was)
                            let before = mesh.clone();
                            // a pad and its hole have their size to the last digit
                            let pad = |p: DVec3| j.places.iter().any(|a| pad_distance(&a.spot, p).is_some_and(|d| d.abs() < 0.3 * g.step));
                            even(&mut mesh, &|p| p.dot(leans.up) <= leans.over || (leans.fixed)(p) || pad(p), g.step);
                            // and what has to be clear, a bolt's way into its hole as well, is so again
                            exact.correct(&mut mesh, g.step, &folds, with_pads);
                            if !crossings(&mesh, g.step).is_empty() {
                                mesh = before;
                            }
                        }
                        ridges(&mut mesh, &leans, o.cell, g.step);
                    }
                    return Shape { mesh, hollows };
                }
                folds.extend(found);
            }
        };
        if let Some((a, sides, exact, hold)) = &long {
            let s = make(exact, hold);
            let out = DVec3::AXES[*a];
            let (mut mesh, mut open) = (s.mesh, false);
            for (k, at) in sides.iter().enumerate() {
                if let Some(at) = at {
                    let [over, under] = plane_cut(&mesh, out * *at, out, true);
                    let cut = if k == 0 { over } else { under };
                    (mesh, open) = (cut.mesh, open || cut.open);
                }
            }
            if !open && !mesh.indices.is_empty() && construct_mesh::analyse(&mesh, 45.0).watertight() {
                return Ok(Shape { mesh, hollows: s.hollows });
            }
        }
        // the edges of a plate come out a little blunt this way
        Some(make(&exact, &hold)).filter(|s| !s.mesh.indices.is_empty()).ok_or_else(|| "nothing is left of the part".into())
    }))
}

/// The volume of a new part with its places: a body counts by its exact shape, of `mesh` what is beside the bodies, and of
/// pads what is beside both. In columns `step` apart, along which it is exact.
///
/// Counting cells as wide as the grid the mesh was made on says up to 5 % too much, as its walls keep to that grid.
pub(crate) fn volume_with(j: &Join, mesh: &TriMesh, step: f64) -> f64 {
    let bodies: Vec<&TriMesh> = j.places.iter().filter_map(|p| if let Spot::Body(m) = &p.spot { Some(m) } else { None }).collect();
    let own: f64 = bodies.iter().map(|m| construct_mesh::analyse(m, 45.0).volume).sum();
    let pads: Vec<(&Spot, DVec3, DVec3)> = j.places.iter().filter(|p| pad_distance(&p.spot, DVec3::ZERO).is_some()).filter_map(|p| if let [a, b] = extent_of(&p.spot)[..] { Some((&p.spot, a, b)) } else { None }).collect();
    let (lo, hi) = mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from))).chain(pads.iter().flat_map(|p| [p.1, p.2])).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| (a.min(p), b.max(p)));
    if !(hi - lo).is_finite() {
        return own;
    }
    // (a little beside the middle, as corners like to be on round numbers)
    let from = lo.truncate() + DVec2::new(0.4637, 0.5291) * step;
    let [nx, ny] = [hi.x - from.x, hi.y - from.y].map(|d| (d / step).floor().max(0.0) as usize + 1);
    // where each column goes in and out: of the part, and of any body
    let mut turns: Vec<Vec<(f64, i32, i32)>> = vec![vec![]; nx * ny];
    for (m, body) in std::iter::once((mesh, false)).chain(bodies.iter().map(|m| (*m, true))) {
        for t in m.indices.chunks_exact(3) {
            let [a, b, c] = [0, 1, 2].map(|k| DVec3::from(m.positions[t[k] as usize].map(f64::from)));
            let side = |p: DVec3, q: DVec3, at: DVec2| (q.truncate() - p.truncate()).perp_dot(at - p.truncate());
            let area = side(a, b, c.truncate());
            if area == 0.0 {
                continue;
            }
            let (l, h) = (a.min(b).min(c), a.max(b).max(c));
            let range = |l: f64, h: f64, from: f64, n: usize| (((l - from) / step).ceil().max(0.0) as usize)..(((h - from) / step).floor() + 1.0).clamp(0.0, n as f64) as usize;
            for y in range(l.y, h.y, from.y, ny) {
                for x in range(l.x, h.x, from.x, nx) {
                    let at = from + DVec2::new(x as f64, y as f64) * step;
                    let w = [side(b, c, at) / area, side(c, a, at) / area, side(a, b, at) / area];
                    if w.iter().all(|w| *w >= 0.0) {
                        let way = if area > 0.0 { -1 } else { 1 };
                        turns[y * nx + x].push((w[0] * a.z + w[1] * b.z + w[2] * c.z, if body { 0 } else { way }, if body { way } else { 0 }));
                    }
                }
            }
        }
    }
    let mut long = 0.0;
    for (k, t) in turns.iter_mut().enumerate() {
        t.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut part, mut body) = (0, 0);
        for w in 0..t.len().saturating_sub(1) {
            (part, body) = (part + t[w].1, body + t[w].2);
            if part > 0 && body <= 0 {
                long += t[w + 1].0 - t[w].0;
            }
        }
        // the pads are in the mesh, or belong to it all the same
        let at = from + DVec2::new((k % nx) as f64, (k / nx) as f64) * step;
        for (n, (_, l, h)) in pads.iter().enumerate().filter(|(_, p)| at.x >= p.1.x && at.y >= p.1.y && at.x <= p.2.x && at.y <= p.2.y) {
            for i in 0..((h.z - l.z) / step).ceil() as usize {
                let z = l.z + (i as f64 + 0.5) * step;
                let of = |p: &Spot| pad_distance(p, at.extend(z)).is_some_and(|d| d < 0.0);
                let (part, body) = t.iter().take_while(|t| t.0 < z).fold((0, 0), |s, t| (s.0 + t.1, s.1 + t.2));
                if of(pads[n].0) && part <= 0 && body <= 0 && !pads[..n].iter().any(|p| of(p.0)) {
                    long += step;
                }
            }
        }
    }
    own + long * step * step
}

/// Smooths what [`lightest`] found for a [`join`], and works its figures out again.
pub fn smooth(j: &Join, q: &Joined, l: &Light, o: &Outcome, stop: &AtomicBool) -> Result<Smooth, String> {
    let shape = shaper(j, q, l, o, true, Smoothing::Even)?;
    let placed: Vec<bool> = (0..o.solid.len()).map(|e| q.places.iter().any(|p| p[e])).collect();
    let volume_of = |mesh: &TriMesh| volume_with(j, mesh, o.cell / 10.0);
    let made = strengthen(j, q, l, o, &shape, &|s| (&s.mesh, volume_of(&s.mesh)), stop)?;
    let (Shape { mesh, hollows, .. }, fuller, thicker, checked, holds, short) = (made.part, made.fuller, made.thicker, made.checked, made.holds, made.short);
    if stop.load(Relaxed) {
        return Err(construct_fea::STOPPED.into());
    }
    let crossings = crossings(&mesh, o.cell / FINE as f64).len();
    let finer = if o.solid.iter().filter(|s| **s).count() * 8 <= FINER { Some(study(j, q, l, o, &mesh, 2)?) } else { None };
    let volume = volume_of(&mesh);
    let judge = Judge::Cubes("as it is studied together with its places");
    Ok(Smooth { judge, off: furthest(&mesh, o, &placed), mesh, fuller, thicker, volume, mass: volume * j.material.density / 1000.0, hollows, crossings, checked, finer_holds: finer.as_ref().map(|f| keeps(l, f)), finer, holds, short })
}

/// The cells of places the new part only reaches into: bodies, and without pads in it also those of points.
fn own_cells(j: &Join, q: &Joined, with_pads: bool) -> Vec<bool> {
    let all: Vec<&Vec<bool>> = j.places.iter().zip(&q.places).filter(|p| match p.0.spot { Spot::Body(_) => true, Spot::Faces(_) => false, _ => !with_pads }).map(|p| p.1).collect();
    (0..q.clear.len()).map(|e| all.iter().any(|p| p[e])).collect()
}

/// The new part's own field in mm, negative within, without pads and limits.
fn surface_field(j: &Join, q: &Joined, l: &Light, o: &Outcome, g: &Grid, with_pads: bool, how: Smoothing) -> Vec<f32> {
    // the cells of a place with a shape of its own go on with what is in front of them, two deep: as full
    // they would leave a film on its sides, as empty the new part would shrink away from it
    let mut known: Vec<bool> = own_cells(j, q, with_pads).iter().map(|p| !p).collect();
    let of_design = if how >= Smoothing::Clean { design_field(o) } else { o.field.clone() };
    let mut field: Vec<f32> = of_design.into_iter().zip(&known).map(|(v, k)| if *k { v } else { 0.0 }).collect();
    let c = Cells { origin: o.origin, cell: o.cell, dims: o.dims };
    let step = [1, o.dims[0], o.dims[0] * o.dims[1]];
    for _ in 0..2 {
        let more: Vec<(usize, f32)> = (0..field.len())
            .filter(|e| !known[*e])
            .filter_map(|e| {
                let at = c.at(e);
                let beside = (0..3).flat_map(|a| [(at[a] > 0).then(|| e - step[a]), (at[a] + 1 < o.dims[a]).then(|| e + step[a])]).flatten();
                beside.filter(|q| known[*q]).map(|q| field[q]).reduce(f32::max).map(|v| (e, v))
            })
            .collect();
        for (e, v) in more {
            (field[e], known[e]) = (v, true);
        }
    }
    // at a flat side the filter's field falls from full to empty by one part in its radius a mm
    let scale = (l.member / PLATE) as f32;
    let mut out: Vec<f32> = g.sample(&field, o.origin, o.cell, o.dims).into_iter().map(|v| (0.5 - v) * scale).collect();
    if let Some(b) = l.making.print {
        struts(&mut out, b, o, g);
    }
    if let Some(a) = l.making.plate {
        let step = [1, g.n[0], g.n[0] * g.n[1]][a];
        let copy = out.clone();
        // from the third cell in from each side on it is the same
        let (lo, hi) = (4 * FINE, g.n[a] - 1 - 4 * FINE);
        let (lo, hi) = if lo < hi { (lo, hi) } else { (g.n[a] / 2, g.n[a] / 2) };
        out.iter_mut().enumerate().for_each(|(e, v)| {
            let i = e / step % g.n[a];
            *v = copy[e - i * step + i.clamp(lo, hi) * step];
        });
    }
    out
}

/// Thin struts from every cell to the one in the layer beneath that holds it, at the lean the design
/// was allowed: smoothing alone wears those places away.
pub(crate) fn struts(field: &mut [f32], b: Build, o: &Outcome, g: &Grid) {
    let c = Cells { origin: o.origin, cell: o.cell, dims: o.dims };
    let far = b.overhang.to_radians().same_tan() + 1e-9;
    let r = far as i64;
    let mut around: Vec<[i64; 2]> = (-r..=r).flat_map(|a| (-r..=r).map(move |b| [a, b])).filter(|[a, b]| ((a * a + b * b) as f64).sqrt() <= far).collect();
    around.sort_by_key(|[a, b]| a * a + b * b);
    let thick = 0.5 * o.cell;
    for e in (0..o.solid.len()).filter(|e| o.solid[*e]) {
        let at = c.at(e).map(|v| v as i64);
        let below = around.iter().map(|d| {
            let mut q = at;
            q[b.axis] -= if b.down { -1 } else { 1 };
            q[(b.axis + 1) % 3] += d[0];
            q[(b.axis + 2) % 3] += d[1];
            q
        });
        let is = |q: &[i64; 3]| (0..3).all(|a| q[a] >= 0 && q[a] < o.dims[a] as i64) && o.solid[c.id(q.map(|v| v as usize))];
        let place = |q: [i64; 3]| o.origin + (DVec3::from_array(q.map(|v| v as f64)) + 0.5) * o.cell;
        let bed = at[b.axis] == if b.down { o.dims[b.axis] as i64 - 1 } else { 0 };
        // the first is straight beneath: from the lowest layer the strut goes down to the bed
        let Some(under) = (if bed { below.clone().next() } else { below.clone().find(is) }) else { continue };
        let (p, q) = (place(at), place(under));
        let lo = ((p.min(q) - thick - g.o) / g.step).ceil().max(DVec3::ZERO);
        let hi = ((p.max(q) + thick - g.o) / g.step).floor();
        for z in lo.z as usize..=(hi.z as usize).min(g.n[2] - 1) {
            for y in lo.y as usize..=(hi.y as usize).min(g.n[1] - 1) {
                for x in lo.x as usize..=(hi.x as usize).min(g.n[0] - 1) {
                    let s = g.o + DVec3::new(x as f64, y as f64, z as f64) * g.step;
                    let t = ((s - p).dot(q - p) / (q - p).length_squared()).clamp(0.0, 1.0);
                    let v = &mut field[(z * g.n[1] + y) * g.n[0] + x];
                    *v = v.min(((s - p.lerp(q, t)).length() - thick) as f32);
                }
            }
        }
    }
}

/// Smoothing rounds what a printer or a tool needs as it is. This takes away what leans out further than
/// is printed without support, and fills what no tool gets to. `bodies` holds up and is in the way as well,
/// and pads stay where they are, even if they begin above the bed.
pub(crate) fn made(field: &mut [f32], l: &Light, g: &Grid, bodies: &[f32], pads: &[f32], hold: &[f32], how: Smoothing) {
    let step = [1, g.n[0], g.n[0] * g.n[1]];
    if let Some(b) = l.making.print {
        let (u, w) = ((b.axis + 1) % 3, (b.axis + 2) % 3);
        let reach = b.overhang.to_radians().same_tan() as f32;
        // the whole samples within reach and a ring at its end
        let r = (reach + 1e-4) as i64;
        let whole = (-r..=r).flat_map(|x| (-r..=r).map(move |y| (x as f32, y as f32))).filter(|(x, y)| x.same_hypot(*y) <= reach + 1e-4);
        let around: Vec<(f32, f32)> = whole.chain((0..16).map(|a| { let a = a as f32 * std::f32::consts::TAU / 16.0; (reach * a.same_cos(), reach * a.same_sin()) })).collect();
        // the first layer of the room is on the printer's bed
        let layers: Vec<usize> = if b.down { (0..g.n[b.axis]).rev().collect() } else { (0..g.n[b.axis]).collect() };
        let bed = layers.iter().position(|k| (0..g.n[u] * g.n[w]).any(|i| hold[k * step[b.axis] + i % g.n[u] * step[u] + i / g.n[u] * step[w]] < 0.0)).unwrap_or(0);
        // the filter wears the foot round where the room ends: what is over the bed goes straight down to it
        // (the room begins in the middle between the samples before and at `ROOM`)
        let foot: Vec<usize> = layers[bed..(ROOM + FOOT * FINE + 1).clamp(bed, layers.len())].to_vec();
        for k in foot.windows(2).rev() {
            for i in 0..g.n[u] * g.n[w] {
                let e = |k: usize| k * step[b.axis] + i % g.n[u] * step[u] + i / g.n[u] * step[w];
                field[e(k[0])] = field[e(k[0])].min(field[e(k[1])]).max(hold[e(k[0])]);
            }
        }
        // a layer between its samples
        let between = |of: &dyn Fn(usize) -> f32, k: usize, x: f32, y: f32| {
            let (x, y) = (x.clamp(0.0, g.n[u] as f32 - 1.001), y.clamp(0.0, g.n[w] as f32 - 1.001));
            let (i, j, s, t) = (x as usize, y as usize, x.fract(), y.fract());
            let at = |i: usize, j: usize| of(k * step[b.axis] + i * step[u] + j * step[w]);
            (at(i, j) * (1.0 - s) + at(i + 1, j) * s) * (1.0 - t) + (at(i, j + 1) * (1.0 - s) + at(i + 1, j + 1) * s) * t
        };
        // A leaning side comes out wavy, and all over a place that is a little too low would fall. So from the top down each
        // layer first gets beneath it what is further in than it may reach out: that fills those places, and ends by itself.
        for k in layers[bed..].windows(2).rev().filter(|_| how >= Smoothing::Ridged) {
            let under: Vec<f32> = (0..g.n[u] * g.n[w])
                .into_par_iter()
                .map(|i| {
                    let (x, y) = ((i % g.n[u]) as f32, (i / g.n[u]) as f32);
                    around.iter().map(|(a, c)| between(&|e| field[e], k[1], x + a, y + c)).fold(f32::NEG_INFINITY, f32::max)
                })
                .collect();
            for (i, v) in under.into_iter().enumerate() {
                let e = k[0] * step[b.axis] + i % g.n[u] * step[u] + i / g.n[u] * step[w];
                field[e] = field[e].min(v.max(hold[e]));
            }
        }
        for k in layers.windows(2).skip(bed) {
            let below = |x: f32, y: f32| between(&|e| field[e].min(bodies[e]), k[0], x, y);
            let new: Vec<f32> = (0..g.n[u] * g.n[w])
                .into_par_iter()
                .map(|i| {
                    let (x, y) = ((i % g.n[u]) as f32, (i / g.n[u]) as f32);
                    around.iter().map(|(a, b)| below(x + a, y + b)).fold(f32::INFINITY, f32::min)
                })
                .collect();
            for (i, held) in new.into_iter().enumerate() {
                let e = k[1] * step[b.axis] + i % g.n[u] * step[u] + i / g.n[u] * step[w];
                field[e] = field[e].max(held.min(pads[e]));
            }
        }
    }
    if let Some(m) = &l.making.mill {
        let shape: Vec<f32> = field.iter().zip(bodies).map(|(a, b)| a.min(*b)).collect();
        let open = milling::Mill::new(g.n, &m.from, m.radius / g.step).expect("the design was made with the same").open(&shape);
        // not into the bodies themselves, nor where nothing may be
        for (e, v) in field.iter_mut().enumerate() {
            if bodies[e] > 0.0 {
                *v = v.min(open[e]).max(hold[e]);
            }
        }
    }
}

/// The height of a print's bed along its way up.
pub(crate) fn bed_of(b: Build, o: &Outcome) -> f64 {
    if b.down { -(o.origin[b.axis] + o.dims[b.axis] as f64 * o.cell) } else { o.origin[b.axis] }
}

/// Whether a place lies within a cell of what stands for a place of the join.
pub(crate) fn placed_near(q: &Joined, o: &Outcome, p: DVec3) -> bool {
    let c = ((p - o.origin) / o.cell).floor();
    (-1..=1).any(|k| (-1..=1).any(|m| (-1..=1).any(|i| {
        let at = [c.x as i64 + i, c.y as i64 + m, c.z as i64 + k];
        (0..3).all(|a| at[a] >= 0 && at[a] < o.dims[a] as i64) && { let e = ((at[2] as usize) * o.dims[1] + at[1] as usize) * o.dims[0] + at[0] as usize; q.places.iter().any(|p| p[e]) }
    })))
}

/// What a print's walls have to keep to: which way is up, how low its walls may be, and over which height that counts.
pub(crate) struct Leans<'a> {
    pub up: DVec3,
    /// The cosine of a wall's lowest angle from the bed.
    flat: f64,
    /// How steep that is: up over along.
    slope: f64,
    pub over: f64,
    /// Places that hold up what lies on them.
    pub fixed: &'a (dyn Fn(DVec3) -> bool + Sync),
}

impl<'a> Leans<'a> {
    pub fn new(b: Build, o: &Outcome, fixed: &'a (dyn Fn(DVec3) -> bool + Sync)) -> Leans<'a> {
        let up = if b.down { -DVec3::AXES[b.axis] } else { DVec3::AXES[b.axis] };
        // (a little steeper, as what is stored is rounded; and upright walls can be so only to within a little)
        Leans { up, flat: ((90.0 - b.overhang).min(85.0) + 0.2).to_radians().same_cos(), slope: (90.0 - b.overhang).min(85.0).to_radians().same_tan(), over: bed_of(b, o) + 0.02 * o.cell, fixed }
    }

    /// Whether a triangle is too low, over the height from which that counts.
    pub fn low(&self, p: [DVec3; 3]) -> bool {
        // a normal's lean from straight down is the wall's angle from the bed
        let n = (p[1] - p[0]).cross(p[2] - p[0]);
        -n.dot(self.up) > self.flat * n.length() && (p[0] + p[1] + p[2]).dot(self.up) / 3.0 > self.over
    }

    /// Of a triangle that is too low the corner that is to go up, of those that `may`, and how far, if `most` is enough.
    pub fn lift(&self, p: [DVec3; 3], may: [bool; 3], most: f64) -> Option<(usize, f64)> {
        if !self.low(p) {
            return None;
        }
        let k = (0..3).filter(|k| may[*k]).max_by(|a, b| p[*a].dot(self.up).total_cmp(&p[*b].dot(self.up)).then(a.cmp(b)))?;
        let with = |h: f64| { let mut p = p; p[k] += self.up * h; p };
        let (mut lo, mut hi) = (0.0, most);
        if self.low(with(hi)) {
            return None;
        }
        for _ in 0..20 {
            let mid = 0.5 * (lo + hi);
            if self.low(with(mid)) { lo = mid } else { hi = mid }
        }
        Some((k, hi))
    }
}

/// How often a print's surface is evened out, and how far a corner goes each time towards the middle of those beside it, and back out.
const EVENED: usize = 12;
const IN: f64 = 0.5;
const OUT: f64 = -0.53;

/// Takes the steps out of a surface that was made on a grid by largest and smallest values, as a print's is: every corner goes a
/// little towards the middle of those beside it and then nearly as far back, all at once, over and over (Taubin 1995), which takes
/// what is rough and leaves what is large as it is. Corners that `stay` do not move, nor does what would go through itself.
pub(crate) fn even(mesh: &mut TriMesh, stay: &(dyn Fn(DVec3) -> bool + Sync), step: f64) {
    let was: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
    let mut held: Vec<bool> = was.par_iter().map(|p| stay(*p)).collect();
    let mut beside: Vec<Vec<u32>> = vec![vec![]; was.len()];
    for t in mesh.indices.chunks_exact(3) {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            for (a, b) in [(a, b), (b, a)] {
                if !beside[a as usize].contains(&b) {
                    beside[a as usize].push(b);
                }
            }
        }
    }
    for _ in 0..6 {
        let mut at = was.clone();
        for round in 0..2 * EVENED {
            let by = if round % 2 == 0 { IN } else { OUT };
            at = (0..at.len()).into_par_iter().map(|e| if held[e] || beside[e].is_empty() { at[e] } else { at[e] + by * (beside[e].iter().map(|b| at[*b as usize]).sum::<DVec3>() / beside[e].len() as f64 - at[e]) }).collect();
        }
        mesh.positions = at.iter().map(|p| p.as_vec3().to_array()).collect();
        let bad = crossings(mesh, step);
        if bad.is_empty() {
            return;
        }
        for (e, p) in at.iter().enumerate() {
            held[e] |= bad.iter().any(|b| b.distance(*p) < 3.0 * step);
        }
    }
    mesh.positions = was.iter().map(|p| p.as_vec3().to_array()).collect();
}

/// How often the undersides of a print are looked at for walls that are too low, and how far a corner may go up at most (cells).
const LIFTS: usize = 60;
const LIFTED: f64 = 0.8;

/// Lets the arches of a print close in a ridge: where two leaning sides meet, a surface made on a grid has a flat strip as wide
/// as the grid is fine. Of every triangle that is too low its highest corner goes up until it is not, over and over, as that
/// changes those beside it. Corners at places stay, and so does all round a spot where the surface would go through itself.
pub(crate) fn ridges(mesh: &mut TriMesh, l: &Leans, cell: f64, step: f64) {
    let up = l.up;
    // a strip is no wider than the samples are apart, so one of its sides comes up no further than the slope over that
    let most_up = (1.1 * step * l.slope).min(LIFTED * cell);
    let was = mesh.positions.clone();
    let mut held: Vec<bool> = was.iter().map(|p| { let p = DVec3::from(p.map(f64::from)); p.dot(up) <= l.over || (l.fixed)(p) }).collect();
    for _ in 0..6 {
        let mut at: Vec<DVec3> = was.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
        let start = at.clone();
        for _ in 0..LIFTS {
            let mut lift = vec![0.0f64; at.len()];
            for t in mesh.indices.chunks_exact(3) {
                let v = [0, 1, 2].map(|k| t[k] as usize);
                if let Some((k, h)) = l.lift(v.map(|v| at[v]), v.map(|v| !held[v]), most_up) {
                    lift[v[k]] = lift[v[k]].max(h);
                }
            }
            let mut moved = false;
            for (e, h) in lift.into_iter().enumerate().filter(|h| h.1 > 0.0) {
                let most = most_up - (at[e] - start[e]).dot(up);
                if h.min(most) > 1e-4 * cell {
                    at[e] += up * h.min(most);
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        mesh.positions = at.iter().map(|p| p.as_vec3().to_array()).collect();
        let bad = crossings(mesh, step);
        if bad.is_empty() {
            return;
        }
        // there it stays as it was
        for (e, p) in start.iter().enumerate() {
            held[e] |= bad.iter().any(|b| b.distance(*p) < 3.0 * cell);
        }
    }
    mesh.positions = was;
}

/// What the new part may not cross, in mm, negative where it may be.
fn barriers(j: &Join, q: &Joined, o: &Outcome, g: &Grid, exact: &Exact, with_pads: bool) -> Vec<f32> {
    let c = g.cells();
    let mut out: Vec<f32> = (0..g.count()).into_par_iter().map(|e| exact.simple(c.middle(c.at(e))) as f32).collect();
    for k in &j.clear {
        let far = g.outside(&k.body, k.distance + 2.0 * o.cell);
        out.iter_mut().zip(far).for_each(|(o, d)| *o = o.max(k.distance as f32 - d));
    }
    if let Room::Body(m) = &j.room {
        // pads against faces may lie beside it
        let beside: Vec<bool> = q.places.iter().fold(vec![false; o.solid.len()], |a, p| a.iter().zip(p).map(|(a, b)| *a || *b).collect());
        let beside = g.sample(&near(&beside, o.dims, 1.8, true).iter().map(|b| *b as u8 as f32).collect::<Vec<_>>(), o.origin, o.cell, o.dims);
        let far = g.outside(m, 2.0 * o.cell);
        out.iter_mut().zip(far.iter().zip(&beside)).for_each(|(o, (d, b))| if *b < 0.5 { *o = o.max(*d) });
    }
    // where a place is the new part stays within it, less strictly close to where it leaves it
    let own = own_cells(j, q, with_pads);
    let beside = g.sample(&o.solid.iter().zip(&own).map(|(s, p)| (*s && !p) as u8 as f32).collect::<Vec<_>>(), o.origin, o.cell, o.dims);
    for ((p, cells), holes) in j.places.iter().zip(&q.places).zip(&exact.holes) {
        let far = match &p.spot {
            Spot::Body(m) => g.outside(m, 2.0 * o.cell),
            Spot::Faces(_) => continue,
            _ if with_pads => continue,
            s => (0..g.count()).into_par_iter().map(|e| pad_distance(s, c.middle(c.at(e))).unwrap_or(f64::INFINITY) as f32).collect(),
        };
        out.par_iter_mut().enumerate().for_each(|(e, v)| {
            let p = c.middle(c.at(e));
            let at = ((p - o.origin) / o.cell).floor();
            let inside = (0..3).all(|a| at[a] >= 0.0 && at[a] < o.dims[a] as f64);
            if inside && cells[((at.z as usize) * o.dims[1] + at.y as usize) * o.dims[0] + at.x as usize] {
                *v = v.max(far[e] - beside[e].clamp(0.0, 1.0) * o.cell as f32);
            }
            for h in holes {
                if let Some(i) = h.beside(c.at(e), g) {
                    *v = v.max(far[i]);
                }
            }
        });
    }
    out
}

/// The way through the holes of a body along one axis: for each line of samples along it, in a hole or
/// in its wall, between which samples the hole is. Off its ends, where its rim would be nearest.
struct Hole {
    axis: usize,
    lines: Vec<Option<(usize, usize)>>,
}

impl Hole {
    fn line(&self, at: [usize; 3], g: &Grid) -> usize {
        at[(self.axis + 2) % 3] * g.n[(self.axis + 1) % 3] + at[(self.axis + 1) % 3]
    }

    /// The sample beside `at` within the hole's length.
    fn beside(&self, mut at: [usize; 3], g: &Grid) -> Option<usize> {
        let (lo, hi) = self.lines[self.line(at, g)]?;
        at[self.axis] = at[self.axis].clamp(lo, hi);
        Some((at[2] * g.n[1] + at[1]) * g.n[0] + at[0])
    }

    fn all(m: &TriMesh, g: &Grid) -> Vec<Hole> {
        let c = g.cells();
        let between = c.between(&c.inside(m));
        (0..3)
            .filter_map(|axis| {
                let (b, d) = (g.n[(axis + 1) % 3], g.n[(axis + 2) % 3]);
                let mut h = Hole { axis, lines: vec![None; b * d] };
                for e in (0..g.count()).filter(|e| between[axis][*e]) {
                    let at = c.at(e);
                    let i = h.line(at, g);
                    let l = h.lines[i].get_or_insert((at[axis], at[axis]));
                    *l = (l.0.min(at[axis]), l.1.max(at[axis]));
                }
                let own = h.lines.clone();
                own.iter().any(Option::is_some).then(|| {
                    for i in 0..own.len() {
                        let (x, y) = ((i % b) as i64, (i / b) as i64);
                        // the nearest line that is in it
                        let found = (-2i64..=2).flat_map(|p| (-2i64..=2).map(move |q| (p, q))).filter(|(p, q)| (0..b as i64).contains(&(x + p)) && (0..d as i64).contains(&(y + q))).filter_map(|(p, q)| own[((y + q) * b as i64 + x + p) as usize].map(|l| (p * p + q * q, l))).min();
                        h.lines[i] = found.map(|(_, (lo, hi))| if hi - lo > 4 { (lo + 2, hi - 2) } else { ((lo + hi) / 2, (lo + hi) / 2) });
                    }
                    h
                })
            })
            .collect()
    }
}

/// The triangles near a place, to know its distance from a mesh exactly.
pub(crate) struct Near {
    tris: Vec<[DVec3; 3]>,
    /// By cells of `g`, those that come nearer than `reach` to some of the cell.
    by: std::collections::HashMap<[i64; 3], Vec<u32>>,
    size: f64,
}

impl Near {
    pub fn new(m: &TriMesh, g: &Grid, reach: f64) -> Near {
        let size = g.step * 4.0;
        let tris: Vec<[DVec3; 3]> = (0..m.triangle_count()).map(|t| m.tri(t)).collect();
        let mut by = std::collections::HashMap::<[i64; 3], Vec<u32>>::new();
        let end = g.o + DVec3::from_array(g.n.map(|n| n as f64)) * g.step;
        for (i, t) in tris.iter().enumerate() {
            let lo = ((t[0].min(t[1]).min(t[2]) - reach).max(g.o) / size).floor();
            let hi = ((t[0].max(t[1]).max(t[2]) + reach).min(end) / size).floor();
            for z in lo.z as i64..=hi.z as i64 {
                for y in lo.y as i64..=hi.y as i64 {
                    for x in lo.x as i64..=hi.x as i64 {
                        let middle = (DVec3::new(x as f64, y as f64, z as f64) + 0.5) * size;
                        if (middle - construct_fea::nearest_on_triangle(middle, t)).length() < reach + size * 0.87 {
                            by.entry([x, y, z]).or_default().push(i as u32);
                        }
                    }
                }
            }
        }
        Near { tris, by, size }
    }

    /// How far outside of the mesh a place is, negative within; none if it is further than the reach.
    pub fn outside(&self, p: DVec3) -> Option<f64> {
        let near = self.by.get(&(p / self.size).floor().to_array().map(|v| v as i64))?;
        let mut best = (f64::INFINITY, 0.0f64);
        for t in near {
            let t = &self.tris[*t as usize];
            let d = p - construct_fea::nearest_on_triangle(p, t);
            let (far, up) = (d.length(), d.dot((t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()));
            // at an edge the side is told by the triangle that faces the place the most
            if far < best.0 - 1e-9 || (far < best.0 + 1e-9 && up.abs() > best.1.abs()) {
                best = (far, up);
            }
        }
        best.0.is_finite().then_some(if best.1 < 0.0 { -best.0 } else { best.0 })
    }
}

/// Everything that has to be exact, to be asked at any place.
pub(crate) struct Exact<'a> {
    j: &'a Join,
    box_of: (DVec3, DVec3),
    clear: Vec<(Near, f64)>,
    /// By place; empty for all but bodies with holes.
    holes: Vec<Vec<Hole>>,
    walls: Vec<Option<Near>>,
    g: Grid,
    cell: f64,
}

impl<'a> Exact<'a> {
    pub fn new(j: &'a Join, g: &Grid, cell: f64) -> Exact<'a> {
        let holes: Vec<Vec<Hole>> = j.places.iter().map(|p| if let Spot::Body(m) = &p.spot { Hole::all(m, g) } else { vec![] }).collect();
        let walls = j.places.iter().zip(&holes).map(|(p, h)| if let (Spot::Body(m), false) = (&p.spot, h.is_empty()) { Some(Near::new(m, g, cell)) } else { None }).collect();
        let lo = g.o + 1.75 * cell;
        let box_of = (lo, lo + DVec3::from_array(g.n.map(|n| (n / FINE - 4) as f64)) * cell);
        Exact { j, box_of, clear: j.clear.iter().map(|c| (Near::new(&c.body, g, c.distance + cell), c.distance)).collect(), holes, walls, g: g.clone(), cell }
    }

    /// How far outside of all pads of points a place is.
    pub fn pad(&self, p: DVec3) -> f64 {
        self.j.places.iter().filter_map(|s| pad_distance(&s.spot, p)).fold(f64::INFINITY, f64::min)
    }

    /// How far it is beyond a face it has to lie against, while it is over it; negative on the free side.
    fn face(&self, p: DVec3) -> Option<f64> {
        let faces = self.j.places.iter().filter_map(|s| if let Spot::Faces(f) = &s.spot { Some(f) } else { None }).flatten();
        faces
            .filter_map(|t| {
                let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                let up = (p - t[0]).dot(n);
                (up.abs() < 2.0 * self.cell && (construct_fea::nearest_on_triangle(p, t) - (p - n * up)).length() < 1e-6).then_some(-up)
            })
            .min_by(|a, b| a.abs().total_cmp(&b.abs()))
    }

    /// How far a place is beyond the box, in a hole of a pad or behind a face.
    fn simple(&self, p: DVec3) -> f64 {
        let out = (self.box_of.0 - p).max(p - self.box_of.1).max_element();
        let holes = self.j.places.iter().filter_map(|s| match &s.spot {
            Spot::Disc { at, axis, hole, .. } if *hole > 0.0 => {
                let (n, d) = (axis.normalize(), p - *at);
                Some(hole - (d - n * d.dot(n)).length())
            }
            _ => None,
        });
        holes.chain(self.face(p)).fold(out, f64::max)
    }

    /// How far a place is where nothing may be; negative, or nothing known, where it may.
    pub fn beyond(&self, p: DVec3) -> f64 {
        let mut most = self.simple(p);
        for (n, d) in &self.clear {
            most = most.max(n.outside(p).map_or(f64::NEG_INFINITY, |v| d - v));
        }
        for (holes, wall) in self.holes.iter().zip(&self.walls) {
            let Some(wall) = wall else { continue };
            for h in holes {
                let at = (p - self.g.o) / self.g.step;
                let near = [0, 1, 2].map(|a| (at[a].round().max(0.0) as usize).min(self.g.n[a] - 1));
                if let Some((lo, hi)) = h.lines[h.line(near, &self.g)] {
                    let mut q = p;
                    q[h.axis] = q[h.axis].clamp(self.g.o[h.axis] + lo as f64 * self.g.step, self.g.o[h.axis] + hi as f64 * self.g.step);
                    most = most.max(wall.outside(q).unwrap_or(f64::NEG_INFINITY));
                }
            }
        }
        most
    }

    /// Whether a place is on the surface of a pad or against a face.
    fn on(&self, p: DVec3, by: f64) -> bool {
        self.pad(p).abs() < by || self.face(p).is_some_and(|f| f.abs() < by)
    }

    pub fn slope(&self, f: &dyn Fn(DVec3) -> f64, p: DVec3) -> DVec3 {
        let h = 1e-5 * self.cell;
        let d = DVec3::from_array([DVec3::X, DVec3::Y, DVec3::Z].map(|a| f(p + a * h) - f(p - a * h)));
        if d.is_finite() { d.normalize_or_zero() } else { DVec3::ZERO }
    }

    /// Which way the exact surface nearest to a place looks.
    fn lean(&self, p: DVec3) -> DVec3 {
        let (a, b) = (self.pad(p), self.beyond(p));
        if a.abs() < b.abs() { self.slope(&|p| self.pad(p), p) } else { -self.slope(&|p| self.beyond(p), p) }
    }

    /// Puts a place on the pads and faces if it is nearer than `reach` to them, and out of where
    /// nothing may be.
    fn put(&self, mut p: DVec3, reach: f64) -> DVec3 {
        let slope = |f: &dyn Fn(DVec3) -> f64, p: DVec3| self.slope(f, p);
        for _ in 0..6 {
            let from = p;
            let d = self.pad(p);
            if d.abs() < reach {
                p -= slope(&|p| self.pad(p), p) * d;
            }
            if let Some(d) = self.face(p).filter(|d| d.abs() < reach) {
                p -= slope(&|p| self.face(p).unwrap_or(d), p) * d;
            }
            let d = self.beyond(p);
            if d > 0.0 {
                p -= slope(&|p| self.beyond(p), p) * d;
            }
            if from.distance(p) < 1e-7 {
                break;
            }
        }
        p
    }

    /// Corners that lie on something exact but for the coarseness of the samples are put right on it,
    /// and edges that cut across something round are given more corners.
    fn correct(&self, m: &mut TriMesh, step: f64, folds: &[DVec3], with_pads: bool) {
        let reach = |p: DVec3| if !with_pads || folds.iter().any(|f| f.distance(p) < step) { 0.0 } else { REACH * step };
        let mut at: Vec<DVec3> = m.positions.par_iter().map(|p| { let p = DVec3::from(p.map(f64::from)); self.put(p, reach(p)) }).collect();
        for _ in 0..6 {
            let mut edges: Vec<[u32; 2]> = m.indices.chunks_exact(3).flat_map(|t| [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]]).filter(|e| e[0] < e[1]).collect();
            edges.sort_unstable();
            let new: Vec<Option<DVec3>> = edges
                .par_iter()
                .map(|e| {
                    let (a, b) = (at[e[0] as usize], at[e[1] as usize]);
                    let mid = (a + b) / 2.0;
                    // not over a rim, which stays a little blunt
                    if a.distance(b) < 0.05 * step || self.lean(a).dot(self.lean(b)) < 0.5 {
                        return None;
                    }
                    let off = self.beyond(mid) > TRUE || (self.on(a, TRUE) && self.on(b, TRUE) && !self.on(mid, TRUE) && self.on(mid, REACH * step));
                    off.then(|| self.put(mid, reach(mid)))
                })
                .collect();
            let mut split = std::collections::HashMap::<[u32; 2], u32>::new();
            for (e, p) in edges.iter().zip(new) {
                if let Some(p) = p {
                    split.insert(*e, at.len() as u32);
                    at.push(p);
                }
            }
            if split.is_empty() {
                break;
            }
            let mut out = Vec::with_capacity(m.indices.len() * 2);
            for t in m.indices.chunks_exact(3) {
                let half = |a: u32, b: u32| split.get(&[a.min(b), a.max(b)]).copied();
                let mids = [half(t[0], t[1]), half(t[1], t[2]), half(t[2], t[0])];
                // turned so that the edges that are cut come first
                let r = match mids.map(|m| m.is_some()) {
                    [_, _, _] if mids.iter().flatten().count() == 1 => mids.iter().position(Option::is_some).unwrap_or(0),
                    [_, _, _] if mids.iter().flatten().count() == 2 => (mids.iter().position(Option::is_none).unwrap_or(0) + 1) % 3,
                    _ => 0,
                };
                let [a, b, c] = [t[r], t[(r + 1) % 3], t[(r + 2) % 3]];
                match [mids[r], mids[(r + 1) % 3], mids[(r + 2) % 3]] {
                    [None, _, _] => out.extend([a, b, c]),
                    [Some(x), None, _] => out.extend([a, x, c, x, b, c]),
                    [Some(x), Some(y), None] => out.extend([a, x, c, x, y, c, x, b, y]),
                    [Some(x), Some(y), Some(z)] => out.extend([a, x, z, x, b, y, z, y, c, x, y, z]),
                }
            }
            m.indices = out;
        }
        m.positions = at.iter().map(|p| p.as_vec3().to_array()).collect();
    }
}

/// How far the surface of a mesh is from that of the cells, at its corners that are not in a place.
pub(crate) fn furthest(m: &TriMesh, o: &Outcome, placed: &[bool]) -> f64 {
    let all = |at: [i64; 3]| (0..3).all(|a| at[a] >= 0 && at[a] < o.dims[a] as i64) && o.solid[((at[2] as usize) * o.dims[1] + at[1] as usize) * o.dims[0] + at[0] as usize];
    // the sides between a full and an empty cell
    let mut sides = std::collections::HashMap::<[i64; 3], Vec<[DVec3; 2]>>::new();
    for e in 0..o.solid.len() {
        let at = [(e % o.dims[0]) as i64, (e / o.dims[0] % o.dims[1]) as i64, (e / o.dims[0] / o.dims[1]) as i64];
        if !o.solid[e] {
            continue;
        }
        for a in 0..3 {
            for s in [-1, 1] {
                let mut q = at;
                q[a] += s;
                if !all(q) {
                    let lo = DVec3::from_array(at.map(|v| v as f64));
                    let (mut l, mut h) = (lo, lo + 1.0);
                    if s > 0 { l[a] += 1.0 } else { h[a] -= 1.0 }
                    sides.entry(at).or_default().push([l, h]);
                }
            }
        }
    }
    let far = |p: DVec3| {
        let p = (p - o.origin) / o.cell;
        let c = p.floor().to_array().map(|v| v as i64);
        if (0..3).all(|a| c[a] >= 0 && c[a] < o.dims[a] as i64) && placed[((c[2] as usize) * o.dims[1] + c[1] as usize) * o.dims[0] + c[0] as usize] {
            return 0.0;
        }
        for r in 1i64..=4 {
            let best = (-r..=r).flat_map(|x| (-r..=r).flat_map(move |y| (-r..=r).map(move |z| [x, y, z]))).filter_map(|d| sides.get(&[c[0] + d[0], c[1] + d[1], c[2] + d[2]])).flatten().map(|s| (p - p.clamp(s[0], s[1])).length()).fold(f64::INFINITY, f64::min);
            if best <= r as f64 {
                return best * o.cell;
            }
        }
        4.0 * o.cell
    };
    m.positions.par_iter().map(|p| far(DVec3::from(p.map(f64::from)))).reduce(|| 0.0, f64::max)
}

/// Where edges of a mesh go through a triangle they have no corner in common with. `size` is about the
/// length of its edges.
pub(crate) fn crossings(m: &TriMesh, size: f64) -> Vec<DVec3> {
    let at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
    let tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
    let cells = |ps: &[DVec3]| {
        let (lo, hi) = ps.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| (a.min(*p / size), b.max(*p / size)));
        let r = |a: f64, b: f64| a.floor() as i64..=b.floor() as i64;
        r(lo.x, hi.x).flat_map(move |x| r(lo.y, hi.y).flat_map(move |y| r(lo.z, hi.z).map(move |z| [x, y, z])))
    };
    let mut by = std::collections::HashMap::<[i64; 3], Vec<u32>>::new();
    for (i, t) in tris.iter().enumerate() {
        cells(&t.map(|c| at[c as usize])).for_each(|c| by.entry(c).or_default().push(i as u32));
    }
    let side = |a: DVec3, b: DVec3, c: DVec3, d: DVec3| (b - a).cross(c - a).dot(d - a);
    // six times the volume between them: less is a touch, by the rounding of the stored places
    let least = 1e-6 * size.powi(3);
    tris.par_iter()
        .flat_map_iter(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
        .filter(|e| e.0 < e.1)
        .filter_map(|(a, b)| {
            let (p, q) = (at[a as usize], at[b as usize]);
            cells(&[p, q]).filter_map(|c| by.get(&c)).flatten().find_map(|o| {
                let u = tris[*o as usize];
                if u.contains(&a) || u.contains(&b) {
                    return None;
                }
                let [x, y, z] = u.map(|c| at[c as usize]);
                let (s, r) = (side(x, y, z, p), side(x, y, z, q));
                if s * r >= 0.0 || s.abs() < least || r.abs() < least {
                    return None;
                }
                let w = [side(p, q, x, y), side(p, q, y, z), side(p, q, z, x)];
                (w.iter().all(|v| *v > least) || w.iter().all(|v| *v < -least)).then(|| p.lerp(q, s / (s - r)))
            })
        })
        .collect()
}

/// Cells `parts` times as fine as those of the design: all that are filled, and those of bodies.
pub(crate) fn filled(j: &Join, q: &Joined, o: &Outcome, mesh: &TriMesh, parts: usize) -> (Cells, Vec<bool>, Vec<bool>) {
    let c = Cells { origin: o.origin, cell: o.cell / parts as f64, dims: o.dims.map(|d| d * parts) };
    let mut bodies = vec![false; c.count()];
    for (p, cells) in j.places.iter().zip(&q.places) {
        if let Spot::Body(m) = &p.spot {
            let own = if parts == 1 { cells.clone() } else { c.inside(m) };
            bodies.iter_mut().zip(own).for_each(|(a, b)| *a |= b);
        }
    }
    // pads of points are in the mesh, or belong to it all the same
    let pad = |e: usize| j.places.iter().any(|p| pad_distance(&p.spot, c.middle(c.at(e))).is_some_and(|d| d < 0.0));
    let all = c.inside(mesh).iter().zip(&bodies).enumerate().map(|(e, (a, b))| *a || *b || pad(e)).collect();
    (c, all, bodies)
}

/// Whether figures keep the limits.
pub(crate) fn keeps(l: &Light, checked: &[Checked]) -> bool {
    checked.iter().all(|c| c.safety >= l.asks() && c.still.iter().zip(l.still.iter().map(|s| s.1).chain(l.still_in.iter().map(|s| s.1))).all(|(a, most)| *a <= most) && l.above.is_none_or(|f| c.frequency.is_some_and(|c| c >= f)))
}

/// The stress in the new part `mesh` with its places, everywhere the highest of all load cases, from the
/// study with the cells it was found with, by which it holds.
pub fn stress_of(j: &Join, q: &Joined, o: &Outcome, mesh: &TriMesh) -> Result<construct_fea::Field, String> {
    let (cells, all, _) = filled(j, q, o, mesh, 1);
    let shape = shape_of(cells.origin, cells.cell, cells.dims, &all);
    let mut worst: Option<construct_fea::Field> = None;
    for c in &q.problem.cases {
        let mut study = construct_fea::Study::new(j.material, cells.cell);
        (study.fixed, study.sliding, study.loads, study.temperature) = (c.fixed.clone(), c.sliding.clone(), c.loads.clone(), c.heat.as_ref().map(|h| h.rise.clone()));
        let f = construct_fea::Field::stress(&construct_fea::solve(&shape, &study)?);
        match &mut worst {
            // the same cells for every case, so the same corners
            Some(w) => {
                w.high = w.high.max(f.high);
                f.values.into_iter().for_each(|(k, v)| { let s = w.values.entry(k).or_insert(v); *s = s.max(v) });
            }
            None => worst = Some(f),
        }
    }
    worst.ok_or_else(|| "there is no load case".into())
}

/// A study of the new part `mesh` with its places, in cells `parts` times as fine as the design's.
pub(crate) fn study(j: &Join, q: &Joined, l: &Light, o: &Outcome, mesh: &TriMesh, parts: usize) -> Result<Vec<Checked>, String> {
    study_where(j, q, l, o, mesh, parts, &mut vec![])
}

/// The same, with the places where the stress is more than allowed, and how many times as high.
fn study_where(j: &Join, q: &Joined, l: &Light, o: &Outcome, mesh: &TriMesh, parts: usize, hot: &mut Vec<(DVec3, f64)>) -> Result<Vec<Checked>, String> {
    let (cells, all, _) = filled(j, q, o, mesh, parts);
    let shape = shape_of(cells.origin, cells.cell, cells.dims, &all);
    // the corners of cells each face with a limit on its movement has
    let mut faces: Vec<std::collections::HashSet<[i64; 3]>> = Vec::new();
    for (patch, _) in &l.still {
        let spot = SlidingSupport::new(patch.clone(), true, true, true);
        let hold = construct_fea::grid_case(&q.problem.part, &j.material, cells.cell, &[], &[spot], &[])?.hold;
        let n = cells.dims.map(|d| d + 1);
        if hold.len() != n[0] * n[1] * n[2] {
            return Err("the cells do not fit the part".into());
        }
        faces.push((0..hold.len()).filter(|e| hold[*e] != 0).map(|e| [e % n[0], e / n[0] % n[1], e / n[0] / n[1]].map(|v| v as i64)).collect());
    }
    let mut checked = Vec::new();
    for c in &q.problem.cases {
        let mut study = construct_fea::Study::new(j.material, cells.cell);
        (study.fixed, study.sliding, study.loads, study.temperature) = (c.fixed.clone(), c.sliding.clone(), c.loads.clone(), c.heat.as_ref().map(|h| h.rise.clone()));
        // in pieces it cannot be studied, and does not hold
        let Ok(r) = construct_fea::solve(&shape, &study) else {
            checked.push(Checked { name: c.name.clone(), stress: f64::INFINITY, movement: f64::INFINITY, safety: 0.0, across: None, heat_alone: None, still: vec![f64::INFINITY; l.still.len() + l.still_in.len()], frequency: l.above.map(|_| 0.0) });
            continue;
        };
        let (safety, across) = super::lightest::safety_of(&r, c.yields(&j.material), &l.making);
        let allowed = c.yields(&j.material) / l.asks().max(1e-9);
        for (e, at) in r.elements.iter().enumerate() {
            let pull = l.making.print.zip(l.making.across).map_or(0.0, |(b, share)| r.stress[e][b.axis] / share);
            let over = r.von_mises[e].max(pull) / allowed;
            // (a little before it is too much, or what is mended here comes back beside it)
            if over > 0.99 {
                hot.push((r.origin + (DVec3::from_array(at.map(|v| v as f64)) + 0.5) * r.cell, over));
            }
        }
        let heat_alone = match &study.temperature {
            Some(_) => construct_fea::solve(&shape, &construct_fea::Study { loads: vec![], ..study }).ok().map(|r| r.max_von_mises),
            None => None,
        };
        let frequency = match l.above {
            Some(_) => Some(construct_fea::modes(&shape, &j.material, cells.cell, &c.fixed, &c.sliding, 1)?.frequencies[0]),
            None => None,
        };
        let far = |on: &std::collections::HashSet<[i64; 3]>| {
            let at = |n: usize| ((r.node_position(n) - cells.origin) / cells.cell).round().to_array().map(|v| v as i64);
            (0..r.nodes.len()).filter(|n| on.contains(&at(*n))).map(|n| r.displacement[n].length()).reduce(f64::max).unwrap_or(f64::INFINITY)
        };
        let within = l
            .still_in
            .iter()
            .map(|(b, _)| {
                let (lo, hi) = b.positions.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, c), p| { let p = DVec3::from(p.map(f64::from)); (a.min(p), c.max(p)) });
                (0..r.nodes.len()).filter(|n| { let p = r.node_position(*n); p.cmpge(lo - 1e-6).all() && p.cmple(hi + 1e-6).all() }).map(|n| r.displacement[n].length()).reduce(f64::max).unwrap_or(f64::INFINITY)
            });
        let still = faces.iter().map(far).chain(within).collect();
        checked.push(Checked { name: c.name.clone(), stress: r.max_von_mises, movement: r.max_displacement, safety, across, heat_alone, still, frequency });
    }
    Ok(checked)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tests::*;
    use construct_mesh::analyse;

    pub fn body(name: &str, m: TriMesh) -> Place {
        Place { name: name.into(), spot: Spot::Body(m) }
    }

    pub fn join_of(places: Vec<Place>, f: DVec3) -> Join {
        let last = places.len().saturating_sub(1);
        Join { places, cases: vec![JoinCase { name: "a".into(), held: (0..last).map(|i| (i, HOLD_ALL)).collect(), pushes: vec![(last, Push::Force { force: f, at: None, moment: DVec3::ZERO })], gravity: None, heat: None }], clear: vec![], room: Room::Round(5.0), material: STEEL, cell: 2.5, member: 5.0, along: false }
    }

    pub fn light(j: &Join, steps: usize) -> Light {
        Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making: Making::default(), member: j.member, thickest: None, steps, threads: 0 }
    }

    /// A ball in steps, as largest and smallest values on a grid make one: evened out it folds a quarter as much, has the volume it had to
    /// two percent, and the corners that stay are where they were.
    #[test]
    fn steps_of_a_grid_are_evened_out() {
        let n = [28usize; 3];
        let place = |e: usize| v((e % 28) as f64, (e / 28 % 28) as f64, (e / 784) as f64) - 13.5;
        let cells: Vec<bool> = (0..21952).map(|e| place(e).length() < 10.0).collect();
        let mut m = shape_of(DVec3::ZERO, 1.0, n, &cells);
        let fold = |m: &TriMesh| {
            let mut half = std::collections::HashMap::<(u32, u32), DVec3>::new();
            let (mut turn, mut long) = (0.0, 0.0);
            for (t, i) in m.indices.chunks_exact(3).enumerate() {
                let p = m.tri(t);
                let up = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
                for k in 0..3 {
                    let e = (i[k], i[(k + 1) % 3]);
                    match half.remove(&(e.1, e.0)) {
                        Some(other) => { let l = p[k].distance(p[(k + 1) % 3]); (turn, long) = (turn + l * other.angle_between(up).to_degrees(), long + l); }
                        None => { half.insert(e, up); }
                    }
                }
            }
            turn / long
        };
        m = m.welded(1e-4);
        let was = m.clone();
        let stays = |p: DVec3| p.z < 6.0;
        even(&mut m, &stays, 1.0);
        let volume = |m: &TriMesh| analyse(m, 45.0).volume;
        println!("folds {:.1} -> {:.1} degrees, volume {:.0} -> {:.0}", fold(&was), fold(&m), volume(&was), volume(&m));
        assert!(m.positions.iter().zip(&was.positions).all(|(a, b)| f64::from(b[2]) >= 6.0 || a == b) && m.positions != was.positions);
        assert!(crossings(&m, 1.0).is_empty() && analyse(&m, 45.0).watertight() && (volume(&m) / volume(&was) - 1.0).abs() < 0.02);
        let mut all = was.clone();
        even(&mut all, &|_| false, 1.0);
        println!("all of it: {:.1} degrees, volume {:.0}", fold(&all), volume(&all));
        assert!(fold(&all) < 0.25 * fold(&was) && (volume(&all) / volume(&was) - 1.0).abs() < 0.02);
    }

    /// A beam between two blocks that stands on a leg, which widens to hold all of it for a printer. The leg is only just full. One that may
    /// weigh a little less than that is made thinner: then the leg goes, and most of what it holds with it. What is left is light enough
    /// and carries this small load, but it is not the part that was found.
    #[test]
    fn a_part_that_lost_its_leg_does_not_hold() {
        let j = Join { cell: 2.0, member: 3.0, room: Room::Round(20.0), ..join_of(vec![body("a", block(v(0.0, 0.0, 12.0), v(8.0, 12.0, 24.0))), body("b", block(v(28.0, 0.0, 12.0), v(36.0, 12.0, 24.0)))], v(0.0, 0.0, -1.0)) };
        let q = join(&j).unwrap();
        let place = |e: usize| q.origin + (v((e % q.dims[0]) as f64, (e / q.dims[0] % q.dims[1]) as f64, (e / q.dims[0] / q.dims[1]) as f64) + 0.5) * j.cell;
        let beam = |p: DVec3| p.x > 0.0 && p.x < 36.0 && p.y > 0.0 && p.y < 12.0 && p.z > 12.0 && p.z < 24.0;
        let leg = |p: DVec3| { let r = 2.0 + (p.z + 2.0).max(0.0); p.z < 12.0 && (p.x - 18.0).abs() < r && (p.y - 6.0).abs() < r.min(6.0) };
        let n = q.dims.iter().product::<usize>();
        let solid: Vec<bool> = (0..n).map(|e| beam(place(e)) || leg(place(e))).collect();
        let field: Vec<f32> = (0..n).map(|e| if beam(place(e)) { 1.0 } else if leg(place(e)) { 0.52 } else { 0.0 }).collect();
        let o = Outcome::of_cells(q.origin, j.cell, q.dims, solid, field);
        let l = Light { making: Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() }, ..light(&j, 1) };
        let go = |l: &Light| smooth(&j, &q, l, &o, &AtomicBool::new(false)).unwrap();
        let first = go(&l);
        assert!(first.holds);
        // of the leg and what is on it, how much is there
        let stands = |s: &Smooth| {
            let there = construct_fea::cells_inside(&s.mesh, q.origin, j.cell, q.dims);
            let (all, of) = (0..n).filter(|e| leg(place(*e)) && !beam(place(*e))).fold((0, 0), |(a, b), e| (a + 1, b + there[e] as usize));
            f64::from(of as u32) / f64::from(all)
        };
        assert!(stands(&first) > 0.8);
        for share in [0.95, 0.9, 0.85, 0.8, 0.7] {
            let less = go(&Light { safety: 1.0, weighs: Some(Most::Grams(share * first.mass)), ..l.clone() });
            println!("{:.1} g with {:.2} of its leg; of {share} of that: {:.1} g with {:.2}, holds {}", first.mass, stands(&first), less.mass, stands(&less), less.holds);
            assert!(!less.holds || stands(&less) > 0.7);
        }
    }

    /// Joins, smooths, and looks at what has to be so of every smooth part.
    fn run(j: &Join, steps: usize) -> (Joined, Outcome, Smooth) {
        let q = join(j).unwrap();
        let l = light(j, steps);
        let r = lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let s = smooth(j, &q, &l, &r.outcome, &AtomicBool::new(false)).unwrap();
        let a = analyse(&s.mesh, 45.0);
        assert_eq!(s.finer_holds, s.finer.as_ref().map(|f| f.iter().all(|c| c.safety >= 2.0)));
        println!("finer {:?}", s.finer.as_ref().map(|f| f.iter().map(|c| c.stress).collect::<Vec<_>>()));
        println!("cells {:.2} g {:?}\nsmooth {:.2} g {:?} fuller {} off {:.2} mm of {} triangles {} closed {} volume {:.0}", r.mass, r.checked.iter().map(|c| c.stress).collect::<Vec<_>>(), s.mass, s.checked.iter().map(|c| c.stress).collect::<Vec<_>>(), s.fuller, s.off, j.cell, a.triangles, a.watertight(), a.volume);
        assert!(a.watertight() && a.volume > 0.0, "{a:?}");
        assert_eq!(crossings(&s.mesh, 1.5).len(), 0);
        assert!(r.holds && s.holds, "{:?}", s.checked);
        (q, r.outcome, s)
    }

    /// Weights by theory: a bar into a body, whose end in it does not count twice, and a pad half out of it.
    #[test]
    fn a_part_weighs_what_it_is() {
        // a body of 10 x 20 x 20, and a slanted bar of 2 x 3 that goes 4 mm into it
        let place = |spot| Place { name: "p".into(), spot };
        let j = |places| Join { places, ..join_of(vec![], v(0.0, 0.0, -1.0)) };
        let body = block(DVec3::ZERO, v(10.0, 20.0, 20.0));
        let mut bar = block(v(6.0, 5.0, 5.0), v(40.0, 7.0, 8.0));
        let straight = volume_with(&j(vec![place(Spot::Body(body.clone()))]), &bar, 0.2);
        assert!((straight - 4000.0 - 30.0 * 6.0).abs() < 0.05 * 180.0, "{straight}");
        // sheared along z by x its volume is the same, and what is beyond x = 10 too
        bar.positions.iter_mut().for_each(|p| p[2] += 0.31 * p[0]);
        let slanted = volume_with(&j(vec![place(Spot::Body(body.clone()))]), &bar, 0.05);
        assert!((slanted - 4000.0 - 180.0).abs() < 0.02 * 180.0, "{slanted}");
        // a ball of 5 alone, and one with half of it in the body
        let ball = |x: f64| j(vec![place(Spot::Body(body.clone())), place(Spot::Ball { at: v(x, 10.0, 10.0), radius: 5.0 })]);
        let whole = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
        let none = TriMesh::default();
        assert!((volume_with(&ball(30.0), &none, 0.2) - 4000.0 - whole).abs() < 0.01 * whole);
        assert!((volume_with(&ball(10.0), &none, 0.2) - 4000.0 - whole / 2.0).abs() < 0.02 * whole);
    }

    /// A ball in cells: its area and volume, with an error that falls as the square of the cells.
    #[test]
    fn a_ball_comes_out_round() {
        let radius = 10.0;
        let off: Vec<[f64; 2]> = [2.0, 1.0, 0.5]
            .iter()
            .map(|cell| {
                let dims = [(26.0 / cell) as usize; 3];
                let c = Cells { origin: DVec3::splat(-13.0), cell: *cell, dims };
                // what a filter of 5 mm makes of a flat side, which this nearly is
                let field: Vec<f32> = (0..c.count()).map(|e| (0.5 + (radius - (c.middle(c.at(e)) - DVec3::new(0.13, 0.27, -0.19)).length()) / 5.0).clamp(0.0, 1.0) as f32).collect();
                let g = Grid::round(c.origin, *cell, dims);
                let f: Vec<f32> = g.sample(&field, c.origin, *cell, dims).iter().map(|v| (0.5 - v) * 5.0).collect();
                let (m, crumbs, hollows) = from_field(&f, g.o, g.step, g.n);
                let a = analyse(&m, 45.0);
                assert!(a.watertight() && (crumbs, hollows) == (0, 0));
                let pi = std::f64::consts::PI;
                [a.volume / (4.0 / 3.0 * pi * 1000.0) - 1.0, a.area / (4.0 * pi * 100.0) - 1.0]
            })
            .collect();
        println!("{off:?}");
        for k in 0..2 {
            assert!(off[0][k].abs() < 0.02 && off[2][k].abs() < 0.002, "{off:?}");
            // to less than a half each time the cells are halved: the corners merged where it is nearly
            // flat may be a twentieth of a step off, and the rest falls to a quarter
            assert!(off[1][k].abs() < off[0][k].abs() / 2.0 && off[2][k].abs() < off[1][k].abs() / 2.0, "{off:?}");
        }
    }

    #[test]
    fn a_tie_is_smooth_and_as_strong() {
        let j = join_of(vec![body("left", block(DVec3::ZERO, v(5.0, 20.0, 20.0))), body("right", block(v(45.0, 0.0, 0.0), v(50.0, 20.0, 20.0)))], v(10_000.0, 0.0, 0.0));
        let (_, o, s) = run(&j, 80);
        let cells = o.solid.iter().filter(|s| **s).count() as f64 * 2.5f64.powi(3);
        println!("{} {cells}", s.volume);
        // as strong by the same study takes a little more than the cells, which stand out in steps
        assert!((s.volume / cells - 1.0).abs() < 0.1, "{} {cells}", s.volume);
        assert!(s.off < 2.0 * 2.5, "{}", s.off);
        // the highest stress that is painted is that of the figures
        let q = join(&j).unwrap();
        let f = stress_of(&j, &q, &o, &s.mesh).unwrap();
        assert!((f.high - s.checked[0].stress).abs() < 1e-6 * f.high, "{} {}", f.high, s.checked[0].stress);
        let corner = f.at(v(47.5, 1.0, 1.0)).unwrap();
        assert!(corner < 0.5 * f.high, "the corner of a plate carries little: {corner}");
        // two cases at once: the higher counts
        let mut two = j.clone();
        two.cases.push(two.cases[0].clone());
        if let Push::Force { force, .. } = &mut two.cases[1].pushes[0].1 { *force *= 2.0 }
        let twice = stress_of(&two, &join(&two).unwrap(), &o, &s.mesh).unwrap();
        assert!((twice.high / f.high - 2.0).abs() < 1e-3, "{}", twice.high);
        // 80 mm² all the way, by hand: in slices across, counted in squares of 0.1 mm
        // no film on the plates: just off the left one it covers what the cells there do, or not much more
        let c = Cells { origin: v(5.2, -10.0, -10.0), cell: 0.1, dims: [1, 400, 400] };
        let film = c.inside(&s.mesh).iter().filter(|i| **i).count() as f64 * 0.01;
        let there = (0..o.solid.len()).filter(|e| o.solid[*e] && e % o.dims[0] == ((6.0 - o.origin.x) / 2.5) as usize).count() as f64 * 6.25;
        println!("on the plate {film:.1} mm², of the cells {there}");
        assert!(film < 2.0 * there, "{film} {there}");
        for x in [15.0, 20.0, 25.0, 30.0, 35.0] {
            let c = Cells { origin: v(x - 0.05, -10.0, -10.0), cell: 0.1, dims: [1, 400, 400] };
            let cells: f64 = c.inside(&s.mesh).iter().filter(|i| **i).count() as f64 * 0.01;
            println!("{x}: {cells:.1} mm²");
            assert!(cells >= 80.0, "{x}: {cells}");
        }
    }

    /// Pads of points with holes, and a wall to stay clear of: the holes and flat sides are exact and the
    /// distance is kept, at every corner and between them.
    #[test]
    fn holes_flats_and_distances_are_exact() {
        let disc = |name: &str, x: f64| Place { name: name.into(), spot: Spot::Disc { at: v(x, 0.0, 0.0), axis: DVec3::Z, radius: 9.0, thick: 8.0, hole: 3.3 } };
        let mut j = join_of(vec![disc("a", 0.0), disc("b", 50.0)], v(300.0, 0.0, -300.0));
        let (lo, hi) = (v(20.0, -30.0, -30.0), v(30.0, 2.0, 30.0));
        j.clear = vec![Clear { name: "wall".into(), body: block(lo, hi), distance: 2.0 }];
        (j.cell, j.member) = (2.0, 4.0);
        let (_, _, s) = run(&j, 15);
        let m = &s.mesh;
        let at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
        let near = |p: &DVec3, x: f64| ((p.x - x).hypot(p.y), p.z.abs());
        for x in [0.0, 50.0] {
            let wall: Vec<f64> = at.iter().map(|p| near(p, x)).filter(|(r, z)| *r < 4.0 && *z < 3.0).map(|n| n.0).collect();
            assert!(wall.len() > 20 && wall.iter().all(|r| (r - 3.3).abs() < 0.01), "{} {:?}", wall.len(), wall.iter().copied().fold(9.0, f64::min));
            assert!(at.iter().all(|p| near(p, x).0 > 3.29), "something in the hole");
            // the flat sides, off the rims and where nothing joins: on the side away from the other
            let side = if x == 0.0 { -1.0 } else { 1.0 };
            let flat: Vec<f64> = at.iter().filter(|p| { let (r, z) = near(p, x); (4.5..7.5).contains(&r) && (p.x - x) * side > 3.0 && z > 3.0 }).map(|p| p.z.abs()).collect();
            assert!(!flat.is_empty() && flat.iter().all(|z| (z - 4.0).abs() < 0.01), "{flat:?}");
        }
        let away = |p: DVec3| (p - p.clamp(lo, hi)).length();
        let least = m.indices.chunks_exact(3).flat_map(|t| { let [a, b, c] = [0, 1, 2].map(|i| at[t[i] as usize]); [a, (a + b) / 2.0, (b + c) / 2.0, (a + b + c) / 3.0] }).map(away).fold(9.0, f64::min);
        println!("{least} mm from the wall");
        assert!(least > 2.0 - 0.01, "{least}");
    }

    /// A pad that is a body, with a round hole that does not fit the cells: the new part has the hole's
    /// own shape where it comes to it, and overlaps the body it grows out of.
    #[test]
    fn a_bodys_hole_stays_open_and_round() {
        let n = 64;
        let ring = |r: f64, z: f64| (0..n).map(move |i| { let a = i as f64 / n as f64 * std::f64::consts::TAU; [(8.3 + r * a.cos()) as f32, (7.9 + r * a.sin()) as f32, z as f32] });
        let mut m = TriMesh { positions: ring(8.0, 0.0).chain(ring(8.0, 7.0)).chain(ring(3.3, 0.0)).chain(ring(3.3, 7.0)).collect(), indices: vec![] };
        for i in 0..n as u32 {
            let k = (i + 1) % n as u32;
            let [a, b, c, d] = [0, 1, 2, 3].map(|q| q * n as u32);
            for [p, q, r, s] in [[a + i, a + k, b + k, b + i], [c + k, c + i, d + i, d + k], [b + i, b + k, d + k, d + i], [a + k, a + i, c + i, c + k]] {
                m.indices.extend([p, q, r, p, r, s]);
            }
        }
        assert!(analyse(&m, 45.0).watertight() && analyse(&m, 45.0).volume > 0.0);
        let j = join_of(vec![body("pad", m), body("block", block(v(0.0, 0.0, 35.0), v(17.0, 17.0, 40.0)))], v(300.0, 0.0, -1000.0));
        let (_, _, s) = run(&j, 60);
        // through the hole a bolt of its size goes all the way: the 64 sides of it are up to 0.004 mm nearer
        let least = s.mesh.positions.iter().filter(|p| p[2] < 34.0).map(|p| (f64::from(p[0]) - 8.3).hypot(f64::from(p[1]) - 7.9)).fold(99.0, f64::min);
        println!("{least} mm from the axis");
        assert!(least > 3.3 - 0.01, "{least}");
        // it reaches into the pad, so that the two can be one
        assert!(s.mesh.positions.iter().any(|p| (0.5..6.5).contains(&p[2]) && (4.0..7.5).contains(&(p[0] - 8.3).hypot(p[1] - 7.9))));
    }

    fn made_part(making: Making) -> (Outcome, Smooth, Cells, Vec<bool>, Vec<bool>) {
        let j = join_of(vec![body("left", block(DVec3::ZERO, v(5.0, 20.0, 20.0))), body("right", block(v(45.0, 0.0, 0.0), v(50.0, 20.0, 20.0)))], v(1000.0, 0.0, -3000.0));
        let q = join(&j).unwrap();
        let l = Light { making, ..light(&j, 40) };
        let r = lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let s = smooth(&j, &q, &l, &r.outcome, &AtomicBool::new(false)).unwrap();
        println!("cells {:.1} g, smooth {:.1} g, fuller {}, holds {}", r.mass, s.mass, s.fuller, s.holds);
        assert!(r.holds && s.holds && analyse(&s.mesh, 45.0).watertight());
        assert!((s.mass / r.mass - 1.0).abs() < 0.05, "{} {}", s.mass, r.mass);
        let (c, all, bodies) = filled(&j, &q, &r.outcome, &s.mesh, 2);
        (r.outcome, s, c, all, bodies)
    }

    /// The outline of a plate is the same all the way through, and its two sides are flat.
    #[test]
    fn a_plate_stays_a_plate() {
        let (_, s, _, _, _) = made_part(Making { plate: Some(1), ..Default::default() });
        let (lo, hi) = s.mesh.positions.iter().fold((99.0f32, -99.0f32), |(a, b), p| (a.min(p[1]), b.max(p[1])));
        let (mut flat, mut skew) = (0.0, 0.0);
        for t in 0..s.mesh.triangle_count() {
            let [a, b, c] = s.mesh.tri(t);
            // beside the places, which are not as thick
            if [a, b, c].iter().any(|p| p.x < 6.5 || p.x > 43.5) {
                continue;
            }
            let n = (b - a).cross(c - a) / 2.0;
            let far = [a, b, c].iter().map(|p| (p.y - lo as f64).min(hi as f64 - p.y)).fold(0.0, f64::max);
            if far > 0.01 && n.normalize_or_zero().y.abs() > 0.1 {

                skew += n.length();
            }
            if far < 0.01 {
                flat += n.length();
            }
        }
        println!("{lo} {hi} flat {flat} skew {skew}");
        assert!((lo + 5.0).abs() < 1e-3 && (hi - 25.0).abs() < 1e-3, "{lo} {hi}");
        assert_eq!(crossings(&s.mesh, 1.5).len(), 0);
        assert!(skew < 10.0 && flat > 300.0, "{skew} {flat}");
    }

    /// In layers of half a cell all of it is held by the one beneath, but for the odd cell where two
    /// slopes meet; the places themselves begin above the bed.
    #[test]
    fn a_print_still_holds_itself() {
        let (_, _, c, all, bodies) = made_part(Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() });
        let free = unheld(&all, c.dims, 2, 1, 45.0).iter().filter(|e| !bodies[**e]).count();
        println!("{free} of {} hang free", all.iter().filter(|a| **a).count());
        assert!(free < 20, "{free}");
    }

    /// A ball on a thin post, milled from above: beneath the ball it is filled down to the ground, and
    /// milled from two sides across as well it is left as it is. A hole that has to stay is not filled.
    #[test]
    fn what_no_tool_reaches_is_filled() {
        let g = Grid { o: DVec3::ZERO, step: 0.5, n: [40, 40, 40] };
        let c = g.cells();
        let at = |e: usize| c.middle(c.at(e)) - v(10.0, 10.0, 0.0);
        let shape: Vec<f32> = (0..g.count()).map(|e| { let p = at(e); ((p - v(0.0, 0.0, 13.0)).length() - 4.0).min(p.x.hypot(p.y) - 1.0).max(p.z - 18.0).max(2.0 - p.z) as f32 }).collect();
        let (none, free) = (vec![f32::INFINITY; g.count()], vec![f32::NEG_INFINITY; g.count()]);
        let mill = |sides: Vec<(usize, bool)>, hold: &[f32]| {
            let j = join_of(vec![], DVec3::ZERO);
            let mut f = shape.clone();
            made(&mut f, &Light { making: Making { mill: Some(Milling::sides(&sides, 0.0)), ..Default::default() }, ..light(&j, 1) }, &g, &none, &none, hold, Smoothing::Ridged);
            f.iter().filter(|v| **v < 0.0).count() as f64 * 0.125
        };
        // half the ball over a cylinder of its size down to the lowest sample
        let expected = std::f64::consts::PI * (2.0 / 3.0 * 64.0 + 16.0 * 13.0);
        let filled = mill(vec![(2, true)], &free);
        println!("{filled} {expected}");
        assert!((filled / expected - 1.0).abs() < 0.05, "{filled} {expected}");
        let own = shape.iter().filter(|v| **v < 0.0).count() as f64 * 0.125;
        assert_eq!(mill(vec![(2, true), (0, true), (0, false)], &free), own);
        let hold: Vec<f32> = (0..g.count()).map(|e| if at(e).x > 1.5 { 1.0 } else { -1.0 }).collect();
        // a disc of 4 mm without what is beyond 1.5 mm from its middle
        let part = 1.0 - (0.375f64.acos() - 0.375 * (1.0f64 - 0.375 * 0.375).sqrt()) / std::f64::consts::PI;
        assert!((mill(vec![(2, true)], &hold) / filled - part).abs() < 0.05);
    }

    /// Every place outside is reached straight from one of the two sides the tool comes from.
    #[test]
    fn a_milled_part_has_no_undercuts() {
        let (_, _, c, all, bodies) = made_part(Making { mill: Some(Milling::sides(&vec![(1, true), (1, false)], 0.0)), ..Default::default() });
        let mut shut = 0;
        for first in (0..c.count()).filter(|e| c.at(*e)[1] == 0) {
            let line: Vec<usize> = (0..c.dims[1]).map(|i| first + i * c.dims[0]).collect();
            if line.iter().any(|e| bodies[*e]) {
                continue;
            }
            let full: Vec<usize> = (0..line.len()).filter(|i| all[line[*i]]).collect();
            if let (Some(a), Some(b)) = (full.first(), full.last()) {
                shut += b - a + 1 - full.len();
            }
        }
        assert_eq!(shut, 0);
    }

    /// Pads of every kind, in many places, under many loads and ways of making: always closed, never
    /// through itself, never nearer to what stays clear, holes open.
    #[test]
    #[ignore = "48 joins and their forms, ten minutes optimised"]
    fn many_parts_are_sound() {
        let mut seed = 7u64;
        let mut next = move || { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (seed >> 33) as f64 / (1u64 << 31) as f64 };
        let (mut made, mut bad, mut unmet, mut forms, mut off) = (0, vec![], 0, 0, vec![]);
        for n in 0..48 {
            let mut places = vec![];
            for i in 0..2 + n % 3 {
                let a = i as f64 * 2.3 + next();
                let at = v(28.0 * a.cos(), 28.0 * a.sin(), 20.0 * next());
                let spot = match (n + i) % 4 {
                    0 => Spot::Ball { at, radius: 4.0 + 3.0 * next() },
                    1 => Spot::Body(block(at - v(6.0, 5.0, 4.0), at + v(5.0, 6.0, 4.5))),
                    _ => Spot::Disc { at, axis: if n % 5 == 0 { v(0.3, 0.5, 1.0) } else { DVec3::AXES[(n + i) % 3] }, radius: 7.0 + 2.0 * next(), thick: 5.0 + 4.0 * next(), hole: if i == 0 { 0.0 } else { 2.0 + 2.0 * next() } },
                };
                places.push(Place { name: format!("p{i}"), spot });
            }
            let mut j = join_of(places, v(400.0 * (next() - 0.5), 400.0 * (next() - 0.5), -300.0));
            let wall = (v(-4.0, -4.0, -30.0), v(4.0, 4.0, 40.0));
            j.clear = vec![Clear { name: "post".into(), body: block(wall.0, wall.1), distance: 1.0 + next() }];
            (j.cell, j.member) = (2.0, 4.0);
            let making = match n % 4 {
                1 => Making { print: Some(Build { axis: 2, down: false, overhang: if n % 8 == 1 { 45.0 } else { 60.0 } }), ..Default::default() },
                2 => Making { mill: Some(Milling::sides(&vec![(2, true), (2, false)], 0.0)), ..Default::default() },
                3 => Making { plate: Some(2), ..Default::default() },
                _ => Making::default(),
            };
            let l = Light { making, ..light(&j, 12) };
            let Ok(q) = join(&j) else { continue };
            let Ok(r) = lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true) else { continue };
            let Ok(s) = smooth(&j, &q, &l, &r.outcome, &AtomicBool::new(false)) else { bad.push(format!("{n}: no shape")); continue };
            made += 1;
            unmet += (r.holds && !s.holds) as usize;
            if l.making.plate.is_none() {
                let from = std::time::Instant::now();
                match solid(&j, &q, &l, &r.outcome, 0, &AtomicBool::new(false)) {
                    // pads that touch leave nothing between them
                    Err(e) => println!("{n}: no form: {e}"),
                    Ok(f) => {
                        println!("{n}: smooth {:.1} g, form {:.1} g of {} faces, {} pieces, off {:.2}, into {:.3}, crossings {}, holds {} {}, {:.1} s", s.mass, f.mass, f.cage.faces.len(), f.cage.pieces().len(), f.off, f.into, crossings(&f.mesh, 0.5).len(), s.holds, f.holds, from.elapsed().as_secs_f64());
                        forms += 1;
                        off.push((f.off / j.cell * 100.0).round() as i64);
                        if !crossings(&f.mesh, 0.5).is_empty() || f.into > 0.02 || (s.holds && !f.holds) || (f.mass / s.mass - 1.0).abs() > 0.1 {
                            bad.push(format!("{n}: the form"));
                        }
                    }
                }
            }
            let a = analyse(&s.mesh, 45.0);
            let near = s.mesh.positions.iter().map(|p| { let p = DVec3::from(p.map(f64::from)); (p - p.clamp(wall.0, wall.1)).length() }).fold(99.0, f64::min) - j.clear[0].distance;
            let hole = j.places.iter().filter_map(|p| if let Spot::Disc { at, axis, hole, .. } = &p.spot { Some(s.mesh.positions.iter().map(|p| { let d = DVec3::from(p.map(f64::from)) - *at; let n = axis.normalize(); (d - n * d.dot(n)).length() }).fold(99.0, f64::min) - hole) } else { None }).fold(99.0, f64::min);
            if !a.watertight() || s.crossings > 0 || near < -0.01 || hole < -0.01 {
                bad.push(format!("{n}: closed {} ({} open, {} shared), crossings {}, distance {near:.3}, hole {hole:.3}", a.watertight(), a.boundary_edges, a.non_manifold_edges, s.crossings));
            }
        }
        off.sort();
        println!("{forms} forms, off by % of a cell: {off:?}");
        println!("{made} made, {unmet} no longer hold when smooth\n{}", bad.join("\n"));
        assert!(made > 35 && forms > 25 && bad.is_empty());
    }
}
