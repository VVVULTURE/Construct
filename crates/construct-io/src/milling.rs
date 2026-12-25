//! From a milling setup in a design to what the machine gets: the part, the stock and what holds
//! them turned the way they are clamped, with zero where the setup has it.

use crate::generative::Numbers;
use construct_mesh::TriMesh;
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::milling::{CutterShape, MillKind, MillOperation, MillSetup, Side, Stock, Up, Zero};
use construct_model::{BodyId, Document, OriginAxis};
use construct_params::Dim;
use construct_slice::mill::{self, Held, Kind, Operation, Work};
use construct_slice::tools::{CutterKind, LibTool, Post};
use glam::{DMat3, DMat4, DVec3};
use std::sync::atomic::AtomicBool;

pub use construct_slice::mill::STOPPED;

/// A setup with its numbers and places worked out, and those it starts from before it.
#[derive(Debug, Clone)]
pub struct Job {
    pub design: String,
    chain: Vec<Given>,
}

/// One setup. Its meshes are turned as it is clamped, about the design's origin.
#[derive(Debug, Clone)]
struct Given {
    name: String,
    /// From the design to how it is clamped.
    turn: DMat3,
    part: TriMesh,
    fixtures: Option<TriMesh>,
    /// None: what the one before leaves.
    stock: Option<TriMesh>,
    zero: ZeroAt,
    clearance: f64,
    wcs: u8,
    operations: Vec<Operation>,
    up: String,
}

#[derive(Debug, Clone)]
enum ZeroAt {
    Stock([Side; 3]),
    Part([Side; 3]),
    /// A place as it is clamped, and what it is.
    At(DVec3, &'static str),
}

/// A setup worked out.
#[derive(Debug, Clone)]
pub struct Milled {
    pub name: String,
    pub work: Work,
    /// As the machine has it.
    pub held: Held,
    pub operations: Vec<Operation>,
    pub wcs: u8,
    /// In words: where zero is, and which way of the design is up, to the right and to the back.
    pub zero: String,
    pub up: String,
    pub right: String,
    pub back: String,
    /// From the design to the machine.
    pub to: DMat4,
}

fn bounds(m: &TriMesh) -> [DVec3; 2] {
    m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold([DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)], |[a, b], p| [a.min(p), b.max(p)])
}

fn moved(m: &TriMesh, by: impl Fn(DVec3) -> DVec3) -> TriMesh {
    TriMesh { positions: m.positions.iter().map(|p| by(DVec3::from(p.map(f64::from))).as_vec3().to_array()).collect(), indices: m.indices.clone() }
}

/// The place of a box that is low, in the middle or high along each way.
fn place([lo, hi]: [DVec3; 2], at: &[Side; 3]) -> DVec3 {
    DVec3::from_array(std::array::from_fn(|k| match at[k] {
        Side::Low => lo[k],
        Side::Middle => (lo[k] + hi[k]) / 2.0,
        Side::High => hi[k],
    }))
}

fn in_words(at: &[Side; 3], of: &str) -> String {
    let side = |s: Side, low: &'static str, high: &'static str| match s {
        Side::Low => Some(low),
        Side::Middle => None,
        Side::High => Some(high),
    };
    let flat = match (side(at[1], "front", "back"), side(at[0], "left", "right")) {
        (None, None) => "the middle".into(),
        (Some(s), None) | (None, Some(s)) => format!("the middle of the {s} side"),
        (Some(a), Some(b)) => format!("the {a} {b} corner"),
    };
    let high = match at[2] {
        Side::Low => "at the bottom",
        Side::Middle => "halfway up",
        Side::High => "at the top",
    };
    format!("{flat} of the {of}, {high}")
}

/// A direction of the design in words.
fn way(d: DVec3) -> String {
    for (k, name) in ["X", "Y", "Z"].iter().enumerate() {
        if d[k].abs() > 1.0 - 1e-9 {
            return format!("{}{name} of the design", if d[k] > 0.0 { '+' } else { '-' });
        }
    }
    format!("({:.3}, {:.3}, {:.3}) of the design", d.x, d.y, d.z)
}

/// From the design to a machine that has `up` upwards. X stays X as nearly as can be, and is then
/// turned by an angle.
fn turned(up: DVec3, by: f64) -> DMat3 {
    let z = up.normalize();
    let along = if z.x.abs() > 0.9 { DVec3::Y } else { DVec3::X };
    let x = (along - z * along.dot(z)).normalize();
    let x = x * by.cos() + z.cross(x) * by.sin();
    // square turns are to be exact
    let clean = |v: DVec3| DVec3::from_array(v.to_array().map(|c| if c.abs() < 1e-12 { 0.0 } else { c })).normalize();
    let (x, z) = (clean(x), clean(z));
    DMat3::from_cols(x, z.cross(x), z).transpose()
}

/// The named bodies in one mesh.
fn solid(scene: &Scene, ids: &[BodyId], what: &str) -> Result<TriMesh, String> {
    let mut out = TriMesh::default();
    for id in ids {
        let b = scene.body(*id).ok_or_else(|| format!("{what}: body {id} is not there any more"))?;
        if matches!(b.kind, SceneBodyKind::Sheet { .. }) {
            return Err(format!("{what}: {} is a surface and has no inside", b.name));
        }
        if b.mesh.indices.is_empty() {
            return Err(format!("{what}: {} has nothing to show", b.name));
        }
        let first = out.positions.len() as u32;
        out.positions.extend(&b.mesh.positions);
        out.indices.extend(b.mesh.indices.iter().map(|i| i + first));
    }
    Ok(out)
}

fn cutter(c: &construct_model::milling::Cutter) -> LibTool {
    let kind = match c.shape {
        CutterShape::Flat => CutterKind::FlatEnd,
        CutterShape::Ball => CutterKind::BallEnd,
        CutterShape::Drill => CutterKind::Drill,
    };
    LibTool { name: c.name.clone(), kind, diameter: c.diameter, flutes: c.flutes, flute_length: c.flute_length, stickout: c.stickout, carbide: true, number: c.number }
}

fn operation(n: &Numbers, o: &MillOperation) -> Result<Operation, String> {
    let more = |what: &str, v: f64| if v > 0.0 { Ok(v) } else { Err(format!("{}: {what} has to be more than 0", o.name)) };
    let not_less = |what: &str, v: Option<f64>| if v.is_none_or(|v| v >= 0.0) { Ok(v.unwrap_or(0.0)) } else { Err(format!("{}: {what} cannot be less than 0", o.name)) };
    let of = |what: &str, t: &str| n.of(&format!("{}: {what}", o.name), t, Dim::LENGTH);
    let maybe = |what: &str, t: &str| n.maybe(&format!("{}: {what}", o.name), t, Dim::LENGTH);
    let kind = match &o.kind {
        MillKind::Clear(c) => Kind::Clear { even: c.even, stepover: c.stepover, stepdown: more("the stepdown", of("the stepdown", &c.stepdown)?)?, leave: not_less("what stays on the walls", maybe("what stays on the walls", &c.leave)?)?, bottom: maybe("how deep to go", &c.bottom)? },
        MillKind::Walls(w) => Kind::Walls { stepdown: more("the stepdown", of("the stepdown", &w.stepdown)?)?, leave: not_less("what stays on the walls", maybe("what stays on the walls", &w.leave)?)?, bottom: maybe("how deep to go", &w.bottom)?, tabs: if w.tabs == 0 { None } else { Some(construct_slice::tabs::Tabs { count: w.tabs, width: more("the width of the tabs", of("the width of the tabs", &w.tab_width)?)?, height: more("the height of the tabs", of("the height of the tabs", &w.tab_height)?)? }) } },
        MillKind::Drill(d) => Kind::Drill { largest: maybe("the largest hole", &d.largest)?.map(|v| more("the largest hole", v)).transpose()?, peck: more("the peck", of("the peck", &d.peck)?)? },
        MillKind::Finish(f) => Kind::Finish { stepover: more("the stepover", of("the stepover", &f.stepover)?)?, along_y: f.along_y, tolerance: more("the tolerance", of("the tolerance", &f.tolerance)?)?, steep: n.maybe(&format!("{}: what counts as steep", o.name), &f.steep, Dim::ANGLE)? },
    };
    Ok(Operation { name: o.name.clone(), cutter: cutter(&o.cutter), rpm: o.rpm, feed: o.feed, plunge: o.plunge, kind })
}

/// How a setup is clamped, as far as it is known before it is worked out. Places are as it is
/// clamped, turned about the design's origin.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub turn: DMat3,
    pub part: [DVec3; 2],
    /// None: what the setup before leaves.
    pub stock: Option<[DVec3; 2]>,
    /// None: it is on what the setup before leaves.
    pub at: Option<DVec3>,
    pub zero: String,
    pub up: String,
    pub right: String,
    pub back: String,
}

impl Given {
    fn new(all: &[MillSetup], scene: &Scene, engine: &mut Engine, s: &MillSetup) -> Result<Given, String> {
        if s.unread.is_some() {
            return Err("a newer Construct made this setup, and this version cannot read it".into());
        }
        let n = Numbers(scene);
        let len = |what: &str, t: &str| Ok::<f64, String>(n.maybe(what, t, Dim::LENGTH)?.unwrap_or(0.0));
        let (up, says) = match &s.up {
            Up::Along { axis, against } => {
                let d = match axis {
                    OriginAxis::X => DVec3::X,
                    OriginAxis::Y => DVec3::Y,
                    OriginAxis::Z => DVec3::Z,
                };
                let d = if *against { -d } else { d };
                (d, way(d))
            }
            Up::Face(f) => {
                let (_, d) = engine.flat_face(f).map_err(|e| format!("what is up: {e}"))?;
                (d, format!("{}, the way the face picked looks", way(d)))
            }
        };
        let turn = turned(up, n.maybe("how far it is turned", &s.turned, Dim::ANGLE)?.unwrap_or(0.0));
        let clamped = |m: TriMesh| moved(&m, |p| turn * p);

        let bodies = if s.bodies.is_empty() {
            // what is a clamp or the stock in one setup is not the part in another
            let but = |id: BodyId| all.iter().any(|s| s.fixtures.contains(&id) || matches!(s.stock, Stock::Body(b) if b == id));
            scene.bodies.iter().filter(|b| b.visible && !but(b.id) && !matches!(b.kind, SceneBodyKind::Sheet { .. })).map(|b| b.id).collect()
        } else {
            s.bodies.clone()
        };
        if bodies.is_empty() {
            return Err("there is no part to make: no solid is visible".into());
        }
        let part = clamped(solid(scene, &bodies, "the part")?);
        let fixtures = if s.fixtures.is_empty() { None } else { Some(clamped(solid(scene, &s.fixtures, "what holds it")?)) };
        let [lo, hi] = bounds(&part);
        let stock = match &s.stock {
            Stock::Around { side, above, below } => {
                let side = len("the stock at the sides", side)?;
                Some(mill::block(lo - DVec3::new(side, side, len("the stock under it", below)?), hi + DVec3::new(side, side, len("the stock over it", above)?)))
            }
            Stock::Box { size, at } => {
                let size = n.three("the stock's size", size, Dim::LENGTH)?;
                if size.min_element() <= 0.0 {
                    return Err("the stock's sizes have to be more than 0".into());
                }
                let from = place([lo, hi], at) - place([DVec3::ZERO, size], at);
                Some(mill::block(from, from + size))
            }
            Stock::Cylinder { diameter, height, at } => {
                let (d, h) = (n.of("the stock's diameter", diameter, Dim::LENGTH)?, n.of("the stock's height", height, Dim::LENGTH)?);
                if d.min(h) <= 0.0 {
                    return Err("the stock's sizes have to be more than 0".into());
                }
                let at = [Side::Middle, Side::Middle, *at];
                let foot = place([lo, hi], &at) - DVec3::Z * place([DVec3::ZERO, DVec3::splat(h)], &at).z;
                Some(mill::bar(foot, d, h))
            }
            Stock::Body(b) => Some(clamped(solid(scene, &[*b], "the stock")?)),
            Stock::LeftBy(_) => None,
        };
        let zero = match &s.zero {
            Zero::Stock(at) => ZeroAt::Stock(*at),
            Zero::Part(at) => ZeroAt::Part(*at),
            Zero::Origin => ZeroAt::At(DVec3::ZERO, "the origin of the design"),
            Zero::Point(on) => ZeroAt::At(turn * engine.point_of(on, &scene.params).map_err(|e| format!("where zero is: {e}"))?, "the point picked in the design"),
        };
        let clearance = n.of("the height of rapid moves", &s.clearance, Dim::LENGTH)?;
        if clearance <= 0.0 {
            return Err("rapid moves have to go over the stock: their height is to be more than 0".into());
        }
        let operations = s.operations.iter().filter(|o| !o.off).map(|o| operation(&n, o)).collect::<Result<_, _>>()?;
        Ok(Given { name: s.name.clone(), turn, part, fixtures, stock, zero, clearance, wcs: s.wcs, operations, up: says })
    }

    /// `left` is what the setup before leaves, as the design has it.
    fn work(&self, design: &str, left: Option<&(TriMesh, f64, Option<f64>)>, post: Post, stop: &AtomicBool) -> Result<Milled, String> {
        let left = left.filter(|_| self.stock.is_none());
        let stock = match (&self.stock, left) {
            (Some(s), _) => s.clone(),
            (None, Some((l, ..))) => moved(l, |p| self.turn * p),
            (None, None) => return Err("there is no setup before it to start from".into()),
        };
        let (at, zero) = match &self.zero {
            ZeroAt::Stock(at) => (place(bounds(&stock), at), in_words(at, "stock")),
            ZeroAt::Part(at) => (place(bounds(&self.part), at), in_words(at, "part")),
            ZeroAt::At(p, what) => (*p, what.to_string()),
        };
        let set = |m: &TriMesh| moved(m, |p| p - at);
        let held = Held { part: set(&self.part), stock: set(&stock), fixtures: self.fixtures.as_ref().map(set), clearance: self.clearance, about: left.map_or(0.0, |l| l.1), cleared: left.and_then(|l| l.2) };
        let head = [format!("{design}: {}", self.name), format!("zero, G{}: {zero}", self.wcs), format!("up: {}", self.up)];
        let work = mill::work(&held, &self.operations, self.wcs, post, &head, stop)?;
        let to = DMat4::from_translation(-at) * DMat4::from_mat3(self.turn);
        let (right, back) = (way(self.turn.row(0)), way(self.turn.row(1)));
        Ok(Milled { name: self.name.clone(), work, held, operations: self.operations.clone(), wcs: self.wcs, zero, up: self.up.clone(), right, back, to })
    }
}

/// Works out the numbers and places of a setup, by its name. The scene has to be the engine's
/// last one.
pub fn job(doc: &Document, scene: &Scene, engine: &mut Engine, name: &str) -> Result<Job, String> {
    if scene.stopped || scene.errors() > 0 {
        return Err("the design has errors: solve them first".into());
    }
    let all = &doc.mill_setups;
    let names = || all.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ");
    let mut s = all.iter().find(|s| s.name.trim().to_lowercase() == name.trim().to_lowercase()).ok_or_else(|| if all.is_empty() { "the design has no milling setups".into() } else { format!("there is no milling setup '{name}'; there are: {}", names()) })?;
    let mut chain = Vec::new();
    loop {
        chain.push(Given::new(all, scene, engine, s).map_err(|e| format!("{}: {e}", s.name))?);
        let Stock::LeftBy(of) = s.stock else { break };
        // (each starts from an earlier one, so this ends)
        s = all.iter().take_while(|b| b.id != s.id).find(|b| b.id == of).ok_or_else(|| format!("{}: the setup it starts from is not there", s.name))?;
    }
    chain.reverse();
    Ok(Job { design: doc.meta.name.clone(), chain })
}

impl Job {
    pub fn look(&self) -> Look {
        let g = self.chain.last().expect("a job has a setup");
        let (part, stock) = (bounds(&g.part), g.stock.as_ref().map(bounds));
        let (at, zero) = match &g.zero {
            ZeroAt::Stock(at) => (stock.map(|s| place(s, at)), in_words(at, "stock")),
            ZeroAt::Part(at) => (Some(place(part, at)), in_words(at, "part")),
            ZeroAt::At(p, what) => (Some(*p), what.to_string()),
        };
        Look { turn: g.turn, part, stock, at, zero, up: g.up.clone(), right: way(g.turn.row(0)), back: way(g.turn.row(1)) }
    }

    /// Works it out, with all setups it starts from. An error in one of those is one here too.
    pub fn work(&self, post: Post) -> Result<Milled, String> {
        self.work_until(post, &AtomicBool::new(false))
    }

    /// The same, until `stop` is set from elsewhere: then it ends soon with [`STOPPED`].
    pub fn work_until(&self, post: Post, stop: &AtomicBool) -> Result<Milled, String> {
        let mut done: Option<Milled> = None;
        for g in &self.chain {
            let left = done.map(|d| {
                let back = d.to.inverse();
                (moved(&d.work.left.mesh(), |p| back.transform_point3(p)), d.work.left.exact(), d.work.left.cleared)
            });
            done = Some(g.work(&self.design, left.as_ref(), post, stop).map_err(|e| if e == STOPPED { e } else { format!("{}: {e}", g.name) })?);
        }
        done.ok_or_else(|| "there is no setup".into())
    }
}

impl Milled {
    /// The setup sheet as a web page. `files` are the names of the programs.
    pub fn sheet(&self, design: &str, post: &str, files: &[String]) -> String {
        let clamped = construct_slice::sheet::Clamped { design, setup: &self.name, wcs: self.wcs, zero: &self.zero, up: &self.up, right: &self.right, back: &self.back, post, files };
        construct_slice::sheet::work_sheet(&self.work, &self.held, &self.operations, &clamped)
    }
}

/// The names of the files for so many programs: the name itself for one, numbered for more.
pub fn file_names(path: &std::path::Path, programs: usize) -> Vec<std::path::PathBuf> {
    if programs < 2 {
        return vec![path.to_path_buf()];
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..=programs).map(|n| path.with_file_name(format!("{stem}-{n}{end}"))).collect()
}
