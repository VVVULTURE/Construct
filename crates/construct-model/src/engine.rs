//! Recompute: replays the active timeline through a kernel session.
//!
//! Incremental: every feature's result is cached under a hash chained from the previous
//! feature's hash, the feature's own data, and the values of the parameters its expressions
//! read. On recompute the longest unchanged prefix is reused and only the rest is replayed.
//! A failing feature records its error and is skipped; later features still run, so one
//! broken reference does not blank the whole model.

use crate::naming::{self, NameCtx, Names, Resolution};
use crate::*;
use construct_geom::*;
use construct_params::{Dim, Evaluated, Expr};
use construct_sketch::{Region, Seg, SketchIssue, SolveReport};
use glam::{DMat4, DVec2, DVec3};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Instant;

/// A triangle mesh body (imported meshes).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshBody {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    /// The face group of each triangle, numbered from 1; empty while the mesh has none.
    pub groups: Vec<u32>,
}

impl MeshBody {
    /// The body moved by `m` (turned the right way out again if `m` mirrors).
    fn transformed(&self, m: &DMat4) -> MeshBody {
        let mut out = self.clone();
        for p in &mut out.positions {
            *p = m.transform_point3(DVec3::from(p.map(|v| v as f64))).as_vec3().to_array();
        }
        if m.determinant() < 0.0 {
            out.indices.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
        }
        out
    }
}

/// Whether `w`, square to the straight edge from `a` to `b`, points into a flat face from there:
/// to the side its surface lies on where the edge bounds it, which no change of size turns
/// round. For any other edge, towards the middle of the face.
pub fn into_face(mesh: &BodyMesh, face: u32, a: DVec3, b: DVec3, w: DVec3) -> bool {
    let (u, len) = ((b - a).normalize_or_zero(), a.distance(b));
    // the mesh has single precision
    let tol = 1e-4 + 1e-6 * (a.abs().max_element() + len);
    let on = |q: DVec3| {
        let t = (q - a).dot(u);
        (q - a - u * t).length() < tol && t > -tol && t < len + tol
    };
    let (mut sum, mut all) = (DVec3::ZERO, 0.0);
    for (t, _) in mesh.indices.chunks_exact(3).zip(&mesh.tri_face).filter(|(_, f)| **f == face) {
        let q = [t[0], t[1], t[2]].map(|i| DVec3::from(mesh.positions[i as usize].map(f64::from)));
        // a triangle with one side along the edge lies where the face does
        let mut off = q.iter().filter(|q| !on(**q));
        if let (Some(p), None) = (off.next(), off.next()) {
            let far = (*p - a).dot(w);
            if far.abs() > tol {
                return far > 0.0;
            }
        }
        let area = (q[1] - q[0]).cross(q[2] - q[0]).length();
        sum += (q[0] + q[1] + q[2]) / 3.0 * area;
        all += area;
    }
    all <= 0.0 || (sum / all - a).dot(w) >= 0.0
}

/// Decodes an imported mesh attachment by file name; supplied by the I/O layer.
pub type MeshDecoder = fn(name: &str, bytes: &[u8]) -> Result<MeshBody, String>;

/// What a custom feature asks its script for.
pub struct ScriptCall<'a> {
    pub name: &'a str,
    pub text: &'a str,
    /// Its inputs by name, as the script gets them.
    pub values: &'a [(String, String)],
    pub units: construct_params::LengthUnit,
    pub stop: &'a Arc<std::sync::atomic::AtomicBool>,
}

/// Runs the scripts of custom features; supplied by the layer that has the language.
///
/// A design may come from anybody, and with it a script: `allowed` says whether the user has let
/// this text run. One that is not allowed is not run, and its feature says so.
#[derive(Clone, Copy)]
pub struct Scripts {
    pub allowed: fn(&str) -> bool,
    pub run: fn(&ScriptCall, Box<dyn FnOnce() -> Engine + Send>) -> Result<Document, String>,
}

/// What a custom feature says whose script may not run.
pub const NOT_ALLOWED: &str = "a script that came with this design wants to run. Look at it and allow it in the feature's dialog";

#[derive(Debug, Clone)]
pub struct SolvedSketch {
    pub frame: Frame3,
    pub sketch: construct_sketch::Sketch2d,
    pub report: SolveReport,
    pub regions: Vec<Region>,
    /// With what can only be picked, see `Sketch2d::shapes`.
    pub shapes: construct_sketch::profile::Shapes,
    pub issues: Vec<SketchIssue>,
}

/// Sketches, planes, axes and points of a derived design, by the steps there.
#[derive(Debug, Default)]
struct Brought {
    sketches: BTreeMap<u32, Arc<SolvedSketch>>,
    planes: BTreeMap<u32, Frame3>,
    axes: BTreeMap<u32, (DVec3, DVec3)>,
    points: BTreeMap<u32, DVec3>,
}

#[derive(Debug, Clone)]
pub struct BodyState {
    pub h: BodyH,
    pub names: Arc<Names>,
}

/// What Replace Face puts a face on: a plane without end, or faces of a body.
enum Onto {
    Plane(Frame3),
    Faces(BodyState, Vec<FaceH>),
}

#[derive(Debug, Clone, Default)]
struct State {
    bodies: BTreeMap<BodyId, BodyState>,
    /// Bodies of the design round this one, only to be measured from ([`FeatureKind::Around`]): apart from the others, so that
    /// nothing takes them for bodies of this design.
    around: BTreeMap<BodyId, BodyState>,
    /// What each Derive has besides bodies, where it was put, for the steps that take of it.
    brought: BTreeMap<FeatureId, Arc<Brought>>,
    meshes: BTreeMap<BodyId, Arc<MeshBody>>,
    sketches: BTreeMap<FeatureId, Arc<SolvedSketch>>,
    planes: BTreeMap<FeatureId, Frame3>,
    axes: BTreeMap<FeatureId, (DVec3, DVec3)>,
    points: BTreeMap<FeatureId, DVec3>,
    plane_copies: BTreeMap<(FeatureId, u32), Frame3>,
    axis_copies: BTreeMap<(FeatureId, u32), (DVec3, DVec3)>,
    joints: BTreeMap<FeatureId, (DVec3, DVec3)>,
    /// How far each joint has turned and slid from its rest.
    moved: BTreeMap<FeatureId, [f64; 2]>,
    /// The joints that have placed a body, in their order, and where that body and the one it is on stood then: a chain of
    /// them can be closed.
    links: Vec<(crate::mechanism::Link, [DMat4; 2])>,
    /// The step that moved a body last, by its place in the timeline.
    put: BTreeMap<BodyId, usize>,
    /// Placed copies: the body each is of, and where it stands.
    copies: BTreeMap<BodyId, (BodyId, DMat4)>,
    /// Where bodies that were moved stand, from where they were made.
    stands: BTreeMap<BodyId, DMat4>,
    /// The bodies the feature at hand only moved.
    shifted: std::collections::BTreeSet<BodyId>,
    /// Bodies that came late to copies and have been placed.
    late: std::collections::BTreeSet<BodyId>,
    /// Faces were divided on purpose before: the pieces of a face are not to be taken for one.
    divided: bool,
}

/// What an inserted design comes to: independent of where it is put.
#[derive(Default)]
struct Inserted {
    name: String,
    /// Its solids and surfaces, each under its number.
    step: String,
    /// Number, name, and what each face is called and like.
    bodies: Vec<(u32, String, Vec<(String, FaceInfo)>)>,
    meshes: Vec<(u32, Arc<MeshBody>)>,
    warnings: Vec<String>,
}

impl State {
    /// A body of this design or of the one round it, to measure from.
    fn seen(&self, b: BodyId) -> FResult<&BodyState> {
        self.bodies.get(&b).or_else(|| self.around.get(&b)).ok_or_else(|| self.none(b))
    }
    /// Why there is no such body to work on.
    fn none(&self, b: BodyId) -> String {
        if self.around.contains_key(&b) { "that is a body of the design round this one: it can be measured from, not worked on".into() } else { format!("body {b} is not available") }
    }
    fn has(&self, b: BodyId) -> bool {
        self.bodies.contains_key(&b) || self.meshes.contains_key(&b)
    }

    /// What a body is at this moment, to tell whether it changed.
    fn now(&self, b: BodyId) -> (Option<BodyH>, Option<*const MeshBody>) {
        (self.bodies.get(&b).map(|b| b.h), self.meshes.get(&b).map(Arc::as_ptr))
    }

    /// The body a placed copy is of, or the body itself, and where it stands.
    fn root(&self, b: BodyId) -> (BodyId, DMat4) {
        self.copies.get(&b).copied().unwrap_or_else(|| (b, self.stands.get(&b).copied().unwrap_or(DMat4::IDENTITY)))
    }

    /// The origins of components that were moved whole since `was` go along.
    fn take_origins(&mut self, doc: &Document, was: &State) {
        if self.shifted.is_empty() {
            return;
        }
        for c in &doc.components {
            let Some(o) = c.origin.filter(|o| was.plane_copies.contains_key(&(*o, 1))) else { continue };
            // how far each body in it went
            let mut by: Option<DMat4> = None;
            let whole = crate::component::with_parts(&doc.components, &c.name).into_iter().flat_map(|c| &c.bodies).filter(|b| was.has(**b) && self.has(**b)).all(|b| {
                let ((of, from), (now, to)) = (was.root(*b), self.root(*b));
                let m = to * from.inverse();
                self.shifted.contains(b) && of == now && by.get_or_insert(m).abs_diff_eq(m, 1e-7)
            });
            let Some(m) = by.filter(|_| whole) else { continue };
            for n in 1..=3 {
                if let Some(p) = self.plane_copies.get_mut(&(o, n)) {
                    *p = Frame3 { origin: m.transform_point3(p.origin), x: m.transform_vector3(p.x), y: m.transform_vector3(p.y) };
                }
                if let Some((p, d)) = self.axis_copies.get_mut(&(o, n)) {
                    (*p, *d) = (m.transform_point3(*p), m.transform_vector3(*d));
                }
            }
            if let Some(p) = self.points.get_mut(&o) {
                *p = m.transform_point3(*p);
            }
        }
    }

    /// Notes that a body was moved as it is.
    fn shift(&mut self, body: BodyId, m: &DMat4) {
        let at = match self.copies.get_mut(&body) {
            Some(c) => &mut c.1,
            None => self.stands.entry(body).or_insert(DMat4::IDENTITY),
        };
        *at = *m * *at;
        self.shifted.insert(body);
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeatureStatus {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// What was done, where nothing is wrong with it: what a Repair mended.
    pub notes: Vec<String>,
    /// What the kernel said word for word, where the errors and warnings tell it more plainly.
    pub details: Vec<String>,
    /// Boundary Fill: every cell found, in number order (cell 1 first).
    pub cells: Vec<CellInfo>,
    /// Patterns: the middle of every copy, left out or not, from copy 2 on.
    pub copies: Vec<DVec3>,
    /// Extrude or Revolve of a face: the first face's centre and outward normal.
    pub anchor: Option<(DVec3, DVec3)>,
    /// Revolve: a point of the axis, its unit direction, and the centre of what is turned
    /// (where it starts).
    pub spin: Option<(DVec3, DVec3, DVec3)>,
    /// The plane a mesh cut works from, before its offset.
    pub plane: Option<Frame3>,
    /// How many triangles a step was not made for, see [`crate::MOST_UNASKED`].
    pub triangles: Option<usize>,
}

/// One region a Boundary Fill found.
#[derive(Debug, Clone, PartialEq)]
pub struct CellInfo {
    pub centroid: DVec3,
    pub volume: f64,
    /// Whether these are not exact.
    pub about: bool,
    /// Inside a tool body (false: an empty pocket the tools and planes close off).
    pub inside: bool,
}

impl FeatureStatus {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

struct CacheEntry {
    hash: u64,
    state: State,
    status: FeatureStatus,
}

#[derive(Debug, Clone)]
pub enum SceneBodyKind {
    Solid { h: BodyH, mass: Option<MassProps> },
    /// A surface body: faces with open edges, no volume.
    Sheet { h: BodyH, area: f64, about: bool },
    Mesh,
}

#[derive(Debug, Clone)]
pub struct SceneBody {
    pub id: BodyId,
    pub name: String,
    pub visible: bool,
    pub kind: SceneBodyKind,
    pub mesh: Arc<BodyMesh>,
    /// Names aligned with `mesh.faces`.
    pub face_names: Vec<String>,
    /// Names aligned with `mesh.edges`.
    pub edge_names: Vec<String>,
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RecomputeStats {
    pub reused: usize,
    pub computed: usize,
    pub millis: f64,
    pub kernel_reset: bool,
}

/// What the views show after a recompute.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    pub bodies: Vec<SceneBody>,
    /// Bodies of the design round this one, which sketches and planes can be measured from.
    pub around: Vec<SceneBody>,
    pub sketches: BTreeMap<FeatureId, Arc<SolvedSketch>>,
    pub planes: BTreeMap<FeatureId, Frame3>,
    pub axes: BTreeMap<FeatureId, (DVec3, DVec3)>,
    pub points: BTreeMap<FeatureId, DVec3>,
    /// What patterns of construction geometry make: by the pattern and the copy's number.
    pub plane_copies: BTreeMap<(FeatureId, u32), Frame3>,
    pub axis_copies: BTreeMap<(FeatureId, u32), (DVec3, DVec3)>,
    /// Joint origins and axes, for display.
    pub joints: BTreeMap<FeatureId, (DVec3, DVec3)>,
    /// The joints as they stand, and the places where chains of them are closed, to move them on.
    pub mechanism: (Vec<crate::mechanism::Link>, Vec<crate::mechanism::Closing>),
    pub status: BTreeMap<FeatureId, FeatureStatus>,
    /// Where each of the design's annotations stands, or why it cannot.
    pub callouts: Vec<Result<crate::callout::Placed, String>>,
    /// The annotations of a STEP file that was read for this, once.
    pub offered: Option<crate::callout::Offered>,
    pub params: Evaluated,
    /// What the design's rules leave out and refuse.
    pub ruled: crate::rules::Ruled,
    pub stats: RecomputeStats,
    /// It was stopped before it was all worked out: there is nothing in it to show.
    pub stopped: bool,
}

impl Scene {
    pub fn body(&self, id: BodyId) -> Option<&SceneBody> {
        self.bodies.iter().find(|b| b.id == id)
    }
    pub fn errors(&self) -> usize {
        self.status.values().map(|s| s.errors.len()).sum()
    }
}

pub type KernelFactory = Box<dyn Fn() -> Box<dyn KernelSession> + Send + Sync>;

pub struct Engine {
    make: Arc<dyn Fn() -> Box<dyn KernelSession> + Send + Sync>,
    kernel: Box<dyn KernelSession>,
    /// How many Derive features deep this engine is (a derived document's own engine is one
    /// deeper).
    depth: u32,
    cache: Vec<CacheEntry>,
    /// Features the rules of the design leave out now.
    left_out: BTreeSet<FeatureId>,
    mesh_cache: HashMap<BodyH, Arc<BodyMesh>>,
    /// The rules the step at hand was made under, see [`crate::RULES`].
    rules: u32,
    /// Whether it is one they have a say in.
    cuts: bool,
    /// The rules for every step, whatever it says: for what a script makes, which is made anew each time and goes by the
    /// step that has the script.
    under: Option<u32>,
    mass_cache: HashMap<BodyH, Option<MassProps>>,
    problems_cache: HashMap<BodyH, Vec<String>>,
    pub quality: Quality,
    /// The quality the kept meshes were made at.
    meshed: Quality,
    /// The feature being worked out, by its hash.
    at: Option<u64>,
    /// Features the kernel broke down on, by their hashes, and what it said.
    broke: HashMap<u64, String>,
    /// Inserted designs worked out so far, by their file; the last few.
    inserted: Vec<(u64, Arc<Inserted>)>,
    pub mesh_decoder: Option<MeshDecoder>,
    pub scripts: Option<Scripts>,
    last: State,
    /// Annotations that came with a file, until the design they came into stands.
    noted: Option<(FeatureId, construct_geom::StepNotes, Vec<String>)>,
    /// Whether to tessellate bodies into the scene (the CLI turns this off).
    pub tessellate: bool,
    /// Makes every step as if it were allowed to come to any number of triangles.
    pub large: bool,
    /// Set from elsewhere, it ends a recompute at the next step. What was worked out before
    /// that is kept; what the kernel says from then on is not believed, nor kept.
    pub stop: Arc<std::sync::atomic::AtomicBool>,
}

type FResult<T> = Result<T, String>;

/// How a step is allowed to come to more triangles than [`crate::MOST_UNASKED`].
const ALLOW: &str = "OK in its dialog, --large with 'construct run', or \"large\": true in a command";

/// What a body is as a sheet: see `Engine::check_sheet`.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetCheck {
    pub thickness: f64,
    /// The number of bends, or why it cannot be laid flat.
    pub flat: Result<usize, String>,
}

/// The end of a flat sheet: see `Engine::sheet_end`.
struct SheetEnd {
    body: BodyState,
    t: f64,
    from: DVec3,
    to: DVec3,
    out: DVec3,
    n: DVec3,
}

/// The plane all points of a parting line lie in, looking along `dir`.
fn parting_plane(pts: &[DVec3], dir: DVec3) -> FResult<Frame3> {
    let Some(&o) = pts.first() else { return Err("nothing round turns away from that direction: split the body with a plane instead".into()) };
    let far = |f: &dyn Fn(DVec3) -> f64| pts.iter().copied().max_by(|a, b| f(*a).total_cmp(&f(*b))).unwrap_or(o);
    let a = far(&|p| p.distance(o));
    let x = (a - o).try_normalize().ok_or("the parting line is a single point")?;
    let b = far(&|p| (p - o).cross(x).length());
    let size = a.distance(o);
    if (b - o).cross(x).length() < 1e-3 * size {
        return Err("the parting line is one straight line, which many planes contain: split the body with a plane instead".into());
    }
    let mut z = x.cross(b - o).normalize();
    if z.dot(dir) < 0.0 {
        z = -z;
    }
    if z.dot(dir) < 1e-6 {
        return Err("the parting line lies in a plane along the direction, which would not part the body".into());
    }
    if pts.iter().any(|p| (*p - o).dot(z).abs() > 1e-5 * size.max(1.0)) {
        return Err("the parting line does not lie in one plane: split only the faces, or split the body with a surface".into());
    }
    Ok(Frame3 { origin: o, x, y: z.cross(x) })
}

/// Whether a round face looks away from its axis.
fn outward(fi: &construct_geom::FaceInfo) -> bool {
    fi.axis.is_some_and(|(o, d, _)| {
        let d = d.normalize();
        let arm = fi.point - o - d * (fi.point - o).dot(d);
        arm.dot(fi.normal) > 0.0
    })
}

fn ke(e: KernelError) -> String {
    match e {
        // our own words for what was given
        KernelError::Invalid(s) => s,
        e => e.to_string(),
    }
}

/// The same, with what helps where faces ran through each other.
fn crossed(e: KernelError, help: &str) -> String {
    let t = ke(e);
    if ["through each other", "is wound inward", "closes a cone"].iter().any(|w| t.contains(w)) { help.into() } else { t }
}

const THICK: &str = "walls this thick run into each other here, as they do at a step narrower than the wall: try a thinner wall, or open another face";
const FAR: &str = "faces moved this far run into each other here, as they do at a step narrower than the distance: try a shorter one";
const OPEN: &str = "the faces around do not close the gap without running into each other: pick every face of the hole, pocket or boss";
const STEEP: &str = "faces tilted this far run into others here: try a smaller angle, or other faces";

/// Two bodies that overlap (volume > 0) or sit closer than a clearance.
#[derive(Debug, Clone, PartialEq)]
pub struct Interference {
    pub a: BodyId,
    pub b: BodyId,
    /// Shared volume (mm³); 0 for a clearance finding.
    pub volume: f64,
    /// Gap (mm) for a clearance finding; 0 when they overlap.
    pub distance: f64,
    pub points: Option<(DVec3, DVec3)>,
}

/// How much of pad `i` is first met going along z, and how much of it is met twice; shares of
/// its area across z, by lines through the middles of its triangles. Hits nearer than `same`
/// are one: next to its rim, the flat triangles of a round pad fold over a little.
fn pad_seen(pads: &[Vec<[DVec3; 3]>], i: usize, same: f64) -> (f64, f64) {
    let across = |t: &[DVec3; 3]| (t[1] - t[0]).truncate().perp_dot((t[2] - t[0]).truncate());
    // what stands on edge has no way through it to measure
    let caps: Vec<Vec<([DVec3; 3], f64)>> = pads
        .iter()
        .map(|p| p.iter().map(|t| (*t, across(t))).filter(|(t, a)| a.abs() > 1e-3 * (t[1] - t[0]).cross(t[2] - t[0]).length()).collect())
        .collect();
    let hits = |p: &[([DVec3; 3], f64)], q: DVec2| -> Vec<f64> {
        let mut v: Vec<f64> = p
            .iter()
            .filter_map(|(t, a)| {
                let w = [0, 1, 2].map(|k| (t[(k + 1) % 3].truncate() - q).perp_dot(t[(k + 2) % 3].truncate() - q) / a);
                (w.iter().all(|w| *w >= -1e-9)).then(|| t[0].z * w[0] + t[1].z * w[1] + t[2].z * w[2])
            })
            .collect();
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < same);
        v
    };
    let step = caps[i].len().div_ceil(500).max(1);
    let (mut all, mut seen, mut twice) = (0.0, 0.0, 0.0);
    for (t, a) in caps[i].iter().step_by(step) {
        let q = ((t[0] + t[1] + t[2]) / 3.0).truncate();
        let own = hits(&caps[i], q);
        let Some(first) = own.first() else { continue };
        all += a.abs();
        if own.len() > 2 {
            twice += a.abs();
        }
        if caps.iter().enumerate().all(|(k, c)| k == i || hits(c, q).first().is_none_or(|h| h > first)) {
            seen += a.abs();
        }
    }
    if all > 0.0 { (seen / all, twice / all) } else { (0.0, 0.0) }
}

impl Engine {
    pub fn new(make: KernelFactory) -> Engine {
        let kernel = make();
        Engine {
            make: Arc::from(make),
            kernel,
            depth: 0,
            cache: Vec::new(),
            left_out: BTreeSet::new(),
            mesh_cache: HashMap::new(),
            rules: 0,
            cuts: false,
            under: None,
            mass_cache: HashMap::new(),
            problems_cache: HashMap::new(),
            quality: Quality::default(),
            meshed: Quality::default(),
            at: None,
            broke: HashMap::new(),
            inserted: vec![],
            mesh_decoder: None,
            scripts: None,
            last: State::default(),
            noted: None,
            tessellate: true,
            large: false,
            stop: Default::default(),
        }
    }

    pub fn kernel_name(&self) -> &'static str {
        self.kernel.name()
    }

    /// Drops every cached result and starts a fresh kernel session.
    pub fn reset(&mut self) {
        self.kernel = (self.make)();
        self.cache.clear();
        self.mesh_cache.clear();
        self.mass_cache.clear();
        self.problems_cache.clear();
    }

    /// Of a body, or of one that is only there to be measured from.
    pub(crate) fn names(&self, body: BodyId) -> Option<Arc<Names>> {
        self.last.bodies.get(&body).or_else(|| self.last.around.get(&body)).map(|b| b.names.clone())
    }

    /// A body to measure: of the design, or one that is only there to be measured from.
    pub(crate) fn body_to_measure(&self, id: BodyId) -> Option<BodyH> {
        self.last.bodies.get(&id).or_else(|| self.last.around.get(&id)).map(|b| b.h)
    }

    /// The names of a body's faces in the last recompute.
    pub fn face_names(&self, body: BodyId) -> HashMap<FaceH, String> {
        self.last.bodies.get(&body).map(|b| b.names.each_face().map(|(h, n)| (h, n.clone())).collect()).unwrap_or_default()
    }

    /// Bodies of the last recompute as a base feature has them: the file, and what is in it.
    pub fn based(&self, ids: &[BodyId]) -> Result<(String, Vec<crate::BaseBody>), String> {
        let mut hs = vec![];
        let mut bodies = vec![];
        for id in ids {
            let b = self.last.bodies.get(id).ok_or_else(|| format!("body {id} is not available"))?;
            let faces = self.kernel.faces(b.h).map_err(ke)?;
            let faces = faces.iter().map(|f| b.names.faces.get(f).cloned().ok_or("a face has no name")).collect::<Result<_, _>>()?;
            hs.push(b.h);
            bodies.push(crate::BaseBody { id: *id, faces });
        }
        Ok((self.kernel.write_bodies(&hs).map_err(ke)?, bodies))
    }

    /// One body as a design sees it that stands so in this one: what an [`Around`](crate::FeatureKind::Around) keeps of it.
    pub fn seen_from(&mut self, body: BodyId, at: &Frame3) -> Result<(String, Vec<String>), String> {
        let b = self.last.bodies.get(&body).ok_or_else(|| format!("body {body} is not available"))?.clone();
        let faces = self.kernel.faces(b.h).map_err(ke)?;
        let out = self.kernel.transform(b.h, &stands(at).inverse()).map_err(ke)?;
        let now = self.kernel.faces(out.body).map_err(ke)?;
        // the name of the face each was
        let called = now.iter().map(|f| {
            let of = out.lineage.faces.iter().find(|(n, _)| n == f).and_then(|(_, p)| p.iter().find_map(|p| if let Parent::Face(p) = p { Some(*p) } else { None }))?;
            b.names.faces.get(&of).cloned()
        }).collect::<Option<Vec<_>>>().ok_or("a face has no name")?;
        if called.len() != faces.len() {
            return Err("the body came out with other faces".into());
        }
        Ok((self.kernel.write_bodies(&[out.body]).map_err(ke)?, called))
    }

    /// Whether two bodies that [`Engine::seen_from`] gave are one and the same: every face, by its name, where it was and as it
    /// was. (The same body is not always written with the same letters.)
    pub fn same_seen(&mut self, a: (&str, &[String]), b: (&str, &[String])) -> bool {
        let mut read = |(text, names): (&str, &[String])| -> Option<BTreeMap<String, FaceInfo>> {
            let hs = self.kernel.read_bodies(text).ok()?;
            let [h] = hs[..] else { return None };
            let faces = self.kernel.faces(h).ok()?;
            (faces.len() == names.len()).then_some(())?;
            faces.iter().zip(names).map(|(f, n)| Some((n.clone(), self.kernel.face_info(*f).ok()?))).collect()
        };
        let (Some(a), Some(b)) = (read(a), read(b)) else { return false };
        a.len() == b.len() && a.iter().zip(&b).all(|((n, x), (m, y))| {
            let long = 1.0 + x.centroid.length() + x.area.sqrt();
            let round = match (&x.axis, &y.axis) {
                (Some((_, _, r)), Some((_, _, q))) => (r - q).abs() < 1e-8 * long,
                (None, None) => true,
                _ => false,
            };
            n == m && x.kind == y.kind && round && x.centroid.distance(y.centroid) < 1e-8 * long && x.normal.distance(y.normal) < 1e-8 && (x.area - y.area).abs() < 1e-8 * long * long
        })
    }

    /// The names of a body's edges in the last recompute.
    pub fn edge_names(&self, body: BodyId) -> HashMap<EdgeH, String> {
        self.last.bodies.get(&body).map(|b| b.names.each_edge().map(|(h, n)| (h, n.clone())).collect()).unwrap_or_default()
    }

    pub fn kernel(&mut self) -> &mut dyn KernelSession {
        self.kernel.as_mut()
    }

    /// The kernel handle of a body in the last recompute.
    /// Every pair of the given bodies (all bodies when empty) that overlap, with the volume
    /// they share; and, when `clearance` > 0, the pairs closer than it.
    pub fn interference(&mut self, bodies: &[BodyId], clearance: f64) -> Result<Vec<Interference>, String> {
        let ids: Vec<BodyId> = if bodies.is_empty() { self.last.bodies.keys().copied().collect() } else { bodies.to_vec() };
        let hs: Vec<(BodyId, BodyH)> = ids.iter().map(|i| self.body_handle(*i).map(|h| (*i, h)).ok_or_else(|| format!("body {i} is not available"))).collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for i in 0..hs.len() {
            for j in i + 1..hs.len() {
                let (a, b) = (hs[i], hs[j]);
                let (ba, bb) = (self.kernel.bounds(a.1).map_err(|e| e.to_string())?, self.kernel.bounds(b.1).map_err(|e| e.to_string())?);
                let gap = (ba.0 - bb.1).max(bb.0 - ba.1).max(DVec3::ZERO).length();
                if gap > clearance.max(0.0) + 1e-9 {
                    continue;
                }
                // a surface has no volume to share
                let shared = if self.kernel.is_sheet(a.1) || self.kernel.is_sheet(b.1) {
                    0.0
                } else {
                    self.overlap(a.1, b.1).map_err(|e| format!("whether bodies {} and {} overlap could not be worked out: {e}", a.0, b.0))?
                };
                if shared > 1e-9 {
                    out.push(Interference { a: a.0, b: b.0, volume: shared, distance: 0.0, points: None });
                } else if clearance > 0.0 {
                    let (d, pa, pb) = self.kernel.distance(a.1, b.1).map_err(|e| e.to_string())?;
                    if d < clearance {
                        out.push(Interference { a: a.0, b: b.0, volume: 0.0, distance: d, points: Some((pa, pb)) });
                    }
                }
            }
        }
        Ok(out)
    }

    /// A boolean by the rules of the step at hand.
    fn boolean(&mut self, a: BodyH, b: BodyH, op: BoolOp) -> Result<OpOut, KernelError> {
        debug_assert!(self.cuts, "a step that comes to a boolean has to be on the list of FeatureKind::cuts_or_joins");
        let out = self.kernel.boolean(a, b, op)?;
        if self.rules >= crate::NO_MARKS { self.kernel.without_marks(out) } else { Ok(out) }
    }

    /// The volume two solids share. Where the kernel cannot cut one with the other as they stand,
    /// one is put aside by a hair, one way and the other: the lesser of the two volumes, so that
    /// solids that only touch share nothing.
    fn overlap(&mut self, a: BodyH, b: BodyH) -> FResult<f64> {
        let mut at = |v: DVec3| -> FResult<f64> {
            let a = if v == DVec3::ZERO { a } else { self.kernel.transform(a, &DMat4::from_translation(v * 1e-5)).map_err(ke)?.body };
            match self.kernel.boolean(a, b, BoolOp::Intersect) {
                Ok(o) => self.kernel.mass(o.body).map(|m| m.volume).map_err(ke),
                Err(KernelError::Failed(m)) if m.contains("empty") => Ok(0.0),
                Err(e) => Err(ke(e)),
            }
        };
        let first = at(DVec3::ZERO);
        if first.is_ok() {
            return first;
        }
        for v in [DVec3::ONE, DVec3::new(-1.0, 0.7, 0.3), DVec3::Z, DVec3::X, DVec3::Y] {
            if let (Ok(p), Ok(q)) = (at(v), at(-v)) {
                return Ok(p.min(q));
            }
        }
        first
    }

    pub fn body_handle(&self, id: BodyId) -> Option<BodyH> {
        self.last.bodies.get(&id).map(|b| b.h)
    }

    pub fn mesh_body(&self, id: BodyId) -> Option<Arc<MeshBody>> {
        self.last.meshes.get(&id).cloned()
    }

    fn feature_hash(prev: u64, doc: &Document, ev: &Evaluated, f: &Feature) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        prev.hash(&mut h);
        serde_json::to_string(f).unwrap_or_default().hash(&mut h);
        f.mends.0.min(crate::MENDS).hash(&mut h);
        format!("{:?}", doc.late.get(&f.id)).hash(&mut h);
        for text in f.kind.expressions() {
            if let Ok(e) = Expr::parse(text) {
                for r in e.references() {
                    r.hash(&mut h);
                    match ev.get(&r) {
                        // 10 mm and a bare 10 are the same number and not the same size
                        Some(q) => (q.value.to_bits(), q.dim).hash(&mut h),
                        None => 0u8.hash(&mut h),
                    }
                }
            }
        }
        match &f.kind {
            FeatureKind::Base { attachment, .. } | FeatureKind::Around { attachment, .. } | FeatureKind::ImportStep { attachment } | FeatureKind::ImportMesh { attachment } | FeatureKind::Derive { attachment, .. } | FeatureKind::Insert { attachment, .. } => {
                doc.attachments.get(attachment).hash(&mut h);
            }
            _ => {}
        }
        h.finish()
    }

    /// Works out the design. A feature the kernel breaks down on (a panic, not an error) fails
    /// like any other: the session it left half done is dropped, and the rest is worked out in a
    /// new one. A panic outside the features goes on to the caller, with the engine reset.
    pub fn recompute(&mut self, doc: &Document) -> Scene {
        let mut before = std::collections::HashSet::new();
        loop {
            self.at = None;
            let why = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.work_out(doc))) {
                Ok(scene) => return scene,
                Err(why) => why,
            };
            self.reset();
            if self.stopped() {
                // no fault of the feature's: it was cut short
                self.at = None;
                return Scene { stopped: true, ..Default::default() };
            }
            // one already passed over breaks down in what comes after it: that does not get better
            let Some(at) = self.at.take().filter(|at| !self.broke.contains_key(at)) else { std::panic::resume_unwind(why) };
            // it may have been the session, so it gets a second go in a new one
            if !before.insert(at) {
                let said = why.downcast_ref::<String>().cloned().or_else(|| why.downcast_ref::<&str>().map(|s| s.to_string()));
                self.broke.insert(at, said.unwrap_or_else(|| "no reason given".into()));
            }
        }
    }

    fn work_out(&mut self, doc: &Document) -> Scene {
        let t0 = Instant::now();
        // an export asks for finer meshes than the ones on the screen
        if self.meshed != self.quality {
            self.mesh_cache.clear();
            self.meshed = self.quality;
        }
        let ev = doc.params.evaluate(doc.units);
        let ruled = crate::rules::apply(&doc.rules, &ev);
        self.left_out = ruled.out.keys().copied().collect();
        // blank sheet metal fields filled in first, so a change of rule recomputes what uses it
        let rule = doc.sheet_rule.clone().unwrap_or_default();
        let active: Vec<std::borrow::Cow<Feature>> = doc
            .active()
            .iter()
            .map(|f| match rule.fill(&f.kind) {
                Some(kind) => std::borrow::Cow::Owned(Feature { kind, ..f.clone() }),
                None => std::borrow::Cow::Borrowed(f),
            })
            .map(|f| if ruled.out.contains_key(&f.id) { std::borrow::Cow::Owned(Feature { suppressed: true, ..f.into_owned() }) } else { f })
            .collect();
        let mut seed = std::collections::hash_map::DefaultHasher::new();
        format!("{:?}", doc.units).hash(&mut seed);
        let mut prev = seed.finish();
        // components decide what moves, what may not and which origins go along
        let mut together = std::collections::hash_map::DefaultHasher::new();
        for c in &doc.components {
            (&c.name, &c.parent, &c.bodies, c.origin, c.grounded).hash(&mut together);
        }
        let together = together.finish();
        let hashes: Vec<u64> = active
            .iter()
            .map(|f| {
                prev = Self::feature_hash(prev, doc, &ev, f);
                if matches!(&f.kind, FeatureKind::Custom { script, .. } if !self.may_run(script)) {
                    prev = !prev;
                }
                if matches!(f.kind, FeatureKind::Joint { .. } | FeatureKind::CloseLoop { .. } | FeatureKind::Constrain { .. } | FeatureKind::Move { .. } | FeatureKind::Align { .. }) {
                    prev = prev.rotate_left(1) ^ together;
                }
                prev
            })
            .collect();
        let reuse = self
            .cache
            .iter()
            .zip(hashes.iter())
            .take_while(|(c, h)| c.hash == **h)
            .count();
        let mut stats = RecomputeStats {
            reused: reuse,
            ..Default::default()
        };
        if reuse == 0 && !self.cache.is_empty() {
            // Nothing reusable: start a clean kernel session so memory does not grow forever.
            self.reset();
            stats.kernel_reset = true;
        }
        self.cache.truncate(reuse);
        let mut state = self
            .cache
            .last()
            .map(|c| c.state.clone())
            .unwrap_or_default();
        for (i, f) in active.iter().enumerate().skip(reuse) {
            if self.stopped() {
                return Scene { stopped: true, ..Default::default() };
            }
            let mut status = FeatureStatus::default();
            self.at = Some(hashes[i]);
            if let Some(why) = self.broke.get(&hashes[i]).filter(|_| !f.suppressed) {
                status.errors.push(format!("the geometry kernel broke down on this feature: {why}"));
            } else if let Some(why) = crate::newer_rules(f).filter(|_| !f.suppressed) {
                // (a design inside this one, which is not looked at when this is opened)
                status.errors.push(why);
            } else if !f.suppressed {
                self.rules = self.under.unwrap_or(f.rules);
                self.cuts = f.kind.cuts_or_joins();
                let mut next = state.clone();
                next.shifted.clear();
                self.kernel.mended();
                match self.run(doc, &ev, f, &mut next, &mut status).and_then(|()| self.follow(doc, &state, &mut next, &mut status)) {
                    Ok(()) => {
                        next.take_origins(doc, &state);
                        next.put.extend(next.shifted.iter().map(|b| (*b, i)));
                        state = next;
                    }
                    Err(e) => status.errors.push(e),
                }
                let mended = self.kernel.mended();
                if status.errors.is_empty() {
                    status.warnings.extend(mended.into_iter().filter(|m| f.mends.0 < m.0).map(|m| m.1));
                }
            }
            if !doc.late.is_empty() {
                self.place_late(doc, &active[..=i], &mut state, &mut status);
            }
            self.at = None;
            if self.stopped() {
                return Scene { stopped: true, ..Default::default() };
            }
            let cannot = match f.kind {
                FeatureKind::Fillet { .. } => "the edges cannot be rounded like this",
                FeatureKind::Chamfer { .. } => "the edges cannot be chamfered like this",
                _ => "this cannot be made",
            };
            for e in status.errors.iter_mut().chain(&mut status.warnings) {
                if let Some(told) = crate::plain::plain(e, cannot) {
                    status.details.push(std::mem::replace(e, told));
                }
            }
            stats.computed += 1;
            self.cache.push(CacheEntry {
                hash: hashes[i],
                state: state.clone(),
                status,
            });
        }
        let mut scene = Scene {
            params: ev,
            ruled,
            ..Default::default()
        };
        for (f, c) in active.iter().zip(self.cache.iter()) {
            scene.status.insert(f.id, c.status.clone());
        }
        scene.sketches = state.sketches.clone();
        scene.planes = state.planes.clone();
        scene.axes = state.axes.clone();
        scene.points = state.points.clone();
        scene.plane_copies = state.plane_copies.clone();
        scene.axis_copies = state.axis_copies.clone();
        scene.joints = state.joints.clone();
        scene.mechanism = self.mechanism_now(&state, doc, &scene.params);
        self.build_bodies(doc, &state, &mut scene);
        self.last = state;
        if self.stopped() {
            // a mesh or a mass that was cut short is none
            self.mesh_cache.clear();
            self.mass_cache.clear();
            self.problems_cache.clear();
            return Scene { stopped: true, ..Default::default() };
        }
        stats.millis = t0.elapsed().as_secs_f64() * 1000.0;
        if self.tessellate && !doc.callouts.is_empty() && !self.stopped() {
            scene.callouts = self.place_callouts(&doc.callouts, &scene);
        }
        if !self.stopped()
            && let Some((feature, notes, left)) = self.noted.take()
        {
            scene.offered = Some(self.offer(doc, feature, notes, left, &scene));
        }
        scene.stats = stats;
        scene
    }

    fn stopped(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn build_bodies(&mut self, doc: &Document, state: &State, scene: &mut Scene) {
        let mut n = 0;
        for (id, b) in &state.bodies {
            if self.stopped() {
                return;
            }
            n += 1;
            let name = doc
                .body_names
                .get(id)
                .cloned()
                .unwrap_or_else(|| format!("Body{n}"));
            let visible = !doc.hidden_bodies.contains(id);
            let mesh = if self.tessellate {
                match self.mesh_cache.get(&b.h) {
                    Some(m) => m.clone(),
                    None => {
                        let m = Arc::new(
                            self.kernel
                                .tessellate(b.h, self.quality)
                                .unwrap_or_default(),
                        );
                        self.mesh_cache.insert(b.h, m.clone());
                        m
                    }
                }
            } else {
                Arc::new(BodyMesh::default())
            };
            let mass = match self.mass_cache.get(&b.h) {
                Some(m) => m.clone(),
                None => {
                    let m = self.kernel.mass(b.h).ok();
                    self.mass_cache.insert(b.h, m.clone());
                    m
                }
            };
            let problems = match self.problems_cache.get(&b.h) {
                Some(p) => p.clone(),
                None => {
                    let p = self
                        .kernel
                        .check(b.h)
                        .unwrap_or_else(|e| vec![e.to_string()]);
                    self.problems_cache.insert(b.h, p.clone());
                    p
                }
            };
            let face_names = mesh
                .faces
                .iter()
                .map(|f| b.names.face(*f).cloned().unwrap_or_default())
                .collect();
            let edge_names = mesh
                .edges
                .iter()
                .map(|(e, _)| b.names.edge(*e).cloned().unwrap_or_default())
                .collect();
            scene.bodies.push(SceneBody {
                id: *id,
                name,
                visible,
                kind: if self.kernel.is_sheet(b.h) {
                    SceneBodyKind::Sheet { h: b.h, area: mass.as_ref().map(|m| m.area).unwrap_or(0.0), about: mass.as_ref().is_some_and(|m| m.about) }
                } else {
                    SceneBodyKind::Solid { h: b.h, mass }
                },
                mesh,
                face_names,
                edge_names,
                problems,
            });
        }
        for (id, b) in &state.around {
            let mesh = match self.mesh_cache.get(&b.h) {
                Some(m) => m.clone(),
                None => {
                    let m = Arc::new(self.kernel.tessellate(b.h, self.quality).unwrap_or_default());
                    self.mesh_cache.insert(b.h, m.clone());
                    m
                }
            };
            let called = doc.feature(id.0).map_or_else(String::new, |f| if let FeatureKind::Around { called, .. } = &f.kind { called.clone() } else { f.name.clone() });
            scene.around.push(SceneBody {
                id: *id,
                name: called,
                visible: true,
                kind: if self.kernel.is_sheet(b.h) { SceneBodyKind::Sheet { h: b.h, area: 0.0, about: false } } else { SceneBodyKind::Solid { h: b.h, mass: None } },
                face_names: mesh.faces.iter().map(|f| b.names.face(*f).cloned().unwrap_or_default()).collect(),
                edge_names: mesh.edges.iter().map(|(e, _)| b.names.edge(*e).cloned().unwrap_or_default()).collect(),
                mesh,
                problems: vec![],
            });
        }
        for (id, m) in &state.meshes {
            n += 1;
            let name = doc
                .body_names
                .get(id)
                .cloned()
                .unwrap_or_else(|| format!("Mesh{n}"));
            let mut bm = BodyMesh {
                positions: m.positions.clone(),
                indices: m.indices.clone(),
                ..Default::default()
            };
            bm.normals = vertex_normals(&bm.positions, &bm.indices);
            // each face group is a face of its own, named by its number
            let mut face_names = vec!["mesh".to_string()];
            if m.groups.is_empty() {
                bm.tri_face = vec![0; bm.indices.len() / 3];
            } else {
                let ids: std::collections::BTreeSet<u32> = m.groups.iter().copied().collect();
                let at: HashMap<u32, u32> = ids.iter().enumerate().map(|(i, g)| (*g, i as u32)).collect();
                bm.tri_face = m.groups.iter().map(|g| at[g]).collect();
                face_names = ids.iter().map(|g| format!("g{g}")).collect();
            }
            bm.faces = (0..face_names.len() as u32).collect();
            scene.bodies.push(SceneBody {
                id: *id,
                name,
                visible: !doc.hidden_bodies.contains(id),
                kind: SceneBodyKind::Mesh,
                mesh: Arc::new(bm),
                face_names,
                edge_names: vec![],
                problems: vec![],
            });
        }
    }

    // ---- evaluation helpers ---------------------------------------------------------------

    /// A turn about an axis through the origin, then a move.
    fn placing(ev: &Evaluated, p: &Placed) -> Result<DMat4, String> {
        let d = DVec3::new(Self::len(ev, &p.translate[0])?, Self::len(ev, &p.translate[1])?, Self::len(ev, &p.translate[2])?);
        let ax = match p.axis {
            OriginAxis::X => DVec3::X,
            OriginAxis::Y => DVec3::Y,
            OriginAxis::Z => DVec3::Z,
        };
        Ok(DMat4::from_translation(d) * DMat4::from_axis_angle(ax, Self::ang(ev, &p.angle)?))
    }

    fn len(ev: &Evaluated, t: &str) -> FResult<f64> {
        ev.eval_field(t, Dim::LENGTH)
            .map_err(|e| format!("'{t}': {e}"))
    }
    fn ang(ev: &Evaluated, t: &str) -> FResult<f64> {
        ev.eval_field(t, Dim::ANGLE)
            .map_err(|e| format!("'{t}': {e}"))
    }
    /// A joint origin as a frame: origin, x, and z = x × y along the attachment's normal.
    fn joint_frame(&mut self, o: &JointOrigin, moving: bool, st: &State, ev: &Evaluated, status: &mut FeatureStatus) -> FResult<Frame3> {
        match o {
            JointOrigin::Point(p) => Ok(Frame3 { origin: Self::point3(ev, p)?, x: DVec3::X, y: DVec3::Y }),
            JointOrigin::On(on) => {
                let (p, d) = self.align_on(on, ev, st, status)?;
                let up = Frame3 { origin: p, x: DVec3::X, y: if moving { -DVec3::Y } else { DVec3::Y } };
                Ok(d.map_or(up, |d| Frame3 { origin: p, ..face_frame(p, d) }))
            }
            JointOrigin::Origin(id) => {
                let f = *st.plane_copies.get(&(*id, 1)).ok_or("the component's origin is not available")?;
                Ok(Frame3 { y: if moving { -f.y } else { f.y }, ..f })
            }
            JointOrigin::Face(f) => {
                let h = self.seen_face(st, f, status)?;
                let fi = self.kernel.face_info(h).map_err(ke)?;
                if fi.kind != construct_geom::SurfaceKind::Plane {
                    return Err("a joint attaches to a planar face or a circular edge".into());
                }
                let fr = face_frame(fi.centroid, fi.normal);
                Ok(Frame3 { origin: fi.centroid, ..fr })
            }
            JointOrigin::Circle(e) => {
                let h = self.seen_edge(st, e, status)?;
                let info = self.kernel.edge_info(h).map_err(ke)?;
                let (c, mut axis, _) = info.circle.ok_or("a joint attaches to a planar face or a circular edge")?;
                // point the axis out of the material: along the normal of the planar face it bounds
                let bh = st.seen(e.body)?.h;
                for fh in self.kernel.edge_faces(bh, h).map_err(ke)? {
                    let fi = self.kernel.face_info(fh).map_err(ke)?;
                    if fi.kind == construct_geom::SurfaceKind::Plane && fi.normal.cross(axis).length() < 1e-6 {
                        axis = fi.normal.normalize();
                        break;
                    }
                }
                let fr = face_frame(c, axis);
                Ok(Frame3 { origin: c, ..fr })
            }
        }
    }

    /// Makes the copy `to` of a body as that body is now.
    fn place(&mut self, st: &mut State, to: BodyId, of: BodyId, at: DMat4) -> FResult<()> {
        let made = st.stands.get(&of).copied().unwrap_or(DMat4::IDENTITY);
        let m = at * made.inverse();
        st.copies.insert(to, (of, at));
        if let Some(mesh) = st.meshes.get(&of) {
            let mesh = Arc::new(mesh.transformed(&m));
            st.bodies.remove(&to);
            st.meshes.insert(to, mesh);
            return Ok(());
        }
        let b = st.bodies.get(&of).ok_or_else(|| format!("body {of} is not available"))?.clone();
        st.meshes.remove(&to);
        let out = self.kernel.transform(b.h, &m).map_err(ke)?;
        let mut pre = Names::default();
        for (h, n) in &b.names.faces {
            pre.faces.insert(*h, crate::component::copied(to) + n);
        }
        let names = self.name(to.0, &out, vec![&pre])?;
        st.bodies.insert(to, BodyState { h: out.body, names });
        Ok(())
    }

    /// Gives copies the bodies their original was given after they were placed, each beside
    /// the rest of its copy as the new one is beside the rest of the original.
    fn place_late(&mut self, doc: &Document, done: &[std::borrow::Cow<Feature>], st: &mut State, status: &mut FeatureStatus) {
        let laid = doc.laid_out();
        for f in done.iter().filter(|f| !f.suppressed) {
            let Some((list, (bodies, ks))) = doc.late.get(&f.id).zip(Document::places(f, &laid)) else { continue };
            for l in list.iter().filter(|l| done.iter().any(|d| d.id == l.after)) {
                for k in &ks {
                    let to = crate::component::late_id(f.id, l.slot, *k);
                    if st.late.contains(&to) || !st.has(l.body) {
                        continue;
                    }
                    let beside = bodies.iter().enumerate().map(|(i, b)| (crate::component::nth(f.id, bodies.len(), *k, i), *b)).filter(|(c, b)| st.has(*c) && st.has(*b));
                    let with: Vec<_> = beside.collect();
                    let Some((c, b)) = with.iter().find(|(c, _)| st.copies.contains_key(c)) else {
                        if !with.is_empty() && done.last().is_some_and(|d| d.id == l.after) {
                            status.warnings.push(format!("body {} was not added to the copy made by {}, which no longer follows its original", l.body, f.name));
                        }
                        continue;
                    };
                    let (of, at) = st.root(l.body);
                    let at = st.root(*c).1 * st.root(*b).1.inverse() * at;
                    match self.place(st, to, of, at) {
                        Ok(()) => drop(st.late.insert(to)),
                        Err(e) => status.warnings.push(format!("body {} could not be added to the copy made by {}: {e}", l.body, f.name)),
                    }
                }
            }
        }
    }

    /// After a feature: copies of a body it changed are made again, and a copy it changed
    /// itself is a body of its own from here on.
    fn follow(&mut self, doc: &Document, was: &State, st: &mut State, status: &mut FeatureStatus) -> FResult<()> {
        if st.copies.is_empty() {
            return Ok(());
        }
        let changed = |st: &State, b: &BodyId| st.now(*b) != was.now(*b) && !st.shifted.contains(b);
        for (id, (of, at)) in st.copies.clone() {
            if !st.has(id) || !st.has(of) {
                st.copies.remove(&id);
            } else if was.copies.contains_key(&id) && changed(st, &id) {
                st.copies.remove(&id);
                let name = |b: &BodyId| doc.body_names.get(b).cloned().unwrap_or_else(|| format!("body {b}"));
                status.warnings.push(format!("{} (copy {id}) is changed by itself here, so it no longer follows {}; change the original to change every copy", name(&id), name(&of)));
            } else if changed(st, &of) {
                self.place(st, id, of, at)?;
            }
        }
        Ok(())
    }

    /// Refuses to move what a component holds in place.
    fn may_move(doc: &Document, bodies: &[BodyId]) -> FResult<()> {
        match bodies.iter().find_map(|b| doc.held_by(*b)) {
            Some(c) => Err(format!("{} is grounded, so it stays where it is; unground it, or move the other part", c.name)),
            None => Ok(()),
        }
    }

    /// Moves `body` and the rest of its component rigidly by `m`.
    fn move_group(&mut self, st: &mut State, fid: FeatureId, doc: &Document, body: BodyId, m: &DMat4) -> FResult<()> {
        if !st.has(body) {
            return Err(format!("body {body} is not available"));
        }
        Self::may_move(doc, &[body])?;
        for id in doc.rigid_group(body) {
            if let Some(mesh) = st.meshes.get_mut(&id) {
                *mesh = Arc::new(mesh.transformed(m));
                st.shift(id, m);
                continue;
            }
            // a component may list bodies made later in the timeline: move those present
            let Some(b) = st.bodies.get(&id).cloned() else { continue };
            let out = self.kernel.transform(b.h, m).map_err(ke)?;
            let names = self.name(fid, &out, vec![&b.names])?;
            st.bodies.insert(id, BodyState { h: out.body, names });
            st.shift(id, m);
        }
        Ok(())
    }

    /// The joints that have placed a body, where they are now; and whether each still holds: a whole assembly can have been moved
    /// since, but not one part of it alone.
    fn links_now(st: &State) -> Vec<(crate::mechanism::Link, bool)> {
        // (a joint whose part is used up places nothing any more)
        st.links.iter().filter(|l| st.has(l.0.bodies[0])).map(|(l, stood)| {
            let by = |b: BodyId, was: DMat4| st.root(b).1 * was.inverse();
            let with = l.on.map_or(DMat4::IDENTITY, |b| by(b, stood[1]));
            let holds = by(l.bodies[0], stood[0]).abs_diff_eq(with, 1e-6);
            (crate::mechanism::Link { there: with * l.there, ..l.clone() }, holds)
        }).collect()
    }

    fn closing(&mut self, st: &State, doc: &Document, (a, b, kind): (&JointOrigin, &JointOrigin, JointKind), ev: &Evaluated, status: &mut FeatureStatus) -> FResult<crate::mechanism::Closing> {
        let on = [a, b].map(|o| o.body().or_else(|| match o {
            JointOrigin::Origin(id) => doc.components.iter().find(|c| c.origin == Some(*id)).and_then(|c| crate::component::with_parts(&doc.components, &c.name).into_iter().flat_map(|c| &c.bodies).find(|b| st.has(**b)).copied()),
            _ => None,
        }));
        let at = [self.joint_frame(a, false, st, ev, status)?, self.joint_frame(b, false, st, ev, status)?].map(|f| {
            let (z, x) = (f.z().normalize(), f.x.normalize());
            DMat4::from_cols(x.extend(0.0), z.cross(x).extend(0.0), z.extend(0.0), f.origin.extend(1.0))
        });
        Ok(crate::mechanism::Closing { on, at, kind })
    }

    /// The mechanism as the design has it at the end. Nothing where a place that closes a chain is no longer to be found.
    fn mechanism_now(&mut self, st: &State, doc: &Document, ev: &Evaluated) -> (Vec<crate::mechanism::Link>, Vec<crate::mechanism::Closing>) {
        if st.links.is_empty() {
            return Default::default();
        }
        let loops: Vec<_> = doc.active().iter().filter(|f| !f.suppressed).filter_map(|f| if let FeatureKind::CloseLoop { a, b, kind } = &f.kind { Some((a, b, *kind)) } else { None }).collect();
        let closings: FResult<Vec<_>> = loops.into_iter().map(|l| self.closing(st, doc, l, ev, &mut FeatureStatus::default())).collect();
        let Ok(closings) = closings else { return Default::default() };
        (Self::links_now(st).into_iter().filter(|l| l.1).map(|l| l.0).collect(), closings)
    }

    /// Closes a chain of joints, together with those that were closed before.
    fn close_loop(&mut self, st: &mut State, fid: FeatureId, doc: &Document, (a, b, kind): (&JointOrigin, &JointOrigin, JointKind), ev: &Evaluated, status: &mut FeatureStatus) -> FResult<()> {
        use crate::mechanism::{closes, solve};
        if !closes(kind) {
            return Err(format!("a chain is closed by a pin, a ball, a slot or a plane; a {} joint can be one of the joints in it", kind.label().to_lowercase()));
        }
        let name = |id: FeatureId| doc.feature(id).map_or_else(|| format!("joint {}", id.0), |f| f.name.clone());
        // the joints as they stand: a whole assembly can have been moved since, but not one part of it alone
        let mut links = vec![];
        for (l, holds) in Self::links_now(st) {
            if !holds {
                return Err(format!("what {} placed, or what that is on, was moved after it. Put the joints of a chain one after the other from the part that stays, and this step after them", name(l.joint)));
            }
            links.push(l);
        }
        let mut closings = vec![];
        let before = doc.active().iter().take_while(|f| f.id != fid).filter(|f| !f.suppressed).filter_map(|f| if let FeatureKind::CloseLoop { a, b, kind } = &f.kind { Some((a, b, *kind)) } else { None });
        for (a, b, kind) in before.chain([(a, b, kind)]).collect::<Vec<_>>() {
            let closing = self.closing(st, doc, (a, b, kind), ev, status)?;
            let on = closing.on;
            if on[0] == on[1] || on[0].is_some_and(|x| on[1].is_some_and(|y| doc.rigid_group(x).contains(&y))) {
                return Err("both places are on the same part: pick the two ends that are to meet".into());
            }
            closings.push(closing);
        }
        let found = solve(&links, &closings)?;
        if found.way < 1.0 {
            let held: Vec<String> = links.iter().zip(&found.links).filter_map(|(l, (v, _))| {
                let mut at = vec![];
                if !l.free[0] && (v.angle - l.at.angle).abs() > 1e-9 {
                    at.push(format!("{:.2}° instead of {:.2}°", v.angle.to_degrees(), l.at.angle.to_degrees()));
                }
                if !l.free[1] && (v.offset - l.at.offset).abs() > 1e-9 {
                    at.push(format!("{:.3} mm instead of {:.3} mm", v.offset, l.at.offset));
                }
                (!at.is_empty()).then(|| format!("{} at {}", name(l.joint), at.join(" and ")))
            }).collect();
            status.warnings.push(format!("the mechanism cannot go on, it locks or a joint is at its limit: it stops with {}", held.join(", ")));
        }
        if found.loose > 0 {
            status.notes.push(format!("{} movement{} of the chain {} held by nothing: it can still move there", found.loose, if found.loose == 1 { "" } else { "s" }, if found.loose == 1 { "is" } else { "are" }));
        }
        for (l, (_, m)) in links.iter().zip(&found.links).filter(|x| !x.1.1.abs_diff_eq(DMat4::IDENTITY, 1e-12)) {
            self.move_group(st, fid, doc, l.bodies[0], m)?;
        }
        let gone: Vec<DMat4> = links.iter().enumerate().map(|(i, l)| {
            // how far what it is on went
            l.on.and_then(|b| links[..i].iter().rposition(|x| x.bodies.contains(&b))).map_or(DMat4::IDENTITY, |i| found.links[i].1)
        }).collect();
        st.links = vec![];
        for (((mut l, (v, m)), with), rest) in links.into_iter().zip(found.links).zip(gone).zip(found.rest) {
            if let Some(j) = st.joints.get_mut(&l.joint) {
                *j = (with.transform_point3(j.0), with.transform_vector3(j.1));
            }
            let gone = st.moved.get(&l.joint).copied().unwrap_or_default();
            st.moved.insert(l.joint, [gone[0] + v.angle - l.at.angle, gone[1] + v.offset - l.at.offset]);
            // (what was apart is together now)
            (l.there, l.at, l.rest, l.apart, l.before) = (with * l.there, v, rest, false, l.before * m.inverse());
            let stood = [st.root(l.bodies[0]).1, l.on.map_or(DMat4::IDENTITY, |b| st.root(b).1)];
            st.links.push((l, stood));
        }
        Ok(())
    }

    /// How far along a motion (`pose` at 0 to 1) the bodies `group` get before they run into
    /// another solid, and which one; None when nothing is in the way. Bodies that touch or
    /// overlap at the start only count once they overlap by more than they did there. `turn`
    /// (radians, about an axis through `centre`) and `slide` (mm) are the motion's size.
    fn first_contact(&mut self, st: &State, group: &[BodyId], pose: &dyn Fn(f64) -> DMat4, centre: DVec3, turn: f64, slide: f64) -> FResult<Option<(f64, BodyId)>> {
        let solids = |k: &Self, inside: bool| -> Vec<(BodyId, BodyH)> { st.bodies.iter().filter(|(id, b)| group.contains(id) == inside && !k.kernel.is_sheet(b.h)).map(|(id, b)| (*id, b.h)).collect() };
        let (ours, others) = (solids(self, true), solids(self, false));
        if ours.is_empty() || others.is_empty() || turn + slide <= 0.0 {
            return Ok(None);
        }
        // a plate's 2V/A is its thickness, so steps of half the two thinnest parts together
        // cannot carry one through the other
        let mut thin = [f64::INFINITY; 2];
        for (k, list) in [&ours, &others].into_iter().enumerate() {
            for (_, h) in list {
                let m = self.kernel.mass(*h).map_err(ke)?;
                thin[k] = thin[k].min(2.0 * m.volume / m.area);
            }
        }
        let start = pose(0.0);
        let mut reach = 0f64;
        for (_, h) in &ours {
            let (lo, hi) = self.kernel.bounds(*h).map_err(ke)?;
            for c in 0..8 {
                let p = DVec3::new(if c & 1 == 0 { lo.x } else { hi.x }, if c & 2 == 0 { lo.y } else { hi.y }, if c & 4 == 0 { lo.z } else { hi.z });
                reach = reach.max((start.transform_point3(p) - centre).length());
            }
        }
        let travel = turn * (reach + slide) + slide;
        let steps = (travel / ((thin[0] + thin[1]) / 2.0)).ceil().max(8.0);
        if steps > 2000.0 {
            return Err("the parts are too thin for so long a motion: shorten it, or turn off stopping at contact".into());
        }
        // the volume shared with each other body at `t`
        let shared = |k: &mut Self, t: f64| -> FResult<Vec<f64>> {
            let m = pose(t);
            let mut out = vec![0.0; others.len()];
            for (_, h) in &ours {
                let moved = k.kernel.transform(*h, &m).map_err(ke)?.body;
                let a = k.kernel.bounds(moved).map_err(ke)?;
                for (i, (_, o)) in others.iter().enumerate() {
                    let b = k.kernel.bounds(*o).map_err(ke)?;
                    if (a.0 - b.1).max(b.0 - a.1).max_element() > 1e-9 {
                        continue;
                    }
                    out[i] += k.overlap(moved, *o).map_err(|e| format!("whether the parts touch could not be worked out: {e}"))?;
                }
            }
            Ok(out)
        };
        let before = shared(self, 0.0)?;
        let hit = |now: &[f64]| (0..now.len()).filter(|i| now[*i] > before[*i] * (1.0 + 1e-6) + 1e-9).max_by(|i, j| (now[*i] - before[*i]).total_cmp(&(now[*j] - before[*j])));
        let mut free = 0.0;
        for s in 1..=steps as usize {
            let t = s as f64 / steps;
            if let Some(mut which) = hit(&shared(self, t)?) {
                // close in on the contact to a ten-thousandth of a millimetre
                let mut stop = t;
                while (stop - free) * travel > 1e-4 {
                    let mid = (free + stop) / 2.0;
                    match hit(&shared(self, mid)?) {
                        Some(w) => (stop, which) = (mid, w),
                        None => free = mid,
                    }
                }
                return Ok(Some((free, others[which].0)));
            }
            free = t;
        }
        Ok(None)
    }

    /// `fr` moved by `origin` along its own axes.
    fn placed(ev: &Evaluated, fr: &Frame3, origin: &[String; 3]) -> FResult<Frame3> {
        let o = [
            Self::len(ev, &origin[0])?,
            Self::len(ev, &origin[1])?,
            Self::len(ev, &origin[2])?,
        ];
        Ok(Frame3 {
            origin: fr.origin + fr.x * o[0] + fr.y * o[1] + fr.z() * o[2],
            ..*fr
        })
    }

    fn sized(ev: &Evaluated, kind: &PrimitiveKind) -> FResult<Primitive> {
        let pos = |v: f64, what: &str| {
            if v > 0.0 {
                Ok(v)
            } else {
                Err(format!("{what} must be positive"))
            }
        };
        Ok(match kind {
            PrimitiveKind::Box { x, y, z } => Primitive::Box {
                dx: pos(Self::len(ev, x)?, "length")?,
                dy: pos(Self::len(ev, y)?, "width")?,
                dz: pos(Self::len(ev, z)?, "height")?,
            },
            PrimitiveKind::Cylinder { radius, height } => Primitive::Cylinder {
                r: pos(Self::len(ev, radius)?, "radius")?,
                h: pos(Self::len(ev, height)?, "height")?,
            },
            PrimitiveKind::Sphere { radius } => Primitive::Sphere {
                r: pos(Self::len(ev, radius)?, "radius")?,
            },
            PrimitiveKind::Cone { r1, r2, height } => Primitive::Cone {
                r1: Self::len(ev, r1)?,
                r2: Self::len(ev, r2)?,
                h: pos(Self::len(ev, height)?, "height")?,
            },
            PrimitiveKind::Torus { major, minor } => {
                let (major, minor) = (pos(Self::len(ev, major)?, "major radius")?, pos(Self::len(ev, minor)?, "minor radius")?);
                if minor > major {
                    return Err("the minor radius cannot be larger than the major radius: the ring would run through itself".into());
                }
                Primitive::Torus { major, minor }
            }
        })
    }

    /// The point and unit direction Align takes from a face or edge.
    /// The one point something stands for: a corner, the middle or an end of an edge, or the
    /// centre of a circular edge, a flat face, a ball or a ring.
    fn spot(&mut self, on: &AlignOn, ev: &Evaluated, st: &State, status: &mut FeatureStatus) -> FResult<DVec3> {
        if on.name().is_empty() {
            return Err("click a corner, an edge, a face or a point of a sketch, or type a point".into());
        }
        match on {
            AlignOn::Face(f) => {
                let h = self.seen_face(st, f, status)?;
                let i = self.kernel.face_info(h).map_err(ke)?;
                match (i.kind, i.axis) {
                    (SurfaceKind::Plane, _) => Ok(i.centroid),
                    (SurfaceKind::Sphere | SurfaceKind::Torus, Some((o, ..))) => Ok(o),
                    _ => Err("that face has no one centre: pick a flat face, a ball or a ring".into()),
                }
            }
            AlignOn::Edge { .. } => Ok(self.align_on(on, ev, st, status)?.0),
            AlignOn::Plane { plane: PlaneRef::Copy(d, n) } if st.brought.contains_key(d) => Ok(*st.brought[d].points.get(n).ok_or("the point is not in the derived design any more")?),
            _ if on.is_point() => Ok(self.align_on(on, ev, st, status)?.0),
            _ => Err("that is not a point".into()),
        }
    }

    /// The point this far (0 to 1) along a sketch path, and the way it runs there.
    fn on_path(&mut self, ev: &Evaluated, st: &State, path: &PathRef, at: &str, status: &mut FeatureStatus) -> FResult<(Frame3, DVec3, DVec3)> {
        use construct_sketch::profile::{chain_length, chain_point};
        let t = Self::num(ev, at)?;
        if !(0.0..=1.0).contains(&t) {
            return Err("the position along the path is a fraction from 0 (start) to 1 (end)".into());
        }
        let (frame, chain) = self.chain_of(st, path, status)?;
        let (p, tan) = chain_point(&chain, t * chain_length(&chain)).ok_or("the path is empty")?;
        Ok((frame, frame.to_world(DVec2::new(p[0], p[1])), (frame.x * tan[0] + frame.y * tan[1]).normalize()))
    }

    fn align_on(&mut self, on: &AlignOn, ev: &Evaluated, st: &State, status: &mut FeatureStatus) -> FResult<(DVec3, Option<DVec3>)> {
        match on {
            AlignOn::Face(f) => {
                let h = self.seen_face(st, f, status)?;
                let fi = self.kernel.face_info(h).map_err(ke)?;
                match (fi.kind, fi.axis) {
                    (SurfaceKind::Plane, _) => Ok((fi.centroid, Some(fi.normal.normalize()))),
                    (SurfaceKind::Cylinder | SurfaceKind::Cone, Some((o, d, _))) => {
                        let d = d.normalize();
                        Ok((o + d * (fi.centroid - o).dot(d), Some(d)))
                    }
                    (SurfaceKind::Sphere, Some((o, ..))) => Ok((o, None)),
                    (SurfaceKind::Torus, Some((o, d, _))) => Ok((o, Some(d.normalize()))),
                    _ => Err("a free-form face has no centre or axis: pick a flat or round face, or a straight or circular edge".into()),
                }
            }
            AlignOn::Edge { edge, at } => {
                let h = self.seen_edge(st, edge, status)?;
                let i = self.kernel.edge_info(h).map_err(ke)?;
                if i.circle.is_some() {
                    let f = self.joint_frame(&JointOrigin::Circle(edge.clone()), false, st, &Evaluated::default(), status)?;
                    return Ok((f.origin, Some(f.z().normalize())));
                }
                if i.kind != construct_geom::CurveKind::Line {
                    return Err("a free-form edge has no centre or direction: pick a flat or round face, or a straight or circular edge".into());
                }
                let p = match at {
                    EdgeSpot::Middle => (i.start + i.end) / 2.0,
                    EdgeSpot::Start => i.start,
                    EdgeSpot::End => i.end,
                };
                Ok((p, Some((i.end - i.start).normalize())))
            }
            AlignOn::Plane { plane } => {
                let f = self.plane_frame(plane, st, status)?;
                Ok((f.origin, Some(f.z().normalize())))
            }
            AlignOn::Axis { axis } => {
                let (p, d) = self.axis(axis, st, status)?;
                Ok((p, Some(d.normalize())))
            }
            AlignOn::Corner { corner, end } => {
                let h = self.seen_edge(st, corner, status)?;
                let i = self.kernel.edge_info(h).map_err(ke)?;
                Ok((if *end { i.end } else { i.start }, None))
            }
            AlignOn::Sketch { sketch, point } => {
                let s = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?;
                let Some(n) = point else { return Ok((s.frame.origin, Some(s.frame.z().normalize()))) };
                let p = s.sketch.pos(*n).ok_or_else(|| format!("sketch point {n} no longer exists"))?;
                Ok((s.frame.to_world(DVec2::new(p[0], p[1])), None))
            }
            AlignOn::Spot { spot } => Ok((*st.points.get(spot).ok_or_else(|| format!("construction point {spot} is not available"))?, None)),
            AlignOn::Place { place: [x, y, z] } => Ok((DVec3::new(Self::len(ev, x)?, Self::len(ev, y)?, Self::len(ev, z)?), None)),
        }
    }

    /// The frame of the face holes are drilled into, and where on it they go.
    fn hole_places(&mut self, st: &State, ev: &Evaluated, p: &crate::HolePlace, status: &mut FeatureStatus) -> FResult<(Frame3, Vec<DVec3>)> {
        use crate::HoleAt;
        let frame = self.plane_frame(&PlaneRef::Face(p.face.clone()), st, status)?;
        let n = frame.z().normalize();
        let on = |q: DVec3| q - n * (q - frame.origin).dot(n);
        let at = match &p.at {
            HoleAt::Over(v) => {
                if v.is_empty() {
                    return Err("pick the points the holes go over".into());
                }
                let mut at: Vec<DVec3> = Vec::new();
                for o in v {
                    let q = on(self.spot(o, ev, st, status)?);
                    // two points over the same place are one hole
                    if at.iter().all(|a| a.distance(q) > 1e-6) {
                        at.push(q);
                    }
                }
                at
            }
            HoleAt::FromEdges(v) => {
                let [a, b] = v.as_slice() else { return Err("pick two straight edges to measure from".into()) };
                let face = self.face(st, &p.face, status)?;
                let h = st.bodies.get(&p.face.body).ok_or_else(|| format!("body {} is not available", p.face.body))?.h;
                let mesh = self.kernel.tessellate(h, Default::default()).map_err(ke)?;
                let on_mesh = mesh.faces.iter().position(|x| *x == face).ok_or_else(|| format!("face {} has no surface to measure on", p.face.name))? as u32;
                // what is so far from an edge: all q with q.w = c
                let mut line = |e: &crate::FromEdge| -> FResult<(DVec3, f64)> {
                    let i = self.kernel.edge_info(self.edge(st, &e.edge, status)?).map_err(ke)?;
                    let u = (i.end - i.start).normalize_or_zero();
                    if i.kind != construct_geom::CurveKind::Line || u == DVec3::ZERO || u.dot(n).abs() > 1e-6 {
                        return Err(format!("edge {} is not a straight edge along the face", e.edge.name));
                    }
                    let w = n.cross(u);
                    let w = if into_face(&mesh, on_mesh, i.start, i.end, w) { w } else { -w };
                    Ok((w, i.start.dot(w) + Self::len(ev, &e.distance)?))
                };
                let ((wa, ca), (wb, cb)) = (line(a)?, line(b)?);
                let turn = wa.cross(wb).dot(n);
                if turn.abs() < 1e-6 {
                    return Err("the two edges run the same way: pick two that would meet".into());
                }
                // both within the face's plane
                vec![(wb.cross(n) * ca + n.cross(wa) * cb) / turn + n * frame.origin.dot(n)]
            }
        };
        Ok((frame, at))
    }

    /// The plane or axis an assembly constraint item stands for.
    fn geo(&mut self, g: &GeoRef, st: &State, status: &mut FeatureStatus) -> FResult<crate::asm::Geo> {
        use crate::asm::Geo;
        use construct_geom::{CurveKind, SurfaceKind};
        match g {
            GeoRef::Face(f) => {
                let h = self.seen_face(st, f, status)?;
                let fi = self.kernel.face_info(h).map_err(ke)?;
                match (fi.kind, fi.axis) {
                    (SurfaceKind::Plane, _) => Ok(Geo::Plane { p: fi.centroid, n: fi.normal.normalize() }),
                    (_, Some((o, d, _))) => Ok(Geo::Axis { p: o, d: d.normalize() }),
                    _ => Err(format!("face {} is neither flat nor round", f.name)),
                }
            }
            GeoRef::Edge(e) => {
                let h = self.seen_edge(st, e, status)?;
                let info = self.kernel.edge_info(h).map_err(ke)?;
                if let Some((c, axis, _)) = info.circle {
                    Ok(Geo::Axis { p: c, d: axis.normalize() })
                } else if info.kind == CurveKind::Line {
                    Ok(Geo::Axis { p: info.start, d: (info.end - info.start).normalize() })
                } else {
                    Err(format!("edge {} is neither straight nor circular", e.name))
                }
            }
            GeoRef::Plane(p) => {
                let fr = self.plane_frame(p, st, status)?.normalized();
                Ok(Geo::Plane { p: fr.origin, n: fr.z().normalize() })
            }
            GeoRef::Axis(a) => {
                let (o, d) = self.axis(a, st, status)?;
                Ok(Geo::Axis { p: o, d: d.normalize() })
            }
        }
    }

    fn point3(ev: &Evaluated, p: &[String; 3]) -> FResult<DVec3> {
        Ok(DVec3::new(Self::len(ev, &p[0])?, Self::len(ev, &p[1])?, Self::len(ev, &p[2])?))
    }

    fn num(ev: &Evaluated, t: &str) -> FResult<f64> {
        ev.eval_field(t, Dim::NONE).map_err(|e| format!("'{t}': {e}"))
    }

    /// The body without what lies on one side of a plane (above it for `side` > 0); none when
    /// nothing is left.
    fn without_side(&mut self, fid: FeatureId, b: &BodyState, fr: &Frame3, side: f64) -> FResult<Option<(OpOut, BodyState)>> {
        let (lo, hi) = self.kernel.bounds(b.h).map_err(ke)?;
        let mid = (lo + hi) / 2.0 - fr.origin;
        let size = 4.0 * ((hi - lo).length() + mid.length()) + 1.0;
        let centre = fr.origin + fr.x * mid.dot(fr.x) + fr.y * mid.dot(fr.y);
        let corner = Frame3 { origin: centre - fr.x * size / 2.0 - fr.y * size / 2.0 + fr.z() * if side > 0.0 { 0.0 } else { -size }, ..*fr };
        let bx = self.kernel.primitive(&Primitive::Box { dx: size, dy: size, dz: size }, &corner).map_err(ke)?;
        let bnames = self.name(fid, &bx, vec![])?;
        match self.boolean(b.h, bx.body, BoolOp::Subtract) {
            Ok(out) => {
                let names = self.name(fid, &out, vec![&b.names, &bnames])?;
                let h = out.body;
                Ok(Some((out, BodyState { h, names })))
            }
            Err(KernelError::Failed(m)) if m.contains("empty") => Ok(None),
            Err(e) => Err(ke(e)),
        }
    }

    /// Puts a flat face of a solid on a surface: the column between the two is added, or taken
    /// away, and the faces round it go on as they are.
    fn replace_face(&mut self, st: &mut State, fid: FeatureId, face: &FaceRef, with: &SplitTool, status: &mut FeatureStatus) -> FResult<()> {
        let h = self.face(st, face, status)?;
        let was = st.bodies[&face.body].clone();
        if self.kernel.is_sheet(was.h) {
            return Err("Replace Face works on solids".into());
        }
        let info = self.kernel.face_info(h).map_err(ke)?;
        if info.kind != SurfaceKind::Plane {
            return Err("Replace Face takes a flat face".into());
        }
        let n = info.normal.normalize();
        let onto = match with {
            SplitTool::Body(t) => {
                let t = st.bodies.get(t).ok_or_else(|| format!("body {t} is not available"))?.clone();
                if !self.kernel.is_sheet(t.h) {
                    return Err("pick a surface, or one face of the solid".into());
                }
                let f = self.kernel.faces(t.h).map_err(ke)?;
                Onto::Faces(t, f)
            }
            SplitTool::Face(f) => {
                let g = self.face(st, f, status)?;
                let i = self.kernel.face_info(g).map_err(ke)?;
                match i.kind {
                    SurfaceKind::Plane => Onto::Plane(face_frame(i.point, i.normal)),
                    _ => Onto::Faces(st.bodies[&f.body].clone(), vec![g]),
                }
            }
            SplitTool::Plane(p) => Onto::Plane(self.plane_frame(p, st, status)?.normalized()),
        };
        if let Onto::Plane(fr) = &onto
            && fr.z().dot(n).abs() < 1e-6
        {
            return Err("the two faces are square to each other".into());
        }
        let mut done = match self.replace_whole(fid, &was, h, n, &onto)? {
            Some(b) => b,
            None => self.replace_column(fid, &was, h, n, &onto)?,
        };
        // Either way the face was pulled past its new level and cut off there, and rounds beside it, which go along with it,
        // were cut off as well: by a millimetre, so that small ones were gone and of large ones a stump was left.
        if self.rounds_beside(was.h, h, n)? {
            let up = self.level_above(h, n, &onto)?;
            match up {
                Some(up) if self.rules >= crate::ROUNDS_STAY => done = self.moved_face(fid, &was, h, up)?.1,
                Some(_) => status.warnings.push("The round beside the face is cut off at its new level: older versions of Construct made it so, and this step keeps its shape. Delete the step and make it anew, and the round goes along with the face".into()),
                None if self.gap(h, n, &onto)?.1 > 1e-6 => status.warnings.push("The round beside the face is cut off where the face now lies: it cannot go along with a face that is slanted. Make the round after this step".into()),
                None => {}
            }
        }
        st.bodies.insert(face.body, done);
        Ok(())
    }

    /// Whether a face that is not flat goes on smoothly from an edge of a flat one, as a round does.
    fn rounds_beside(&self, body: BodyH, face: FaceH, n: DVec3) -> FResult<bool> {
        for (e, beside) in self.kernel.edge_face_map(body).map_err(ke)?.into_iter().filter(|(_, fs)| fs.contains(&face)) {
            let at = self.kernel.edge_info(e).map_err(ke)?.mid;
            for g in beside.into_iter().filter(|g| *g != face) {
                if self.kernel.face_info(g).map_err(ke)?.kind != SurfaceKind::Plane && self.kernel.normals_at(g, &[at]).map_err(ke)?.first().is_some_and(|m| m.dot(n) > 1.0 - 1e-6) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// How far above a flat face the plane is that it is put on, where the two are parallel.
    fn level_above(&self, face: FaceH, n: DVec3, onto: &Onto) -> FResult<Option<f64>> {
        let from = self.kernel.face_info(face).map_err(ke)?.point;
        let mut up = None;
        let planes: Vec<(DVec3, DVec3)> = match onto {
            Onto::Plane(fr) => vec![(fr.origin, fr.z())],
            Onto::Faces(_, fs) => {
                let infos = fs.iter().map(|f| self.kernel.face_info(*f).map_err(ke)).collect::<FResult<Vec<_>>>()?;
                if infos.iter().any(|i| i.kind != SurfaceKind::Plane) {
                    return Ok(None);
                }
                infos.iter().map(|i| (i.point, i.normal)).collect()
            }
        };
        for (p, z) in planes {
            let here = (p - from).dot(n);
            if z.normalize().cross(n).length() > 1e-9 || here < 1e-6 || up.is_some_and(|u: f64| (u - here).abs() > 1e-6) {
                return Ok(None);
            }
            up = Some(here);
        }
        Ok(up)
    }

    /// The least and most a surface stands above (along `n`) the corners and edge middles of a
    /// flat face; for one of limited extent, above the level of the face.
    fn gap(&mut self, face: FaceH, n: DVec3, onto: &Onto) -> FResult<(f64, f64)> {
        let mut at = Vec::new();
        match onto {
            Onto::Plane(fr) => {
                for e in self.kernel.face_edges(face).map_err(ke)? {
                    let i = self.kernel.edge_info(e).map_err(ke)?;
                    at.extend([i.start, i.end, i.mid].map(|p| (fr.origin - p).dot(fr.z()) / fr.z().dot(n)));
                }
            }
            Onto::Faces(t, _) => {
                let level = self.kernel.face_info(face).map_err(ke)?.point;
                at.extend(self.box_corners(t.h)?.map(|p| (p - level).dot(n)));
            }
        }
        Ok((at.iter().copied().fold(f64::MAX, f64::min), at.iter().copied().fold(f64::MIN, f64::max)))
    }

    fn box_corners(&self, h: BodyH) -> FResult<[DVec3; 8]> {
        let (lo, hi) = self.kernel.bounds(h).map_err(ke)?;
        Ok([0, 1, 2, 3, 4, 5, 6, 7].map(|i| DVec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z })))
    }

    /// A face moved along its normal, its neighbours with it, and what it is then.
    fn moved_face(&mut self, fid: FeatureId, b: &BodyState, h: FaceH, by: f64) -> FResult<(OpOut, BodyState, FaceH)> {
        let out = self.kernel.offset_faces(b.h, &[h], by).map_err(ke)?;
        let names = self.name(fid, &out, vec![&b.names])?;
        let h = out.lineage.faces.iter().find(|(_, ps)| ps.contains(&Parent::Face(h))).ok_or("the face was lost while it was being moved")?.0;
        let b = BodyState { h: out.body, names };
        Ok((out, b, h))
    }

    /// A body cut by the surface: its pieces.
    fn cut_onto(&mut self, fid: FeatureId, b: &BodyState, onto: &Onto) -> FResult<Vec<(OpOut, BodyState)>> {
        let mut pieces = Vec::new();
        match onto {
            Onto::Plane(fr) => {
                for side in [-1.0, 1.0] {
                    pieces.extend(self.without_side(fid, b, fr, side)?);
                }
            }
            Onto::Faces(tool, faces) => {
                for out in self.kernel.split_by_faces(b.h, faces).map_err(ke)? {
                    let names = self.name(fid, &out, vec![&b.names, &tool.names])?;
                    let h = out.body;
                    pieces.push((out, BodyState { h, names }));
                }
            }
        }
        Ok(pieces)
    }

    /// The face pulled out past the surface, its neighbours with it, and cut off there with all
    /// that is beyond: what is kept is the piece that no longer has the face. None where that
    /// would take away more than what stands on the face.
    fn replace_whole(&mut self, fid: FeatureId, was: &BodyState, face: FaceH, n: DVec3, onto: &Onto) -> FResult<Option<BodyState>> {
        let level = self.kernel.face_info(face).map_err(ke)?.point;
        if !matches!(self.without_side(fid, was, &face_frame(level, n), -1.0), Ok(None)) {
            return Ok(None);
        }
        let reach = match onto {
            Onto::Plane(fr) => self.box_corners(was.h)?.iter().map(|p| { let p = *p - n * (*p - level).dot(n); (fr.origin - p).dot(fr.z()) / fr.z().dot(n) }).fold(f64::MIN, f64::max),
            Onto::Faces(..) => self.gap(face, n, onto)?.1,
        };
        let mut near = BTreeSet::from([face]);
        for (_, fs) in self.kernel.edge_face_map(was.h).map_err(ke)?.into_iter().filter(|(_, fs)| fs.contains(&face)) {
            near.extend(fs);
        }
        let (mut b, mut h) = (was.clone(), face);
        let mut from: BTreeMap<FaceH, Vec<FaceH>> = self.kernel.faces(was.h).map_err(ke)?.into_iter().map(|f| (f, vec![f])).collect();
        if reach > -1e-6 {
            let Ok((out, grown, now)) = self.moved_face(fid, was, face, reach + 1.0) else { return Ok(None) };
            from = out.lineage.faces.iter().map(|(f, ps)| (*f, ps.iter().filter_map(|p| if let Parent::Face(p) = p { Some(*p) } else { None }).collect())).collect();
            (b, h) = (grown, now);
        }
        let (mut kept, mut off) = (Vec::new(), Vec::new());
        for (o, b) in self.cut_onto(fid, &b, onto)? {
            let gone = o.lineage.faces.iter().any(|(_, ps)| ps.contains(&Parent::Face(h)));
            if gone { off.push(o) } else { kept.push(b) }
        }
        let others = off.iter().flat_map(|o| &o.lineage.faces).flat_map(|(_, ps)| ps).any(|p| matches!(p, Parent::Face(f) if from.get(f).into_iter().flatten().any(|f| !near.contains(f))));
        Ok(if kept.len() == 1 && !others { kept.pop() } else { None })
    }

    /// The face put down below the surface, and the column from there up to it added.
    fn replace_column(&mut self, fid: FeatureId, was: &BodyState, face: FaceH, n: DVec3, onto: &Onto) -> FResult<BodyState> {
        let aside = || "the surface does not cut the face off whole: it must lie right across the face, and the sides must reach it".to_string();
        // moved until it is clear of the surface, which takes another go where the sides lean
        let clear = |k: &mut Self, up: bool| -> FResult<(BodyState, FaceH)> {
            let (mut b, mut h) = (was.clone(), face);
            for _ in 0..6 {
                let (lo, hi) = k.gap(h, n, onto)?;
                let by = if up { hi } else { lo };
                if if up { by < -1e-6 } else { by > -1e-9 } {
                    return Ok((b, h));
                }
                let more = if up { 1.0 } else { -1.0 };
                let (_, c, g) = match k.moved_face(fid, &b, h, by + more) {
                    Ok(m) => m,
                    // where there is little room
                    Err(_) => k.moved_face(fid, &b, h, by + more * 0.01).map_err(|_| aside())?,
                };
                (b, h) = (c, g);
            }
            Err(aside())
        };
        let (base, _) = clear(self, false)?;
        let (top, top_face) = clear(self, true)?;
        let column = self.boolean(top.h, base.h, BoolOp::Subtract).map_err(|_| aside())?;
        let names = self.name(fid, &column, vec![&top.names, &base.names])?;
        let lid: Vec<FaceH> = column.lineage.faces.iter().filter(|(_, ps)| ps.contains(&Parent::Face(top_face))).map(|f| f.0).collect();
        let column = BodyState { h: column.body, names };
        let pieces = self.cut_onto(fid, &column, onto)?;
        let mut under = pieces.into_iter().filter(|(o, _)| !o.lineage.faces.iter().any(|(_, ps)| lid.iter().any(|l| ps.contains(&Parent::Face(*l))))).map(|p| p.1);
        let (Some(add), None) = (under.next(), under.next()) else { return Err(aside()) };
        let both = self.boolean(base.h, add.h, BoolOp::Union).map_err(ke)?;
        let names = self.name(fid, &both, vec![&base.names, &add.names])?;
        let done = self.kernel.unify(both.body).map_err(ke)?;
        let names = self.name(fid, &done, vec![&names])?;
        let volume = |k: &Self, b| k.kernel.mass(b).map(|m| m.volume).map_err(ke);
        let want = volume(self, base.h)? + volume(self, add.h)?;
        if (volume(self, done.body)? - want).abs() > 1e-6 * want || self.kernel.solids(done.body).map_err(ke)?.len() != self.kernel.solids(was.h).map_err(ke)?.len() || self.kernel.check(done.body).is_ok_and(|p| !p.is_empty()) {
            return Err(aside());
        }
        Ok(BodyState { h: done.body, names })
    }

    /// Press-pull (`Some(distance)`) or delete faces (`None`), body by body.
    /// What moves faces of a body. Joined bodies keep a flat or round side in the pieces it was joined from, which
    /// look like one face: where moving some of them is refused, all of that side moves.
    fn or_whole_faces(&mut self, st: &State, body: BodyH, picked: &[FaceH], mut make: impl FnMut(&mut dyn KernelSession, &[FaceH]) -> KResult<OpOut>) -> FResult<OpOut> {
        let refused = match make(self.kernel.as_mut(), picked) {
            Ok(out) => return Ok(out),
            Err(e) => ke(e),
        };
        let all = self.whole_faces(body, picked)?;
        if all.len() == picked.len() {
            return Err(refused);
        }
        if st.divided {
            return Err(format!("{refused}. The face goes on without an edge into another piece: pick all its pieces"));
        }
        make(self.kernel.as_mut(), &all).map_err(|_| refused)
    }

    /// The faces, and all that go on from them on the same plane or round the same cylinder.
    fn whole_faces(&self, body: BodyH, picked: &[FaceH]) -> FResult<Vec<FaceH>> {
        let beside = self.kernel.edge_face_map(body).map_err(ke)?;
        let mut all = picked.to_vec();
        let mut at = 0;
        while at < all.len() {
            let here = all[at];
            let i = self.kernel.face_info(here).map_err(ke)?;
            for (_, faces) in beside.iter().filter(|(_, f)| f.contains(&here)) {
                for f in faces {
                    if all.contains(f) {
                        continue;
                    }
                    let j = self.kernel.face_info(*f).map_err(ke)?;
                    let same = i.kind == j.kind
                        && match (i.kind, i.axis, j.axis) {
                            (SurfaceKind::Plane, ..) => i.normal.dot(j.normal) > 1.0 - 1e-12 && (i.point - j.point).dot(i.normal).abs() < 1e-6,
                            (SurfaceKind::Cylinder, Some((c, a, r)), Some((d, b, s))) => (r - s).abs() < 1e-6 && a.cross(b).length() < 1e-9 && (c - d).cross(a).length() < 1e-6,
                            _ => false,
                        };
                    if same {
                        all.push(*f);
                    }
                }
            }
            at += 1;
        }
        Ok(all)
    }

    fn face_op(&mut self, st: &mut State, fid: FeatureId, faces: &[FaceRef], dist: Option<f64>, status: &mut FeatureStatus) -> FResult<()> {
        if faces.is_empty() {
            return Err("no faces selected".into());
        }
        let mut by_body: BTreeMap<BodyId, Vec<FaceH>> = BTreeMap::new();
        for r in faces {
            let h = self.face(st, r, status)?;
            by_body.entry(r.body).or_default().push(h);
        }
        for (bid, hs) in by_body {
            let b = st.bodies[&bid].clone();
            let out = match dist {
                Some(d) => self.or_whole_faces(st, b.h, &hs, |k, hs| k.offset_faces(b.h, hs, d))?,
                None => self.kernel.remove_faces(b.h, &hs).map_err(ke)?,
            };
            if dist.is_none() {
                self.still_sound(b.h, &out, OPEN)?;
            }
            let names = self.name(fid, &out, vec![&b.names])?;
            st.bodies.insert(bid, BodyState { h: out.body, names });
        }
        Ok(())
    }

    fn count(ev: &Evaluated, t: &str) -> FResult<usize> {
        let v = ev
            .eval_field(t, Dim::NONE)
            .map_err(|e| format!("'{t}': {e}"))?;
        let n = v.round();
        if !(1.0..=10000.0).contains(&n) || (v - n).abs() > 1e-9 {
            return Err(format!(
                "count must be a whole number from 1 to 10000, got {v}"
            ));
        }
        Ok(n as usize)
    }

    fn plane_frame(&self, p: &PlaneRef, st: &State, status: &mut FeatureStatus) -> FResult<Frame3> {
        Ok(match p {
            PlaneRef::Origin(OriginPlane::XY) => Frame3::WORLD,
            PlaneRef::Origin(OriginPlane::XZ) => Frame3 {
                origin: DVec3::ZERO,
                x: DVec3::X,
                y: DVec3::Z,
            },
            PlaneRef::Origin(OriginPlane::YZ) => Frame3 {
                origin: DVec3::ZERO,
                x: DVec3::Y,
                y: DVec3::Z,
            },
            PlaneRef::Fixed(f) => {
                let ok = (f.x.length() - 1.0).abs().max((f.y.length() - 1.0).abs()).max(f.x.dot(f.y).abs()) < 1e-6 && f.origin.is_finite();
                if !ok {
                    return Err("the fixed plane is damaged".into());
                }
                *f
            }
            PlaneRef::Construction(id) => *st
                .planes
                .get(id)
                .ok_or_else(|| format!("construction plane {id} is not available"))?,
            PlaneRef::Copy(id, n) => match st.brought.get(id) {
                Some(b) => b.planes.get(n).copied().or_else(|| b.sketches.get(n).map(|s| s.frame)).ok_or("the plane is not in the derived design any more")?,
                None => *st.plane_copies.get(&(*id, *n)).ok_or_else(|| format!("{id} gives no plane number {n}"))?,
            },
            PlaneRef::Face(fr) => {
                let h = self.seen_face(st, fr, status)?;
                let info = self.kernel.face_info(h).map_err(ke)?;
                if info.kind != SurfaceKind::Plane {
                    return Err(format!("face {} is not planar", fr.name));
                }
                face_frame(info.point, info.normal)
            }
        })
    }

    /// Bends a flat sheet (`h`) along the line `pa`→`pb` lying in its face of outward normal
    /// `n`: the side left of the line (looking along it, from outside that face) swings by `th`
    /// (positive: out of the face) about a bend of inner radius `r`, taking the bend allowance
    /// (r + k·t)·|θ| of flat length. Returns the bent body.
    #[allow(clippy::too_many_arguments)]
    fn bend_sheet(&mut self, h: BodyH, n: DVec3, pa: DVec3, pb: DVec3, th: f64, r: f64, k: f64) -> FResult<OpOut> {
        let u = (pb - pa).try_normalize().ok_or("the bend line has no length")?;
        // local frame: x along the line, z out of the face, y toward the moving side
        let lf = Frame3 { origin: pa, x: u, y: n.cross(u) };
        let w = DMat4::from_cols(lf.x.extend(0.0), lf.y.extend(0.0), lf.z().extend(0.0), lf.origin.extend(1.0));
        let local = self.kernel.transform(h, &w.inverse()).map_err(ke)?;
        let (lo, hi) = self.kernel.bounds(local.body).map_err(ke)?;
        // exact levels of a body's flat faces facing along ±axis (bounds carry the
        // kernel's tolerance pad)
        let levels = |s: &Self, body: BodyH, axis: usize| -> FResult<(f64, f64)> {
            let (mut mn, mut mx) = (f64::INFINITY, f64::NEG_INFINITY);
            for f in s.kernel.faces(body).map_err(ke)? {
                let fi = s.kernel.face_info(f).map_err(ke)?;
                if fi.kind == construct_geom::SurfaceKind::Plane && fi.normal[axis].abs() > 1.0 - 1e-9 {
                    mn = mn.min(fi.point[axis]);
                    mx = mx.max(fi.point[axis]);
                }
            }
            if mn.is_finite() { Ok((mn, mx)) } else { Err("the sheet has no flat faces across that direction".into()) }
        };
        let (zlo, zhi) = levels(self, local.body, 2)?;
        let t = zhi - zlo;
        if zhi.abs() > 1e-9 * (1.0 + t) || t <= 1e-9 || lo.z < zlo - 1e-6 {
            return Err("the face is not the top or bottom of a flat sheet".into());
        }
        if hi.y <= 1e-9 || lo.y >= -1e-9 {
            return Err("the bend line does not cross the sheet".into());
        }
        let ba = (r + k * t) * th.abs();
        if hi.y <= ba + 1e-9 {
            return Err(format!("the sheet past the bend line ({:.3}) is shorter than the bend allowance ({ba:.3})", hi.y));
        }
        // pieces in the local frame: the fixed side (y ≤ 0), the strip the bend takes
        // (0..BA), and the moving side (y ≥ BA)
        let span = (hi - lo).length() * 2.0 + 10.0;
        let cut = |s: &mut Self, y0: f64, y1: f64| -> FResult<Option<BodyH>> {
            let bx = s.kernel.primitive(&Primitive::Box { dx: span, dy: y1 - y0, dz: span }, &Frame3 { origin: DVec3::new(lo.x - span / 4.0, y0, -span / 2.0), x: DVec3::X, y: DVec3::Y }).map_err(ke)?;
            match s.boolean(local.body, bx.body, BoolOp::Intersect) {
                Ok(o) => Ok(Some(o.body)),
                Err(KernelError::Failed(m)) if m.contains("empty") => Ok(None),
                Err(e) => Err(ke(e)),
            }
        };
        let near = cut(self, lo.y - 1.0, 0.0)?.ok_or("nothing on the fixed side of the bend line")?;
        let strip = cut(self, 0.0, ba)?.ok_or("nothing under the bend")?;
        let far = cut(self, ba, hi.y + 1.0)?.ok_or("nothing on the moving side of the bend line")?;
        // the strip must be a plain band of the sheet: width × t × BA
        let (sx0, sx1) = levels(self, strip, 0)?;
        let (slo, shi) = (DVec3::new(sx0, 0.0, 0.0), DVec3::new(sx1, 0.0, 0.0));
        let width = shi.x - slo.x;
        let sv = self.kernel.mass(strip).map_err(ke)?.volume;
        if (sv - width * t * ba).abs() > 1e-6 * (1.0 + width * t * ba) {
            return Err("the sheet under the bend must be a plain band (no holes or notches across the bend)".into());
        }
        // the bend axis: r above the top face (up) or r below the bottom face (down)
        let up = th > 0.0;
        let cz = if up { r } else { -t - r };
        let rot = DMat4::from_translation(DVec3::new(0.0, 0.0, cz)) * DMat4::from_rotation_x(th) * DMat4::from_translation(DVec3::new(0.0, 0.0, -cz));
        let far_moved = self.kernel.transform(far, &(rot * DMat4::from_translation(DVec3::new(0.0, -ba, 0.0)))).map_err(ke)?;
        // the bend: the band's section (x across the sheet, through its thickness) turned
        // about the axis
        let sec = Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z };
        let region = PRegion {
            outer: vec![
                PSeg::Line { a: DVec2::new(slo.x, -t), b: DVec2::new(shi.x, -t), tag: 1 },
                PSeg::Line { a: DVec2::new(shi.x, -t), b: DVec2::new(shi.x, 0.0), tag: 2 },
                PSeg::Line { a: DVec2::new(shi.x, 0.0), b: DVec2::new(slo.x, 0.0), tag: 3 },
                PSeg::Line { a: DVec2::new(slo.x, 0.0), b: DVec2::new(slo.x, -t), tag: 4 },
            ],
            holes: vec![],
        };
        // the kernel turns one way only: downward is about the axis the other way round
        let bend = self.kernel.revolve(&sec, &[region], DVec3::new(0.0, 0.0, cz), DVec3::X * th.signum(), th.abs()).map_err(ke)?;
        let joined = self.boolean(near, bend.body, BoolOp::Union).map_err(ke)?;
        let joined = self.boolean(joined.body, far_moved.body, BoolOp::Union).map_err(ke)?;
        // one face per side of the sheet again (the unions leave the sides in pieces)
        let joined = self.kernel.unify(joined.body).map_err(ke)?;
        self.kernel.transform(joined.body, &w).map_err(ke)
    }

    fn face(&self, st: &State, r: &FaceRef, status: &mut FeatureStatus) -> FResult<FaceH> {
        let b = st.bodies.get(&r.body).ok_or_else(|| st.none(r.body))?;
        self.face_in(b, r, status)
    }

    /// A face to measure from, which can be of the design round this one.
    fn seen_face(&self, st: &State, r: &FaceRef, status: &mut FeatureStatus) -> FResult<FaceH> {
        self.face_in(st.seen(r.body)?, r, status)
    }

    fn face_in(&self, b: &BodyState, r: &FaceRef, status: &mut FeatureStatus) -> FResult<FaceH> {
        let res = naming::resolve_face(self.kernel.as_ref(), &b.names, r);
        if let Some(w) = res.warning(&format!("face {}", r.name)) {
            if matches!(res, Resolution::Lost) {
                return Err(w);
            }
            status.warnings.push(w);
        }
        Ok(res.get().unwrap())
    }

    fn edge(&self, st: &State, r: &EdgeRef, status: &mut FeatureStatus) -> FResult<EdgeH> {
        let b = st.bodies.get(&r.body).ok_or_else(|| st.none(r.body))?;
        self.edge_in(b, r, status)
    }

    /// An edge to measure from, which can be of the design round this one.
    fn seen_edge(&self, st: &State, r: &EdgeRef, status: &mut FeatureStatus) -> FResult<EdgeH> {
        self.edge_in(st.seen(r.body)?, r, status)
    }

    fn edge_in(&self, b: &BodyState, r: &EdgeRef, status: &mut FeatureStatus) -> FResult<EdgeH> {
        let res = naming::resolve_edge(self.kernel.as_ref(), &b.names, r);
        if let Some(w) = res.warning(&format!("edge {}", r.name)) {
            if matches!(res, Resolution::Lost) {
                return Err(w);
            }
            status.warnings.push(w);
        }
        Ok(res.get().unwrap())
    }

    fn axis(&self, a: &AxisRef, st: &State, status: &mut FeatureStatus) -> FResult<(DVec3, DVec3)> {
        Ok(match a {
            AxisRef::Origin(OriginAxis::X) => (DVec3::ZERO, DVec3::X),
            AxisRef::Origin(OriginAxis::Y) => (DVec3::ZERO, DVec3::Y),
            AxisRef::Origin(OriginAxis::Z) => (DVec3::ZERO, DVec3::Z),
            AxisRef::Construction(id) => *st.axes.get(id).ok_or_else(|| format!("construction axis {id} is not available"))?,
            AxisRef::Copy(id, n) => match st.brought.get(id) {
                Some(b) => *b.axes.get(n).ok_or("the axis is not in the derived design any more")?,
                None => *st.axis_copies.get(&(*id, *n)).ok_or_else(|| format!("{id} gives no axis number {n}"))?,
            },
            AxisRef::SketchLine { sketch, curve } => {
                let s = st
                    .sketches
                    .get(sketch)
                    .ok_or_else(|| format!("sketch {sketch} is not available"))?;
                let c = s
                    .sketch
                    .curve(*curve)
                    .ok_or_else(|| format!("sketch line {curve} no longer exists"))?;
                let construct_sketch::Geom::Line { a, b } = c.geom else {
                    return Err("the axis must be a sketch line".into());
                };
                let (pa, pb) = (s.sketch.pos(a).unwrap(), s.sketch.pos(b).unwrap());
                let wa = s.frame.to_world(DVec2::new(pa[0], pa[1]));
                let wb = s.frame.to_world(DVec2::new(pb[0], pb[1]));
                (wa, (wb - wa).normalize())
            }
            AxisRef::Edge(er) => {
                let h = self.seen_edge(st, er, status)?;
                let info = self.kernel.edge_info(h).map_err(ke)?;
                match info.kind {
                    CurveKind::Line => (info.start, (info.end - info.start).normalize()),
                    CurveKind::Circle => {
                        let b = st.seen(er.body)?;
                        let faces = self.kernel.edge_faces(b.h, h).map_err(ke)?;
                        faces
                            .iter()
                            .find_map(|f| {
                                self.kernel
                                    .face_info(*f)
                                    .ok()
                                    .and_then(|i| i.axis.map(|(o, d, _)| (o, d)))
                            })
                            .ok_or("no axis found for that circular edge")?
                    }
                    CurveKind::Other => {
                        return Err("the axis edge must be straight or circular".into());
                    }
                }
            }
        })
    }

    /// An inserted design worked out in an engine of its own, or as it was the last time.
    fn insert(&mut self, file: &str, bytes: &[u8]) -> FResult<Arc<Inserted>> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        bytes.hash(&mut h);
        self.brought(h.finish(), "the inserted design", None, |_| {
            let src: DerivedSource = serde_json::from_slice(bytes).map_err(|e| format!("the inserted design {file} is unreadable: {e}"))?;
            Ok(Document { attachments: src.attachments, ..src.document })
        })
    }

    /// The solids and surfaces of another design, standing on a plane of this one.
    fn bring(&mut self, fid: FeatureId, part: &Inserted, f: &Frame3, status: &mut FeatureStatus) -> FResult<Vec<(u32, OpOut, Arc<Names>)>> {
        status.warnings.extend(part.warnings.iter().cloned());
        let m = stands(f);
        let mut all = vec![];
        let got = if part.step.is_empty() { vec![] } else { self.kernel.import_step(&part.step).map_err(ke)? };
        status.warnings.extend(self.kernel.left_out().iter().cloned());
        let mut left: Vec<&(u32, String, Vec<(String, FaceInfo)>)> = part.bodies.iter().collect();
        for (name, h) in got {
            // each body has its number for a name on the way
            let Some(i) = left.iter().position(|b| b.0.to_string() == name) else {
                status.warnings.push(format!("a body of {} came across without its number and was left out", part.name));
                continue;
            };
            let (n, _, was) = left.remove(i);
            let mut faces = Vec::new();
            let mut free: Vec<&(String, FaceInfo)> = was.iter().collect();
            for h in self.kernel.faces(h).map_err(ke)? {
                let i = self.kernel.face_info(h).map_err(ke)?;
                let near = |o: &FaceInfo| (o.centroid - i.centroid).length();
                let same = |o: &FaceInfo| o.kind == i.kind && near(o) < 1e-4 && (o.area - i.area).abs() <= 1e-5 * i.area.max(1.0) && o.normal.dot(i.normal) > -0.5;
                let k = (0..free.len()).filter(|k| same(&free[*k].1)).min_by(|a, b| near(&free[*a].1).total_cmp(&near(&free[*b].1)));
                faces.push((h, k.map(|k| Parent::Role(format!("{n}/{}", free.remove(k).0))).into_iter().collect()));
            }
            let there = self.name(fid, &OpOut { body: h, lineage: Lineage { faces }, warnings: vec![] }, vec![])?;
            let out = self.kernel.transform(h, &m).map_err(ke)?;
            let names = self.name(fid, &out, vec![&there])?;
            all.push((*n, out, names));
        }
        for (_, name, _) in left {
            status.warnings.push(format!("{name} of {} did not come across", part.name));
        }
        Ok(all)
    }

    fn may_run(&self, script: &str) -> bool {
        self.scripts.is_some_and(|s| (s.allowed)(script))
    }

    /// Makes an engine for a design within this one, wherever it is wanted.
    fn nested(&self, under: Option<u32>) -> Box<dyn FnOnce() -> Engine + Send> {
        let (make, depth, decoder, scripts, stop) = (self.make.clone(), self.depth + 1, self.mesh_decoder, self.scripts, self.stop.clone());
        Box::new(move || {
            let mut e = Engine::new(Box::new(move || make()));
            (e.depth, e.tessellate, e.mesh_decoder, e.scripts, e.stop) = (depth, false, decoder, scripts, stop);
            e.under = under;
            e
        })
    }

    /// What a script makes of its values.
    fn scripted(&mut self, name: &str, script: &str, values: &[(String, String)], ev: &Evaluated, units: construct_params::LengthUnit) -> FResult<Arc<Inserted>> {
        let Some(scripts) = self.scripts.filter(|s| (s.allowed)(script)) else { return Err(NOT_ALLOWED.into()) };
        // parameters are not known to the script: it gets what they come to
        let values: Vec<(String, String)> = values
            .iter()
            .map(|(n, t)| {
                let v = match Expr::parse(t) {
                    Ok(e) if !e.references().is_empty() => e.eval_in(units.factor(), &|r| ev.get(r)).ok().map(plainly),
                    _ => None,
                };
                (n.clone(), v.unwrap_or_else(|| t.clone()))
            })
            .collect();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        ("script", name, script, &values, format!("{units:?}"), self.rules).hash(&mut h);
        let rules = Some(self.rules);
        self.brought(h.finish(), "what the script made:", rules, |e| {
            let make = e.nested(rules);
            let doc = (scripts.run)(&ScriptCall { name, text: script, values: &values, units, stop: &e.stop }, make)?;
            if e.stopped() { Err("stopped".into()) } else { Ok(doc) }
        })
    }

    /// The bodies of another design, worked out once for each `key`.
    fn brought(&mut self, key: u64, what: &str, under: Option<u32>, design: impl FnOnce(&mut Self) -> FResult<Document>) -> FResult<Arc<Inserted>> {
        if let Some(i) = self.inserted.iter().position(|p| p.0 == key) {
            let p = self.inserted.remove(i);
            self.inserted.push(p.clone());
            return Ok(p.1);
        }
        if self.depth >= 8 {
            return Err("designs are inserted in each other more than 8 deep".into());
        }
        let doc = design(self)?;
        let mut sub = self.nested(under)();
        let scene = sub.recompute(&doc);
        if scene.stopped {
            return Err("stopped".into());
        }
        let name = doc.meta.name.clone();
        if scene.errors() > 0 {
            let first = scene.status.values().flat_map(|s| s.errors.iter()).next().cloned().unwrap_or_default();
            return Err(format!("{what} {name} has {} error(s): {first}", scene.errors()));
        }
        let mut out = Inserted { name, ..Default::default() };
        let mut solid = Vec::new();
        for b in scene.bodies.iter().filter(|b| b.visible) {
            let n = crate::inserted(b.id);
            if out.bodies.iter().any(|x| x.0 == n) || out.meshes.iter().any(|x| x.0 == n) {
                out.warnings.push(format!("{} of {} was left out: another body has its number", b.name, out.name));
            } else if let Some(m) = sub.mesh_body(b.id) {
                out.meshes.push((n, m));
            } else if let Some(h) = sub.body_handle(b.id) {
                let mut faces = Vec::new();
                for (f, name) in sub.face_names(b.id) {
                    faces.push((name, sub.kernel.face_info(f).map_err(ke)?));
                }
                faces.sort_by(|a, b| a.0.cmp(&b.0));
                solid.push((n.to_string(), h));
                out.bodies.push((n, b.name.clone(), faces));
            }
        }
        if out.bodies.is_empty() && out.meshes.is_empty() {
            return Err(format!("{what} {} has no bodies to show", out.name));
        }
        if !solid.is_empty() {
            out.step = sub.kernel.export_step(&solid).map_err(ke)?;
        }
        let out = Arc::new(out);
        if self.inserted.len() >= 32 {
            self.inserted.remove(0);
        }
        self.inserted.push((key, out.clone()));
        Ok(out)
    }

    /// Curves of a sketch joined end to end, where they are in space.
    fn path(&mut self, st: &State, p: &PathRef, status: &mut FeatureStatus) -> FResult<crate::loft::Section> {
        let (frame, chain) = self.chain_of(st, p, status)?;
        Ok((frame, chain.iter().map(to_pseg).collect()))
    }

    /// The curves of a path in the order it runs, and the plane they lie in.
    fn chain_of(&mut self, st: &State, p: &PathRef, status: &mut FeatureStatus) -> FResult<(Frame3, Vec<Seg>)> {
        if !p.edges.is_empty() {
            return self.chain_of_edges(st, &p.edges, status);
        }
        if p.sketch == FeatureId(0) {
            return Err("no path yet: pick a curve of a sketch, or edges of a body".into());
        }
        let sk = st.sketches.get(&p.sketch).ok_or_else(|| format!("sketch {} is not available", p.sketch))?;
        let chain = sk.sketch.chain(&all_if_empty(&sk.sketch, &p.curves))?;
        if chain.is_empty() {
            return Err(format!("sketch {} has no curves to follow", p.sketch));
        }
        Ok((sk.frame, chain))
    }

    /// Edges as curves in the plane they lie in.
    fn chain_of_edges(&mut self, st: &State, edges: &[EdgeRef], status: &mut FeatureStatus) -> FResult<(Frame3, Vec<Seg>)> {
        use construct_geom::CurveKind;
        let mut hs = Vec::new();
        for e in edges {
            let h = self.edge(st, e, status)?;
            if !hs.contains(&h) {
                hs.push(h);
            }
        }
        let infos: Vec<_> = hs.iter().map(|h| self.kernel.edge_info(*h).map_err(ke)).collect::<FResult<_>>()?;
        if infos.iter().any(|i| !matches!(i.kind, CurveKind::Line | CurveKind::Circle)) {
            return Err("a path along edges takes straight and round edges only: for another curve, project the edge into a sketch and take that".into());
        }
        let ends: Vec<DVec3> = infos.iter().flat_map(|i| [i.start, i.mid, i.end]).collect();
        let size = ends.iter().map(|p| p.distance(ends[0])).fold(0.0, f64::max);
        // square to a round edge, or to the two straight ones that differ most in direction
        let ways: Vec<DVec3> = infos.iter().map(|i| (i.end - i.start).normalize_or_zero()).collect();
        let normal = infos.iter().find_map(|i| i.circle.map(|c| c.1)).unwrap_or_else(|| {
            let widest = ways.iter().flat_map(|a| ways.iter().map(|b| a.cross(*b))).fold(DVec3::ZERO, |m, c| if c.length() > m.length() * (1.0 + 1e-9) { c } else { m });
            if widest.length() > 1e-6 { widest } else { ways[0].any_orthogonal_vector() }
        });
        // the same way up however the edges run
        let normal = normal.normalize();
        let first = normal.to_array().into_iter().find(|v| v.abs() > 1e-6).unwrap_or(1.0);
        let frame = face_frame(ends[0], normal * first.signum());
        let up = frame.z();
        let level = |p: DVec3| (p - ends[0]).dot(up).abs() < 1e-6 * size.max(1.0);
        if !ends.iter().all(|p| level(*p)) || infos.iter().filter_map(|i| i.circle).any(|c| !level(c.0) || c.1.normalize().cross(up).length() > 1e-6) {
            return Err("the edges of a path have to lie in one plane".into());
        }
        let proj: Vec<_> = self.kernel.project_edges(&hs, &frame).map_err(ke)?.iter().map(to_proj).collect();
        let mut s = construct_sketch::Sketch2d::default();
        construct_sketch::import::add_projected(&mut s, &proj);
        let chain = s.chain(&all_if_empty(&s, &[])).map_err(|_| "the edges of a path have to run on from one another, without gaps or branches".to_string())?;
        if chain.is_empty() {
            return Err("the path is empty".into());
        }
        Ok((frame, chain))
    }

    fn new_body_id(st: &State, fid: FeatureId) -> BodyId {
        let k = st
            .bodies
            .keys()
            .chain(st.meshes.keys())
            .filter(|b| b.0 == fid)
            .count() as u32;
        BodyId(fid, k)
    }

    fn name(&self, fid: FeatureId, out: &OpOut, inputs: Vec<&Names>) -> FResult<Arc<Names>> {
        let ctx = NameCtx {
            feature: fid,
            inputs,
            sweep: false,
        };
        naming::name_result(self.kernel.as_ref(), out.body, &out.lineage, &ctx)
            .map(Arc::new)
            .map_err(ke)
    }

    /// A flange on one edge of a sheet: the angle, the length past the bend and the bend's inner
    /// radius; how far it is set in from the ends; the slots' width and depth, if said.
    #[allow(clippy::too_many_arguments)]
    fn edge_flange(&mut self, st: &mut State, fid: FeatureId, edge: &EdgeRef, [th, l, r]: [f64; 3], insets: [f64; 2], relief: [Option<f64>; 2], status: &mut FeatureStatus) -> FResult<()> {
        let eh = self.edge(st, edge, status)?;
        let b = st.bodies.get(&edge.body).ok_or_else(|| format!("body {} is not available", edge.body))?.clone();
        let ei = self.kernel.edge_info(eh).map_err(ke)?;
        if ei.kind != construct_geom::CurveKind::Line {
            return Err("an edge flange goes on a straight edge".into());
        }
        let faces = self.kernel.edge_faces(b.h, eh).map_err(ke)?;
        let mut infos = Vec::new();
        for f in &faces {
            let fi = self.kernel.face_info(*f).map_err(ke)?;
            if fi.kind != construct_geom::SurfaceKind::Plane {
                return Err("the edge must be between two flat faces of a sheet".into());
            }
            infos.push(fi);
        }
        if infos.len() != 2 {
            return Err("the edge must be between two faces".into());
        }
        // the sheet's face is the larger; the other is the sheet's end
        infos.sort_by(|a, b| b.area.total_cmp(&a.area));
        let (n, m) = (infos[0].normal.normalize(), infos[1].normal.normalize());
        if n.dot(m).abs() > 1e-9 {
            return Err("the edge's faces must be square to each other".into());
        }
        let (mut pa, mut pb) = (ei.start, ei.end);
        if n.cross(pb - pa).dot(m) < 0.0 {
            std::mem::swap(&mut pa, &mut pb);
        }
        let u = (pb - pa).normalize();
        // the thickness: the nearest flat face behind the sheet's face
        let mut t = f64::INFINITY;
        for f in self.kernel.faces(b.h).map_err(ke)? {
            let fi = self.kernel.face_info(f).map_err(ke)?;
            if fi.kind == construct_geom::SurfaceKind::Plane && fi.normal.normalize().dot(n) < -1.0 + 1e-9 {
                let d = -(fi.point - pa).dot(n);
                if d > 1e-9 {
                    t = t.min(d);
                }
            }
        }
        if !t.is_finite() {
            return Err("no back face found: the body is not a flat sheet at this edge".into());
        }
        let [a0, a1] = insets;
        let [slot, deep] = relief.map(|x| x.unwrap_or(t));
        if a0 < 0.0 || a1 < 0.0 || slot < 0.0 || deep < 0.0 {
            return Err("the distances from the ends and the relief must not be negative".into());
        }
        let wide = (pb - pa).length() - a0 - a1;
        if wide <= 1e-6 {
            return Err(format!("nothing is left of the flange: the edge is {:.3} mm long", (pb - pa).length()));
        }
        let into = -n.cross(u);
        let low = pa - n * t;
        let mut b = b;
        // the slots beside it, no wider than what it is set in by
        for (gap, at) in [(a0, (a0 - slot).max(0.0)), (a1, a0 + wide)] {
            let w = slot.min(gap);
            if w > 1e-9 && deep > 1e-9 {
                let cut = self.kernel.primitive(&Primitive::Box { dx: deep, dy: w, dz: t }, &Frame3 { origin: low + u * at, x: into, y: u }).map_err(ke)?;
                b = self.joined(fid, b, cut, BoolOp::Subtract)?;
            }
        }
        let volume = |k: &dyn KernelSession, h: BodyH| k.mass(h).map(|m| m.volume).map_err(ke);
        let mut want = volume(self.kernel.as_ref(), b.h)?;
        // the bend turns the sheet's end about an axis r off the side it goes to; the
        // flat part starts where the bend ends
        let c = pa + n * if th > 0.0 { r } else { -t - r };
        let turn = glam::DQuat::from_axis_angle(u, th);
        let end = PRegion {
            outer: vec![
                PSeg::Line { a: DVec2::new(0.0, -t), b: DVec2::new(wide, -t), tag: 1 },
                PSeg::Line { a: DVec2::new(wide, -t), b: DVec2::new(wide, 0.0), tag: 2 },
                PSeg::Line { a: DVec2::new(wide, 0.0), b: DVec2::new(0.0, 0.0), tag: 3 },
                PSeg::Line { a: DVec2::new(0.0, 0.0), b: DVec2::new(0.0, -t), tag: 4 },
            ],
            holes: vec![],
        };
        let bend = self.kernel.revolve(&Frame3 { origin: pa + u * a0, x: u, y: n }, &[end], c, u * th.signum(), th.abs()).map_err(ke)?;
        let flat = self.kernel.primitive(&Primitive::Box { dx: wide, dy: l, dz: t }, &Frame3 { origin: c + turn * (low + u * a0 - c), x: u, y: turn * -into }).map_err(ke)?;
        for part in [bend, flat] {
            want += volume(self.kernel.as_ref(), part.body)?;
            b = self.joined(fid, b, part, BoolOp::Union)?;
        }
        // one face per side of the sheet again
        let out = self.kernel.unify(b.h).map_err(ke)?;
        let names = self.name(fid, &out, vec![&b.names])?;
        if volume(self.kernel.as_ref(), out.body)? < want * (1.0 - 1e-6) {
            return Err("the flange runs into the rest of the sheet: make it shorter or set it in from the end".into());
        }
        if self.kernel.check(out.body).is_ok_and(|p| !p.is_empty()) {
            return Err("the flange does not join the sheet cleanly: change its size or set it in from the ends".into());
        }
        st.bodies.insert(edge.body, BodyState { h: out.body, names });
        Ok(())
    }

    /// A body with a new piece put on or taken off, the faces of both keeping their names.
    fn joined(&mut self, fid: FeatureId, b: BodyState, piece: OpOut, op: BoolOp) -> FResult<BodyState> {
        let names = self.name(fid, &piece, vec![])?;
        let out = self.boolean(b.h, piece.body, op).map_err(ke)?;
        let names = self.name(fid, &out, vec![&b.names, &names])?;
        Ok(BodyState { h: out.body, names })
    }

    /// The thickness of a flat or round wall: how far behind this side of it the other lies.
    fn wall(&self, b: BodyH, fi: &construct_geom::FaceInfo) -> FResult<f64> {
        use construct_geom::SurfaceKind::{Cylinder, Plane};
        let n = fi.normal.normalize();
        let mut t = f64::INFINITY;
        for f in self.kernel.faces(b).map_err(ke)? {
            let g = self.kernel.face_info(f).map_err(ke)?;
            let d = match (fi.kind, g.kind) {
                (Plane, Plane) if g.normal.normalize().dot(n) < -1.0 + 1e-9 => (fi.point - g.point).dot(n),
                (Cylinder, Cylinder) => {
                    let (Some((o, d, r)), Some((o2, d2, r2))) = (fi.axis, g.axis) else { continue };
                    let d = d.normalize();
                    if d.cross(d2.normalize()).length() > 1e-9 || (o2 - o).cross(d).length() > 1e-6 || outward(fi) == outward(&g) {
                        continue;
                    }
                    if outward(fi) { r - r2 } else { r2 - r }
                }
                _ => continue,
            };
            if d > 1e-9 {
                t = t.min(d);
            }
        }
        if t.is_finite() { Ok(t) } else { Err("no other side was found behind this face: the body is not a sheet there".into()) }
    }

    /// The point something picked stands for, once the whole timeline is worked out. What is not
    /// surely the same as when it was picked is refused.
    pub fn point_of(&mut self, on: &AlignOn, ev: &Evaluated) -> Result<DVec3, String> {
        let mut status = FeatureStatus::default();
        let last = std::mem::take(&mut self.last);
        let p = self.spot(on, ev, &last, &mut status);
        self.last = last;
        match status.warnings.first() {
            Some(w) => Err(format!("{w}; pick it again")),
            None => p,
        }
    }

    /// The middle of a flat face and the way it looks, once the whole timeline is worked out.
    pub fn flat_face(&mut self, face: &FaceRef) -> Result<(DVec3, DVec3), String> {
        let mut status = FeatureStatus::default();
        let h = self.face(&self.last, face, &mut status)?;
        if let Some(w) = status.warnings.first() {
            return Err(format!("{w}; pick it again"));
        }
        let i = self.kernel.face_info(h).map_err(ke)?;
        if i.kind != construct_geom::SurfaceKind::Plane {
            return Err(format!("face {} is not flat", face.name));
        }
        Ok((i.centroid, i.normal.normalize()))
    }

    /// How thick the body is behind one of its faces, and whether it can be laid flat from there
    /// as a sheet of that thickness: with how many bends, or why not.
    pub fn check_sheet(&mut self, face: &FaceRef) -> Result<SheetCheck, String> {
        let h = self.find_face(face)?;
        let b = self.body_handle(face.body).ok_or_else(|| format!("body {} is not available", face.body))?;
        let fi = self.kernel.face_info(h).map_err(ke)?;
        let thickness = self.wall(b, &fi)?;
        let flat = if fi.kind == construct_geom::SurfaceKind::Plane {
            // (only tried: the body stays as it is)
            match self.not_flattened(b, h) {
                Ok((bends, lost)) if lost.abs() < 1e-6 => Ok(bends),
                Ok(_) => Err("it is not one sheet of even thickness: steps, countersinks and the like would be lost".into()),
                Err(e) => Err(e),
            }
        } else {
            Err("a flat face is needed to lay it flat from".into())
        };
        Ok(SheetCheck { thickness, flat })
    }

    /// Lays a body flat to see what becomes of it: the number of bends, and the part of its
    /// volume the flat pattern leaves out. (Bent about the middle of its thickness a sheet keeps
    /// its volume; the kernel follows one side and does not mind what stands on the other.)
    fn not_flattened(&mut self, b: BodyH, face: FaceH) -> FResult<(usize, f64)> {
        let (flat, bends) = self.kernel.unfold(b, face, 0.5).map_err(ke)?;
        let (was, now) = (self.kernel.mass(b).map_err(ke)?.volume, self.kernel.mass(flat.body).map_err(ke)?.volume);
        Ok((bends.len(), (was - now) / was))
    }

    /// The thickness of the sheet a body is made of, from its largest side.
    fn sheet_thickness(&self, b: BodyH) -> FResult<f64> {
        use construct_geom::SurfaceKind::{Cylinder, Plane};
        let mut big: Option<construct_geom::FaceInfo> = None;
        for f in self.kernel.faces(b).map_err(ke)? {
            let fi = self.kernel.face_info(f).map_err(ke)?;
            if matches!(fi.kind, Plane | Cylinder) && big.as_ref().is_none_or(|g| fi.area > g.area) {
                big = Some(fi);
            }
        }
        self.wall(b, &big.ok_or("the body has no flat or round wall")?)
    }

    /// The part of a wall beside a line on it: from `lo` to `hi` along `s`, through the sheet.
    /// `p` and `n` are a point of the line and the wall's normal there, `len` its length along `u`.
    #[allow(clippy::too_many_arguments)]
    fn strip(&mut self, f: FaceH, fi: &construct_geom::FaceInfo, t: f64, p: DVec3, u: DVec3, n: DVec3, s: DVec3, [lo, hi]: [f64; 2], [before, len]: [f64; 2]) -> FResult<OpOut> {
        let w = lo.abs().max(hi.abs());
        let (top, deep) = match fi.axis {
            Some((_, _, r)) if fi.kind == construct_geom::SurfaceKind::Cylinder => {
                // the wall curves away from its tangent plane
                let drop = |r: f64, at: f64| if w < at { Ok(r - (at * at - w * w).sqrt()) } else { Err(String::from("the gap is too wide for this bend")) };
                if outward(fi) { (0.0, drop(r, r - t)?) } else { (drop(r, r)?, t) }
            }
            _ => (0.0, t),
        };
        // x along s, y along u, so z is ±n
        let up = s.cross(u).dot(n) > 0.0;
        let z0 = if up { -deep } else { -top };
        let origin = p + s * lo - u * before + s.cross(u) * z0;
        let bx = self.kernel.primitive(&Primitive::Box { dx: hi - lo, dy: before + len, dz: top + deep }, &Frame3 { origin, x: s, y: u }).map_err(ke)?;
        // only from this wall
        let wall = self.kernel.thicken(&[f], -t, false).map_err(ke)?;
        Ok(self.shared(bx.body, wall.body)?.ok_or("the slot misses the sheet")?)
    }

    /// Opens a sheet along a face, an edge or between two points.
    fn rip(&mut self, st: &mut State, ev: &Evaluated, fid: FeatureId, along: &crate::RipAlong, gap: &str, side: crate::RipSide, status: &mut FeatureStatus) -> FResult<()> {
        use crate::{RipAlong, RipSide};
        use construct_geom::{CurveKind, SurfaceKind};
        let id = along.body();
        let g = if matches!(along, RipAlong::Face(_)) { 0.0 } else { Self::len(ev, &gap.to_string())? };
        if !matches!(along, RipAlong::Face(_)) && !(g > 1e-6) {
            return Err("the gap must be wider than zero".into());
        }
        let unset = |e: &EdgeRef| e.name.is_empty();
        match along {
            RipAlong::Face(f) if f.name.is_empty() => return Err("pick the face to take out".into()),
            RipAlong::Edge(e) if unset(e) => return Err("pick the edge to rip along".into()),
            RipAlong::Points { from, to } if unset(&from.edge) || unset(&to.edge) => return Err("pick two outer edges of one face, for the ends of the rip".into()),
            RipAlong::Points { from, to } if from.edge.body != to.edge.body => return Err("the two ends must be on the same body".into()),
            _ => {}
        }
        let b = st.bodies.get(&id).ok_or_else(|| format!("body {id} is not available"))?.clone();
        let sheet = self.sheet_thickness(b.h)?;
        // a side of the sheet, not one of its ends
        let side_of = |e: &Self, f: FaceH| -> FResult<construct_geom::FaceInfo> {
            let fi = e.kernel.face_info(f).map_err(ke)?;
            if !matches!(fi.kind, SurfaceKind::Plane | SurfaceKind::Cylinder) {
                return Err("only flat and round walls can be ripped".into());
            }
            match e.wall(b.h, &fi) {
                Ok(t) if (t - sheet).abs() < 1e-6 * sheet.max(1.0) => Ok(fi),
                _ => Err("that is not a side of the sheet: pick a wall, or an edge between two walls".into()),
            }
        };
        let normal_at = |fi: &construct_geom::FaceInfo, p: DVec3| match fi.axis {
            Some((o, d, _)) if fi.kind == SurfaceKind::Cylinder => {
                let d = d.normalize();
                let r = (p - o - d * (p - o).dot(d)).normalize();
                if outward(fi) { r } else { -r }
            }
            _ => fi.normal.normalize(),
        };
        let mut cuts: Vec<OpOut> = Vec::new();
        match along {
            RipAlong::Face(f) => {
                let h = self.face(st, f, status)?;
                side_of(self, h)?;
                cuts.push(self.kernel.thicken(&[h], -sheet, false).map_err(ke)?);
            }
            RipAlong::Edge(e) => {
                let eh = self.edge(st, e, status)?;
                let ei = self.kernel.edge_info(eh).map_err(ke)?;
                if ei.kind != CurveKind::Line {
                    return Err("a rip goes along a straight edge".into());
                }
                // in the order of their names, so that the sides stay what they were
                let mut fs = self.kernel.edge_faces(b.h, eh).map_err(ke)?;
                fs.sort_by_key(|f| b.names.face(*f).cloned());
                let [fa, fb] = fs[..] else { return Err("the edge must be between two walls of the sheet".into()) };
                let (ia, ib) = (side_of(self, fa)?, side_of(self, fb)?);
                let (p, len) = (ei.start, (ei.end - ei.start).length());
                let u = (ei.end - ei.start) / len;
                let (na, nb) = (normal_at(&ia, p), normal_at(&ib, p));
                // the way into each wall from the edge
                let mut into = |f: FaceH, n: DVec3| -> FResult<DVec3> {
                    let s = n.cross(u);
                    let m = (ei.start + ei.end) / 2.0;
                    let mut far = [0.0; 2];
                    for (d, s) in far.iter_mut().zip([s, -s]) {
                        let v = self.kernel.point(m + s * sheet * 1e-2).map_err(ke)?;
                        *d = self.kernel.distance(v, f).map_err(ke)?.0;
                    }
                    Ok(if far[0] < far[1] { s } else { -s })
                };
                let (sa, sb) = (into(fa, na)?, into(fb, nb)?);
                let sides = match side {
                    RipSide::Side1 => vec![(fa, &ia, na, sa, g)],
                    RipSide::Side2 => vec![(fb, &ib, nb, sb, g)],
                    RipSide::Centre => vec![(fa, &ia, na, sa, g / 2.0), (fb, &ib, nb, sb, g / 2.0)],
                };
                if na.dot(nb) > 1.0 - 1e-9 {
                    for (f, fi, n, s, w) in sides {
                        cuts.push(self.strip(f, fi, sheet, p, u, n, s, [0.0, w], [0.0, len])?);
                    }
                } else if ia.kind != SurfaceKind::Plane || ib.kind != SurfaceKind::Plane {
                    return Err("a rip along a sharp corner needs two flat walls".into());
                } else {
                    // a sharp corner, met from outside or from inside
                    let cos = sa.dot(sb);
                    let sin = (1.0 - cos * cos).sqrt();
                    let outside = sa.dot(nb) < 0.0;
                    if side == RipSide::Centre {
                        // along the mitre, through both walls
                        let mid = (sa + sb).normalize();
                        let (sh, ch) = (((1.0 - cos) / 2.0).sqrt(), ((1.0 + cos) / 2.0).sqrt());
                        let o = if outside { p } else { p - mid * (sheet / sh) };
                        let across = mid.cross(u);
                        let size = Primitive::Box { dx: sheet / sh + g / 2.0 * ch / sh, dy: g, dz: len };
                        let up = if mid.cross(across).dot(u) > 0.0 { 0.0 } else { len };
                        let at = Frame3 { origin: o - across * (g / 2.0) + u * up, x: mid, y: across };
                        cuts.push(self.kernel.primitive(&size, &at).map_err(ke)?);
                    } else {
                        // the other wall is left whole; this one ends the gap away from it
                        let from = if outside { sheet * (1.0 + cos.max(0.0)) / sin } else { sheet * (-cos).max(0.0) / sin };
                        for (f, fi, n, s, w) in sides {
                            cuts.push(self.strip(f, fi, sheet, p, u, n, s, [from, from + w], [0.0, len])?);
                        }
                    }
                }
            }
            RipAlong::Points { from, to } => {
                let (ea, pa, da, ra) = self.rip_point(st, ev, from, status)?;
                let (eb, pb, db, rb) = self.rip_point(st, ev, to, status)?;
                let fb = self.kernel.edge_faces(b.h, eb).map_err(ke)?;
                let both: Vec<FaceH> = self.kernel.edge_faces(b.h, ea).map_err(ke)?.into_iter().filter(|f| fb.contains(f)).collect();
                let Some((f, fi)) = both.into_iter().find_map(|f| side_of(self, f).ok().map(|i| (f, i))) else {
                    return Err("the two ends must be on outer edges of the same face of the sheet".into());
                };
                let len = (pb - pa).length();
                if len < 1e-6 {
                    return Err("the two ends are the same point".into());
                }
                let u = (pb - pa) / len;
                if let Some((_, d, _)) = fi.axis.filter(|_| fi.kind == SurfaceKind::Cylinder)
                    && u.cross(d.normalize()).length() > 1e-6
                {
                    return Err("on a round wall the rip must run straight along it: put the two ends opposite each other".into());
                }
                let n = normal_at(&fi, pa);
                let s = n.cross(u);
                let w = match side {
                    RipSide::Centre => [-g / 2.0, g / 2.0],
                    RipSide::Side1 => [0.0, g],
                    RipSide::Side2 => [-g, 0.0],
                };
                // far enough past the edges that a slanting slot goes right through them
                let past = |d: DVec3, r: f64| -> FResult<f64> {
                    let (sin, cos) = (u.cross(d).length(), u.dot(d).abs());
                    if sin < 1e-3 {
                        return Err("the rip would run along the edge it starts from: pick edges across from each other".into());
                    }
                    let w = w[0].abs().max(w[1].abs());
                    let round = if r.is_infinite() { 0.0 } else if w < r { r - (r * r - w * w).sqrt() } else { r };
                    Ok(w * cos / sin + round + 1e-3)
                };
                let (pre, post) = (past(da, ra)?, past(db, rb)?);
                cuts.push(self.strip(f, &fi, sheet, pa, u, n, s, w, [pre, len + post])?);
            }
        }
        let (pieces, whole) = (self.kernel.solids(b.h).map_err(ke)?.len(), self.kernel.mass(b.h).map_err(ke)?.volume);
        let mut b = b;
        for c in cuts {
            b = self.joined(fid, b, c, BoolOp::Subtract)?;
        }
        if self.kernel.mass(b.h).map_err(ke)?.volume > whole - 1e-9 {
            return Err("the rip takes nothing away".into());
        }
        if self.kernel.check(b.h).is_ok_and(|p| !p.is_empty()) {
            return Err("the rip does not cut the sheet cleanly: change its place or its gap".into());
        }
        if self.kernel.solids(b.h).map_err(ke)?.len() > pieces {
            status.warnings.push("the rip cuts the sheet into separate pieces, which stay one body".into());
        }
        st.bodies.insert(id, b);
        Ok(())
    }

    /// The end of a flat sheet at an edge: the sheet's body and thickness, the edge's ends, the
    /// way the sheet points there and its normal, and the middle of its thickness.
    fn sheet_end(&mut self, st: &State, e: &EdgeRef, status: &mut FeatureStatus) -> FResult<SheetEnd> {
        use construct_geom::SurfaceKind::Plane;
        let h = self.edge(st, e, status)?;
        let b = st.bodies.get(&e.body).ok_or_else(|| format!("body {} is not available", e.body))?.clone();
        let t = self.sheet_thickness(b.h)?;
        let i = self.kernel.edge_info(h).map_err(ke)?;
        if i.kind != construct_geom::CurveKind::Line {
            return Err("sheets are joined at straight edges".into());
        }
        let mut side = None;
        let mut end = None;
        for f in self.kernel.edge_faces(b.h, h).map_err(ke)? {
            let fi = self.kernel.face_info(f).map_err(ke)?;
            if fi.kind != Plane {
                continue;
            }
            if side.is_none() && self.wall(b.h, &fi).is_ok_and(|w| (w - t).abs() < 1e-6 * t.max(1.0)) {
                side = Some(fi.normal.normalize());
            } else {
                end = Some(fi.normal.normalize());
            }
        }
        let (Some(n), Some(out)) = (side, end) else {
            return Err("pick the edge at the end of a flat sheet, between one of its sides and its end".into());
        };
        if n.dot(out).abs() > 1e-9 {
            return Err("the end of the sheet must be square to its sides".into());
        }
        Ok(SheetEnd { body: b, t, from: i.start, to: i.end, out, n })
    }

    /// A sheet made longer at one of its ends by `s`, or shorter when it is below zero. `at` is
    /// that end, as far as it is moved, on the side of the sheet that `e.n` looks out of.
    fn sheet_to(&mut self, fid: FeatureId, body: BodyState, e: &SheetEnd, at: [DVec3; 2], s: f64) -> FResult<BodyState> {
        if s.abs() < 1e-9 {
            return Ok(body);
        }
        let was = self.kernel.mass(body.h).map_err(ke)?.volume;
        let wide = (at[1] - at[0]).length();
        let u = (at[1] - at[0]) / wide;
        // x outwards, y along the end
        let up = e.out.cross(u).dot(e.n) > 0.0;
        let origin = at[0] + e.out * s.min(0.0) - if up { e.n * e.t } else { DVec3::ZERO };
        let piece = self.kernel.primitive(&Primitive::Box { dx: s.abs(), dy: wide, dz: e.t }, &Frame3 { origin, x: e.out, y: u }).map_err(ke)?;
        let out = if s > 0.0 { self.joined(fid, body, piece, BoolOp::Union) } else { self.joined(fid, body, piece, BoolOp::Subtract).map_err(|_| "a sheet is too short: nothing would be left of it".to_string()) }?;
        let change = self.kernel.mass(out.h).map_err(ke)?.volume - was;
        if (change - wide * e.t * s).abs() > 1e-6 * was {
            return Err(if s > 0.0 { "a sheet runs into something where it is made longer".into() } else { "a sheet has holes or notches, or ends, where it would be cut back".to_string() });
        }
        Ok(out)
    }

    /// Closes the corner between two flanges of one sheet.
    #[allow(clippy::too_many_arguments)]
    fn corner_closure(&mut self, st: &mut State, fid: FeatureId, a: &EdgeRef, b: &EdgeRef, gap: f64, overlap: Option<f64>, flip: bool, relief: f64, status: &mut FeatureStatus) -> FResult<()> {
        if a.name.is_empty() || b.name.is_empty() {
            return Err("pick the upright edge at the end of each flange".into());
        }
        if a.body != b.body {
            return Err("both flanges must belong to the same body".into());
        }
        if !(gap > 1e-6) {
            return Err("the gap must be wider than zero".into());
        }
        if overlap.is_some_and(|f| !(0.0..=1.0).contains(&f)) {
            return Err("the overlap is between 0 (none of the other flange's thickness) and 1 (all of it)".into());
        }
        if relief < 0.0 {
            return Err("the relief must not be negative".into());
        }
        let (ea, eb) = (self.sheet_end(st, a, status)?, self.sheet_end(st, b, status)?);
        let t = ea.t;
        if ea.n.cross(eb.n).length() < 1e-6 {
            return Err("the two flanges are parallel and never meet".into());
        }
        let u = (ea.to - ea.from).normalize();
        if u.cross((eb.to - eb.from).normalize()).length() > 1e-6 || eb.n.dot(u).abs() > 1e-6 {
            return Err("both edges must run along the line where the flanges meet, as they do when both are bent square to the sheet".into());
        }
        // the sides that look into the corner, and where they cross
        let inner = |e: &SheetEnd, other: &SheetEnd| if e.n.dot(other.out) < 0.0 { (e.from, e.n) } else { (e.from - e.n * t, -e.n) };
        let ((pa, na), (pb, nb)) = (inner(&ea, &eb), inner(&eb, &ea));
        let (sa, sb) = ((pb - pa).dot(nb) / ea.out.dot(nb), (pa - pb).dot(na) / eb.out.dot(na));
        // the angle between the flanges, inside the corner
        let cos = ea.out.dot(eb.out).clamp(-1.0, 1.0);
        let (sin, half) = ((1.0 - cos * cos).sqrt(), ((1.0 - cos) / 2.0).sqrt());
        let (la, lb) = match overlap {
            // the inner edges come as close as the gap
            None => (sa - gap / (2.0 * half), sb - gap / (2.0 * half)),
            Some(f) => {
                let (over, under) = (f * t / sin, -(gap + t * (-cos).max(0.0)) / sin);
                if flip { (sa + under, sb + over) } else { (sa + over, sb + under) }
            }
        };
        let mut body = ea.body.clone();
        for (e, l) in [(&ea, la), (&eb, lb)] {
            body = self.sheet_to(fid, body, e, [e.from, e.to], l)?;
        }
        if relief > 1e-9 {
            if cos.abs() > 1e-9 {
                return Err("a relief is only cut where the two flanges are square to each other".into());
            }
            // the bend below each flange: its radius, and the way down to it
            let below = |s: &Self, e: &SheetEnd, p: DVec3, n: DVec3| -> FResult<(f64, DVec3, DVec3)> {
                for f in s.kernel.faces(ea.body.h).map_err(ke)? {
                    let fi = s.kernel.face_info(f).map_err(ke)?;
                    let Some((o, d, r)) = fi.axis.filter(|_| fi.kind == construct_geom::SurfaceKind::Cylinder && !outward(&fi)) else { continue };
                    // the side it starts from is the flange's inner side, along its foot
                    let arm = (p - o) - d * (p - o).dot(d);
                    if d.cross(e.out).length() > 1e-9 || (arm.dot(-n) - r).abs() > 1e-6 {
                        continue;
                    }
                    for (foot, top) in [(e.from, e.to), (e.to, e.from)] {
                        if (foot - o).dot(u).abs() < 1e-6 {
                            return Ok((r, foot, (foot - top).normalize()));
                        }
                    }
                }
                Err("no bend was found at the foot of a flange to relieve".into())
            };
            let ((ra, fa, da), (rb, fb, db)) = (below(self, &ea, pa, na)?, below(self, &eb, pb, nb)?);
            if (ra - rb).abs() > 1e-6 || da.dot(db) < 0.0 || (fa - fb).dot(da).abs() > 1e-6 {
                return Err("a relief needs both flanges bent the same way with the same radius".into());
            }
            // from the line where its bend starts to its outer side, and down past the sheet
            let deep = ra + t;
            for (e, p, n, foot) in [(&ea, pa, na, fa), (&eb, pb, nb, fb)] {
                let start = foot + n * ((p - foot).dot(n) + ra) - e.out * relief;
                body = self.cut_box(fid, body, start, e.out, -n, da, [relief, deep, deep])?;
            }
            // the corner of the sheet itself, between the lines where the bends start
            let o = fa + na * ((pa - fa).dot(na) + ra) + nb * ((pb - fa).dot(nb) + rb) + da * ra;
            body = self.cut_box(fid, body, o, na, nb, da, [relief, relief, t])?;
        }
        if self.kernel.solids(body.h).map_err(ke)?.len() != self.kernel.solids(ea.body.h).map_err(ke)?.len() {
            return Err("the relief cuts the sheet apart: make it smaller".into());
        }
        let out = self.kernel.unify(body.h).map_err(ke)?;
        let names = self.name(fid, &out, vec![&body.names])?;
        if self.kernel.check(out.body).is_ok_and(|p| !p.is_empty()) {
            return Err("the corner does not close cleanly: change the gap or the relief".into());
        }
        st.bodies.insert(a.body, BodyState { h: out.body, names });
        Ok(())
    }

    /// Takes a box off a body: from a corner, along three directions square to each other.
    #[allow(clippy::too_many_arguments)]
    fn cut_box(&mut self, fid: FeatureId, b: BodyState, o: DVec3, x: DVec3, y: DVec3, z: DVec3, [dx, dy, dz]: [f64; 3]) -> FResult<BodyState> {
        let origin = if x.cross(y).dot(z) > 0.0 { o } else { o + z * dz };
        let piece = self.kernel.primitive(&Primitive::Box { dx, dy, dz }, &Frame3 { origin, x, y }).map_err(ke)?;
        self.joined(fid, b, piece, BoolOp::Subtract)
    }

    /// Joins two flat sheets by a bend round the line where their middle planes meet.
    fn join_by_bend(&mut self, st: &mut State, fid: FeatureId, a: &EdgeRef, b: &EdgeRef, r: f64, status: &mut FeatureStatus) -> FResult<()> {
        if a.name.is_empty() || b.name.is_empty() {
            return Err("pick an end edge of each sheet".into());
        }
        if a.body == b.body {
            return Err("pick the edges on two different bodies".into());
        }
        if r < 0.0 {
            return Err("the bend radius must not be negative".into());
        }
        let (ea, eb) = (self.sheet_end(st, a, status)?, self.sheet_end(st, b, status)?);
        let t = ea.t;
        if (t - eb.t).abs() > 1e-6 * t.max(1.0) {
            return Err(format!("the sheets differ in thickness: {t:.3} and {:.3} mm", eb.t));
        }
        if ea.n.cross(eb.n).length() < 1e-6 {
            return Err("the sheets are parallel, so their planes never meet in a line".into());
        }
        let u = (ea.to - ea.from).normalize();
        if u.cross((eb.to - eb.from).normalize()).length() > 1e-6 || eb.n.dot(u).abs() > 1e-6 {
            return Err("both edges must run along the line where the two sheets meet".into());
        }
        // across u: the middle lines of the two sheets, pointing at each other
        let (ma, mb) = (ea.from - ea.n * (t / 2.0), eb.from - eb.n * (t / 2.0));
        let (da, db) = (ea.out, eb.out);
        // how far each goes on until they cross (below zero: cut back)
        let (sa, sb) = ((mb - ma).dot(eb.n) / da.dot(eb.n), (ma - mb).dot(ea.n) / db.dot(ea.n));
        let cross = ma + da * sa;
        let turn = (-da.dot(db)).clamp(-1.0, 1.0).acos();
        let mid = r + t / 2.0;
        let back = mid * (turn / 2.0).tan();
        let c = cross - (da + db).normalize() * (mid / (turn / 2.0).cos());
        // along u: each sheet's end, and where both are
        let along = |e: &SheetEnd| {
            let (p, q) = ((e.from - ea.from).dot(u), (e.to - ea.from).dot(u));
            (p.min(q), p.max(q))
        };
        let (wa, wb) = (along(&ea), along(&eb));
        let (lo, hi) = (wa.0.max(wb.0), wa.1.min(wb.1));
        if hi - lo < 1e-6 {
            return Err("the two ends do not lie opposite each other anywhere".into());
        }
        let volume = |k: &dyn KernelSession, h: BodyH| k.mass(h).map(|m| m.volume).map_err(ke);
        let mut want = 0.0;
        let mut sheets = Vec::new();
        for (e, s, w) in [(ea, sa - back, wa), (eb, sb - back, wb)] {
            let was = volume(self.kernel.as_ref(), e.body.h)?;
            let (from, to) = (e.from + u * (w.0 - (e.from - ma).dot(u)), e.from + u * (w.1 - (e.from - ma).dot(u)));
            sheets.push(self.sheet_to(fid, e.body.clone(), &e, [from, to], s)?);
            want += was + (w.1 - w.0) * t * s;
        }
        // the bend, from the end of the first sheet to the end of the second
        let arm = |d: DVec3| (cross - d * back - c).normalize();
        let (xa, xb) = (arm(da), arm(db));
        let axis = xa.cross(xb).normalize();
        let wide = hi - lo;
        let end = PRegion {
            outer: vec![
                PSeg::Line { a: DVec2::new(0.0, r), b: DVec2::new(wide, r), tag: 1 },
                PSeg::Line { a: DVec2::new(wide, r), b: DVec2::new(wide, r + t), tag: 2 },
                PSeg::Line { a: DVec2::new(wide, r + t), b: DVec2::new(0.0, r + t), tag: 3 },
                PSeg::Line { a: DVec2::new(0.0, r + t), b: DVec2::new(0.0, r), tag: 4 },
            ],
            holes: vec![],
        };
        let at = c + u * lo;
        let bend = self.kernel.revolve(&Frame3 { origin: at, x: u, y: xa }, &[end], at, axis, turn).map_err(ke)?;
        want += volume(self.kernel.as_ref(), bend.body)?;
        let [first, second]: [BodyState; 2] = sheets.try_into().map_err(|_| "two sheets are needed")?;
        let out = self.joined(fid, first, bend, BoolOp::Union)?;
        let both = self.boolean(out.h, second.h, BoolOp::Union).map_err(ke)?;
        let names = self.name(fid, &both, vec![&out.names, &second.names])?;
        let done = self.kernel.unify(both.body).map_err(ke)?;
        let names = self.name(fid, &done, vec![&names])?;
        if (volume(self.kernel.as_ref(), done.body)? - want).abs() > 1e-6 * want || self.kernel.solids(done.body).map_err(ke)?.len() != 1 {
            return Err("the sheets run into each other, or do not meet, at this bend: change the radius or move one".into());
        }
        if self.kernel.check(done.body).is_ok_and(|p| !p.is_empty()) {
            return Err("the bend does not join the sheets cleanly: change its radius".into());
        }
        st.bodies.remove(&b.body);
        st.bodies.insert(a.body, BodyState { h: done.body, names });
        Ok(())
    }

    /// An end of a rip: its edge, the point, the edge's direction there and its radius (infinite
    /// when straight).
    fn rip_point(&mut self, st: &State, ev: &Evaluated, p: &crate::RipPoint, status: &mut FeatureStatus) -> FResult<(EdgeH, DVec3, DVec3, f64)> {
        use std::f64::consts::TAU;
        let h = self.edge(st, &p.edge, status)?;
        let i = self.kernel.edge_info(h).map_err(ke)?;
        let at = if p.at.trim().is_empty() { None } else { Some(Self::len(ev, &p.at)?) };
        let on = |len: f64| -> FResult<f64> {
            match at {
                None => Ok(len / 2.0),
                Some(a) if a >= 0.0 && a <= len + 1e-9 => Ok(a),
                Some(a) => Err(format!("{a:.3} mm is past the end of the edge, which is {len:.3} mm long")),
            }
        };
        if let Some((c, axis, r)) = i.circle {
            let arm = i.start - c;
            let turn = |p: DVec3, k: f64| {
                let a = axis.dot(arm.cross(p - c)).atan2(arm.dot(p - c)) * k;
                if a < 1e-9 { a + TAU } else { a }
            };
            // the way round that goes through its middle
            let (mut k, mut all) = (1.0, TAU);
            if (i.end - i.start).length() > 1e-9 {
                k = if turn(i.mid, 1.0) < turn(i.end, 1.0) { 1.0 } else { -1.0 };
                all = turn(i.end, k);
            }
            let a = on(all * r)? / r;
            let q = c + glam::DQuat::from_axis_angle(axis, a * k) * arm;
            return Ok((h, q, axis.cross(q - c).normalize(), r));
        }
        if i.kind != construct_geom::CurveKind::Line {
            return Err("the ends of a rip go on straight or round edges".into());
        }
        let u = (i.end - i.start).normalize();
        Ok((h, i.start + u * on((i.end - i.start).length())?, u, f64::INFINITY))
    }

    #[allow(clippy::too_many_arguments)]
    fn lip(&mut self, st: &mut State, fid: FeatureId, face: &FaceRef, outside: bool, groove: bool, [width, height, gap]: [f64; 3], mate: Option<BodyId>, status: &mut FeatureStatus) -> FResult<()> {
        if !(width > 0.0 && height > 0.0 && gap >= 0.0) {
            return Err("the lip needs a width and a height above zero, and a gap of zero or more".into());
        }
        if groove && mate.is_some() {
            return Err("pick the rim that carries the lip to make both halves at once".into());
        }
        if mate == Some(face.body) {
            return Err("the groove goes in another body than the lip".into());
        }
        let sets = self.profile_sets(st, FeatureId(0), &[], std::slice::from_ref(face), status)?;
        let (frame, regions) = &sets[0];
        let mut work = Vec::new();
        if !groove {
            work.push((face.body, width, (0.0, height), BoolOp::Union));
        }
        let (w, d) = (width + gap, height + gap);
        if groove {
            work.push((face.body, w, (-d, 0.0), BoolOp::Subtract));
        } else if let Some(m) = mate {
            work.push((m, w, (0.0, d), BoolOp::Subtract));
        }
        let mut made = Vec::new();
        for (id, w, (from, to), op) in work {
            let mut b = st.bodies.get(&id).ok_or_else(|| format!("body {id} is not available"))?.clone();
            let volume = |k: &dyn KernelSession, h: BodyH| k.mass(h).map(|m| m.volume).map_err(ke);
            let before = volume(self.kernel.as_ref(), b.h)?;
            let mut asked = 0.0;
            for r in crate::wall::rim(&regions[0], outside, w)? {
                let tool = self.kernel.extrude(frame, &[r], from, to).map_err(ke)?;
                asked += volume(self.kernel.as_ref(), tool.body)?;
                let names = self.name(fid, &tool, vec![])?;
                let out = self.boolean(b.h, tool.body, op).map_err(ke)?;
                let names = self.name(fid, &out, vec![&b.names, &names])?;
                b = BodyState { h: out.body, names };
            }
            if op == BoolOp::Subtract {
                let cut = before - volume(self.kernel.as_ref(), b.h)?;
                if cut < asked * 1e-6 {
                    return Err("the body for the groove does not sit on this rim".into());
                }
                if cut < asked * (1.0 - 1e-6) {
                    status.warnings.push("the groove is not all in material: the wall there is thinner than the groove, or not on the rim".into());
                }
            }
            if self.kernel.check(b.h).is_ok_and(|p| !p.is_empty()) {
                return Err("the lip or groove does not join the body cleanly: change its size".into());
            }
            made.push((id, b));
        }
        st.bodies.extend(made);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn bosses(&mut self, st: &mut State, fid: FeatureId, ev: &Evaluated, sketch: FeatureId, points: &[u32], body: BodyId, shape: &Boss, flip: bool) -> FResult<()> {
        let sk = st.sketches.get(&sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
        let ids = centres(&sk.sketch, points);
        if ids.is_empty() {
            return Err("nowhere to put a boss: add sketch points (not line ends) or pick some".into());
        }
        let or = |t: &str, none: f64, f: fn(&Evaluated, &str) -> FResult<f64>| if t.trim().is_empty() { Ok(none) } else { f(ev, t) };
        let height = Self::len(ev, &shape.height)?;
        let sizes = crate::boss::Sizes {
            radius: Self::len(ev, &shape.diameter)? / 2.0,
            height,
            draft: or(&shape.draft, 0.0, Self::ang)?,
            hole: match &shape.hole {
                Some(h) => Some((Self::len(ev, &h.diameter)? / 2.0, or(&h.depth, height, Self::len)?)),
                None => None,
            },
            ribs: match &shape.ribs {
                Some(r) => Some(crate::boss::Ribs { count: Self::count(ev, &r.count)?, thickness: Self::len(ev, &r.thickness)?, length: Self::len(ev, &r.length)?, height: Self::len(ev, &r.height)? }),
                None => None,
            },
        };
        sizes.check()?;
        let (shank, hole, rib) = (polygon_region(&sizes.shank()), sizes.hole_profile().map(|p| polygon_region(&p)), sizes.rib_profile().map(|p| polygon_region(&p)));
        let up = if flip { -sk.frame.z() } else { sk.frame.z() };
        let mut b = st.bodies.get(&body).ok_or_else(|| format!("body {body} is not available"))?.clone();
        let pieces = self.kernel.solids(b.h).map_err(ke)?.len();
        for id in ids {
            let p = sk.sketch.pos(id).ok_or_else(|| format!("sketch point {id} does not exist"))?;
            let c = sk.frame.to_world(DVec2::new(p[0], p[1]));
            let side = Frame3 { origin: c, x: sk.frame.x, y: up };
            let mut tools = vec![(self.kernel.revolve(&side, std::slice::from_ref(&shank), c, up, std::f64::consts::TAU).map_err(ke)?, BoolOp::Union)];
            if let (Some(r), Some(region)) = (sizes.ribs, &rib) {
                for k in 0..r.count {
                    let x = glam::DQuat::from_axis_angle(up, std::f64::consts::TAU * k as f64 / r.count as f64) * sk.frame.x;
                    let out = self.kernel.extrude(&Frame3 { origin: c, x, y: up }, std::slice::from_ref(region), -r.thickness / 2.0, r.thickness / 2.0).map_err(ke)?;
                    tools.push((out, BoolOp::Union));
                }
            }
            if let Some(h) = &hole {
                tools.push((self.kernel.revolve(&side, std::slice::from_ref(h), c, up, std::f64::consts::TAU).map_err(ke)?, BoolOp::Subtract));
            }
            for (tool, op) in tools {
                let names = self.name(fid, &tool, vec![])?;
                let out = self.boolean(b.h, tool.body, op).map_err(ke)?;
                let names = self.name(fid, &out, vec![&b.names, &names])?;
                b = BodyState { h: out.body, names };
            }
        }
        self.stands(b.h, pieces, "boss")?;
        st.bodies.insert(body, b);
        Ok(())
    }

    /// What two bodies share; none when they do not overlap.
    fn shared(&mut self, a: BodyH, b: BodyH) -> FResult<Option<OpOut>> {
        match self.boolean(a, b, BoolOp::Intersect) {
            Ok(o) => Ok(Some(o)),
            Err(KernelError::Failed(m)) if m.contains("empty result") => Ok(None),
            Err(e) => Err(ke(e)),
        }
    }

    /// Refused, with what helps, where a step has made an unsound body of a sound one. (One that was
    /// not sound before is not made worse by saying so now.)
    fn still_sound(&mut self, was: BodyH, out: &OpOut, help: &str) -> FResult<()> {
        if self.kernel.check(out.body).is_ok_and(|p| !p.is_empty()) && self.kernel.check(was).is_ok_and(|p| p.is_empty()) {
            return Err(help.into());
        }
        Ok(())
    }

    /// Raises each region on `faces` by `d`, or sinks it in when `d` is negative. A region goes
    /// along the plane's normal (against it, `flip`) to the first place where it meets the faces;
    /// the walls of the pads run that way, their tops lie `d` from the faces. With `wrap` it is laid round the
    /// cylinder the faces are part of, in its true size, and the walls are square to that.
    #[allow(clippy::too_many_arguments)]
    fn emboss(&mut self, st: &mut State, fid: FeatureId, plane: Frame3, regions: &[PRegion], faces: &[FaceRef], d: f64, flip: bool, wrap: bool, status: &mut FeatureStatus) -> FResult<()> {
        if d.abs() < 1e-6 {
            return Err("the depth must not be zero".into());
        }
        let Some(body) = faces.first().map(|f| f.body) else { return Err("choose the faces to emboss".into()) };
        if faces.iter().any(|f| f.body != body) {
            return Err("the faces must all belong to one body".into());
        }
        let mut b = st.bodies.get(&body).ok_or_else(|| format!("body {body} is not available"))?.clone();
        let mut hs: Vec<FaceH> = Vec::new();
        for r in faces {
            let h = self.face(st, r, status)?;
            if !hs.contains(&h) {
                hs.push(h);
            }
        }
        let mut round = None;
        if wrap {
            for h in &hs {
                let i = self.kernel.face_info(*h).map_err(ke)?;
                let (SurfaceKind::Cylinder, Some((c, a, r))) = (i.kind, i.axis) else {
                    return Err("only a round face like the side of a post or a hole can have a profile wrapped round it: choose such faces, or turn Wrap off".into());
                };
                let (c0, a0, r0) = *round.get_or_insert((c, a, r));
                if (r - r0).abs() > 1e-6 || a.cross(a0).length() > 1e-9 || (c - c0).cross(a0).length() > 1e-6 {
                    return Err("a profile is wrapped round one cylinder: choose faces that belong to the same one".into());
                }
            }
            if round.is_some_and(|(_, a, _)| plane.z().dot(a).abs() > 1e-9) {
                return Err("to be wrapped round a face the sketch has to lie along its axis: draw it on a plane beside the face".into());
            }
        }
        // the skins the pads are cut from, one for faces that touch; all faces of a body close up,
        // and have no edge to thicken from
        let mut skins = Vec::new();
        if hs.len() == self.kernel.faces(b.h).map_err(ke)?.len() {
            let other = self.kernel.offset_body(b.h, d, false).map_err(ke)?;
            let names = self.name(fid, &other, vec![&b.names])?;
            let (big, small) = if d > 0.0 { (other.body, b.h) } else { (b.h, other.body) };
            let out = self.boolean(big, small, BoolOp::Subtract).map_err(ke)?;
            let names = self.name(fid, &out, vec![&b.names, &names])?;
            skins.push(BodyState { h: out.body, names });
        } else {
            let mut sets: Vec<Vec<FaceH>> = hs.iter().map(|h| vec![*h]).collect();
            for (_, at) in self.kernel.edge_face_map(b.h).map_err(ke)? {
                let (touching, rest): (Vec<_>, Vec<_>) = sets.into_iter().partition(|s| s.iter().any(|f| at.contains(f)));
                sets = rest;
                sets.extend((!touching.is_empty()).then(|| touching.concat()));
            }
            for set in sets {
                let out = self.kernel.thicken(&set, d, false).map_err(|e| format!("the faces cannot be offset by this depth: {}", ke(e)))?;
                status.warnings.extend(out.warnings.iter().cloned());
                let names = self.name(fid, &out, vec![&b.names])?;
                skins.push(BodyState { h: out.body, names });
            }
        }
        let dir = if flip { -plane.z() } else { plane.z() };
        let (lo, hi) = self.kernel.bounds(b.h).map_err(ke)?;
        let far = (0..8).map(|i| (DVec3::new([lo.x, hi.x][i & 1], [lo.y, hi.y][i >> 1 & 1], [lo.z, hi.z][i >> 2]) - plane.origin).dot(dir)).fold(0.0, f64::max) + d.abs() + 1.0;
        // a sketch on the faces has the pads before it
        let spare = 0.01 + 0.05 * d.abs();
        let near = d.abs() + spare;
        let (from, to) = if flip { (-far, near) } else { (-near, far) };
        let count = self.kernel.solids(b.h).map_err(ke)?.len();
        let op = if d > 0.0 { BoolOp::Union } else { BoolOp::Subtract };
        // chosen are all the faces the body has on that cylinder: then what lies on it lies on them
        let whole = match round {
            None => false,
            Some((c, a, r)) => {
                let mut on = 0;
                for f in self.kernel.faces(b.h).map_err(ke)? {
                    let i = self.kernel.face_info(f).map_err(ke)?;
                    on += usize::from(i.axis.is_some_and(|(c2, a2, r2)| i.kind == SurfaceKind::Cylinder && (r - r2).abs() < 1e-6 && a.cross(a2).length() < 1e-9 && (c - c2).cross(a).length() < 1e-6));
                }
                on == hs.len()
            }
        };
        for r in regions {
            if whole && let Some(done) = self.wrap_on(&b, fid, hs[0], &plane, r, dir, d)? {
                b = done;
                continue;
            }
            let column = match round {
                Some((_, _, radius)) => self.kernel.wrap(hs[0], &plane, r, dir, [near.min((radius + d.abs()) / 2.0), near]),
                None => self.kernel.extrude(&plane, std::slice::from_ref(r), from, to),
            }
            .map_err(ke)?;
            let column_names = self.name(fid, &column, vec![])?;
            let mut pieces = Vec::new();
            for skin in &skins {
                if let Some(met) = self.shared(skin.h, column.body)? {
                    let names = self.name(fid, &met, vec![&skin.names, &column_names])?;
                    pieces.extend(self.kernel.solids(met.body).map_err(ke)?.into_iter().map(|p| (p, names.clone())));
                }
            }
            if pieces.is_empty() {
                return Err("a profile does not meet the faces: turn the direction round, or move the sketch".into());
            }
            let chord = (d.abs() / 20.0).min(0.05);
            let mut lines = Vec::new();
            for (p, _) in pieces.iter().filter(|_| !wrap) {
                lines.push(self.pad_lines(p.body, &plane, dir, chord)?);
            }
            if lines.iter().flatten().any(|t: &[DVec3; 3]| t.iter().any(|p| p.z < spare / 4.0 - near)) {
                return Err("the faces run through the plane of the sketch under a profile: draw it in front of them".into());
            }
            let mut put = false;
            for (i, (p, names)) in pieces.iter().enumerate() {
                let (seen, twice) = if wrap { (1.0, 0.0) } else { pad_seen(&lines, i, 4.0 * chord) };
                if twice > 0.01 {
                    return Err("a profile reaches round the side of the faces, where it meets them twice: make it smaller or move it".into());
                }
                if seen < 0.01 {
                    continue; // behind another
                }
                if seen < 0.99 {
                    return Err("a profile meets faces that lie partly behind each other: choose fewer faces or split the profile".into());
                }
                put = true;
                let pad = self.name(fid, p, vec![names])?;
                let before = self.kernel.mass(b.h).map_err(ke)?.volume;
                let all = self.kernel.mass(p.body).map_err(ke)?.volume;
                let out = self.boolean(b.h, p.body, op).map_err(ke)?;
                let names = self.name(fid, &out, vec![&b.names, &pad])?;
                b = BodyState { h: out.body, names };
                let change = (self.kernel.mass(b.h).map_err(ke)?.volume - before) * d.signum();
                let slack = 1e-5 * (before + all);
                if change > all + slack || change < -slack {
                    return Err("the profile does not join the faces cleanly: move it or change the depth".into());
                }
            }
            if !put {
                return Err("a profile only meets faces seen edge on: turn or move the sketch to face them".into());
            }
        }
        if self.kernel.solids(b.h).map_err(ke)?.len() > count {
            return Err("the depth cuts the body apart: make it smaller".into());
        }
        if self.kernel.check(b.h).is_ok_and(|p| !p.is_empty()) {
            return Err("the profiles do not join the faces cleanly: move them or change the depth".into());
        }
        st.bodies.insert(body, b);
        Ok(())
    }

    /// A region wrapped round a cylinder and put on it (or cut out of it) as it is, without the skin: that is
    /// many times as fast. None where it does not lie on the body all over. Then some of its underside stays
    /// open, and the area tells: all of it on the body, both lose just the underside.
    #[allow(clippy::too_many_arguments)]
    fn wrap_on(&mut self, b: &BodyState, fid: FeatureId, face: FaceH, plane: &Frame3, r: &PRegion, dir: DVec3, d: f64) -> FResult<Option<BodyState>> {
        let i = self.kernel.face_info(face).map_err(ke)?;
        let Some((c, a, radius)) = i.axis else { return Ok(None) };
        let out = i.point - c;
        let outwards = ((out - a * out.dot(a)).dot(i.normal) > 0.0) == (d > 0.0);
        let reach = if outwards { [0.0, d.abs()] } else { [d.abs(), 0.0] };
        let pad = self.kernel.wrap(face, plane, r, dir, reach).map_err(ke)?;
        let names = self.name(fid, &pad, vec![])?;
        let op = if d > 0.0 { BoolOp::Union } else { BoolOp::Subtract };
        let Ok(joined) = self.boolean(b.h, pad.body, op) else { return Ok(None) };
        let [was, all, now] = [b.h, pad.body, joined.body].map(|h| self.kernel.mass(h));
        let (was, all, now) = (was.map_err(ke)?, all.map_err(ke)?, now.map_err(ke)?);
        // a skin of r to r + t over an area A of the cylinder holds A t (1 + t / 2r)
        let t = if outwards { d.abs() } else { -d.abs() };
        let under = all.volume / (d.abs() * (1.0 + t / (2.0 * radius)));
        let volume = (now.volume - was.volume) * d.signum() - all.volume;
        let area = now.area - was.area - all.area + 2.0 * under;
        if volume.abs() > 1e-5 * (was.volume + all.volume) || area.abs() > 1e-5 * (was.area + all.area) {
            return Ok(None);
        }
        let names = self.name(fid, &joined, vec![&b.names, &names])?;
        Ok(Some(BodyState { h: joined.body, names }))
    }

    /// The triangles of a body, seen along `dir`, without the walls that run that way: x and y in
    /// the plane, z the way gone from it.
    fn pad_lines(&mut self, body: BodyH, plane: &Frame3, dir: DVec3, chord: f64) -> FResult<Vec<[DVec3; 3]>> {
        let m = self.kernel.tessellate(body, Quality { chord, angle: 0.2 }).map_err(ke)?;
        let at = |i: u32| {
            let p = DVec3::from(m.positions[i as usize].map(f64::from)) - plane.origin;
            DVec3::new(p.dot(plane.x), p.dot(plane.y), p.dot(dir))
        };
        let mut wall = Vec::new();
        for f in &m.faces {
            wall.push(self.kernel.face_sample(*f).map_err(ke)?.1.dot(dir).abs() < 1e-6);
        }
        // a round side seen edge on in the middle of it is no wall: it has more to it
        for (t, f) in m.indices.chunks_exact(3).zip(&m.tri_face) {
            let [a, b, c] = [at(t[0]), at(t[1]), at(t[2])];
            let n = (b - a).cross(c - a);
            if n.z.abs() > 0.2 * n.length() {
                wall[*f as usize] = false;
            }
        }
        Ok(m.indices.chunks_exact(3).zip(&m.tri_face).filter(|(_, f)| !wall[**f as usize]).map(|(t, _)| [at(t[0]), at(t[1]), at(t[2])]).collect())
    }

    /// A landing `t` thick over each region, its top `at` above the plane. The first wall of the
    /// body met from above is opened there and joined to it by walls round the region.
    #[allow(clippy::too_many_arguments)]
    fn rests(&mut self, st: &mut State, fid: FeatureId, body: BodyId, plane: Frame3, regions: &[PRegion], [t, at, draft]: [f64; 3], side: crate::WallSide, flip: bool) -> FResult<()> {
        if !(0.0..=60f64.to_radians()).contains(&draft) {
            return Err("the draft must be from 0 to 60 degrees".into());
        }
        if !(t > 1e-6) {
            return Err("the thickness must be above zero".into());
        }
        let mut b = st.bodies.get(&body).ok_or_else(|| format!("body {body} is not available"))?.clone();
        let count = self.kernel.solids(b.h).map_err(ke)?.len();
        // heights are above the sketch on the outside of the part
        let up = if flip { -plane.z() } else { plane.z() };
        for r in regions {
            let walls = crate::wall::round_profile(r, t, side)?;
            let whole = PRegion { outer: walls[0].outer.clone(), holes: walls[1..].iter().map(|w| w.holes[0].clone()).collect() };
            let (lo, hi) = self.kernel.bounds(b.h).map_err(ke)?;
            let heights = (0..8).map(|i| (DVec3::new([lo.x, hi.x][i & 1], [lo.y, hi.y][i >> 1 & 1], [lo.z, hi.z][i >> 2]) - plane.origin).dot(up));
            let (under, over) = heights.fold((at - t, at), |(a, b), h| (a.min(h), b.max(h)));
            let (under, over) = (under - 1.0, over + 1.0);
            let column = |e: &mut Self, what: &[PRegion], a: f64, b: f64| {
                let (a, b) = if flip { (-b, -a) } else { (a, b) };
                e.kernel.extrude(&plane, what, a, b).map_err(ke)
            };
            // with a draft: straight in the landing's thickness, and wider the further from it
            let lean = |e: &mut Self, what: &PRegion, from: f64, to: f64| {
                let base = Frame3 { origin: plane.origin + up * from, ..plane };
                let d = if flip { from - to } else { to - from };
                e.kernel.extrude_tapered(&base, std::slice::from_ref(what), d.min(0.0), d.max(0.0), -draft).map_err(|_| "walls that lean this far run into each other: try a smaller draft".to_string())
            };
            let clear = PRegion { outer: walls[0].holes[0].clone(), holes: walls[1..].iter().map(|w| w.outer.clone()).collect() };
            // the walls above the landing, and those under it
            let leaning = if draft > 0.0 {
                let ring = |e: &mut Self, from: f64, to: f64| -> FResult<OpOut> {
                    let (o, i) = (lean(e, &whole, from, to)?, lean(e, &clear, from, to)?);
                    e.boolean(o.body, i.body, BoolOp::Subtract).map_err(ke)
                };
                Some([ring(self, at, over)?, ring(self, at - t, under)?])
            } else {
                None
            };
            let all = if draft > 0.0 {
                let mut a = column(self, std::slice::from_ref(&whole), at - t, at)?;
                for (from, to) in [(at, over), (at - t, under)] {
                    let more = lean(self, &whole, from, to)?;
                    a = self.boolean(a.body, more.body, BoolOp::Union).map_err(ke)?;
                }
                a
            } else {
                column(self, std::slice::from_ref(&whole), under, over)?
            };
            let off = || "the profile must lie over a wall of the body all the way round, with no opening in it there".to_string();
            let solid = self.shared(b.h, all.body)?.ok_or_else(off)?;
            let solid = self.kernel.solids(solid.body).map_err(ke)?;
            let air = self.boolean(all.body, b.h, BoolOp::Subtract).map_err(ke)?;
            let air = self.kernel.solids(air.body).map_err(ke)?;
            // the air above reaches the top of the column, and must not reach its foot
            let reaches = |e: &Self, o: &OpOut, h: f64| -> FResult<bool> {
                for f in e.kernel.faces(o.body).map_err(ke)? {
                    let (p, n) = e.kernel.face_sample(f).map_err(ke)?;
                    if ((p - plane.origin).dot(up) - h).abs() < 1e-6 && n.dot(up).abs() > 1.0 - 1e-9 {
                        return Ok(true);
                    }
                }
                Ok(false)
            };
            let mut above = Vec::new();
            for (i, o) in air.iter().enumerate() {
                if reaches(self, o, over)? {
                    above.push(i);
                }
            }
            let [above] = above[..] else { return Err(off()) };
            if reaches(self, &air[above], under)? {
                return Err(off());
            }
            let touches = |e: &Self, a: &OpOut, b: &OpOut| Ok::<_, String>(e.kernel.distance(a.body, b.body).map_err(ke)?.0 < 1e-6);
            let mut first = Vec::new();
            for s in &solid {
                if touches(self, s, &air[above])? {
                    first.push(s);
                }
            }
            let [wall] = first[..] else { return Err(off()) };

            let mut add = vec![column(self, std::slice::from_ref(&whole), at - t, at)?];
            let mut below = Vec::new();
            for (i, o) in air.iter().enumerate() {
                if i != above && touches(self, o, wall)? {
                    below.push(o.body);
                }
            }
            if below.is_empty() {
                return Err(off());
            }
            // from the wall up to the top of the landing, and down to its underside
            let (up_to, down_to) = match &leaning {
                Some([over, under]) => (under.clone(), over.clone()),
                None => (column(self, &walls, under, at)?, column(self, &walls, at - t, over)?),
            };
            add.extend(self.shared(up_to.body, air[above].body)?);
            for o in below {
                add.extend(self.shared(down_to.body, o)?);
            }
            let round = match &leaning {
                Some(two) => {
                    let mut r = column(self, &walls, at - t, at)?;
                    for w in two {
                        r = self.boolean(r.body, w.body, BoolOp::Union).map_err(ke)?;
                    }
                    r
                }
                None => column(self, &walls, under, over)?,
            };
            let opening = self.boolean(wall.body, round.body, BoolOp::Subtract).map_err(ke)?;
            let mut tools = vec![(opening, BoolOp::Subtract)];
            tools.extend(add.into_iter().map(|a| (a, BoolOp::Union)));
            for (tool, op) in tools {
                let names = self.name(fid, &tool, vec![&b.names])?;
                let out = self.boolean(b.h, tool.body, op).map_err(ke)?;
                let names = self.name(fid, &out, vec![&b.names, &names])?;
                b = BodyState { h: out.body, names };
            }
            if self.kernel.solids(b.h).map_err(ke)?.len() > count {
                return Err("the landing lies beyond the next wall, or the opening cuts the body apart: move the sketch or change the offset".into());
            }
            if self.kernel.check(b.h).is_ok_and(|p| !p.is_empty()) {
                return Err("the rest does not join the body cleanly: move it or change its size".into());
            }
        }
        st.bodies.insert(body, b);
        Ok(())
    }

    /// A body with a prism put on it or cut from it: `region` on `plane`, `half` to either side.
    fn prism(&mut self, fid: FeatureId, on: &BodyState, plane: &Frame3, region: &PRegion, half: f64, op: BoolOp) -> FResult<BodyState> {
        let tool = self.kernel.extrude(plane, std::slice::from_ref(region), -half, half).map_err(ke)?;
        let names = self.name(fid, &tool, vec![])?;
        let out = self.boolean(on.h, tool.body, op).map_err(ke)?;
        let names = self.name(fid, &out, vec![&on.names, &names])?;
        Ok(BodyState { h: out.body, names })
    }

    /// That what was put on a body of so many pieces stands on it and left it sound.
    fn stands(&mut self, h: BodyH, pieces: usize, what: &str) -> FResult<()> {
        if self.kernel.solids(h).map_err(ke)?.len() > pieces {
            return Err(format!("a {what} does not stand on the body: the sketch must lie on it, with its points over material"));
        }
        if self.kernel.check(h).is_ok_and(|p| !p.is_empty()) {
            return Err(format!("the {what} does not join the body cleanly: move it or change its size"));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn snaps(&mut self, st: &mut State, fid: FeatureId, ev: &Evaluated, sketch: FeatureId, points: &[u32], body: BodyId, shape: &Snap, flip: bool, mate: Option<BodyId>) -> FResult<()> {
        let sk = st.sketches.get(&sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
        let ids = centres(&sk.sketch, points);
        if ids.is_empty() {
            return Err("nowhere to put a snap hook: add sketch points (not line ends) or pick some".into());
        }
        if mate == Some(body) {
            return Err("the hook catches in another body than the one it stands on".into());
        }
        let sizes = shape.sizes(|t, angle| if angle { Self::ang(ev, t) } else { Self::len(ev, t) })?;
        sizes.check()?;
        let turn = if shape.turn.trim().is_empty() { 0.0 } else { Self::ang(ev, &shape.turn)? };
        let (arm, room) = (polygon_region(&sizes.profile()), polygon_region(&sizes.room()));
        let up = if flip { -sk.frame.z() } else { sk.frame.z() };
        let x = glam::DQuat::from_axis_angle(up, turn) * sk.frame.x;
        let get = |id: BodyId| st.bodies.get(&id).cloned().ok_or_else(|| format!("body {id} is not available"));
        let mut b = get(body)?;
        let mut other = mate.map(get).transpose()?;
        let pieces = self.kernel.solids(b.h).map_err(ke)?.len();
        for id in ids {
            let p = sk.sketch.pos(id).ok_or_else(|| format!("sketch point {id} does not exist"))?;
            let side = Frame3 { origin: sk.frame.to_world(DVec2::new(p[0], p[1])), x, y: up };
            b = self.prism(fid, &b, &side, &arm, sizes.width / 2.0, BoolOp::Union)?;
            if let Some(o) = &mut other {
                let was = self.kernel.mass(o.h).map_err(ke)?.volume;
                *o = self.prism(fid, o, &side, &room, sizes.width / 2.0 + sizes.gap, BoolOp::Subtract)?;
                if was - self.kernel.mass(o.h).map_err(ke)?.volume < 1e-9 {
                    return Err("a hook does not reach the body it should catch in: move or turn it, or leave that body out".into());
                }
            }
        }
        self.stands(b.h, pieces, "snap hook")?;
        if let (Some(m), Some(o)) = (mate, other) {
            if self.kernel.check(o.h).is_ok_and(|p| !p.is_empty()) {
                return Err("the room for the hook leaves a broken solid: change its size or gap".into());
            }
            st.bodies.insert(m, o);
        }
        st.bodies.insert(body, b);
        Ok(())
    }

    /// The separate solids of a kernel result, each named from `inputs`.
    fn solid_pieces(&mut self, fid: FeatureId, out: &OpOut, inputs: Vec<&Names>) -> FResult<Vec<BodyState>> {
        let names = self.name(fid, out, inputs)?;
        let mut v = Vec::new();
        for p in self.kernel.solids(out.body).map_err(ke)? {
            let n = self.name(fid, &p, vec![&names])?;
            v.push(BodyState { h: p.body, names: n });
        }
        Ok(v)
    }

    /// `a op b` as separate solids; nothing when the result is empty.
    fn bool_pieces(&mut self, fid: FeatureId, a: &BodyState, b: &BodyState, op: BoolOp) -> FResult<Vec<BodyState>> {
        match self.boolean(a.h, b.h, op) {
            Ok(out) => self.solid_pieces(fid, &out, vec![&a.names, &b.names]),
            Err(KernelError::Failed(m)) if m.contains("empty") => Ok(vec![]),
            Err(e) => Err(ke(e)),
        }
    }

    /// Boundary Fill: see [`FeatureKind::BoundaryFill`].
    #[allow(clippy::too_many_arguments)]
    fn boundary_fill(
        &mut self,
        st: &mut State,
        fid: FeatureId,
        tools: &[BodyId],
        planes: &[PlaneRef],
        keep: &[usize],
        op: BodyOp,
        targets: &[BodyId],
        remove_tools: bool,
        status: &mut FeatureStatus,
    ) -> FResult<()> {
        if tools.is_empty() {
            return Err("Boundary Fill needs at least one tool body (planes alone enclose no space)".into());
        }
        let mut tb = Vec::new();
        for t in tools {
            if tb.iter().any(|(id, _)| id == t) {
                continue;
            }
            let b = st.bodies.get(t).ok_or_else(|| format!("body {t} is not available"))?.clone();
            if self.kernel.is_sheet(b.h) {
                return Err(format!("tool {t} is a surface; Boundary Fill takes solid tool bodies"));
            }
            tb.push((*t, b));
        }
        // the space the tools take up, with a margin round it
        let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for (_, b) in &tb {
            let (l, h) = self.kernel.bounds(b.h).map_err(ke)?;
            lo = lo.min(l);
            hi = hi.max(h);
        }
        let margin = 0.1 * (hi - lo).length() + 1.0;
        let (blo, bhi) = (lo - DVec3::splat(margin), hi + DVec3::splat(margin));
        let bx = self
            .kernel
            .primitive(&Primitive::Box { dx: bhi.x - blo.x, dy: bhi.y - blo.y, dz: bhi.z - blo.z }, &Frame3 { origin: blo, ..Frame3::WORLD })
            .map_err(ke)?;
        let bnames = self.name(fid, &bx, vec![])?;
        let world = BodyState { h: bx.body, names: bnames };

        // cells inside the tools: each new tool splits every cell so far into the part inside
        // it and the part outside it, and adds what of it no earlier cell covers
        let mut inside: Vec<BodyState> = Vec::new();
        for (_, t) in &tb {
            let mut next = Vec::new();
            let mut rest = vec![t.clone()];
            for c in &inside {
                next.extend(self.bool_pieces(fid, c, t, BoolOp::Intersect)?);
                next.extend(self.bool_pieces(fid, c, t, BoolOp::Subtract)?);
                let mut r2 = Vec::new();
                for r in &rest {
                    r2.extend(self.bool_pieces(fid, r, c, BoolOp::Subtract)?);
                }
                rest = r2;
            }
            next.extend(rest);
            inside = next;
        }
        // the space outside every tool, inside the margin box
        let mut outside = vec![world];
        for (_, t) in &tb {
            let mut next = Vec::new();
            for o in &outside {
                next.extend(self.bool_pieces(fid, o, t, BoolOp::Subtract)?);
            }
            outside = next;
        }
        // planes cut every cell they cross
        let size = 4.0 * (bhi - blo).length() + 1.0;
        for p in planes {
            let fr = self.plane_frame(p, st, status)?.normalized();
            let centre = (blo + bhi) / 2.0;
            let c = fr.origin + fr.x * (centre - fr.origin).dot(fr.x) + fr.y * (centre - fr.origin).dot(fr.y);
            let mut halves = Vec::new();
            for side in [-1.0, 1.0] {
                let corner = Frame3 { origin: c - fr.x * size / 2.0 - fr.y * size / 2.0 + fr.z() * if side > 0.0 { 0.0 } else { -size }, ..fr };
                let hb = self.kernel.primitive(&Primitive::Box { dx: size, dy: size, dz: size }, &corner).map_err(ke)?;
                let hn = self.name(fid, &hb, vec![])?;
                halves.push(BodyState { h: hb.body, names: hn });
            }
            for set in [&mut inside, &mut outside] {
                let mut next = Vec::new();
                for c in set.iter() {
                    for h in &halves {
                        next.extend(self.bool_pieces(fid, c, h, BoolOp::Intersect)?);
                    }
                }
                *set = next;
            }
        }
        // an empty pocket counts only when it is closed off: clear of the margin box's sides
        let gap = margin * 0.5;
        let mut found: Vec<(BodyState, CellInfo)> = Vec::new();
        for (set, is_in) in [(inside, true), (outside, false)] {
            for c in set {
                let (l, h) = self.kernel.bounds(c.h).map_err(ke)?;
                if !is_in && ((l - blo).min_element() < gap || (bhi - h).min_element() < gap) {
                    continue;
                }
                let m = self.kernel.mass(c.h).map_err(ke)?;
                if m.volume <= 1e-9 {
                    continue;
                }
                found.push((c, CellInfo { centroid: m.centroid, volume: m.volume, about: m.about, inside: is_in }));
            }
        }
        let key = |v: f64| (v * 1e4).round() as i64;
        // centroid order; where two share a centroid, the tool's inside first, then the larger
        found.sort_by_key(|(_, i)| (key(i.centroid.x), key(i.centroid.y), key(i.centroid.z), !i.inside, -key(i.volume)));
        status.cells = found.iter().map(|(_, i)| i.clone()).collect();
        if found.is_empty() {
            return Err("the tools and planes enclose no region".into());
        }
        let mut chosen = Vec::new();
        if keep.is_empty() {
            chosen.extend(found.iter().map(|(c, _)| c.clone()));
        } else {
            for &k in keep {
                let (c, _) = found
                    .get(k.wrapping_sub(1))
                    .ok_or_else(|| format!("there is no cell {k} (the tools and planes make {} cells)", found.len()))?;
                chosen.push(c.clone());
            }
        }
        if remove_tools {
            for (id, _) in &tb {
                if targets.contains(id) {
                    return Err(format!("body {id} is both a tool being removed and a target"));
                }
                st.bodies.remove(id);
            }
        }
        if op == BodyOp::NewBody {
            for c in chosen {
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, c);
            }
            return Ok(());
        }
        // the kept cells together, as one tool
        let mut acc = chosen[0].clone();
        for c in &chosen[1..] {
            let out = self.boolean(acc.h, c.h, BoolOp::Union).map_err(ke)?;
            let names = self.name(fid, &out, vec![&acc.names, &c.names])?;
            acc = BodyState { h: out.body, names };
        }
        let out = OpOut { body: acc.h, lineage: Lineage { faces: self.kernel.faces(acc.h).map_err(ke)?.into_iter().map(|f| (f, vec![Parent::Face(f)])).collect() }, warnings: vec![] };
        let names = self.name(fid, &out, vec![&acc.names])?;
        self.apply_op(st, fid, op, out, names, targets, status)
    }

    /// Applies a tool body made by feature `fid` with `op` to the state.
    /// The objects of a geometric pattern, made as one body and put to the face's.
    #[allow(clippy::too_many_arguments)]
    fn graded(&mut self, st: &mut State, fid: FeatureId, face: &FaceRef, mut l: crate::graded::Layout, depth: Option<f64>, op: BodyOp, status: &mut FeatureStatus) -> FResult<()> {
        let h = self.face(st, face, status)?;
        let info = self.kernel.face_info(h).map_err(ke)?;
        if info.kind != construct_geom::SurfaceKind::Plane {
            return Err("a geometric pattern goes on a flat face".into());
        }
        let body = st.bodies.get(&face.body).ok_or_else(|| format!("body {} is not available", face.body))?.h;
        let out = info.normal.normalize();
        let fr = face_frame(info.point, out);
        let edges = self.kernel.face_edges(h).map_err(ke)?;
        // curves as chords, and that much more room to them
        let mut sides = vec![];
        let mut chords = |p: Vec<DVec2>| sides.extend(p.windows(2).map(|w| (w[0], w[1])));
        let mut near = 0.0f64;
        let mut arc = |c: DVec2, r: f64, a: f64, b: f64| -> Vec<DVec2> {
            near = near.max(1e-3);
            let step = 2.0 * (1.0 - (1e-3 / r).min(0.5)).acos();
            let n = ((b - a) / step).ceil().clamp(8.0, 4000.0) as usize;
            (0..=n).map(|i| c + DVec2::from_angle(a + (b - a) * i as f64 / n as f64) * r).collect()
        };
        let mut loose = false;
        for p in self.kernel.project_edges(&edges, &fr).map_err(ke)? {
            use construct_geom::Projected2 as P;
            chords(match p {
                P::Line(a, b) => vec![a, b],
                P::Arc { c, r, a0, a1 } => arc(c, r, a0, a1),
                P::Circle { c, r } => arc(c, r, 0.0, std::f64::consts::TAU),
                P::Chain(p) => { loose = true; p }
            });
        }
        l.margin += if loose { 0.01 } else { near };
        let places = crate::graded::place(&l, &sides)?;
        let regions: Vec<PRegion> = places.iter().zip(0..).map(|(o, i)| l.object.region(o, i * 8)).collect();
        // out of the face, or down into it
        let up = matches!(op, BodyOp::Join | BodyOp::NewBody);
        let (from, to) = match depth {
            Some(d) if !(d > 0.0) => return Err("the depth has to be more than nothing".into()),
            Some(d) => if up { (0.0, d) } else { (-d, 0.0) },
            None if up => return Err("objects that stand on the face need a height".into()),
            None => {
                let (lo, hi) = self.kernel.bounds(body).map_err(ke)?;
                let deep = (0..8).map(|i| DVec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z })).map(|c| (info.point - c).dot(out)).fold(0.0, f64::max);
                (-deep - 1.0, 0.0)
            }
        };
        let made = self.kernel.extrude(&fr, &regions, from, to).map_err(ke)?;
        let names = self.name(fid, &made, vec![])?;
        self.apply_op(st, fid, op, made, names, &[face.body], status)?;
        let (a, b) = places.iter().map(|o| o.size).fold((f64::INFINITY, 0.0f64), |(a, b), s| (a.min(s), b.max(s)));
        status.notes.push(format!("{} objects, {a:.3} to {b:.3} mm", places.len()));
        Ok(())
    }

    fn apply_op(
        &mut self,
        st: &mut State,
        fid: FeatureId,
        op: BodyOp,
        tool: OpOut,
        tool_names: Arc<Names>,
        targets: &[BodyId],
        status: &mut FeatureStatus,
    ) -> FResult<()> {
        status.warnings.extend(tool.warnings.iter().cloned());
        let Some(bop) = op.bool_op() else {
            let id = Self::new_body_id(st, fid);
            st.bodies.insert(
                id,
                BodyState {
                    h: tool.body,
                    names: tool_names,
                },
            );
            return Ok(());
        };
        let mut targets: Vec<BodyId> = targets.to_vec();
        if targets.is_empty() {
            targets = match op {
                BodyOp::Join => st.bodies.keys().last().copied().into_iter().collect(),
                _ => st.bodies.keys().copied().collect(),
            };
        }
        if targets.is_empty() {
            if op == BodyOp::Join {
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(
                    id,
                    BodyState {
                        h: tool.body,
                        names: tool_names,
                    },
                );
                return Ok(());
            }
            return Err(format!(
                "{} needs a body to act on, and there is none",
                op.label()
            ));
        }
        for t in &targets {
            if !st.bodies.contains_key(t) {
                return Err(format!("target body {t} is not available"));
            }
        }
        if op == BodyOp::Join {
            let first = targets[0];
            let mut acc = st.bodies[&first].clone();
            let mut tool_state = BodyState {
                h: tool.body,
                names: tool_names,
            };
            for (i, t) in targets.iter().enumerate() {
                let other = if i == 0 {
                    tool_state.clone()
                } else {
                    st.bodies.remove(t).unwrap()
                };
                let out = self.boolean(acc.h, other.h, bop).map_err(ke)?;
                status.warnings.extend(out.warnings.iter().cloned());
                let names = self.name(fid, &out, vec![&acc.names, &other.names])?;
                acc = BodyState { h: out.body, names };
                tool_state = acc.clone();
            }
            st.bodies.insert(first, acc);
            return Ok(());
        }
        let tool_box = self.kernel.bounds(tool.body).ok();
        let mut changed = 0;
        for t in targets {
            let b = st.bodies[&t].clone();
            if let (Some(tb), Ok(bb)) = (&tool_box, self.kernel.bounds(b.h))
                && op == BodyOp::Cut
                && !boxes_overlap(tb, &bb)
            {
                continue;
            }
            match self.boolean(b.h, tool.body, bop) {
                Ok(out) => {
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&b.names, &tool_names])?;
                    st.bodies.insert(t, BodyState { h: out.body, names });
                    changed += 1;
                }
                Err(KernelError::Failed(m)) if m.contains("empty") => {
                    if op == BodyOp::Intersect || op == BodyOp::Cut {
                        st.bodies.remove(&t);
                        status
                            .warnings
                            .push(format!("body {t} was entirely removed"));
                        changed += 1;
                    }
                }
                Err(e) => return Err(ke(e)),
            }
        }
        if changed == 0 && op == BodyOp::Cut {
            status
                .warnings
                .push("the cut did not touch any body".into());
        }
        Ok(())
    }

    fn regions(
        &self,
        st: &State,
        sketch: FeatureId,
        keys: &[String],
    ) -> FResult<(Frame3, Vec<PRegion>)> {
        let s = st
            .sketches
            .get(&sketch)
            .ok_or_else(|| format!("sketch {sketch} is not available"))?;
        let chosen: Vec<&Region> = if keys.is_empty() {
            s.regions.iter().collect()
        } else {
            let mut v = Vec::new();
            for k in keys {
                match s.shapes.chosen(keys).find(|r| &r.key == k) {
                    Some(r) => v.push(r),
                    None => {
                        return Err(format!(
                            "profile {k} no longer exists in the sketch (its shape changed); reselect it"
                        ));
                    }
                }
            }
            v
        };
        if chosen.is_empty() && !s.shapes.open.is_empty() {
            return Err("the curves of the sketch meet at branches, so it has no profile that is meant by itself: click the shapes between them that you want".into());
        }
        if chosen.is_empty() {
            return Err("the sketch has no closed profile (Extrude can make a thin wall along open lines)".into());
        }
        Ok((s.frame, chosen.iter().map(|r| to_pregion(r)).collect()))
    }

    /// What an Extrude or Revolve sweeps: each face's own outline when faces are given, else
    /// the sketch's chosen profiles. Records the first one's centre and normal in the status.
    fn profile_sets(&mut self, st: &State, sketch: FeatureId, keys: &[String], faces: &[FaceRef], status: &mut FeatureStatus) -> FResult<Vec<(Frame3, Vec<PRegion>)>> {
        if faces.is_empty() {
            if sketch.0 == 0 {
                return Err("pick a flat face or a sketch profile".into());
            }
            return Ok(vec![self.regions(st, sketch, keys)?]);
        }
        let mut v = Vec::new();
        for f in faces {
            let h = self.face(st, f, status)?;
            let info = self.kernel.face_info(h).map_err(ke)?;
            if info.kind != SurfaceKind::Plane {
                return Err(format!("face {} is curved; pick a flat face (Press Pull and Thicken take curved ones)", f.name));
            }
            if v.is_empty() {
                status.anchor = Some((info.centroid, info.normal.normalize()));
            }
            let frame = face_frame(info.point, info.normal);
            let edges = self.kernel.face_edges(h).map_err(ke)?;
            let proj: Vec<_> = self.kernel.project_edges(&edges, &frame).map_err(ke)?.iter().map(to_proj).collect();
            let mut s = construct_sketch::Sketch2d::default();
            construct_sketch::import::add_projected(&mut s, &proj);
            let (regions, _) = s.regions();
            // every edge is the face's own, so it is the region with the widest outline. (Not the
            // one round `face_sample`, which can lie in an opening of the face.)
            let r = regions
                .iter()
                .max_by(|a, b| a.outer.signed_area().abs().total_cmp(&b.outer.signed_area().abs()))
                .ok_or_else(|| format!("the outline of face {} does not close", f.name))?;
            v.push((frame, vec![to_pregion(r)]));
        }
        Ok(v)
    }

    fn run(
        &mut self,
        doc: &Document,
        ev: &Evaluated,
        f: &Feature,
        st: &mut State,
        status: &mut FeatureStatus,
    ) -> FResult<()> {
        let fid = f.id;
        match &f.kind {
            FeatureKind::Sketch { plane, sketch, projected } => {
                let frame = self.plane_frame(plane, st, status)?;
                let mut s = sketch.clone();
                let mut proj = Vec::new();
                let mut cut = Vec::new();
                let mut whole: Option<Arc<SolvedSketch>> = None;
                if !projected.is_empty() {
                    let mut edges = Vec::new();
                    for r in projected {
                        match r {
                            ProjectRef::Edge(e) => edges.push(self.seen_edge(st, e, status)?),
                            ProjectRef::Face(f) => {
                                let h = self.seen_face(st, f, status)?;
                                edges.extend(self.kernel.face_edges(h).map_err(ke)?);
                            }
                            ProjectRef::Derived { derive, sketch } => {
                                let b = st.brought.get(derive).ok_or("the Derive this sketch is of is not available")?;
                                let s = b.sketches.get(&sketch.0).ok_or("the sketch is not in the derived design any more")?;
                                if whole.replace(s.clone()).is_some() {
                                    return Err("a sketch can bring one sketch of another design, not two".into());
                                }
                            }
                            ProjectRef::MeshSection { body, offset, tolerance } => {
                                let m = st.meshes.get(body).ok_or_else(|| format!("{body} is not a mesh body"))?;
                                let (off, tol) = (Self::len(ev, offset)?, Self::len(ev, tolerance)?);
                                if tol <= 0.0 {
                                    return Err("the section's tolerance must be above zero".into());
                                }
                                let tm = construct_mesh::TriMesh { positions: m.positions.clone(), indices: m.indices.clone() };
                                let lines = construct_mesh::groups::section(&tm, frame.origin + frame.z() * off, frame.x, frame.y);
                                if lines.is_empty() {
                                    status.warnings.push("the mesh does not reach the cut: change its height or the plane".into());
                                }
                                for piece in lines.iter().flat_map(|l| construct_mesh::groups::fit(l, tol)) {
                                    use construct_mesh::groups::Piece;
                                    use construct_sketch::import::Proj;
                                    cut.push(match piece {
                                        Piece::Line(a, b) => Proj::Line(a, b),
                                        Piece::Arc(c, r, a, b) => Proj::Arc(c, r, a, b),
                                        Piece::Circle(c, r) => Proj::Circle(c, r),
                                    });
                                }
                            }
                        }
                    }
                    edges.sort_unstable();
                    edges.dedup();
                    proj = self.kernel.project_edges(&edges, &frame).map_err(ke)?;
                }
                let eval = |t: &str, angle: bool| -> Result<f64, String> {
                    ev.eval_field(t, if angle { Dim::ANGLE } else { Dim::LENGTH })
                        .map_err(|e| e.to_string())
                };
                let report = construct_sketch::solve::solve(&mut s, &eval);
                if let Some(w) = whole {
                    construct_sketch::import::add_derived(&mut s, &w.sketch)?;
                }
                let mut items: Vec<_> = proj.iter().map(to_proj).collect();
                items.append(&mut cut);
                if !items.is_empty() {
                    construct_sketch::import::add_projected(&mut s, &items);
                }
                match &report.status {
                    construct_sketch::SolveStatus::Conflicting => status
                        .errors
                        .push(format!("conflicting constraints: {:?}", report.conflicting)),
                    construct_sketch::SolveStatus::InvalidDimension => {
                        for (id, e) in &report.dimension_errors {
                            status.errors.push(format!("dimension {id}: {e}"));
                        }
                    }
                    _ => {}
                }
                let shapes = s.shapes();
                let (regions, issues) = (shapes.regions.clone(), shapes.issues.clone());
                for i in &issues {
                    status.warnings.push(i.to_string());
                }
                st.sketches.insert(
                    fid,
                    Arc::new(SolvedSketch {
                        frame,
                        sketch: s,
                        report,
                        regions,
                        shapes,
                        issues,
                    }),
                );
            }
            FeatureKind::ConstructionAxis { def } => {
                let ax = match def {
                    AxisDef::TwoPoints(..) | AxisDef::Points(..) => {
                        let (pa, pb) = match def {
                            AxisDef::Points(a, b) => (self.spot(a, ev, st, status)?, self.spot(b, ev, st, status)?),
                            AxisDef::TwoPoints(a, b) => (Self::point3(ev, a)?, Self::point3(ev, b)?),
                            _ => unreachable!(),
                        };
                        if (pb - pa).length() < 1e-9 {
                            return Err("the two points are the same".into());
                        }
                        (pa, (pb - pa).normalize())
                    }
                    AxisDef::Along(a) => self.axis(a, st, status)?,
                    AxisDef::ThroughFace(f) => {
                        let fi = self.kernel.face_info(self.seen_face(st, f, status)?).map_err(ke)?;
                        let (o, d, _) = fi.axis.ok_or("the face has no axis: pick a cylindrical, conical, spherical or toroidal face")?;
                        (o, d.normalize())
                    }
                    AxisDef::NormalToFace(f) => {
                        let fi = self.kernel.face_info(self.seen_face(st, f, status)?).map_err(ke)?;
                        if fi.kind != SurfaceKind::Plane {
                            return Err("pick a flat face".into());
                        }
                        (fi.centroid, fi.normal.normalize())
                    }
                    AxisDef::PlanesIntersect(p, q) => {
                        let (f1, f2) = (self.plane_frame(p, st, status)?, self.plane_frame(q, st, status)?);
                        let (n1, n2) = (f1.z().normalize(), f2.z().normalize());
                        let d = n1.cross(n2);
                        if d.length() < 1e-9 {
                            return Err("the planes are parallel".into());
                        }
                        let (h1, h2) = (n1.dot(f1.origin), n2.dot(f2.origin));
                        let p0 = (n2.cross(d) * h1 + d.cross(n1) * h2) / d.length_squared();
                        (p0, d.normalize())
                    }
                };
                st.axes.insert(fid, ax);
            }
            FeatureKind::ConstructionPoint { def } => {
                let p = match def {
                    PointDef::On(on) => self.spot(on, ev, st, status)?,
                    PointDef::Axes(a, b) => {
                        let ((p, u), (q, v)) = (self.axis(a, st, status)?, self.axis(b, st, status)?);
                        let (u, v) = (u.normalize(), v.normalize());
                        let n = u.cross(v);
                        if n.length() < 1e-9 {
                            return Err("the two lines run the same way: they do not meet in a point".into());
                        }
                        let apart = (q - p).dot(n.normalize()).abs();
                        if apart > 1e-6 {
                            return Err(format!("the two lines pass each other {apart:.4} mm apart"));
                        }
                        p + u * (q - p).cross(v).dot(n) / n.length_squared()
                    }
                    PointDef::Planes(a, b, c) => {
                        let f = [self.plane_frame(a, st, status)?, self.plane_frame(b, st, status)?, self.plane_frame(c, st, status)?];
                        let n = f.map(|f| f.z().normalize());
                        let det = n[0].dot(n[1].cross(n[2]));
                        if det.abs() < 1e-9 {
                            return Err("the three planes do not meet in one point".into());
                        }
                        let h = [0, 1, 2].map(|i| n[i].dot(f[i].origin));
                        (n[1].cross(n[2]) * h[0] + n[2].cross(n[0]) * h[1] + n[0].cross(n[1]) * h[2]) / det
                    }
                    PointDef::Through(a, p) => {
                        let ((o, d), f) = (self.axis(a, st, status)?, self.plane_frame(p, st, status)?);
                        let (d, n) = (d.normalize(), f.z().normalize());
                        if d.dot(n).abs() < 1e-9 {
                            return Err("the line runs along the plane".into());
                        }
                        o + d * (f.origin - o).dot(n) / d.dot(n)
                    }
                    PointDef::AlongPath { path, at } => self.on_path(ev, st, path, at, status)?.1,
                };
                st.points.insert(fid, p);
            }
            FeatureKind::ConstructionPlaneBy { def } => {
                let fr = match def {
                    PlaneDef::ThreePoints(..) | PlaneDef::Points(..) => {
                        let (pa, pb, pc) = match def {
                            PlaneDef::Points(a, b, c) => (self.spot(a, ev, st, status)?, self.spot(b, ev, st, status)?, self.spot(c, ev, st, status)?),
                            PlaneDef::ThreePoints(a, b, c) => (Self::point3(ev, a)?, Self::point3(ev, b)?, Self::point3(ev, c)?),
                            _ => unreachable!(),
                        };
                        let n = (pb - pa).cross(pc - pa);
                        if n.length() < 1e-9 {
                            return Err("the three points are in a line".into());
                        }
                        let x = (pb - pa).normalize();
                        Frame3 { origin: pa, x, y: n.normalize().cross(x) }
                    }
                    PlaneDef::AtAngle { axis, reference, angle } => {
                        let (o, d) = self.axis(axis, st, status)?;
                        let rf = self.plane_frame(reference, st, status)?;
                        let a = Self::ang(ev, angle)?;
                        // the in-reference direction square to the axis, turned about the axis
                        let mut u = rf.z().cross(d);
                        if u.length() < 1e-9 {
                            u = d.any_orthonormal_vector();
                        }
                        let u = u.normalize();
                        let r = glam::DQuat::from_axis_angle(d.normalize(), a) * u;
                        Frame3 { origin: o, x: d.normalize(), y: r }
                    }
                    PlaneDef::Midplane(p, q) => {
                        let (f1, f2) = (self.plane_frame(p, st, status)?, self.plane_frame(q, st, status)?);
                        let (n1, mut n2) = (f1.z().normalize(), f2.z().normalize());
                        if n1.dot(n2) < 0.0 {
                            n2 = -n2;
                        }
                        if n1.cross(n2).length() < 1e-9 {
                            f1.translated(n1 * (f2.origin - f1.origin).dot(n1) / 2.0)
                        } else {
                            // planes that meet: the bisector of the angle between them, through
                            // the line where they cross (the narrower of the two bisectors)
                            let d = n1.cross(n2);
                            let (h1, h2) = (n1.dot(f1.origin), n2.dot(f2.origin));
                            let p0 = (n2.cross(d) * h1 + d.cross(n1) * h2) / d.length_squared();
                            let (d, n) = (d.normalize(), (n1 + n2).normalize());
                            Frame3 { origin: p0, x: d, y: n.cross(d) }
                        }
                    }
                    PlaneDef::Tangent { face, reference, angle } => {
                        let fi = self.kernel.face_info(self.face(st, face, status)?).map_err(ke)?;
                        if fi.kind != SurfaceKind::Cylinder {
                            return Err("a tangent plane needs a cylindrical face".into());
                        }
                        let (o, d, r) = fi.axis.ok_or("the cylinder has no axis")?;
                        let d = d.normalize();
                        let rf = self.plane_frame(reference, st, status)?;
                        let a = Self::ang(ev, angle)?;
                        // the side of the cylinder facing along the reference's normal, turned
                        let mut u = rf.z() - d * rf.z().dot(d);
                        if u.length() < 1e-9 {
                            u = d.any_orthonormal_vector();
                        }
                        let radial = glam::DQuat::from_axis_angle(d, a) * u.normalize();
                        // the touching line passes through the face's own height along the axis
                        let along = (fi.centroid - o).dot(d);
                        Frame3 { origin: o + d * along + radial * r, x: d, y: radial.cross(d) }
                    }
                    PlaneDef::AlongPath { path, at } => {
                        let (frame, o, tw) = self.on_path(ev, st, path, at, status)?;
                        let nz = frame.z().normalize();
                        Frame3 { origin: o, x: nz, y: tw.cross(nz) }
                    }
                };
                st.planes.insert(fid, fr);
            }
            FeatureKind::ConstructionPlane { base, offset } => {
                let fr = self.plane_frame(base, st, status)?;
                let d = Self::len(ev, offset)?;
                st.planes.insert(fid, fr.translated(fr.z() * d));
            }
            FeatureKind::SurfacePrimitive { kind, plane, origin } => {
                let fr = self.plane_frame(plane, st, status)?;
                let at = Self::placed(ev, &fr, origin)?.normalized();
                let z = at.z();
                // the profile that is turned about the upright axis, out along x and up along z
                // (about -z, so that the surface faces out)
                let up = Frame3 { origin: at.origin, x: at.x, y: z };
                let line = |a: DVec2, b: DVec2, tag| PSeg::Line { a, b, tag };
                let turn = |k: &mut dyn KernelSession, s: PSeg| k.sheet_revolve(&up, &[s], at.origin, -z, std::f64::consts::TAU);
                let out = match Self::sized(ev, kind)? {
                    Primitive::Box { dx, dy, dz } => {
                        let c = [DVec2::ZERO, DVec2::new(dx, 0.0), DVec2::new(dx, dy), DVec2::new(0.0, dy)];
                        let chain: Vec<PSeg> = (0..4).map(|i| line(c[i], c[(i + 1) % 4], i as u32 + 1)).collect();
                        self.kernel.sheet_extrude(&at, &chain, 0.0, dz)
                    }
                    Primitive::Cylinder { r, h } => self.kernel.sheet_extrude(&at, &[PSeg::Circle { c: DVec2::ZERO, r, tag: 1 }], 0.0, h),
                    Primitive::Sphere { r } => turn(self.kernel.as_mut(), PSeg::Arc { c: DVec2::ZERO, r, a0: -std::f64::consts::FRAC_PI_2, a1: std::f64::consts::FRAC_PI_2, tag: 1 }),
                    Primitive::Cone { r1, r2, h } => {
                        if r1 < 0.0 || r2 < 0.0 || r1 + r2 <= 0.0 {
                            return Err("a cone needs a radius at one end at least".into());
                        }
                        turn(self.kernel.as_mut(), line(DVec2::new(r1, 0.0), DVec2::new(r2, h), 1))
                    }
                    Primitive::Torus { major, minor } => {
                        if minor >= major {
                            return Err("the minor radius must be smaller than the major radius".into());
                        }
                        turn(self.kernel.as_mut(), PSeg::Circle { c: DVec2::new(major, 0.0), r: minor, tag: 1 })
                    }
                }
                .map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::Form { cage, plane, op, targets } => {
                let at = self.plane_frame(plane, st, status)?;
                cage.check()?;
                let pieces = cage.pieces();
                for (piece, of) in &pieces {
                    let made = construct_form::patches(piece)?;
                    let work = construct_geom::Patchwork {
                        points: made.points.iter().map(|p| at.to_world(p.truncate()) + at.z() * p.z).collect(),
                        curves: made.curves.iter().map(|(e, c)| (e.map(|x| x as usize), c.iter().map(|p| at.to_world(p.truncate()) + at.z() * p.z).collect())).collect(),
                        faces: made.faces.iter().map(|f| construct_geom::PatchFace { spans: [f.spans; 2], net: f.net.iter().map(|p| at.to_world(p.truncate()) + at.z() * p.z).collect(), sides: f.sides }).collect(),
                    };
                    let mut out = self.kernel.patchwork(&work).map_err(ke)?;
                    // by the face of the cage; the parts of one with other than four sides are numbered
                    for ((_, from), f) in out.lineage.faces.iter_mut().zip(&made.faces) {
                        *from = vec![construct_geom::Parent::Role(format!("form{}", of[f.of as usize] + 1))];
                    }
                    let names = self.name(fid, &out, vec![])?;
                    if self.kernel.is_sheet(out.body) {
                        if *op != BodyOp::NewBody {
                            return Err("the form is open: a surface is a body of its own (New Body), or close it first".into());
                        }
                    }
                    self.apply_op(st, fid, *op, out, names, targets, status)?;
                }
            }
            FeatureKind::Primitive {
                kind,
                plane,
                origin,
                op,
                targets,
            } => {
                let fr = self.plane_frame(plane, st, status)?;
                let at = Self::placed(ev, &fr, origin)?;
                let prim = Self::sized(ev, kind)?;
                let out = self.kernel.primitive(&prim, &at).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::Extrude { sketch, profiles, extent, op, targets, taper, faces, wall } => {
                let sets = match wall {
                    None => self.profile_sets(st, *sketch, profiles, faces, status)?,
                    Some(w) => {
                        let t = Self::len(ev, &w.thickness)?;
                        if t < 1e-6 {
                            return Err("the wall thickness must be positive".into());
                        }
                        let open = st.sketches.get(sketch).filter(|s| faces.is_empty() && profiles.is_empty() && s.regions.is_empty());
                        if let Some(sk) = open {
                            let mut walls = Vec::new();
                            for g in connected_curves(&sk.sketch, &all_if_empty(&sk.sketch, &[])) {
                                let chain: Vec<PSeg> = sk.sketch.chain(&g)?.iter().map(to_pseg).collect();
                                walls.push(crate::wall::along_chain(&chain, t, w.side)?);
                            }
                            if walls.is_empty() {
                                return Err("the sketch has no lines to make a wall along".into());
                            }
                            vec![(sk.frame, walls)]
                        } else {
                            let mut v = self.profile_sets(st, *sketch, profiles, faces, status)?;
                            for (_, regions) in &mut v {
                                let mut walls = Vec::new();
                                for r in regions.iter() {
                                    walls.extend(crate::wall::round_profile(r, t, w.side)?);
                                }
                                *regions = walls;
                            }
                            v
                        }
                    }
                };
                let targets = &face_targets(*op, targets, faces);
                let taper = if taper.trim().is_empty() { 0.0 } else { Self::ang(ev, taper)? };
                let span = match extent {
                    Extent::ToFace { .. } => (0.0, 0.0),
                    Extent::Distance(d) => (0.0, Self::len(ev, d)?),
                    Extent::Symmetric(d) => {
                        let d = Self::len(ev, d)?;
                        (-d / 2.0, d / 2.0)
                    }
                    Extent::TwoSides(a, b) => (-Self::len(ev, b)?, Self::len(ev, a)?),
                };
                const THICK: &str = "the wall is too thick for this profile: it would run into itself";
                let no = |e| {
                    let m = ke(e);
                    if wall.is_some() && m.contains("crosses itself") { THICK.to_string() } else { m }
                };
                let mut tools = Vec::new();
                for (frame, regions) in &sets {
                    tools.push(if let Extent::ToFace { face, reverse } = extent {
                        let h = self.seen_face(st, face, status)?;
                        self.kernel.extrude_to_faces(frame, regions, &[h], *reverse, taper).map_err(no)?
                    } else {
                        if (span.1 - span.0).abs() < 1e-9 {
                            return Err("the extrude distance is zero".into());
                        }
                        self.kernel.extrude_tapered(frame, regions, span.0, span.1, taper).map_err(no)?
                    });
                }
                // leaning sides that meet below the end, or walls that lie over each other, give
                // a solid that passes through itself
                if (taper != 0.0 || wall.is_some()) && tools.iter().any(|t| self.kernel.check(t.body).is_ok_and(|p| !p.is_empty())) {
                    return Err(if taper != 0.0 { "the leaning sides run into each other: use a smaller taper or a shorter distance" } else { THICK }.into());
                }
                for out in tools {
                    let names = self.name(fid, &out, vec![])?;
                    self.apply_op(st, fid, *op, out, names, targets, status)?;
                }
            }
            FeatureKind::Revolve { sketch, profiles, axis, angle, op, targets, faces } => {
                let sets = self.profile_sets(st, *sketch, profiles, faces, status)?;
                let targets = &face_targets(*op, targets, faces);
                let (o, d) = self.axis(axis, st, status)?;
                let start = if faces.is_empty() {
                    let s = &st.sketches[sketch];
                    let (mut c, mut area) = (DVec2::ZERO, 0.0);
                    for r in s.shapes.chosen(profiles) {
                        c += DVec2::from(r.centroid) * r.area;
                        area += r.area;
                    }
                    s.frame.to_world(c / area)
                } else {
                    status.anchor.ok_or("no face to revolve")?.0
                };
                status.spin = Some((o, d, start));
                let a = Self::ang(ev, angle)?;
                if a.abs() < 1e-9 || a.abs() > std::f64::consts::TAU + 1e-9 {
                    return Err("the revolve angle must be between 0 and 360 degrees".into());
                }
                let mut tools = Vec::new();
                for (frame, regions) in &sets {
                    if d.dot(frame.z()).abs() > 1e-6 || (o - frame.origin).dot(frame.z()).abs() > 1e-6 {
                        return Err(if faces.is_empty() { "the revolve axis must lie in the sketch plane" } else { "the revolve axis must lie in the face's plane (one of its straight edges will do)" }.into());
                    }
                    tools.push(self.kernel.revolve(frame, regions, o, if a < 0.0 { -d } else { d }, a.abs()).map_err(ke)?);
                }
                for out in tools {
                    let names = self.name(fid, &out, vec![])?;
                    self.apply_op(st, fid, *op, out, names, targets, status)?;
                }
            }
            FeatureKind::Fillet { how, .. } if !how.full.is_empty() => {
                let mut by_body: BTreeMap<BodyId, Vec<FaceH>> = BTreeMap::new();
                for r in &how.full {
                    by_body.entry(r.body).or_default().push(self.face(st, r, status)?);
                }
                for (bid, faces) in by_body {
                    let b = st.bodies[&bid].clone();
                    let out = self.kernel.full_rounds(b.h, &faces, how.other).map_err(ke)?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::Fillet { edges, radius, radius_end, how } if *how != crate::RoundHow::default() => {
                if !radius_end.trim().is_empty() {
                    return Err("a radius that changes along its edges is made alone: take out the other edges and kinds".into());
                }
                let mut by_body: BTreeMap<BodyId, Vec<construct_geom::RoundSet>> = BTreeMap::new();
                let first = std::iter::once((edges, radius, &how.kind));
                for (n, (edges, size, kind)) in first.chain(how.sets.iter().map(|s| (&s.edges, &s.size, &s.kind))).enumerate() {
                    if edges.is_empty() {
                        return Err(if n == 0 { "no edges selected".into() } else { format!("set {} has no edges yet: click some, or remove it", n + 1) });
                    }
                    let size = Self::len(ev, size)?;
                    let (round, flip) = match kind {
                        crate::RoundKind::Radius => (construct_geom::EdgeRound::Ball(size), false),
                        crate::RoundKind::Chord => (construct_geom::EdgeRound::Chord(size), false),
                        crate::RoundKind::Sides { second, rho, flip } => {
                            let rho = (!rho.trim().is_empty()).then(|| ev.eval_field(rho, Dim::NONE).map_err(|e| format!("'{rho}': {e}"))).transpose()?;
                            if rho.is_some_and(|r| !(r > 0.0 && r < 1.0)) {
                                return Err("rho must be between 0 and 1".into());
                            }
                            (construct_geom::EdgeRound::Sides { near: size, far: Self::len(ev, second)?, rho }, *flip)
                        }
                    };
                    let mut own: BTreeMap<BodyId, Vec<EdgeH>> = BTreeMap::new();
                    for e in edges {
                        own.entry(e.body).or_default().push(self.edge(st, e, status)?);
                    }
                    for (b, edges) in own {
                        by_body.entry(b).or_default().push(construct_geom::RoundSet { edges, how: round, flip });
                    }
                }
                for (bid, sets) in by_body {
                    let b = st.bodies[&bid].clone();
                    let out = self.kernel.round_edges(b.h, &sets, how.rolling).map_err(ke)?;
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::Fillet { edges, radius, .. }
            | FeatureKind::Chamfer {
                edges,
                distance: radius,
                ..
            } => {
                let r = Self::len(ev, radius)?;
                if r <= 0.0 {
                    return Err("the size must be positive".into());
                }
                // the variable radius's end, or the unequal chamfer's second size
                let second: Option<construct_geom::ChamferSecond> = match &f.kind {
                    FeatureKind::Chamfer { kind: crate::ChamferType::TwoDistances, second, .. } => {
                        Some(construct_geom::ChamferSecond::Distance(Self::len(ev, second)?))
                    }
                    FeatureKind::Chamfer { kind: crate::ChamferType::DistanceAngle, second, .. } => {
                        Some(construct_geom::ChamferSecond::Angle(Self::ang(ev, second)?))
                    }
                    _ => None,
                };
                let r_end = match &f.kind {
                    FeatureKind::Fillet { radius_end, .. } if !radius_end.trim().is_empty() => Some(Self::len(ev, radius_end)?),
                    _ => None,
                };
                let flip = matches!(f.kind, FeatureKind::Chamfer { flip: true, .. });
                if edges.is_empty() {
                    return Err("no edges selected".into());
                }
                let mut by_body: BTreeMap<BodyId, Vec<EdgeH>> = BTreeMap::new();
                for e in edges {
                    let h = self.edge(st, e, status)?;
                    by_body.entry(e.body).or_default().push(h);
                }
                for (bid, hs) in by_body {
                    let b = st.bodies[&bid].clone();
                    let out = if matches!(f.kind, FeatureKind::Fillet { .. }) {
                        match r_end {
                            Some(r1) if (r1 - r).abs() > 1e-12 => self.kernel.fillet_variable(b.h, &hs, r, r1),
                            _ => self.kernel.fillet(b.h, &hs, r),
                        }
                    } else {
                        match second {
                            Some(s2) => self.kernel.chamfer_asym(b.h, &hs, r, s2, flip),
                            None => self.kernel.chamfer(b.h, &hs, r),
                        }
                    }
                    .map_err(ke)?;
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::Align { body, with, from, to, flush, slide, offset, angle } => {
                if !matches!(from, AlignOn::Face(_) | AlignOn::Edge { .. } | AlignOn::Corner { .. }) || from.body() != Some(*body) {
                    return Err("what is moved must be on the moving body".into());
                }
                if to.body().is_some_and(|b| b == *body || with.contains(&b)) {
                    return Err("the target must be on another body than those that move".into());
                }
                Self::may_move(doc, &[&[*body], with.as_slice()].concat())?;
                let off = if offset.trim().is_empty() { 0.0 } else { Self::len(ev, offset)? };
                let ang = if angle.trim().is_empty() { 0.0 } else { Self::ang(ev, angle)? };
                let ((p, u), (q, v)) = (self.align_on(from, ev, st, status)?, self.align_on(to, ev, st, status)?);
                let m = match (u, v) {
                    (Some(u), Some(v)) if !*slide => align_matrix(p, u, q, v, *flush, off, ang),
                    _ => match v.or(u) {
                        Some(d) => DMat4::from_translation(q + d * off - p),
                        None if off != 0.0 => return Err("two points have no direction to keep an offset along: set it to 0".into()),
                        None => DMat4::from_translation(q - p),
                    },
                };
                for body in std::iter::once(body).chain(with).collect::<BTreeSet<_>>() {
                    if let Some(mesh) = st.meshes.get_mut(body) {
                        *mesh = Arc::new(mesh.transformed(&m));
                        st.shift(*body, &m);
                        continue;
                    }
                    let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                    let out = self.kernel.transform(b.h, &m).map_err(ke)?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(*body, BodyState { h: out.body, names });
                    st.shift(*body, &m);
                }
            }
            FeatureKind::SplitFace { faces, by: Some(by), .. } => {
                st.divided = true;
                if faces.is_empty() {
                    return Err("no faces selected".into());
                }
                let cut = match by {
                    FaceCutter::Plane(p) => FaceCut::Plane(self.plane_frame(p, st, status)?),
                    FaceCutter::Body(b) if b.0.0 == 0 => return Err("click the surface or solid to split with".into()),
                    FaceCutter::Face { face, .. } if face.name.is_empty() => return Err("click the face to split with".into()),
                    FaceCutter::Body(b) if faces.iter().any(|f| f.body == *b) => return Err("pick another body to split with".into()),
                    FaceCutter::Body(b) => {
                        let h = st.bodies.get(b).ok_or_else(|| format!("body {b} is not available"))?.h;
                        FaceCut::Faces(self.kernel.faces(h).map_err(ke)?)
                    }
                    FaceCutter::Face { face, extend: false } => FaceCut::Faces(vec![self.face(st, face, status)?]),
                    FaceCutter::Face { face, .. } => {
                        let h = self.face(st, face, status)?;
                        if self.kernel.face_info(h).map_err(ke)?.kind != SurfaceKind::Plane {
                            return Err("only a flat face can go on past its edges".into());
                        }
                        FaceCut::Plane(self.plane_frame(&PlaneRef::Face(face.clone()), st, status)?)
                    }
                };
                let mut by_body: BTreeMap<BodyId, Vec<FaceH>> = BTreeMap::new();
                for r in faces {
                    let h = self.face(st, r, status)?;
                    by_body.entry(r.body).or_default().push(h);
                }
                for (bid, hs) in by_body {
                    let b = st.bodies[&bid].clone();
                    let out = self.kernel.split_faces_by(b.h, &hs, &cut).map_err(ke)?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::SplitFace { faces, sketch, curves, way, by: None } => {
                st.divided = true;
                if faces.is_empty() {
                    return Err("no faces selected".into());
                }
                let sketch = sketch.as_ref().ok_or("choose a sketch, a plane, a face or a body to split with")?;
                let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                let ids = all_if_empty(&sk.sketch, curves);
                let along = match way {
                    CurveWay::Normal => Some(sk.frame.z()),
                    CurveWay::Along(a) => Some(self.axis(a, st, status)?.1),
                    CurveWay::Closest => None,
                };
                let mut chains = Vec::new();
                for group in connected_curves(&sk.sketch, &ids) {
                    let chain = sk.sketch.chain(&group)?;
                    chains.push(chain.iter().map(to_pseg).collect::<Vec<PSeg>>());
                }
                let mut by_body: BTreeMap<BodyId, Vec<FaceH>> = BTreeMap::new();
                for r in faces {
                    let h = self.face(st, r, status)?;
                    by_body.entry(r.body).or_default().push(h);
                }
                for (bid, hs) in by_body {
                    let b = st.bodies[&bid].clone();
                    let out = if self.rules >= crate::ROUND_THE_SIDE { self.kernel.split_faces_round(b.h, &hs, &sk.frame, &chains, along) } else { self.kernel.split_faces(b.h, &hs, &sk.frame, &chains, along) }.map_err(ke)?;
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::Extend { edges, distance, natural } => {
                let d = Self::len(ev, distance)?;
                if !(d > 0.0) {
                    return Err("the extension must be positive".into());
                }
                if edges.is_empty() {
                    return Err("no edges selected".into());
                }
                let mut by_body: BTreeMap<BodyId, Vec<EdgeH>> = BTreeMap::new();
                for e in edges {
                    let h = self.edge(st, e, status)?;
                    by_body.entry(e.body).or_default().push(h);
                }
                for (bid, hs) in by_body {
                    let b = st.bodies[&bid].clone();
                    if !self.kernel.is_sheet(b.h) {
                        return Err(format!("body {bid} is a solid: Extend grows surface bodies (use Press Pull on a solid)"));
                    }
                    let out = self.kernel.extend(b.h, &hs, d, *natural).map_err(ke)?;
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::Shell {
                body,
                open_faces,
                thickness,
            } => {
                let t = Self::len(ev, thickness)?;
                let b = st
                    .bodies
                    .get(body)
                    .ok_or_else(|| format!("body {body} is not available"))?
                    .clone();
                let mut fs = Vec::new();
                for r in open_faces {
                    if r.body != *body {
                        return Err("every open face must be on the shelled body".into());
                    }
                    fs.push(self.face(st, r, status)?);
                }
                // Beside an opening that is only a part of a flat face a wall that leans came out thinner than set, or
                // thicker: the opening went straight on from the hollow's floor.
                let is = self.kernel.shell_beside_opening(b.h, &fs, t).map_err(ke)?;
                let mut follows = None;
                if is.is_some() && self.rules >= crate::OPENINGS_FOLLOW {
                    follows = self.kernel.shell_following(b.h, &fs, t).ok().filter(|o| self.still_sound(b.h, o, THICK).is_ok());
                }
                let out = match follows {
                    Some(out) => out,
                    None => {
                        let out = self.kernel.shell(b.h, &fs, t).map_err(|e| crossed(e, THICK))?;
                        if let Some(is) = is {
                            let is = format!("A wall that leans is {is:.2} mm thick beside the opening where {:.2} mm is set", t.abs());
                            status.warnings.push(if self.rules >= crate::OPENINGS_FOLLOW {
                                format!("{is}: the opening could not be made to follow it. Make the slopes and rounds beside the opening after this step")
                            } else {
                                format!("{is}: older versions of Construct made it so, and this step keeps its shape. Delete the step and make it anew, and the opening follows the wall")
                            });
                        }
                        self.still_sound(b.h, &out, THICK)?;
                        out
                    }
                };
                status.warnings.extend(out.warnings.iter().cloned());
                let names = self.name(fid, &out, vec![&b.names])?;
                st.bodies.insert(*body, BodyState { h: out.body, names });
            }
            FeatureKind::Combine {
                target,
                tools,
                op,
                keep_tools,
            } => {
                let bop = op.bool_op().ok_or("combine needs Join, Cut or Intersect")?;
                let mut acc = st
                    .bodies
                    .get(target)
                    .ok_or_else(|| format!("body {target} is not available"))?
                    .clone();
                if tools.is_empty() {
                    return Err("no tool bodies selected".into());
                }
                for t in tools {
                    if t == target {
                        return Err("a body cannot be combined with itself".into());
                    }
                    let tb = st
                        .bodies
                        .get(t)
                        .ok_or_else(|| format!("body {t} is not available"))?
                        .clone();
                    let out = self.boolean(acc.h, tb.h, bop).map_err(ke)?;
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&acc.names, &tb.names])?;
                    acc = BodyState { h: out.body, names };
                    if !keep_tools {
                        st.bodies.remove(t);
                    }
                }
                st.bodies.insert(*target, acc);
            }
            FeatureKind::Move {
                bodies,
                translate,
                axis,
                angle,
            }
            | FeatureKind::Occurrence { bodies, translate, axis, angle } => {
                let m = Self::placing(ev, &Placed { translate: translate.clone(), axis: *axis, angle: angle.clone() })?;
                if matches!(f.kind, FeatureKind::Occurrence { .. }) {
                    if bodies.is_empty() {
                        return Err("no bodies selected".into());
                    }
                    for (i, b) in bodies.iter().enumerate() {
                        // a copy of a copy is one of the original, so all follow the same body
                        let (of, at) = st.root(*b);
                        self.place(st, BodyId(fid, i as u32), of, m * at)?;
                    }
                    return Ok(());
                }
                Self::may_move(doc, bodies)?;
                for id in bodies {
                    if let Some(mesh) = st.meshes.get_mut(id) {
                        *mesh = Arc::new(mesh.transformed(&m));
                        st.shift(*id, &m);
                        continue;
                    }
                    let b = st
                        .bodies
                        .get(id)
                        .ok_or_else(|| format!("body {id} is not available"))?
                        .clone();
                    let out = self.kernel.transform(b.h, &m).map_err(ke)?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(*id, BodyState { h: out.body, names });
                    st.shift(*id, &m);
                }
            }
            FeatureKind::Mirror {
                bodies,
                plane,
                join,
                gap,
            } => {
                let image = mirror_in(&self.plane_frame(plane, st, status)?);
                let gap = if gap.trim().is_empty() { SEW } else { Self::len(ev, gap)? };
                self.copies(st, fid, bodies, &[image], &[], join.then_some(gap), status)?;
            }
            FeatureKind::FeaturePattern { feature, body, kind, skip, faces, also } => {
                let mats = self.pattern_mats(kind, ev, st, status)?;
                self.repeat_all(doc, fid, feature, also, body, faces.as_deref(), &mats, skip, st, status)?;
            }
            FeatureKind::FeatureMirror { feature, body, plane, faces, also } => {
                let image = mirror_in(&self.plane_frame(plane, st, status)?);
                self.repeat_all(doc, fid, feature, also, body, faces.as_deref(), &[image], &[], st, status)?;
            }
            FeatureKind::ComponentOrigin { base, translate, angle } => {
                let b = self.plane_frame(base, st, status)?;
                let (x, z) = (b.x.normalize(), b.z().normalize());
                let y = z.cross(x);
                let [tx, ty, tz] = translate.each_ref().map(|t| Self::len(ev, t));
                let (s, c) = Self::ang(ev, angle)?.sin_cos();
                let at = b.origin + x * tx? + y * ty? + z * tz?;
                let (x, y) = (x * c + y * s, y * c - x * s);
                for (n, (p, q, d)) in [(x, y, x), (x, z, y), (y, z, z)].into_iter().enumerate() {
                    st.plane_copies.insert((fid, n as u32 + 1), Frame3 { origin: at, x: p, y: q });
                    st.axis_copies.insert((fid, n as u32 + 1), (at, d));
                }
                st.points.insert(fid, at);
            }
            FeatureKind::ConstructionPattern { of, kind, skip } => {
                let mats = self.pattern_mats(kind, ev, st, status)?;
                let (plane, axis) = (st.planes.get(of).copied(), st.axes.get(of).copied());
                let middle = plane.map(|p| p.origin).or(axis.map(|a| a.0)).ok_or("choose a construction plane or axis to repeat")?;
                status.copies = mats.iter().map(|m| m.transform_point3(middle)).collect();
                for (k, m) in mats.iter().enumerate() {
                    let n = k as u32 + 2;
                    if skip.contains(&n) {
                        continue;
                    }
                    if let Some(p) = plane {
                        st.plane_copies.insert((fid, n), Frame3 { origin: m.transform_point3(p.origin), x: m.transform_vector3(p.x), y: m.transform_vector3(p.y) });
                    }
                    if let Some((o, d)) = axis {
                        st.axis_copies.insert((fid, n), (m.transform_point3(o), m.transform_vector3(d).normalize()));
                    }
                }
            }
            FeatureKind::OccurrencePattern { bodies, kind, skip } => {
                if bodies.is_empty() {
                    return Err("click the component or bodies to repeat".into());
                }
                let mats = self.pattern_mats(kind, ev, st, status)?;
                // a copy of a copy is one of the original, so all follow the same body
                let from: Vec<_> = bodies.iter().map(|b| st.root(*b)).collect();
                let middle = self.middle(st, bodies);
                status.copies = middle.map_or(vec![], |c| mats.iter().map(|m| m.transform_point3(c)).collect());
                for (k, m) in mats.iter().enumerate().filter(|(k, _)| !skip.contains(&(*k as u32 + 2))) {
                    for (i, (of, at)) in from.iter().enumerate() {
                        self.place(st, crate::component::nth(fid, bodies.len(), k as u32, i), *of, *m * *at)?;
                    }
                }
            }
            FeatureKind::Pattern { bodies, kind, join, skip } => {
                let mats = self.pattern_mats(kind, ev, st, status)?;
                let middle = self.middle(st, bodies);
                status.copies = middle.map_or(vec![], |c| mats.iter().map(|m| m.transform_point3(c)).collect());
                self.copies(st, fid, bodies, &mats, skip, join.then_some(SEW), status)?;
            }
            FeatureKind::Hole { sketch, place, points, kind, diameter, depth, tip_angle, targets, thread } => {
                let (frame, at) = if let Some(p) = place {
                    self.hole_places(st, ev, p, status)?
                } else {
                    let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?;
                    let ids = centres(&sk.sketch, points);
                    if ids.is_empty() {
                        return Err("no hole centres: add sketch points (not line ends) or pick some".into());
                    }
                    let spot = |id: u32| sk.sketch.pos(id).map(|p| sk.frame.to_world(DVec2::new(p[0], p[1]))).ok_or_else(|| format!("sketch point {id} does not exist"));
                    (sk.frame, ids.into_iter().map(spot).collect::<FResult<Vec<_>>>()?)
                };
                let r = Self::len(ev, diameter)? / 2.0;
                if r <= 0.0 {
                    return Err("the hole diameter must be positive".into());
                }
                if !thread.trim().is_empty() {
                    crate::thread::Thread::parse(thread)?.check(r * 2.0)?;
                }
                let tip = if tip_angle.trim().is_empty() { 0.0 } else { Self::ang(ev, tip_angle)? };
                // the deepest a through-all hole needs to go: across every body's box
                let reach = || -> f64 {
                    let mut m: f64 = 1.0;
                    for b in st.bodies.values() {
                        if let Ok((lo, hi)) = self.kernel.bounds(b.h) {
                            m = m.max((hi - lo).length() + (hi.abs().max(lo.abs())).length());
                        }
                    }
                    m * 2.0
                };
                let (d, through) = match depth {
                    HoleDepth::Distance(t) => (Self::len(ev, t)?, false),
                    HoleDepth::ThroughAll => (reach(), true),
                };
                if !through && !(0.0..=std::f64::consts::PI).contains(&tip) {
                    return Err("the drill-point angle must be between 0 and 180 degrees".into());
                }
                if d <= 0.0 {
                    return Err("the hole depth must be positive".into());
                }
                // profile in (radius, depth-into-material), from the axis outward
                let mut prof: Vec<DVec2> = vec![DVec2::new(0.0, 0.0)];
                let mut top_r = r;
                match kind {
                    HoleKind::Simple => prof.push(DVec2::new(r, 0.0)),
                    HoleKind::Counterbore { diameter: cd, depth: cdp } => {
                        let (cr, cdp) = (Self::len(ev, cd)? / 2.0, Self::len(ev, cdp)?);
                        if cr <= r || cdp <= 0.0 || cdp >= d {
                            return Err("the counterbore must be wider than the hole and shallower than it".into());
                        }
                        prof.extend([DVec2::new(cr, 0.0), DVec2::new(cr, cdp), DVec2::new(r, cdp)]);
                        top_r = cr;
                    }
                    HoleKind::Countersink { diameter: cd, angle } => {
                        let (cr, a) = (Self::len(ev, cd)? / 2.0, Self::ang(ev, angle)?);
                        if cr <= r || !(a > 0.0 && a < std::f64::consts::PI) {
                            return Err("the countersink must be wider than the hole, with an angle between 0 and 180 degrees".into());
                        }
                        let h = (cr - r) / (a / 2.0).tan();
                        if h >= d {
                            return Err("the countersink is deeper than the hole".into());
                        }
                        prof.extend([DVec2::new(cr, 0.0), DVec2::new(r, h)]);
                        top_r = cr;
                    }
                }
                let _ = top_r;
                prof.push(DVec2::new(r, d));
                if tip > 0.0 && !through {
                    prof.push(DVec2::new(0.0, d + r / (tip / 2.0).tan()));
                } else {
                    prof.push(DVec2::new(0.0, d));
                }
                let region = polygon_region(&prof);
                let n = frame.z();
                for c in at {
                    let pf = Frame3 { origin: c, x: frame.x, y: -n };
                    let out = self.kernel.revolve(&pf, std::slice::from_ref(&region), c, -n, std::f64::consts::TAU).map_err(ke)?;
                    let names = self.name(fid, &out, vec![])?;
                    self.apply_op(st, fid, BodyOp::Cut, out, names, targets, status)?;
                }
            }
            FeatureKind::Draft { faces, plane, angle, flip } => {
                if faces.is_empty() {
                    return Err("no faces selected".into());
                }
                let a = Self::ang(ev, angle)?;
                let fr = self.plane_frame(plane, st, status)?;
                let pull = if *flip { -fr.z() } else { fr.z() };
                let mut by_body: BTreeMap<BodyId, Vec<FaceH>> = BTreeMap::new();
                for r in faces {
                    let h = self.face(st, r, status)?;
                    by_body.entry(r.body).or_default().push(h);
                }
                for (bid, hs) in by_body {
                    let b = st.bodies[&bid].clone();
                    let out = match self.kernel.draft(b.h, &hs, &fr, pull, a) {
                        Ok(out) => out,
                        Err(e) => self.or_whole_faces(st, b.h, &hs, |k, hs| k.draft(b.h, hs, &fr, pull, a)).map_err(|_| crossed(e, STEEP))?,
                    };
                    self.still_sound(b.h, &out, STEEP)?;
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::PressPull { faces, distance } => {
                let d = Self::len(ev, distance)?;
                self.face_op(st, fid, faces, Some(d), status)?;
            }
            FeatureKind::MoveFaces { faces, translate, axis, angle } => {
                let m = Self::placing(ev, &Placed { translate: translate.clone(), axis: *axis, angle: angle.clone() })?;
                let mut by_body: BTreeMap<BodyId, Vec<FaceH>> = BTreeMap::new();
                for r in faces {
                    let h = self.face(st, r, status)?;
                    by_body.entry(r.body).or_default().push(h);
                }
                let (mut sum, mut all) = (DVec3::ZERO, 0.0);
                for h in by_body.values().flatten() {
                    let i = self.kernel.face_info(*h).map_err(ke)?;
                    sum += i.centroid * i.area;
                    all += i.area;
                }
                if !(all > 0.0) {
                    return Err("no faces selected".into());
                }
                let mid = sum / all;
                status.anchor = Some((mid, DVec3::ZERO));
                if m.abs_diff_eq(DMat4::IDENTITY, 1e-12) {
                    return Ok(());
                }
                let m = m * DMat4::from_translation(-mid);
                let m = DMat4::from_translation(mid) * m;
                for (bid, hs) in by_body {
                    let b = st.bodies[&bid].clone();
                    let out = self.or_whole_faces(st, b.h, &hs, |k, hs| k.move_faces(b.h, hs, &m)).map_err(|e| {
                        let more = if e.contains("run into the rest") { ". Pick what is to go along as well, such as a hole through the faces" } else { "" };
                        format!("{e}{more}")
                    })?;
                    status.warnings.extend(out.warnings.iter().cloned());
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::DeleteFace { faces } => self.face_op(st, fid, faces, None, status)?,
            FeatureKind::ReplaceFace { face, with, also } => {
                for face in std::iter::once(face).chain(also) {
                    self.replace_face(st, fid, face, with, status)?;
                }
            }
            FeatureKind::Loft { sections, ruled, way, op, targets } => {
                let mut secs = Vec::new();
                for s in sections {
                    let keys: Vec<String> = s.profile.iter().cloned().collect();
                    let (fr, regs) = self.profile_sets(st, s.sketch, &keys, s.face.as_slice(), status)?.swap_remove(0);
                    if regs.len() != 1 {
                        return Err(format!("sketch {} has {} profiles; pick one for the loft", s.sketch, regs.len()));
                    }
                    secs.push((fr, regs.into_iter().next().unwrap()));
                }
                let holes = secs.first().map_or(0, |s| s.1.holes.len());
                if let Some((s, (_, r))) = sections.iter().zip(&secs).find(|(_, (_, r))| r.holes.len() != holes) {
                    let of = s.face.as_ref().map_or_else(|| format!("sketch {}", s.sketch), |f| format!("face {}", f.name));
                    return Err(format!("the first profile has {holes} holes and that of {of} has {}: every profile needs as many", r.holes.len()));
                }
                let mut how = |s: &mut Self, rails: bool, sec: &[crate::loft::Section]| -> FResult<LoftHow> {
                    let (first, last) = (crate::loft::middle(&sec[0]), crate::loft::middle(&sec[sec.len() - 1]));
                    let mut r = Vec::new();
                    for p in way.rails.iter().filter(|_| rails) {
                        r.push(crate::loft::from_near(&s.path(st, p, status)?, first, last));
                    }
                    let centre = match &way.centre {
                        Some(p) => Some(crate::loft::from_near(&s.path(st, p, status)?, first, last)),
                        None => None,
                    };
                    let mut on = [None, None];
                    for (k, at) in on.iter_mut().enumerate().filter(|(k, _)| way.on[*k]) {
                        let f = sections[k * (sections.len() - 1)].face.as_ref().ok_or("only from a face can a loft go on along what is beside it")?;
                        *at = Some((st.bodies.get(&f.body).ok_or_else(|| format!("{} is not available", f.body))?.h, s.face(st, f, status)?));
                    }
                    let mut ends = [None, None];
                    for (e, w) in ends.iter_mut().zip(&way.ends) {
                        if let Some(w) = w {
                            let v = Self::num(ev, w)?;
                            if v <= 0.0 {
                                return Err("the weight of a loft's end must be more than 0".into());
                            }
                            *e = Some(v);
                        }
                    }
                    Ok(LoftHow { ruled: *ruled, closed: way.closed, ends, on, rails: r, centre })
                };
                let loops = crate::loft::loops(&secs);
                let targets = &face_targets(*op, targets, &sections.iter().filter_map(|s| s.face.clone()).collect::<Vec<_>>());
                let h = how(self, true, &loops[0])?;
                let mut out = self.kernel.loft(&loops[0], &h).map_err(|e| loft_error(ke(e), &h))?;
                let mut names = self.name(fid, &out, vec![])?;
                for l in &loops[1..] {
                    let h = how(self, false, l)?;
                    let hole = self.kernel.loft(l, &h).map_err(|e| format!("a hole: {}", ke(e)))?;
                    let inner = self.name(fid, &hole, vec![])?;
                    out = self.boolean(out.body, hole.body, BoolOp::Subtract).map_err(ke)?;
                    names = self.name(fid, &out, vec![&names, &inner])?;
                }
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::Sweep { sketch, profiles, path, way, op, targets } => {
                let (frame, regions) = self.regions(st, *sketch, profiles)?;
                // start the path at the end nearest the profile
                let mut path = self.path(st, path, status)?;
                if crate::loft::ends(&path)[1].distance(frame.origin) < crate::loft::ends(&path)[0].distance(frame.origin) - 1e-9 {
                    path = crate::loft::reversed(&path);
                }
                let said = |t: &String| !t.trim().is_empty();
                let mut how = SweepHow { parallel: way.parallel, ..Default::default() };
                if said(&way.twist) {
                    how.twist = Self::ang(ev, &way.twist)?;
                }
                if said(&way.scale) {
                    let s = Self::num(ev, &way.scale)?;
                    if s < 0.0 {
                        return Err("the size at the end must not be below 0".into());
                    }
                    if s != 1.0 {
                        how.scales = vec![(1.0, s)];
                    }
                }
                if let Some(g) = &way.guide {
                    let g = self.path(st, g, status)?;
                    let start = crate::loft::ends(&path)[0];
                    let g = if crate::loft::ends(&g)[1].distance(start) < crate::loft::ends(&g)[0].distance(start) - 1e-9 { crate::loft::reversed(&g) } else { g };
                    if way.grow {
                        if !how.scales.is_empty() {
                            return Err("the profile grows with the guide: give no size at the end as well".into());
                        }
                        how.scales = crate::loft::scales(&path, &g)?;
                    }
                    how.guide = Some(g);
                }
                if said(&way.distance) {
                    let (d, whole) = (Self::len(ev, &way.distance)?, crate::loft::length(&path));
                    if !(d > 0.0 && d <= whole * (1.0 + 1e-9)) {
                        return Err(format!("the path is {whole:.3} mm long: the distance along it must be more than 0 and no more than that"));
                    }
                    if d < whole * (1.0 - 1e-9) {
                        // what the guide asks for is a matter of the whole path
                        how.scales = if way.grow { crate::loft::scales_to(&how.scales, d / whole) } else { how.scales };
                        path = crate::loft::first_part(&path, d);
                    }
                }
                let out = self.kernel.sweep(&frame, &regions, &path, &how).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::Coil { sketch, profiles, axis, pitch, turns, left_handed, taper, op, targets } => {
                let (frame, regions) = self.regions(st, *sketch, profiles)?;
                let (o, d) = self.axis(axis, st, status)?;
                if d.dot(frame.z()).abs() > 1e-6 {
                    return Err("the coil axis must lie in the profile's sketch plane".into());
                }
                let (pitch, turns) = (Self::len(ev, pitch)?, Self::num(ev, turns)?);
                if pitch <= 0.0 || turns <= 0.0 {
                    return Err("pitch and turns must be positive".into());
                }
                let taper = if taper.trim().is_empty() { 0.0 } else { Self::ang(ev, taper)? };
                if taper.abs() > 80f64.to_radians() {
                    return Err("the taper goes from -80 to 80 degrees".into());
                }
                let out = self.kernel.coil(&frame, &regions, o, d, pitch, turns, *left_handed, pitch * taper.tan()).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::Thread { face, pitch, left_handed } => {
                let p = Self::len(ev, pitch)?;
                let h = self.face(st, face, status)?;
                let b = st.bodies.get(&face.body).ok_or_else(|| format!("body {} is not available", face.body))?.clone();
                let out = self.kernel.thread(b.h, h, p, *left_handed).map_err(ke)?;
                let names = self.name(fid, &out, vec![&b.names])?;
                st.bodies.insert(face.body, BodyState { h: out.body, names });
            }
            FeatureKind::BoundaryFill { tools, planes, cells, op, targets, remove_tools } => {
                self.boundary_fill(st, fid, tools, planes, cells, *op, targets, *remove_tools, status)?;
            }
            FeatureKind::SilhouetteSplit { body, along, faces_only } => {
                let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                let dir = self.axis(along, st, status)?.1.normalize();
                if *faces_only {
                    let out = self.kernel.split_silhouette(b.h, dir).map_err(ke)?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(*body, BodyState { h: out.body, names });
                    return Ok(());
                }
                if self.kernel.is_sheet(b.h) {
                    return Err("a surface can only have its faces split here; Trim cuts surfaces".into());
                }
                let fr = parting_plane(&self.kernel.silhouette_points(b.h, dir).map_err(ke)?, dir)?;
                let mut pieces = Vec::new();
                for side in [-1.0, 1.0] {
                    pieces.extend(self.without_side(fid, &b, &fr, side)?.map(|p| p.1));
                }
                let [above, below]: [BodyState; 2] = pieces.try_into().map_err(|_| "the parting plane does not cross the body")?;
                // each half should come away without catching
                for (h, way) in [(above.h, 1.0), (below.h, -1.0)] {
                    let m = self.kernel.tessellate(h, Default::default()).map_err(ke)?;
                    let (mut all, mut wrong) = (0.0, 0.0);
                    for t in m.indices.chunks(3) {
                        let [p, q, r] = [t[0], t[1], t[2]].map(|i| DVec3::from(m.positions[i as usize].map(f64::from)));
                        let n = (q - p).cross(r - p);
                        let on = [p, q, r].iter().any(|p| (*p - fr.origin).dot(fr.z()).abs() < 1e-3);
                        all += n.length();
                        if !on && n.dot(dir) * way < -0.1 * n.length() {
                            wrong += n.length();
                        }
                    }
                    // (the flat facets of a round face may lean over a little along the line)
                    if wrong > 1e-3 * all {
                        status.warnings.push("a part of one half faces the other way (a hollow or an undercut): check that the halves come apart".into());
                        break;
                    }
                }
                st.bodies.insert(*body, above);
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, below);
            }
            FeatureKind::Split { body, plane, tool } => {
                let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                if self.kernel.is_sheet(b.h) {
                    return Err(format!("body {body} is a surface; Trim cuts surfaces"));
                }
                let mut plane = plane.clone();
                let by = match tool {
                    None => None,
                    Some(SplitTool::Body(t)) if t == body => return Err("pick another body to split with".into()),
                    Some(SplitTool::Body(t)) => Some((st.bodies.get(t).ok_or_else(|| format!("body {t} is not available"))?.clone(), None)),
                    Some(SplitTool::Face(f)) => {
                        let h = self.face(st, f, status)?;
                        if self.kernel.face_info(h).map_err(ke)?.kind == SurfaceKind::Plane {
                            plane = PlaneRef::Face(f.clone());
                            None
                        } else {
                            Some((st.bodies[&f.body].clone(), Some(h)))
                        }
                    }
                    Some(SplitTool::Plane(p)) => {
                        plane = p.clone();
                        None
                    }
                };
                if let Some((t, face)) = by {
                    let outs = if face.is_none() && !self.kernel.is_sheet(t.h) {
                        let cut = |k: &mut Self, op| match k.boolean(b.h, t.h, op) {
                            Err(KernelError::Failed(m)) if m.contains("empty") => Err("the bodies do not cross".to_string()),
                            r => r.map_err(ke),
                        };
                        let outside = cut(self, BoolOp::Subtract)?;
                        [outside, cut(self, BoolOp::Intersect)?]
                    } else {
                        let faces = match face {
                            Some(f) => vec![f],
                            None => self.kernel.faces(t.h).map_err(ke)?,
                        };
                        self.kernel.split_by_faces(b.h, &faces).map_err(ke)?
                    };
                    let mut pieces = Vec::new();
                    for out in outs {
                        let names = self.name(fid, &out, vec![&b.names, &t.names])?;
                        pieces.push(BodyState { h: out.body, names });
                    }
                    let id = Self::new_body_id(st, fid);
                    st.bodies.insert(id, pieces.pop().unwrap());
                    st.bodies.insert(*body, pieces.pop().unwrap());
                    return Ok(());
                }
                let fr = self.plane_frame(&plane, st, status)?.normalized();
                // above the plane first
                let mut pieces = Vec::new();
                for side in [-1.0, 1.0] {
                    pieces.extend(self.without_side(fid, &b, &fr, side)?.map(|p| p.1));
                }
                if pieces.len() < 2 {
                    return Err("the plane does not cross the body".into());
                }
                let above = pieces.remove(0);
                let below = pieces.remove(0);
                st.bodies.insert(*body, above);
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, below);
            }
            FeatureKind::Lip { face, outside, groove, width, height, gap, mate } => {
                let size = [Self::len(ev, width)?, Self::len(ev, height)?, Self::len(ev, gap)?];
                self.lip(st, fid, face, *outside, *groove, size, *mate, status)?;
            }
            FeatureKind::GeometricPattern { face, object, layout, spacing, spokes, sizes, grade, spread, angle, offset, facing, margin, over, depth, op } => {
                let blank = |t: &str| t.trim().is_empty();
                let len = |t: &str| if blank(t) { Ok(0.0) } else { Self::len(ev, t) };
                let spokes = if blank(spokes) { 12.0 } else { Self::num(ev, spokes)? };
                if !(2.0..=3600.0).contains(&spokes) || spokes.fract() != 0.0 {
                    return Err("a radial pattern has from 2 to 3600 spokes".into());
                }
                let l = crate::graded::Layout {
                    object: *object,
                    layout: *layout,
                    spacing: Self::len(ev, spacing)?,
                    spokes: spokes as u32,
                    sizes: [Self::len(ev, &sizes[0])?, Self::len(ev, &sizes[1])?],
                    grade: *grade,
                    spread: if blank(spread) { 1.0 } else { Self::num(ev, spread)? },
                    angle: if blank(angle) { 0.0 } else { Self::ang(ev, angle)? },
                    offset: DVec2::new(len(&offset[0])?, len(&offset[1])?),
                    facing: *facing,
                    margin: len(margin)?,
                    whole: !*over,
                };
                let depth = if blank(depth) { None } else { Some(Self::len(ev, depth)?) };
                self.graded(st, fid, face, l, depth, *op, status)?;
            }
            FeatureKind::Snap { sketch, points, body, shape, flip, mate } => self.snaps(st, fid, ev, *sketch, points, *body, shape, *flip, *mate)?,
            FeatureKind::Boss { sketch, points, body, shape, flip } => self.bosses(st, fid, ev, *sketch, points, *body, shape, *flip)?,
            FeatureKind::Rest { sketch, profiles, body, thickness, side, offset, flip, draft } => {
                let (plane, regions) = self.regions(st, *sketch, profiles)?;
                let t = Self::len(ev, thickness)?;
                let at = if offset.trim().is_empty() { 0.0 } else { Self::len(ev, offset)? };
                let lean = if draft.trim().is_empty() { 0.0 } else { Self::ang(ev, draft)? };
                self.rests(st, fid, *body, plane, &regions, [t, at, lean], *side, *flip)?;
            }
            FeatureKind::Emboss { sketch, profiles, faces, depth, flip, shift, turn, wrap } => {
                let (plane, regions) = self.regions(st, *sketch, profiles)?;
                let mut by = [0.0; 2];
                for (v, s) in by.iter_mut().zip(shift).filter(|(_, s)| !s.trim().is_empty()) {
                    *v = Self::len(ev, s)?;
                }
                let turn = if turn.trim().is_empty() { 0.0 } else { Self::ang(ev, turn)? };
                // the middle of the profiles by their area, which a turn leaves in its place
                let of = &st.sketches[sketch];
                let (mut c, mut all) = (DVec2::ZERO, 0.0);
                for r in of.shapes.chosen(profiles) {
                    c += DVec2::from(r.centroid) * r.area;
                    all += r.area;
                }
                let c = if all > 0.0 { c / all } else { c };
                let (sin, cos) = turn.sin_cos();
                let (x, y) = (plane.x * cos + plane.y * sin, plane.y * cos - plane.x * sin);
                let plane = Frame3 { origin: plane.to_world(c + DVec2::from(by)) - x * c.x - y * c.y, x, y };
                let d = Self::len(ev, depth)?;
                self.emboss(st, fid, plane, &regions, faces, d, *flip, *wrap, status)?;
            }
            FeatureKind::Rib { body, sketch, curves, thickness, flip, web } => {
                let t = Self::len(ev, thickness)?;
                if t <= 0.0 {
                    return Err("the rib thickness must be positive".into());
                }
                let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                let ids = all_if_empty(&sk.sketch, curves);
                let groups = if *web { connected_curves(&sk.sketch, &ids) } else { vec![ids] };
                let mut b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                for (k, g) in groups.iter().enumerate() {
                    let chain = sk.sketch.chain(g)?;
                    let segs: Vec<PSeg> = chain.iter().map(to_pseg).collect();
                    let out = self
                        .kernel
                        .rib(b.h, &sk.frame, &segs, t, *flip)
                        .map_err(|e| if *web { format!("web rib {} of {}: {}", k + 1, groups.len(), ke(e)) } else { ke(e) })?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    b = BodyState { h: out.body, names };
                }
                st.bodies.insert(*body, b);
            }
            FeatureKind::SurfaceExtrude { sketch, curves, distance, symmetric } => {
                let d = Self::len(ev, distance)?;
                let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                let chain = sk.sketch.chain(&all_if_empty(&sk.sketch, curves))?;
                let segs: Vec<PSeg> = chain.iter().map(to_pseg).collect();
                let (a, b) = if *symmetric { (-d.abs() / 2.0, d.abs() / 2.0) } else { (0.0, d) };
                let out = self.kernel.sheet_extrude(&sk.frame, &segs, a, b).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::SurfaceRevolve { sketch, curves, axis, angle } => {
                let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                let chain = sk.sketch.chain(&all_if_empty(&sk.sketch, curves))?;
                let segs: Vec<PSeg> = chain.iter().map(to_pseg).collect();
                let (o, d) = self.axis(axis, st, status)?;
                let a = Self::ang(ev, angle)?;
                if a.abs() < 1e-9 || a.abs() > std::f64::consts::TAU + 1e-9 {
                    return Err("the revolve angle must be between 0 and 360 degrees".into());
                }
                let out = self.kernel.sheet_revolve(&sk.frame, &segs, o, if a < 0.0 { -d } else { d }, a.abs()).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::MeshToBrep { body, merge_planar, level, large } => {
                let mb = st.meshes.get(body).ok_or_else(|| format!("{body} is not a mesh body"))?.clone();
                let n = mb.indices.len() / 3;
                if n > crate::MOST_UNASKED && *large == Some(false) && !self.large {
                    status.triangles = Some(n);
                    return Err(format!(
                        "the mesh has {n} triangles, and more than {} have to be allowed. Measured on one PC, 626994 took 112 s to turn into a solid, and every step after it is slow as well; this one takes about {:.0} GB of memory. Make it lighter first (Mesh Edit > Reduce), or allow it: {ALLOW}",
                        crate::MOST_UNASKED,
                        crate::solid_memory_gb(n).max(1.0)
                    ));
                }
                let tm = construct_mesh::repair(&construct_mesh::TriMesh { positions: mb.positions.clone(), indices: mb.indices.clone() });
                let tris = tm.indices.len() / 3;
                if tris > crate::MANY_TRIANGLES {
                    status.warnings.push(format!("a solid of {tris} facets: later features on it will be slow. Mesh Edit > Reduce on the mesh makes it lighter."));
                }
                if !construct_mesh::analyse(&tm, 45.0).watertight() {
                    return Err("the mesh has holes; fill them first (Mesh Edit)".into());
                }
                let mut pos: Vec<DVec3> = tm.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
                let tri: Vec<[usize; 3]> = tm.indices.chunks_exact(3).map(|t| [t[0] as usize, t[1] as usize, t[2] as usize]).collect();
                if *merge_planar && *level {
                    let done = construct_mesh::level::straighten(&mut pos, &tri);
                    if done.faces > 0 {
                        status.notes.push(format!("{} flat face{} made level again, for which corners moved by up to {:.1e} mm", done.faces, if done.faces == 1 { "" } else { "s" }, done.most));
                    }
                }
                let out = self.kernel.mesh_to_brep(&pos, &tri, *merge_planar).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                st.meshes.remove(body);
                st.bodies.insert(*body, BodyState { h: out.body, names });
            }
            FeatureKind::MeshEdit { body, op: MeshOp::Lattice { surface, cell, wall, skin, detail, large } } => {
                use construct_mesh::lattice::{Kind, Settings, expected, fill_until};
                let s = Settings {
                    kind: match surface {
                        crate::LatticeSurface::Gyroid => Kind::Gyroid,
                        crate::LatticeSurface::SchwarzP => Kind::SchwarzP,
                        crate::LatticeSurface::Diamond => Kind::Diamond,
                    },
                    cell: Self::len(ev, cell)?,
                    wall: Self::len(ev, wall)?,
                    skin: Self::len(ev, skin)?,
                    step: if detail.trim().is_empty() { 0.0 } else { Self::len(ev, detail)? },
                };
                let (positions, indices) = if let Some(mb) = st.meshes.get(body) {
                    (mb.positions.clone(), mb.indices.clone())
                } else {
                    let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?;
                    if self.kernel.is_sheet(b.h) {
                        return Err("a surface has no inside to fill: thicken it, or close it first".into());
                    }
                    let m = self.kernel.tessellate(b.h, Default::default()).map_err(ke)?;
                    (m.positions, m.indices)
                };
                let part = construct_mesh::TriMesh { positions, indices };
                if *large == Some(false) && !self.large {
                    let n = expected(&part, &s)?;
                    if n > crate::MOST_LATTICE {
                        status.triangles = Some(n);
                        return Err(format!(
                            "this comes to about {n} triangles (an estimate), and more than {} have to be allowed: a file of it takes about {:.0} MB, and what is done with it afterwards is slow. Take larger cells, thicker walls or a coarser detail, or allow it: {ALLOW}",
                            crate::MOST_LATTICE,
                            n as f64 * 50e-6
                        ));
                    }
                }
                let stop = self.stop.clone();
                let f = fill_until(&part, &s, &|| stop.load(std::sync::atomic::Ordering::Relaxed))?;
                if f.hollows > 0 {
                    status.warnings.push(format!("{} closed hollow{} inside: powder or resin cannot get out unless you make a hole, or leave the skin out", f.hollows, if f.hollows == 1 { "" } else { "s" }));
                }
                st.bodies.remove(body);
                st.meshes.insert(*body, Arc::new(MeshBody { positions: f.mesh.positions, indices: f.mesh.indices, groups: vec![] }));
            }
            FeatureKind::MeshEdit { body, op } => {
                let mb = st.meshes.get(body).ok_or_else(|| format!("{body} is not a mesh body"))?.clone();
                let tm = construct_mesh::TriMesh { positions: mb.positions.clone(), indices: mb.indices.clone() };
                // the triangles of the listed groups, each of which must exist
                let within = |list: &[u32]| -> FResult<Vec<bool>> {
                    if mb.groups.is_empty() {
                        return Err("the mesh has no face groups yet: make them first (Mesh Edit > Face groups)".into());
                    }
                    if let Some(g) = list.iter().find(|g| !mb.groups.contains(g)) {
                        return Err(format!("the mesh has no face group g{g}"));
                    }
                    Ok(mb.groups.iter().map(|g| list.contains(g)).collect())
                };
                let mut groups = vec![];
                let out = match op {
                    MeshOp::PlaneCut { plane, offset, keep, cap } => {
                        let fr = self.plane_frame(plane, st, status)?;
                        let n = fr.z().normalize();
                        status.plane = Some(fr);
                        let o = fr.origin + n * Self::len(ev, offset)?;
                        let [above, below] = construct_mesh::cut::plane_cut(&tm, o, n, *cap);
                        if above.mesh.indices.is_empty() || below.mesh.indices.is_empty() {
                            return Err("the plane does not cut the mesh".into());
                        }
                        // triangles keep their group; the cut face is a new one
                        let new = mb.groups.iter().max().map_or(0, |g| g + 1);
                        let grouped = |s: &construct_mesh::cut::Side| if mb.groups.is_empty() { vec![] } else { s.from.iter().map(|f| f.map_or(new, |i| mb.groups[i as usize])).collect() };
                        if [(&above, *keep != KeepSide::Below), (&below, *keep != KeepSide::Above)].iter().any(|(s, kept)| *kept && s.open) {
                            status.warnings.push("the mesh is open or crosses itself where it is cut, so the cut is left open: repair it or fill its holes first".into());
                        }
                        if *keep == KeepSide::Both {
                            let id = Self::new_body_id(st, fid);
                            let g = grouped(&below);
                            st.meshes.insert(id, Arc::new(MeshBody { positions: below.mesh.positions, indices: below.mesh.indices, groups: g }));
                            groups = grouped(&above);
                            above.mesh
                        } else {
                            let s = if *keep == KeepSide::Above { above } else { below };
                            groups = grouped(&s);
                            s.mesh
                        }
                    }
                    MeshOp::FaceGroups { angle } => {
                        let a = Self::ang(ev, angle)?.to_degrees();
                        if !(a > 0.0 && a < 180.0) {
                            return Err("the angle must be between 0 and 180 degrees".into());
                        }
                        groups = construct_mesh::groups::face_groups(&tm, a);
                        tm
                    }
                    MeshOp::CombineGroups { groups: list } => {
                        let hit = within(list)?;
                        let Some(low) = list.iter().min().filter(|_| list.len() > 1) else {
                            return Err("click two or more face groups to combine".into());
                        };
                        groups = mb.groups.iter().zip(hit).map(|(g, h)| if h { *low } else { *g }).collect();
                        tm
                    }
                    MeshOp::DeleteGroups { groups: list } => {
                        let hit = within(list)?;
                        if list.is_empty() {
                            return Err("click the face groups to delete".into());
                        }
                        let mut m = tm;
                        m.indices = m.indices.chunks_exact(3).zip(&hit).filter(|(_, h)| !**h).flat_map(|(t, _)| t.iter().copied()).collect();
                        groups = mb.groups.iter().zip(&hit).filter(|(_, h)| !**h).map(|(g, _)| *g).collect();
                        m
                    }
                    MeshOp::Repair => construct_mesh::repair(&tm),
                    MeshOp::FillHoles => {
                        let (m, n) = construct_mesh::fill_holes(&tm);
                        if n == 0 {
                            status.warnings.push("the mesh has no holes".into());
                        }
                        m
                    }
                    MeshOp::Smooth { iterations, factor } => {
                        let n = Self::count(ev, iterations)?;
                        let f = Self::num(ev, factor)?;
                        if !(f > 0.0 && f < 1.0) {
                            return Err("the smoothing factor must be between 0 and 1".into());
                        }
                        construct_mesh::smooth(&tm, n, f)
                    }
                    MeshOp::Reduce { cell } => construct_mesh::reduce(&tm, Self::len(ev, cell)?),
                    MeshOp::Simplify { off, left } => {
                        use construct_mesh::simplify::{Until, simplify};
                        let until = match (off.trim().is_empty(), left.trim().is_empty()) {
                            (false, true) => Until::Off(Self::len(ev, off)?),
                            (true, false) => Until::Left(Self::count(ev, left)?),
                            _ => return Err("give the greatest deviation, or how many triangles are to be left".into()),
                        };
                        if matches!(until, Until::Off(d) if !(d > 0.0)) {
                            return Err("the greatest deviation must be above nothing".into());
                        }
                        let stop = self.stop.clone();
                        let s = simplify(&tm, &mb.groups, until, &|| stop.load(std::sync::atomic::Ordering::Relaxed)).ok_or("stopped")?;
                        status.notes.push(format!("{} triangles became {}, at most {:.4} mm off", tm.triangle_count(), s.mesh.triangle_count(), s.off));
                        if let Until::Left(n) = until && s.mesh.triangle_count() > n {
                            status.warnings.push("no more triangles can go without the mesh folding over or touching itself".into());
                        }
                        groups = s.groups;
                        s.mesh
                    }
                    MeshOp::Lattice { .. } => unreachable!("filled above"),
                };
                if out.indices.is_empty() {
                    return Err("the edit left no triangles".into());
                }
                // smoothing moves corners and keeps every triangle; the others rebuild the mesh
                if matches!(op, MeshOp::Smooth { .. }) && out.indices.len() == mb.indices.len() {
                    groups = mb.groups.clone();
                } else if groups.is_empty() && !mb.groups.is_empty() {
                    status.warnings.push("this edit rebuilt the mesh, so its face groups are gone".into());
                }
                st.meshes.insert(*body, Arc::new(MeshBody { positions: out.positions, indices: out.indices, groups }));
            }
            FeatureKind::SurfaceLoft { sections, ruled, closed, rails } => {
                let mut secs = Vec::new();
                for (sketch, curves) in sections {
                    let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                    let chain = sk.sketch.chain(&all_if_empty(&sk.sketch, curves))?;
                    secs.push((sk.frame, chain.iter().map(to_pseg).collect::<Vec<PSeg>>()));
                }
                let secs = crate::loft::aligned(&secs);
                let mut how = LoftHow { ruled: *ruled, closed: *closed, ..Default::default() };
                if let [first, .., last] = &secs[..] {
                    for r in rails {
                        how.rails.push(crate::loft::from_near(&self.path(st, r, status)?, crate::loft::middle(first), crate::loft::middle(last)));
                    }
                }
                let out = self.kernel.sheet_loft(&secs, &how).map_err(|e| loft_error(ke(e), &how))?;
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::SurfaceSweep { sketch, curves, path_sketch, path_curves } => {
                let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                let pk = st.sketches.get(path_sketch).ok_or_else(|| format!("sketch {path_sketch} is not available"))?.clone();
                let chain: Vec<PSeg> = sk.sketch.chain(&all_if_empty(&sk.sketch, curves))?.iter().map(to_pseg).collect();
                let path: Vec<PSeg> = pk.sketch.chain(&all_if_empty(&pk.sketch, path_curves))?.iter().map(to_pseg).collect();
                let out = self.kernel.sheet_sweep(&sk.frame, &chain, &pk.frame, &path).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::Patch { sketch, profiles } => {
                let (frame, regions) = self.regions(st, *sketch, profiles)?;
                let out = self.kernel.patch(&frame, &regions).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::Stitch { bodies, tolerance } => {
                let tol = Self::len(ev, tolerance)?;
                if bodies.is_empty() {
                    return Err("pick the surfaces to stitch".into());
                }
                let mut hs = Vec::new();
                let mut inputs = Vec::new();
                for b in bodies {
                    let s = st.bodies.get(b).ok_or_else(|| format!("body {b} is not available"))?.clone();
                    hs.push(s.h);
                    inputs.push(s.names.clone());
                }
                let (out, _solid) = self.kernel.stitch(&hs, tol).map_err(ke)?;
                status.warnings.extend(out.warnings.iter().cloned());
                let names = self.name(fid, &out, inputs.iter().map(|n| &**n).collect())?;
                for b in &bodies[1..] {
                    st.bodies.remove(b);
                }
                st.bodies.insert(bodies[0], BodyState { h: out.body, names });
            }
            FeatureKind::Repair { bodies, gap, close } => {
                let gap = Self::len(ev, gap)?;
                if gap < 0.0 {
                    return Err("the gap to sew across cannot be negative".into());
                }
                let Some(first) = bodies.first() else { return Err("pick the body to repair".into()) };
                let mut hs = Vec::new();
                let mut inputs = Vec::new();
                for b in bodies {
                    let s = st.bodies.get(b).ok_or_else(|| format!("body {b} is not available"))?;
                    if !hs.contains(&s.h) {
                        hs.push(s.h);
                        inputs.push(s.names.clone());
                    }
                }
                let (out, did) = self.kernel.repair(&hs, gap, *close).map_err(ke)?;
                status.notes = did.did;
                if did.openings > 0 {
                    status.warnings.push(format!("{} left, so this is a surface and not a solid", if did.openings == 1 { "1 opening is".to_string() } else { format!("{} openings are", did.openings) }));
                } else if status.notes.is_empty() && did.left.is_empty() {
                    status.notes.push("nothing needed mending".into());
                }
                status.warnings.extend(did.left.iter().map(|p| format!("still wrong: {p}")));
                let names = self.name(fid, &out, inputs.iter().map(|n| &**n).collect())?;
                for b in &bodies[1..] {
                    st.bodies.remove(b);
                }
                st.bodies.insert(*first, BodyState { h: out.body, names });
            }
            FeatureKind::Blend { from, to, meet, flip, weight } => {
                let mut sides = Vec::new();
                for (i, edges) in [from, to].into_iter().enumerate() {
                    if edges.is_empty() {
                        return Err(format!("pick the edges of the {} side", ["first", "second"][i]));
                    }
                    let w = if weight[i].trim().is_empty() { 1.0 } else { Self::num(ev, &weight[i])? };
                    let mut all = Vec::new();
                    for e in edges {
                        let h = self.edge(st, e, status)?;
                        let b = st.bodies.get(&e.body).ok_or_else(|| format!("body {} is not available", e.body))?;
                        all.push(construct_geom::FillSide { body: b.h, edge: h, how: meet[i], other: flip[i] });
                    }
                    sides.push(construct_geom::BlendSide { edges: all, meet: meet[i], weight: w });
                }
                let out = self.kernel.blend(&sides[0], &sides[1]).map_err(ke)?;
                status.warnings.extend(out.warnings.iter().cloned());
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::Ruled { edges, way, distance, angle, flip, mitred, join, sketch, curves } => {
                let d = Self::len(ev, distance)?;
                let a = if angle.trim().is_empty() { 0.0 } else { Self::ang(ev, angle)? };
                if edges.is_empty() && sketch.is_none() {
                    return Err("pick the edges for the surface to stand on".into());
                }
                let way = match way {
                    RuledWay::Tangent => RuledAlong::Tangent,
                    RuledWay::Normal => RuledAlong::Normal,
                    RuledWay::Along(x) => RuledAlong::Along(self.axis(x, st, status)?.1),
                };
                let mut sides = Vec::new();
                if let Some(id) = sketch {
                    if *join {
                        return Err("on a sketch there is no surface to join it to: leave Join off".into());
                    }
                    // a wall on the far side of the sketch's plane, which it goes on from or stands square to
                    let sk = st.sketches.get(id).ok_or_else(|| format!("sketch {id} is not available"))?.clone();
                    let up = matches!(way, RuledAlong::Normal) || !*flip;
                    for group in connected_curves(&sk.sketch, &all_if_empty(&sk.sketch, curves)) {
                        let segs: Vec<PSeg> = sk.sketch.chain(&group)?.iter().map(to_pseg).collect();
                        let wall = self.kernel.sheet_extrude(&sk.frame, &segs, if up { -1.0 } else { 0.0 }, if up { 0.0 } else { 1.0 }).map_err(ke)?.body;
                        let (o, z) = (sk.frame.origin, sk.frame.z().normalize());
                        for h in self.kernel.edges(wall).map_err(ke)? {
                            let i = self.kernel.edge_info(h).map_err(ke)?;
                            if [i.start, i.mid, i.end].iter().all(|p| (*p - o).dot(z).abs() < 1e-6) {
                                sides.push(construct_geom::FillSide { body: wall, edge: h, how: Meeting::Touch, other: false });
                            }
                        }
                    }
                    if sides.is_empty() {
                        return Err("the sketch has no curves to stand on".into());
                    }
                }
                for e in edges.iter().filter(|_| sketch.is_none()) {
                    let h = self.edge(st, e, status)?;
                    let b = st.bodies.get(&e.body).ok_or_else(|| format!("body {} is not available", e.body))?;
                    sides.push(construct_geom::FillSide { body: b.h, edge: h, how: Meeting::Touch, other: *flip });
                }
                // (in the sketch's plane the other side is half a turn on, leaned to the same side of it)
                let a = if sketch.is_some() && *flip && matches!(way, RuledAlong::Normal) { std::f64::consts::PI - a } else { a };
                let outs = self.kernel.ruled(&sides, way, d, a, *mitred).map_err(ke)?;
                if *join {
                    let on = edges[0].body;
                    let b = st.bodies[&on].clone();
                    if edges.iter().any(|e| e.body != on) {
                        return Err("joined, it stands on the edges of one surface".into());
                    }
                    if !self.kernel.is_sheet(b.h) {
                        return Err("it cannot be joined to a solid: leave Join off".into());
                    }
                    let mut hs = vec![b.h];
                    let mut named = vec![b.names.clone()];
                    for out in &outs {
                        named.push(self.name(fid, out, vec![])?);
                        hs.push(out.body);
                    }
                    for s in &sides {
                        if self.kernel.edge_faces(b.h, s.edge).map_err(ke)?.len() != 1 {
                            return Err("only free edges can have it joined on: this one has a face on either side".into());
                        }
                    }
                    let (out, _) = self.kernel.stitch(&hs, 1e-4).map_err(ke)?;
                    let names = self.name(fid, &out, named.iter().map(|n| &**n).collect())?;
                    st.bodies.insert(on, BodyState { h: out.body, names });
                } else {
                    for out in outs {
                        let names = self.name(fid, &out, vec![])?;
                        let id = Self::new_body_id(st, fid);
                        st.bodies.insert(id, BodyState { h: out.body, names });
                    }
                }
            }
            FeatureKind::Untrim { faces, what, edges, distance } => {
                let grow = if distance.trim().is_empty() { 0.0 } else { Self::len(ev, distance)? };
                if !(grow >= 0.0) {
                    return Err("the distance cannot be less than nothing".into());
                }
                if faces.is_empty() {
                    return Err("click the faces to make whole".into());
                }
                let mut by_body: BTreeMap<BodyId, (Vec<FaceH>, Vec<EdgeH>)> = BTreeMap::new();
                for r in faces {
                    let h = self.face(st, r, status)?;
                    by_body.entry(r.body).or_default().0.push(h);
                }
                let picked = *what == UntrimLoops::Picked;
                if picked && edges.is_empty() {
                    return Err("click an edge of each opening to fill".into());
                }
                for e in edges.iter().filter(|_| picked) {
                    let h = self.edge(st, e, status)?;
                    by_body.get_mut(&e.body).ok_or("click edges of the faces to make whole")?.1.push(h);
                }
                for (bid, (fs, es)) in by_body {
                    if es.is_empty() && picked {
                        return Err("click an edge of an opening on each body".into());
                    }
                    let b = st.bodies[&bid].clone();
                    if !self.kernel.is_sheet(b.h) {
                        return Err(format!("body {bid} is a solid: Untrim is for surfaces (Delete Face closes a hole in a solid)"));
                    }
                    let (holes, outside) = (*what != UntrimLoops::Outside, *what != UntrimLoops::Inside);
                    let out = self.kernel.untrim(b.h, &fs, &es, holes, outside, grow).map_err(ke)?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(bid, BodyState { h: out.body, names });
                }
            }
            FeatureKind::BoundaryPatch { edges, meet, flip, own, through } => {
                let mut sides = Vec::new();
                for e in edges {
                    let h = self.edge(st, e, status)?;
                    let b = st.bodies.get(&e.body).ok_or_else(|| format!("body {} is not available", e.body))?;
                    let (how, other) = own.iter().find(|o| o.edge.body == e.body && o.edge.name == e.name).map_or((*meet, *flip), |o| (o.how, o.flip));
                    sides.push(construct_geom::FillSide { body: b.h, edge: h, how, other });
                }
                let (mut curves, mut points) = (Vec::new(), Vec::new());
                for id in through {
                    let sk = st.sketches.get(id).ok_or_else(|| format!("sketch {id} is not available"))?;
                    let all = all_if_empty(&sk.sketch, &[]);
                    let loose = centres(&sk.sketch, &[]);
                    if all.is_empty() && loose.is_empty() {
                        return Err("the sketch to pass through has no curves or points in it".into());
                    }
                    for group in connected_curves(&sk.sketch, &all) {
                        curves.push((sk.frame, sk.sketch.chain(&group)?.iter().map(to_pseg).collect::<Vec<PSeg>>()));
                    }
                    points.extend(loose.iter().filter_map(|q| sk.sketch.pos(*q)).map(|q| sk.frame.to_world(DVec2::new(q[0], q[1]))));
                }
                let out = self.kernel.fill(&sides, &curves, &points).map_err(ke)?;
                status.warnings.extend(out.warnings.iter().cloned());
                let names = self.name(fid, &out, vec![])?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::Trim { body, tool, flip } => {
                let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                let out = match tool {
                    TrimTool::Body(t) if t == body => return Err("pick another body to trim with".into()),
                    TrimTool::Body(t) if st.bodies.get(t).is_some_and(|t| self.kernel.is_sheet(t.h)) => {
                        if !self.kernel.is_sheet(b.h) {
                            return Err(format!("body {body} is a solid; Split Body cuts solids"));
                        }
                        let tb = st.bodies[t].clone();
                        let faces = self.kernel.faces(tb.h).map_err(ke)?;
                        let [ahead, behind] = self.kernel.split_by_faces(b.h, &faces).map_err(ke)?;
                        let out = if *flip { ahead } else { behind };
                        let names = self.name(fid, &out, vec![&b.names, &tb.names])?;
                        (out, names)
                    }
                    TrimTool::Body(t) => {
                        let tb = st.bodies.get(t).ok_or_else(|| format!("body {t} is not available"))?.clone();
                        let op = if *flip { BoolOp::Intersect } else { BoolOp::Subtract };
                        let out = self.boolean(b.h, tb.h, op).map_err(ke)?;
                        let names = self.name(fid, &out, vec![&b.names, &tb.names])?;
                        (out, names)
                    }
                    TrimTool::Plane(p) => {
                        let fr = self.plane_frame(p, st, status)?.normalized();
                        let (lo, hi) = self.kernel.bounds(b.h).map_err(ke)?;
                        let size = 4.0 * ((hi - lo).length() + (fr.origin - (lo + hi) / 2.0).length()) + 1.0;
                        let centre = fr.origin + fr.x * ((lo + hi) / 2.0 - fr.origin).dot(fr.x) + fr.y * ((lo + hi) / 2.0 - fr.origin).dot(fr.y);
                        // the box covering the side to remove: along the normal, or against it when flipped
                        let corner = Frame3 { origin: centre - fr.x * size / 2.0 - fr.y * size / 2.0 + fr.z() * if *flip { -size } else { 0.0 }, ..fr };
                        let bx = self.kernel.primitive(&Primitive::Box { dx: size, dy: size, dz: size }, &corner).map_err(ke)?;
                        let bnames = self.name(fid, &bx, vec![])?;
                        let out = self.boolean(b.h, bx.body, BoolOp::Subtract).map_err(ke)?;
                        let names = self.name(fid, &out, vec![&b.names, &bnames])?;
                        (out, names)
                    }
                };
                st.bodies.insert(*body, BodyState { h: out.0.body, names: out.1 });
            }
            FeatureKind::Constrain { moving, constraints } => {
                use crate::asm::Rel;
                let mut cons = Vec::new();
                for (i, c) in constraints.iter().enumerate() {
                    let group = doc.rigid_group(*moving);
                    let on = |g: &GeoRef| match g {
                        GeoRef::Face(f) => group.contains(&f.body),
                        GeoRef::Edge(e) => group.contains(&e.body),
                        _ => false,
                    };
                    if !on(&c.a) {
                        return Err(format!("constraint {}: its first item must be on the moving body {moving}", i + 1));
                    }
                    if on(&c.b) {
                        return Err(format!("constraint {}: its second item must not be on the moving body", i + 1));
                    }
                    let v = |ang: bool| -> FResult<f64> {
                        if c.value.trim().is_empty() {
                            Ok(0.0)
                        } else if ang {
                            Self::ang(ev, &c.value)
                        } else {
                            Self::len(ev, &c.value)
                        }
                    };
                    let rel = match c.kind {
                        AsmKind::Mate => Rel::Mate(v(false)?),
                        AsmKind::Flush => Rel::Flush(v(false)?),
                        AsmKind::Concentric => Rel::Concentric,
                        AsmKind::Angle => Rel::Angle(v(true)?),
                        AsmKind::Parallel => Rel::Parallel,
                    };
                    let a = self.geo(&c.a, st, status)?;
                    let b = self.geo(&c.b, st, status)?;
                    cons.push((a, b, rel));
                }
                let s = crate::asm::solve(&cons)?;
                if s.residual > 1e-6 {
                    return Err(format!("the constraints cannot all hold together (off by {:.4}); remove one that conflicts", s.residual));
                }
                self.move_group(st, fid, doc, *moving, &s.transform)?;
            }
            FeatureKind::Unstitch { body } => {
                let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                let outs = self.kernel.unstitch(b.h).map_err(ke)?;
                st.bodies.remove(body);
                for out in outs {
                    let names = self.name(fid, &out, vec![&b.names])?;
                    let id = Self::new_body_id(st, fid);
                    st.bodies.insert(id, BodyState { h: out.body, names });
                }
            }
            FeatureKind::ReverseNormal { body } => {
                let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                let out = self.kernel.reverse(b.h).map_err(ke)?;
                let names = self.name(fid, &out, vec![&b.names])?;
                st.bodies.insert(*body, BodyState { h: out.body, names });
            }
            FeatureKind::ContourFlange { sketch, curves, thickness, bend_radius, width, flip, op, targets } => {
                let (t, r, w) = (Self::len(ev, thickness)?, Self::len(ev, bend_radius)?, Self::len(ev, width)?);
                if t <= 0.0 || r < 0.0 || w <= 0.0 {
                    return Err("thickness and width must be positive, the bend radius not negative".into());
                }
                let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                let chain = sk.sketch.chain(&all_if_empty(&sk.sketch, curves))?;
                let region = flange_region(&chain, t, r, *flip)?;
                let out = self.kernel.extrude(&sk.frame, &[region], 0.0, w).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::Unfold { face, k_factor } => {
                let k = Self::num(ev, k_factor)?;
                if !(0.0..=1.0).contains(&k) {
                    return Err("the K-factor is between 0 and 1".into());
                }
                let h = self.face(st, face, status)?;
                let b = st.bodies.get(&face.body).ok_or_else(|| format!("body {} is not available", face.body))?.clone();
                let (out, bends) = self.kernel.unfold(b.h, h, k).map_err(ke)?;
                if self.not_flattened(b.h, h)?.1.abs() > 1e-6 {
                    status.warnings.push("the flat pattern is not the whole body: what is not plain sheet (steps, countersinks, a second thickness) is left out".into());
                }
                if bends.is_empty() {
                    status.warnings.push("no bends found: the body is already flat".into());
                }
                let names = self.name(fid, &out, vec![])?;
                st.bodies.insert(face.body, BodyState { h: out.body, names });
            }
            FeatureKind::EdgeFlange { edge, also, length, angle, bend_radius, k_factor, insets, relief } => {
                let th = Self::ang(ev, angle)?;
                let (l, r, k) = (Self::len(ev, length)?, Self::len(ev, bend_radius)?, Self::num(ev, k_factor)?);
                if th == 0.0 || th.abs() >= std::f64::consts::PI {
                    return Err("the flange angle must be between -180° and 180°, not 0".into());
                }
                if l <= 0.0 || r < 0.0 || !(0.0..=1.0).contains(&k) {
                    return Err("the length must be positive, the bend radius not negative and the K-factor between 0 and 1".into());
                }
                let or = |s: &String| if s.trim().is_empty() { Ok(None) } else { Self::len(ev, s).map(Some) };
                let set_in = [or(&insets[0])?.unwrap_or(0.0), or(&insets[1])?.unwrap_or(0.0)];
                let relief = [or(&relief[0])?, or(&relief[1])?];
                let mut done: Vec<&EdgeRef> = Vec::new();
                for e in std::iter::once(edge).chain(also) {
                    if done.iter().any(|d| d.body == e.body && d.name == e.name) {
                        continue;
                    }
                    self.edge_flange(st, fid, e, [th, l, r], set_in, relief, status)?;
                    done.push(e);
                }
            }
            FeatureKind::JoinByBend { a, b, bend_radius } => {
                let r = Self::len(ev, bend_radius)?;
                self.join_by_bend(st, fid, a, b, r, status)?;
            }
            FeatureKind::CornerClosure { a, b, gap, overlap, flip, relief } => {
                let over = if overlap.trim().is_empty() { None } else { Some(Self::num(ev, overlap)?) };
                let cut = if relief.trim().is_empty() { 0.0 } else { Self::len(ev, relief)? };
                let gap = Self::len(ev, gap)?;
                self.corner_closure(st, fid, a, b, gap, over, *flip, cut, status)?;
            }
            FeatureKind::Rip { along, gap, side } => self.rip(st, ev, fid, along, gap, *side, status)?,
            FeatureKind::Bend { face, sketch, line, angle, bend_radius, k_factor, flip } => {
                let th = Self::ang(ev, angle)?;
                let r = Self::len(ev, bend_radius)?;
                let k = Self::num(ev, k_factor)?;
                if th == 0.0 || th.abs() >= std::f64::consts::PI {
                    return Err("the bend angle must be between -180° and 180°, not 0".into());
                }
                if r < 0.0 || !(0.0..=1.0).contains(&k) {
                    return Err("the bend radius must not be negative and the K-factor is between 0 and 1".into());
                }
                let fh = self.face(st, face, status)?;
                let b = st.bodies.get(&face.body).ok_or_else(|| format!("body {} is not available", face.body))?.clone();
                let fi = self.kernel.face_info(fh).map_err(ke)?;
                if fi.kind != construct_geom::SurfaceKind::Plane {
                    return Err("bend from a flat face of the sheet".into());
                }
                let sk = st.sketches.get(sketch).ok_or_else(|| format!("sketch {sketch} is not available"))?.clone();
                let seg = sk.sketch.chain(&[*line])?.first().cloned().ok_or("the bend line is missing")?;
                let Seg::Line { a, b: bb, .. } = seg else {
                    return Err("the bend line must be a straight sketch line".into());
                };
                let (pa, pb) = (sk.frame.to_world(DVec2::new(a[0], a[1])), sk.frame.to_world(DVec2::new(bb[0], bb[1])));
                let n = fi.normal.normalize();
                // the line, dropped onto the face's plane
                let onto = |p: DVec3| p - n * (p - fi.point).dot(n);
                let (pa, pb) = (onto(pa), onto(pb));
                let mut u = (pb - pa).try_normalize().ok_or("the bend line has no length")?;
                if (sk.frame.to_world(DVec2::new(bb[0], bb[1])) - sk.frame.to_world(DVec2::new(a[0], a[1]))).cross(n).length() < 1e-9 {
                    return Err("the bend line runs along the face's normal".into());
                }
                if *flip {
                    u = -u;
                }
                let pb = pa + u;
                let out = self.bend_sheet(b.h, n, pa, pb, th, r, k)?;
                let names = self.name(fid, &out, vec![])?;
                st.bodies.insert(face.body, BodyState { h: out.body, names });
            }
            FeatureKind::Pipe { path, diameter, wall, op, targets } => {
                let r = Self::len(ev, diameter)? / 2.0;
                if r <= 0.0 {
                    return Err("the pipe diameter must be positive".into());
                }
                let w = if wall.trim().is_empty() { None } else { Some(Self::len(ev, wall)?) };
                if w.is_some_and(|w| w <= 0.0 || w >= r) {
                    return Err("the wall must be thinner than the pipe's radius".into());
                }
                let (pf0, chain) = self.chain_of(st, path, status)?;
                let first = chain.first().ok_or("the pipe path is empty")?;
                let t2 = match *first {
                    Seg::Line { a, b, .. } => DVec2::new(b[0] - a[0], b[1] - a[1]),
                    Seg::Arc { a0, a1, .. } => DVec2::new(-a0.sin(), a0.cos()) * (a1 - a0).signum(),
                    Seg::Circle { .. } => DVec2::new(0.0, 1.0),
                    Seg::Spline { ref n, .. } => {
                        let (u0, u1) = n.domain();
                        let (p, q) = (n.eval(u0), n.eval(u0 + (u1 - u0) * 1e-6));
                        DVec2::new(q[0] - p[0], q[1] - p[1])
                    }
                };
                let s0 = first.start();
                let o = pf0.to_world(DVec2::new(s0[0], s0[1]));
                let z = (pf0.x * t2.x + pf0.y * t2.y).normalize();
                let x = pf0.z().normalize();
                let pf = Frame3 { origin: o, x, y: z.cross(x) };
                let region = PRegion {
                    outer: vec![PSeg::Circle { c: DVec2::ZERO, r, tag: 1 }],
                    holes: w.map(|w| vec![vec![PSeg::Circle { c: DVec2::ZERO, r: r - w, tag: 2 }]]).unwrap_or_default(),
                };
                let segs: Vec<PSeg> = chain.iter().map(to_pseg).collect();
                let out = self.kernel.sweep(&pf, &[region], &(pf0, segs), &SweepHow::default()).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::Joint { moving, on_moving, target, kind, angle, offset, slide, tilt, flip, limits, link, as_built, along } => {
                let opt = |t: &str, ang: bool| -> FResult<f64> {
                    if t.trim().is_empty() {
                        Ok(0.0)
                    } else if ang {
                        Self::ang(ev, t)
                    } else {
                        Self::len(ev, t)
                    }
                };
                let own = |o: &JointOrigin| match o {
                    // of the component that moves, or of one inside it
                    JointOrigin::Origin(id) => Some(doc.component_of(*moving).is_some_and(|c| crate::component::with_parts(&doc.components, &c.name).into_iter().any(|c| c.origin == Some(*id)))),
                    _ => None,
                };
                if !*as_built && own(on_moving) == Some(false) {
                    return Err("that origin is not of the component that moves".into());
                }
                if !*as_built && own(target) == Some(true) {
                    return Err("a component cannot be joined to its own origin".into());
                }
                // it would go on from wherever it stands, each time it is worked out
                if !*as_built && target.body() == Some(*moving) {
                    return Err("a body cannot be joined to itself: pick a place on another body, or a point".into());
                }
                let ft = self.joint_frame(target, false, st, ev, status)?;
                let fm = if *as_built { ft } else { self.joint_frame(on_moving, true, st, ev, status)? };
                let bound = |pair: &[String; 2], ang: bool| -> FResult<(f64, f64)> {
                    let lo = if pair[0].trim().is_empty() { f64::NEG_INFINITY } else { opt(&pair[0], ang)? };
                    let hi = if pair[1].trim().is_empty() { f64::INFINITY } else { opt(&pair[1], ang)? };
                    if lo > hi {
                        return Err("a joint limit's low end is above its high end".into());
                    }
                    Ok((lo, hi))
                };
                let (alo, ahi) = bound(&limits.angle, true)?;
                let (dlo, dhi) = bound(&limits.offset, false)?;
                let at_rest = |t: &str, ang: bool, (lo, hi): (f64, f64), what: &str| -> FResult<f64> {
                    if t.trim().is_empty() {
                        return Ok(0f64.clamp(lo, hi));
                    }
                    let v = opt(t, ang)?;
                    if v < lo || v > hi {
                        return Err(format!("the rest {what} is outside the joint's limits"));
                    }
                    Ok(v)
                };
                let rest = (at_rest(&limits.rest[0], true, (alo, ahi), "angle")?, at_rest(&limits.rest[1], false, (dlo, dhi), "offset")?);
                let mut a = if angle.trim().is_empty() { rest.0 } else { opt(angle, true)? };
                let mut d = if offset.trim().is_empty() { rest.1 } else { opt(offset, false)? };
                if let Some(l) = link {
                    let of = *st.moved.get(&l.joint).ok_or("the joint it is linked to is not available")?;
                    let read = |t: &str, m: JointMotion| if m == JointMotion::Angle { Self::ang(ev, t) } else { Self::len(ev, t) };
                    let (moves, by) = (read(&l.moves, l.of)?, read(&l.by, l.motion)?);
                    if moves.abs() < 1e-12 {
                        return Err("a link needs an amount the other joint moves".into());
                    }
                    let push = of[l.of as usize] * by / moves;
                    *if l.motion == JointMotion::Angle { &mut a } else { &mut d } += push;
                }
                // a motion past a limit is held there
                if a < alo || a > ahi {
                    status.warnings.push(format!("the angle is held at its limit ({:.2}°)", a.clamp(alo, ahi).to_degrees()));
                    a = a.clamp(alo, ahi);
                }
                if d < dlo || d > dhi {
                    status.warnings.push(format!("the offset is held at its limit ({:.3})", d.clamp(dlo, dhi)));
                    d = d.clamp(dlo, dhi);
                }
                let (sx, sy) = (opt(&slide[0], false)?, opt(&slide[1], false)?);
                let tl = opt(tilt, true)?;
                // which motions each kind allows
                let (a, d, sx, sy, tl) = match kind {
                    JointKind::Rigid => (a, d, 0.0, 0.0, 0.0),
                    JointKind::Revolute => (a, d, 0.0, 0.0, 0.0),
                    JointKind::Slider => (a, d, 0.0, 0.0, 0.0),
                    JointKind::Cylindrical | JointKind::PinSlot => (a, d, 0.0, 0.0, 0.0),
                    JointKind::Planar => (a, d, sx, sy, 0.0),
                    JointKind::Ball => (a, d, 0.0, 0.0, tl),
                };
                let mat = |f: &Frame3| {
                    let z = f.z().normalize();
                    let x = f.x.normalize();
                    DMat4::from_cols(x.extend(0.0), z.cross(x).extend(0.0), z.extend(0.0), f.origin.extend(1.0))
                };
                let mate = if *flip { DMat4::IDENTITY } else { DMat4::from_rotation_x(std::f64::consts::PI) };
                let turned = if *flip { DMat4::from_rotation_x(std::f64::consts::PI) } else { DMat4::IDENTITY };
                // which way the offset goes, in the frame the motion is made in
                let mut way = DVec3::Z;
                if *kind == JointKind::PinSlot {
                    way = DVec3::X;
                    if let Some(e) = along {
                        let h = self.edge(st, e, status)?;
                        let info = self.kernel.edge_info(h).map_err(ke)?;
                        if info.kind != construct_geom::CurveKind::Line {
                            return Err("a slot runs along a straight edge".into());
                        }
                        let v = info.end - info.start;
                        let big = [v.x, v.y, v.z].into_iter().max_by(|a, b| (a.abs() + 1e-9 * a.signum()).total_cmp(&(b.abs() + 1e-9 * b.signum()))).unwrap_or(1.0);
                        let v = v.normalize_or_zero() * big.signum();
                        let z = ft.z().normalize();
                        let v = (v - z * v.dot(z)).try_normalize().filter(|w| w.dot(v) > 1e-6).ok_or("the slot runs along the joint's axis; pick an edge across it")?;
                        let v = if *as_built && *flip { -v } else { v };
                        let into = if *as_built { mat(&ft) * turned } else { mat(&ft) };
                        way = into.inverse().transform_vector3(v);
                    }
                }
                let pose = |t: f64| {
                    let on = |from: f64, to: f64| from + (to - from) * t;
                    let motion = DMat4::from_translation(DVec3::new(sx * t, sy * t, 0.0) + way * on(rest.1, d)) * DMat4::from_rotation_z(on(rest.0, a)) * DMat4::from_rotation_x(tl * t);
                    // from where it was made: there and back through the same frame
                    let there = if *as_built { mat(&ft) * turned } else { mat(&ft) };
                    let back = if *as_built { turned * mat(&ft).inverse() } else { mate * mat(&fm).inverse() };
                    there * motion * back
                };
                let mut t = 1.0;
                if limits.contact {
                    let turn = (a - rest.0).abs() + tl.abs();
                    let slide = DVec3::new(sx, sy, d - rest.1).length();
                    if let Some((free, other)) = self.first_contact(st, &doc.rigid_group(*moving), &pose, ft.origin, turn, slide)? {
                        t = free;
                        let mut at = Vec::new();
                        if turn > 0.0 {
                            at.push(format!("{:.2}°", (rest.0 + (a - rest.0) * t).to_degrees()));
                        }
                        if slide > 0.0 {
                            at.push(format!("{:.3} mm", if sx == 0.0 && sy == 0.0 { rest.1 + (d - rest.1) * t } else { slide * t }));
                        }
                        let name = doc.body_names.get(&other).cloned().or_else(|| doc.feature(doc.maker(other.0)).map(|f| f.name.clone())).unwrap_or_else(|| format!("body {other}"));
                        status.warnings.push(format!("stopped by contact with {name} at {}", at.join(", ")));
                    }
                }
                let m = pose(t);
                self.move_group(st, fid, doc, *moving, &m)?;
                st.joints.insert(fid, (ft.origin, ft.z().normalize() * if *as_built && *flip { -1.0 } else { 1.0 }));
                st.moved.insert(fid, [(a - rest.0) * t, (d - rest.1) * t]);
                {
                    use crate::mechanism::{Link, Values};
                    let blank = |t: &str| t.trim().is_empty();
                    let still = Values { angle: rest.0, offset: rest.1, slide: [0.0; 2], tilt: 0.0, round: glam::DQuat::IDENTITY };
                    let on = target.body().or_else(|| match target {
                        JointOrigin::Origin(id) => doc.components.iter().find(|c| c.origin == Some(*id)).and_then(|c| crate::component::with_parts(&doc.components, &c.name).into_iter().flat_map(|c| &c.bodies).find(|b| st.has(**b)).copied()),
                        _ => None,
                    });
                    let link = Link {
                        joint: fid,
                        // (the one it names first)
                        bodies: std::iter::once(*moving).chain(doc.rigid_group(*moving).into_iter().filter(|b| b != moving)).collect(),
                        on,
                        kind: *kind,
                        apart: *as_built,
                        order: doc.index_of(fid).unwrap_or(0),
                        since: st.put.get(moving).copied().or_else(|| doc.index_of(doc.maker(moving.0))).unwrap_or(0),
                        before: m.inverse(),
                        there: if *as_built { mat(&ft) * turned } else { mat(&ft) },
                        way,
                        rest: still,
                        at: Values { angle: rest.0 + (a - rest.0) * t, offset: rest.1 + (d - rest.1) * t, slide: [sx * t, sy * t], tilt: tl * t, ..still },
                        limits: [(alo, ahi), (dlo, dhi)],
                        free: [blank(angle), blank(offset), blank(&slide[0]), blank(&slide[1]), blank(angle) && blank(tilt)],
                        follows: match link {
                            Some(l) => {
                                let read = |t: &str, m: JointMotion| if m == JointMotion::Angle { Self::ang(ev, t) } else { Self::len(ev, t) };
                                Some((l.joint, l.of, l.motion, read(&l.by, l.motion)? / read(&l.moves, l.of)?))
                            }
                            None => None,
                        },
                    };
                    // (one that placed the same body before no longer holds it)
                    st.links.retain(|l| !l.0.bodies.contains(moving));
                    let stood = [st.root(*moving).1, on.map_or(DMat4::IDENTITY, |b| st.root(b).1)];
                    st.links.push((link, stood));
                }
            }
            FeatureKind::CloseLoop { a, b, kind } => self.close_loop(st, fid, doc, (a, b, *kind), ev, status)?,
            FeatureKind::Thicken { faces, thickness, symmetric, op, targets } => {
                if faces.is_empty() {
                    return Err("no faces selected".into());
                }
                let t = Self::len(ev, thickness)?;
                let hs: Vec<FaceH> = faces.iter().map(|r| self.face(st, r, status)).collect::<FResult<_>>()?;
                let out = self.kernel.thicken(&hs, t, *symmetric).map_err(ke)?;
                let parents: Vec<BodyId> = faces.iter().map(|f| f.body).collect();
                let olds: Vec<_> = parents.iter().filter_map(|b| st.bodies.get(b)).map(|b| b.names.clone()).collect();
                let names = self.name(fid, &out, olds.iter().map(|n| &**n).collect())?;
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::OffsetSurface { faces, distance } => {
                if faces.is_empty() {
                    return Err("no faces selected".into());
                }
                let d = Self::len(ev, distance)?;
                if d.abs() < 1e-9 {
                    return Err("the offset distance must not be zero".into());
                }
                let hs: Vec<FaceH> = faces.iter().map(|r| self.face(st, r, status)).collect::<FResult<_>>()?;
                let out = self.kernel.offset_sheet(&hs, d).map_err(ke)?;
                let olds: Vec<_> = faces.iter().filter_map(|f| st.bodies.get(&f.body)).map(|b| b.names.clone()).collect();
                let names = self.name(fid, &out, olds.iter().map(|n| &**n).collect())?;
                let id = Self::new_body_id(st, fid);
                st.bodies.insert(id, BodyState { h: out.body, names });
            }
            FeatureKind::OffsetBody { body, distance, rounded } => {
                let d = Self::len(ev, distance)?;
                let b = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.clone();
                let out = self.kernel.offset_body(b.h, d, *rounded).map_err(|e| crossed(e, FAR))?;
                self.still_sound(b.h, &out, FAR)?;
                let names = self.name(fid, &out, vec![&b.names])?;
                st.bodies.insert(*body, BodyState { h: out.body, names });
            }
            FeatureKind::Text { plane, text, position, height, stroke, depth, op, targets } => {
                let fr = self.plane_frame(plane, st, status)?;
                let (x, y) = (Self::len(ev, &position[0])?, Self::len(ev, &position[1])?);
                let (h, w, d) = (Self::len(ev, height)?, Self::len(ev, stroke)?, Self::len(ev, depth)?);
                if !(h > 0.0 && w > 0.0) {
                    return Err("text height and stroke must be positive".into());
                }
                let fr = fr.translated(fr.x * x + fr.y * y);
                let out = self.kernel.text_solid(&fr, text, h, w, d).map_err(ke)?;
                let names = self.name(fid, &out, vec![])?;
                self.apply_op(st, fid, *op, out, names, targets, status)?;
            }
            FeatureKind::Scale { bodies, factor, point, xyz } => {
                let k = match xyz {
                    None => DVec3::splat(Self::num(ev, factor)?),
                    Some(v) => DVec3::new(Self::num(ev, &v[0])?, Self::num(ev, &v[1])?, Self::num(ev, &v[2])?),
                };
                if !(k.min_element() > 0.0) {
                    return Err("scale factors must be positive".into());
                }
                let c = DVec3::new(Self::len(ev, &point[0])?, Self::len(ev, &point[1])?, Self::len(ev, &point[2])?);
                let m = DMat4::from_translation(c) * DMat4::from_scale(k) * DMat4::from_translation(-c);
                if bodies.is_empty() {
                    return Err("no bodies selected".into());
                }
                for id in bodies {
                    if let Some(mesh) = st.meshes.get_mut(id) {
                        *mesh = Arc::new(mesh.transformed(&m));
                        continue;
                    }
                    let b = st.bodies.get(id).ok_or_else(|| format!("body {id} is not available"))?.clone();
                    let out = self.kernel.transform(b.h, &m).map_err(ke)?;
                    let names = self.name(fid, &out, vec![&b.names])?;
                    st.bodies.insert(*id, BodyState { h: out.body, names });
                }
            }
            FeatureKind::Derive { attachment, bodies, place, no_bodies, .. } => {
                if self.depth >= 8 {
                    return Err("derived documents are nested more than 8 deep".into());
                }
                let bytes = doc.attachments.get(attachment).ok_or_else(|| format!("the derived document {attachment} is missing"))?;
                let src: DerivedSource = serde_json::from_slice(bytes).map_err(|e| format!("the derived document {attachment} is unreadable: {e}"))?;
                let mut sub_doc = src.document;
                sub_doc.attachments = src.attachments;
                let mut sub = self.nested(None)();
                let scene = sub.recompute(&sub_doc);
                if scene.stopped {
                    return Err("stopped".into());
                }
                if scene.errors() > 0 {
                    let first = scene.status.values().flat_map(|s| s.errors.iter()).next().cloned().unwrap_or_default();
                    return Err(format!("the derived document {} has {} error(s): {first}", sub_doc.meta.name, scene.errors()));
                }
                let mut picked = Vec::new();
                // surfaces and meshes come where they are named
                let (mut sheets, mut meshes) = (Vec::new(), Vec::new());
                for b in &scene.bodies {
                    let solid = |b: &SceneBody| matches!(b.kind, SceneBodyKind::Solid { .. });
                    // (a solid of the same name is the one that is meant)
                    let named = bodies.iter().any(|n| *n == b.name) && (solid(b) || !scene.bodies.iter().any(|o| o.name == b.name && solid(o)));
                    if *no_bodies || !named && !(bodies.is_empty() && solid(b)) {
                        continue;
                    }
                    let gone = || format!("body {} of the derived document is not available", b.id);
                    match b.kind {
                        SceneBodyKind::Solid { .. } => picked.push((b.name.clone(), sub.body_handle(b.id).ok_or_else(gone)?)),
                        SceneBodyKind::Mesh => meshes.push(sub.mesh_body(b.id).ok_or_else(gone)?),
                        _ => sheets.push(sub.body_handle(b.id).ok_or_else(gone)?),
                    }
                }
                for n in bodies.iter().filter(|_| !no_bodies) {
                    if !scene.bodies.iter().any(|b| b.name == *n) {
                        return Err(format!("the derived document has no body named {n}"));
                    }
                }
                let other: Vec<&str> = scene.bodies.iter().filter(|b| !matches!(b.kind, SceneBodyKind::Solid { .. })).map(|b| b.name.as_str()).collect();
                if bodies.is_empty() && picked.is_empty() && !no_bodies {
                    return Err(if other.is_empty() { "the derived document has no bodies: its sketches and planes can come without any (No bodies)".into() } else { format!("the derived document has no solid bodies; surfaces and meshes come when they are named: {}", other.join(", ")) });
                }
                if bodies.is_empty() && !other.is_empty() && !no_bodies {
                    status.warnings.push(format!("only the solids of {} came across: name its surfaces and meshes to bring them too ({})", sub_doc.meta.name, other.join(", ")));
                }
                // across kernels through STEP (exact B-rep)
                let mut got = Vec::new();
                if !picked.is_empty() {
                    let step = sub.kernel.export_step(&picked).map_err(ke)?;
                    got = self.kernel.import_step(&step).map_err(ke)?;
                    status.warnings.extend(self.kernel.left_out().iter().cloned());
                }
                if got.len() != picked.len() {
                    status.warnings.push(format!("{} of {} bodies came across", got.len(), picked.len()));
                }
                // (surfaces after the solids, so that those keep their numbers)
                if !sheets.is_empty() {
                    let text = sub.kernel.write_bodies(&sheets).map_err(ke)?;
                    got.extend(self.kernel.read_bodies(&text).map_err(ke)?.into_iter().map(|h| (String::new(), h)));
                }
                let at = match place {
                    Some(p) => Some(Self::placing(ev, p)?),
                    None => None,
                };
                let m = at.unwrap_or(DMat4::IDENTITY);
                let frame = |f: &Frame3| Frame3 { origin: m.transform_point3(f.origin), x: m.transform_vector3(f.x), y: m.transform_vector3(f.y) };
                st.brought.insert(fid, Arc::new(Brought {
                    sketches: scene.sketches.iter().map(|(f, s)| (f.0, Arc::new(SolvedSketch { frame: frame(&s.frame), ..(**s).clone() }))).collect(),
                    planes: scene.planes.iter().map(|(f, p)| (f.0, frame(p))).collect(),
                    axes: scene.axes.iter().map(|(f, a)| (f.0, (m.transform_point3(a.0), m.transform_vector3(a.1)))).collect(),
                    points: scene.points.iter().map(|(f, p)| (f.0, m.transform_point3(*p))).collect(),
                }));
                for (_, mut h) in got {
                    if let Some(m) = &at {
                        h = self.kernel.transform(h, m).map_err(ke)?.body;
                    }
                    let lineage = Lineage { faces: self.kernel.faces(h).map_err(ke)?.into_iter().map(|f| (f, vec![])).collect() };
                    let out = OpOut { body: h, lineage, warnings: vec![] };
                    let names = self.name(fid, &out, vec![])?;
                    let id = Self::new_body_id(st, fid);
                    st.bodies.insert(id, BodyState { h, names });
                }
                for mesh in meshes {
                    let id = Self::new_body_id(st, fid);
                    st.meshes.insert(id, at.as_ref().map_or_else(|| mesh.clone(), |m| Arc::new(mesh.transformed(m))));
                }
            }
            FeatureKind::Insert { attachment, on, .. } => {
                let bytes = doc.attachments.get(attachment).ok_or_else(|| format!("the inserted design {attachment} is missing"))?;
                let part = self.insert(attachment, bytes)?;
                let f = self.plane_frame(on, st, status)?;
                for (n, mesh) in &part.meshes {
                    st.meshes.insert(BodyId(fid, *n), Arc::new(mesh.transformed(&stands(&f))));
                }
                for (n, out, names) in self.bring(fid, &part, &f, status)? {
                    st.bodies.insert(BodyId(fid, n), BodyState { h: out.body, names });
                }
            }
            FeatureKind::Custom { name, script, values, on, op, targets } => {
                let part = self.scripted(name, script, values, ev, doc.units)?;
                let f = self.plane_frame(on, st, status)?;
                if *op != BodyOp::NewBody && !part.meshes.is_empty() {
                    return Err("the script made a mesh, which can only be a body of its own".into());
                }
                for (n, mesh) in &part.meshes {
                    st.meshes.insert(BodyId(fid, *n), Arc::new(mesh.transformed(&stands(&f))));
                }
                for (n, out, names) in self.bring(fid, &part, &f, status)? {
                    if *op == BodyOp::NewBody {
                        st.bodies.insert(BodyId(fid, n), BodyState { h: out.body, names });
                    } else {
                        self.apply_op(st, fid, *op, out, names, targets, status)?;
                    }
                }
            }
            FeatureKind::Base { attachment, bodies } => {
                let bytes = doc.attachments.get(attachment).ok_or_else(|| format!("the embedded file {attachment} is missing"))?;
                let text = std::str::from_utf8(bytes).map_err(|_| "the embedded bodies cannot be read")?;
                let hs = self.kernel.read_bodies(text).map_err(ke)?;
                if hs.len() != bodies.len() {
                    return Err("the embedded file does not have the bodies the feature names".into());
                }
                for (h, b) in hs.into_iter().zip(bodies) {
                    let faces = self.kernel.faces(h).map_err(ke)?;
                    if faces.len() != b.faces.len() {
                        return Err(format!("the embedded file does not have the faces of body {}", b.id));
                    }
                    if st.bodies.contains_key(&b.id) || st.meshes.contains_key(&b.id) {
                        return Err(format!("there is a body {} already", b.id));
                    }
                    let mut names = Names::default();
                    names.faces.extend(faces.into_iter().zip(b.faces.iter().cloned()));
                    naming::name_edges(self.kernel.as_ref(), h, &mut names).map_err(ke)?;
                    st.bodies.insert(b.id, BodyState { h, names: Arc::new(names) });
                }
            }
            FeatureKind::Around { attachment, faces: called, .. } => {
                let bytes = doc.attachments.get(attachment).ok_or_else(|| format!("the embedded file {attachment} is missing"))?;
                let text = std::str::from_utf8(bytes).map_err(|_| "the embedded body cannot be read")?;
                let hs = self.kernel.read_bodies(text).map_err(ke)?;
                let [h] = hs[..] else { return Err("the embedded file is not of one body".into()) };
                let faces = self.kernel.faces(h).map_err(ke)?;
                if faces.len() != called.len() {
                    return Err("the embedded file does not have the faces the feature names".into());
                }
                let mut names = Names::default();
                names.faces.extend(faces.into_iter().zip(called.iter().cloned()));
                naming::name_edges(self.kernel.as_ref(), h, &mut names).map_err(ke)?;
                st.around.insert(BodyId(fid, 0), BodyState { h, names: Arc::new(names) });
            }
            FeatureKind::ImportStep { attachment } => {
                let bytes = doc
                    .attachments
                    .get(attachment)
                    .ok_or_else(|| format!("the embedded file {attachment} is missing"))?;
                let text = String::from_utf8_lossy(bytes);
                let lower = attachment.to_ascii_lowercase();
                let bodies = if lower.ends_with(".igs") || lower.ends_with(".iges") {
                    self.kernel.import_iges(&text)
                } else {
                    self.kernel.import_step(&text)
                }
                .map_err(ke)?;
                let (notes, left) = self.kernel.take_notes();
                if !notes.is_empty() || !left.is_empty() {
                    self.noted = Some((fid, notes, left));
                }
                status.warnings.extend(self.kernel.left_out().iter().cloned());
                for (n, h) in bodies {
                    let wrong = match self.problems_cache.get(&h) {
                        Some(p) => p.clone(),
                        None => self.kernel.check(h).unwrap_or_else(|e| vec![e.to_string()]),
                    };
                    self.problems_cache.insert(h, wrong.clone());
                    if let Some(p) = wrong.first() {
                        let more = if wrong.len() > 1 { format!(" and {} more", wrong.len() - 1) } else { String::new() };
                        status.warnings.push(format!("{n} came in damaged; Repair can mend much of this. {p}{more}"));
                    }
                    let lineage = Lineage {
                        faces: self
                            .kernel
                            .faces(h)
                            .map_err(ke)?
                            .into_iter()
                            .map(|f| (f, vec![]))
                            .collect(),
                    };
                    let out = OpOut {
                        body: h,
                        lineage,
                        warnings: vec![],
                    };
                    let names = self.name(fid, &out, vec![])?;
                    let id = Self::new_body_id(st, fid);
                    st.bodies.insert(id, BodyState { h, names });
                }
            }
            FeatureKind::ImportMesh { attachment } => {
                let bytes = doc
                    .attachments
                    .get(attachment)
                    .ok_or_else(|| format!("the embedded file {attachment} is missing"))?;
                let dec = self
                    .mesh_decoder
                    .ok_or("no mesh reader is available in this build")?;
                let m = dec(attachment, bytes)?;
                let id = Self::new_body_id(st, fid);
                st.meshes.insert(id, Arc::new(m));
            }
        }
        Ok(())
    }

    /// Repeats at each of `mats` what the features did to `body`, one after the other as they
    /// stand in the timeline, or what `faces` form.
    #[allow(clippy::too_many_arguments)]
    fn repeat_all(&mut self, doc: &Document, fid: FeatureId, feature: &FeatureId, also: &[FeatureId], body: &BodyId, faces: Option<&[FaceRef]>, mats: &[DMat4], skip: &[u32], st: &mut State, status: &mut FeatureStatus) -> FResult<()> {
        let mut all = vec![*feature];
        if faces.is_none() {
            all.extend(also);
            all.sort_by_key(|f| doc.index_of(*f));
            all.dedup();
        }
        let mut copies = None;
        for f in &all {
            let (before, after) = self.repeated(doc, fid, f, body, faces, st, status)?;
            self.repeat_change(fid, body, before, after, mats, skip, st, status).map_err(|e| match doc.feature(*f) {
                Some(f) if all.len() > 1 => format!("{}: {e}", f.name),
                _ => e,
            })?;
            copies.get_or_insert_with(|| status.copies.clone());
        }
        status.copies = copies.unwrap_or_default();
        Ok(())
    }

    /// `body` before and after the change that a feature pattern or mirror repeats: what
    /// `feature` did, or what `faces` form (before: the body healed without them).
    #[allow(clippy::too_many_arguments)]
    fn repeated(&mut self, doc: &Document, fid: FeatureId, feature: &FeatureId, body: &BodyId, faces: Option<&[FaceRef]>, st: &State, status: &mut FeatureStatus) -> FResult<(Option<BodyH>, BodyH)> {
        if let Some(faces) = faces {
            if faces.is_empty() {
                return Err("no faces selected".into());
            }
            if faces.iter().any(|f| f.body != *body) {
                return Err("the faces are not all on one body".into());
            }
            let hs: Vec<FaceH> = faces.iter().map(|f| self.face(st, f, status)).collect::<FResult<_>>()?;
            let now = st.bodies.get(body).ok_or_else(|| format!("body {body} is not available"))?.h;
            let out = self.kernel.remove_faces(now, &hs).map_err(|e| format!("what to repeat could not be worked out; of a hole, pocket or boss, pick every face ({})", ke(e)))?;
            return Ok((Some(out.body), now));
        }
        let active = doc.active();
        let here = active.iter().position(|g| g.id == fid).ok_or("feature not in the timeline")?;
        let src = active.iter().position(|g| g.id == *feature).ok_or_else(|| format!("feature {feature} is not in the timeline"))?;
        if src >= here {
            return Err(format!("feature {feature} comes after this pattern"));
        }
        if active[src].suppressed || self.left_out.contains(feature) {
            return Err(format!("feature {feature} is suppressed"));
        }
        // the body just before and just after the feature
        let after = self.cache[src].state.bodies.get(body).ok_or_else(|| format!("body {body} does not exist after {feature}"))?.h;
        let before = if src == 0 { None } else { self.cache[src - 1].state.bodies.get(body).map(|b| b.h) };
        Ok((before, after))
    }

    /// Applies again, at each of `mats`, the material that turns `before` into `after`.
    #[allow(clippy::too_many_arguments)]
    fn repeat_change(&mut self, fid: FeatureId, body: &BodyId, before: Option<BodyH>, after: BodyH, mats: &[DMat4], skip: &[u32], st: &mut State, status: &mut FeatureStatus) -> FResult<()> {
        let cur = st.bodies.get(body).cloned().ok_or_else(|| format!("body {body} is not available"))?;
        // material added and material removed (None when nothing)
        let delta = |k: &mut Self, a: BodyH, b: BodyH| -> FResult<Option<BodyH>> {
            match k.boolean(a, b, BoolOp::Subtract) {
                Ok(o) => Ok(Some(o.body)),
                Err(e) if e.to_string().contains("empty result") => Ok(None),
                Err(e) => Err(format!("what to repeat could not be worked out; of a hole, pocket or boss, pick every face ({})", ke(e))),
            }
        };
        let (added, removed) = match before {
            Some(b) => (delta(self, after, b)?, delta(self, b, after)?),
            None => (Some(after), None),
        };
        if added.is_none() && removed.is_none() {
            return Err(format!("there is nothing to repeat: body {body} was not changed"));
        }
        if let Some((lo, hi)) = removed.or(added).and_then(|b| self.kernel.bounds(b).ok()) {
            status.copies = mats.iter().map(|m| m.transform_point3((lo + hi) / 2.0)).collect();
        }
        let mut acc = cur;
        for (_, m) in mats.iter().enumerate().filter(|(k, _)| !skip.contains(&(*k as u32 + 2))) {
            for (tool, op) in [(removed, BoolOp::Subtract), (added, BoolOp::Union)] {
                let Some(t) = tool else { continue };
                let moved = self.kernel.transform(t, m).map_err(ke)?;
                let out = match self.boolean(acc.h, moved.body, op) {
                    Ok(o) => o,
                    Err(e) => return Err(format!("an instance could not be applied: {}", ke(e))),
                };
                status.warnings.extend(out.warnings.iter().cloned());
                let names = self.name(fid, &out, vec![&acc.names])?;
                acc = BodyState { h: out.body, names };
            }
        }
        st.bodies.insert(*body, acc);
        Ok(())
    }

    fn pattern_mats(&mut self, kind: &PatternKind, ev: &Evaluated, st: &mut State, status: &mut FeatureStatus) -> FResult<Vec<DMat4>> {
        let mats: Vec<DMat4> = match kind {
            PatternKind::Mirror { plane } => vec![mirror_in(&self.plane_frame(plane, st, status)?)],
            PatternKind::Linear {
                axis,
                count,
                spacing,
                second,
                spread,
            } => {
                let (_, d) = self.axis(axis, st, status)?;
                let n = Self::count(ev, count)?;
                let s = spread.step(Self::len(ev, spacing)?, n);
                let (mut rows, mut across, mut lay) = (1, DVec3::ZERO, Spread::default());
                if let Some(r) = second {
                    let (_, e) = self.axis(&r.axis, st, status)?;
                    if e.cross(d).length() < 1e-9 {
                        return Err("both directions of the pattern run along the same line".into());
                    }
                    rows = Self::count(ev, &r.count)?;
                    across = e * r.spread.step(Self::len(ev, &r.spacing)?, rows);
                    lay = r.spread;
                }
                if n * rows > 10000 {
                    return Err(format!("{} copies; a pattern makes 10000 at most", n * rows));
                }
                // row by row, the original first
                (1..n * rows).map(|k| DMat4::from_translation(d * s * spread.steps(k % n) + across * lay.steps(k / n))).collect()
            }
            PatternKind::Circular { axis, count, angle, both } => {
                let lay = Spread { both: *both, whole: false };
                let (o, d) = self.axis(axis, st, status)?;
                let n = Self::count(ev, count)?;
                let total = Self::ang(ev, angle)?;
                if total.abs() > std::f64::consts::TAU + 1e-9 {
                    return Err("the pattern goes round more than once: its angle must be between -360 and 360 degrees".into());
                }
                let full = (total.abs() - std::f64::consts::TAU).abs() < 1e-9;
                let step = if full {
                    total / n as f64
                } else if n > 1 {
                    total / (n - 1) as f64
                } else {
                    0.0
                };
                (1..n)
                    .map(|i| {
                        DMat4::from_translation(o)
                            * DMat4::from_axis_angle(d, step * lay.steps(i))
                            * DMat4::from_translation(-o)
                    })
                    .collect()
            }
            PatternKind::Path { path, count, distance, orient, run } => {
                use construct_sketch::profile::{chain_length, chain_point};
                let (pf0, chain) = self.chain_of(st, path, status)?;
                let n = Self::count(ev, count)?;
                let total = chain_length(&chain);
                if !(total > 0.0) {
                    return Err("the pattern path has no length".into());
                }
                let closed = chain.first().zip(chain.last()).is_some_and(|(a, b)| {
                    let (s, e) = (a.start(), b.end());
                    ((s[0] - e[0]).powi(2) + (s[1] - e[1]).powi(2)).sqrt() < 1e-9
                });
                let at = if run.start.trim().is_empty() { 0.0 } else { Self::num(ev, &run.start)? };
                if !(0.0..=1.0).contains(&at) {
                    return Err(format!("the start is a place on the path from 0 to 1, got {at}"));
                }
                let from = at * total;
                let lay = Spread { both: run.both, whole: false };
                // the path there is in the copies' direction, and behind
                let (ahead, behind) = match (closed, run.flip) {
                    (true, _) => (total, total),
                    (_, false) => (total - from, from),
                    (_, true) => (from, total - from),
                };
                let step = if distance.trim().is_empty() {
                    if closed {
                        // all the way round: n copies over the loop
                        total / n as f64
                    } else {
                        let (fore, back) = if run.both { (n / 2, (n - 1) / 2) } else { (n - 1, 0) };
                        let room = |l: f64, k: usize| if k == 0 { f64::INFINITY } else { l / k as f64 };
                        let s = room(ahead, fore).min(room(behind, back));
                        if s.is_finite() { s } else { 0.0 }
                    }
                } else {
                    let dist = Self::len(ev, distance)?;
                    let span = if run.gaps { dist * (n - 1) as f64 } else { dist };
                    if !(dist > 0.0) || span > total + 1e-9 {
                        return Err(format!("the copies would span {span:.3}; the path is {total:.3} long"));
                    }
                    match (run.gaps, closed && (dist - total).abs() < 1e-9) {
                        (true, _) => dist,
                        (_, true) => dist / n as f64,
                        _ if n > 1 => dist / (n - 1) as f64,
                        _ => 0.0,
                    }
                };
                if n > 1 && step < 1e-9 {
                    return Err("there is no path left on that side of the start".into());
                }
                let place = |i: usize| -> FResult<f64> {
                    let s = from + step * lay.steps(i) * if run.flip { -1.0 } else { 1.0 };
                    if closed {
                        return Ok(s.rem_euclid(total));
                    }
                    if s < -1e-9 || s > total + 1e-9 {
                        return Err(format!("copy {} would lie past the end of the path", i + 1));
                    }
                    Ok(s.clamp(0.0, total))
                };
                let (p0, t0) = chain_point(&chain, from).ok_or("the pattern path is empty")?;
                let w0 = pf0.to_world(DVec2::new(p0[0], p0[1]));
                let nz = pf0.z().normalize();
                let a0 = t0[1].atan2(t0[0]);
                let places = (1..n).map(place).collect::<FResult<Vec<f64>>>()?;
                places
                    .into_iter()
                    .map(|s| {
                        let (p, t) = chain_point(&chain, s).unwrap_or((p0, t0));
                        let w = pf0.to_world(DVec2::new(p[0], p[1]));
                        if *orient {
                            let da = t[1].atan2(t[0]) - a0;
                            DMat4::from_translation(w) * DMat4::from_axis_angle(nz, da) * DMat4::from_translation(-w0)
                        } else {
                            DMat4::from_translation(w - w0)
                        }
                    })
                    .collect()
            }
        };
        // a point off every axis comes to the same place twice only where two copies do
        let p = DVec3::new(0.37, 0.61, 0.83) * 1e3;
        let mut at: Vec<[i64; 3]> = std::iter::once(p).chain(mats.iter().map(|m| m.transform_point3(p))).map(|q| (q * 1e6).round().as_i64vec3().to_array()).collect();
        at.sort_unstable();
        if at.windows(2).any(|w| w[0] == w[1]) {
            status.warnings.push("copies of the pattern lie in the same place: check its distance or angle".into());
        }
        Ok(mats)
    }

    /// The middle of the box round these bodies.
    fn middle(&self, st: &State, bodies: &[BodyId]) -> Option<DVec3> {
        let of = |b: &BodyId| match st.meshes.get(b) {
            Some(m) => m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).map(|p| (p, p)).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))),
            None => self.kernel.bounds(st.bodies.get(b)?.h).ok(),
        };
        bodies.iter().filter_map(of).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).map(|(lo, hi)| (lo + hi) / 2.0)
    }

    /// Copies of bodies at each of `mats`. With `join` they become one with the original:
    /// solids united, surfaces sewn where their edges meet within that distance.
    #[allow(clippy::too_many_arguments)]
    fn copies(
        &mut self,
        st: &mut State,
        fid: FeatureId,
        bodies: &[BodyId],
        mats: &[DMat4],
        skip: &[u32],
        join: Option<f64>,
        status: &mut FeatureStatus,
    ) -> FResult<()> {
        if bodies.is_empty() {
            return Err("no bodies selected".into());
        }
        for (s, src) in bodies.iter().enumerate() {
            if let Some(mesh) = st.meshes.get(src).cloned() {
                if join.is_some() {
                    return Err("a mesh can be copied but not joined to its copies: turn Join off, or make it a solid first (Mesh to Solid)".into());
                }
                for (k, m) in mats.iter().enumerate().filter(|(k, _)| !skip.contains(&(*k as u32 + 2))) {
                    st.meshes.insert(BodyId(fid, (s * mats.len() + k) as u32), Arc::new(mesh.transformed(m)));
                }
                continue;
            }
            let b = st
                .bodies
                .get(src)
                .ok_or_else(|| format!("body {src} is not available"))?
                .clone();
            let mut acc = b.clone();
            let sheet = self.kernel.is_sheet(b.h);
            for (k, m) in mats.iter().enumerate().filter(|(k, _)| !skip.contains(&(*k as u32 + 2))) {
                let out = self.kernel.transform(b.h, m).map_err(ke)?;
                // Copies get names prefixed by their instance so they never collide.
                let mut pre = Names::default();
                for (h, n) in &b.names.faces {
                    pre.faces
                        .insert(*h, format!("{fid}.{}.{}/{n}", src.1, k + 1));
                }
                let names = self.name(fid, &out, vec![&pre])?;
                // a copy keeps its number whichever others are left out
                let id = BodyId(fid, (s * mats.len() + k) as u32);
                if let (true, Some(gap)) = (sheet, join) {
                    match self.kernel.stitch(&[acc.h, out.body], gap) {
                        Ok((u, _)) => {
                            let un = self.name(fid, &u, vec![&acc.names, &names])?;
                            acc = BodyState { h: u.body, names: un };
                        }
                        Err(e) => {
                            status.warnings.push(format!("a copy of {src} stays a surface of its own: {}", ke(e)));
                            st.bodies.insert(id, BodyState { h: out.body, names });
                        }
                    }
                } else if join.is_some() {
                    let u = self
                        .kernel
                        .boolean(acc.h, out.body, BoolOp::Union)
                        .map_err(ke)?;
                    status.warnings.extend(u.warnings.iter().cloned());
                    let un = self.name(fid, &u, vec![&acc.names, &names])?;
                    acc = BodyState {
                        h: u.body,
                        names: un,
                    };
                } else {
                    st.bodies.insert(id, BodyState { h: out.body, names });
                }
            }
            if join.is_some() {
                st.bodies.insert(*src, acc);
            }
        }
        Ok(())
    }
}

fn boxes_overlap(a: &(DVec3, DVec3), b: &(DVec3, DVec3)) -> bool {
    let e = 1e-6;
    a.0.x <= b.1.x + e
        && b.0.x <= a.1.x + e
        && a.0.y <= b.1.y + e
        && b.0.y <= a.1.y + e
        && a.0.z <= b.1.z + e
        && b.0.z <= a.1.z + e
}

/// How far apart the edges of surfaces may be to be sewn together, where nothing else is asked.
const SEW: f64 = 0.01;

/// What takes everything to its mirror image in the plane of `fr`.
fn mirror_in(fr: &Frame3) -> DMat4 {
    DMat4::from_translation(fr.origin) * reflection(fr.z().normalize()) * DMat4::from_translation(-fr.origin)
}

fn reflection(n: DVec3) -> DMat4 {
    let c = |v: DVec3| v - n * 2.0 * v.dot(n);
    DMat4::from_cols(
        c(DVec3::X).extend(0.0),
        c(DVec3::Y).extend(0.0),
        c(DVec3::Z).extend(0.0),
        glam::DVec4::W,
    )
}

/// The sketch frame for a planar face: origin at the projection of the world origin, x axis
/// horizontal where possible. Deterministic, so a sketch on a face is stable across recomputes.
pub fn face_frame(point: DVec3, normal: DVec3) -> Frame3 {
    let n = normal.normalize();
    let origin = n * point.dot(n);
    let x = if n.z.abs() < 0.9 {
        DVec3::Z.cross(n).normalize()
    } else {
        DVec3::X
    };
    let x = (x - n * x.dot(n)).normalize();
    Frame3 {
        origin,
        x,
        y: n.cross(x),
    }
}

pub fn to_pseg(s: &Seg) -> PSeg {
    match s {
        Seg::Line { a, b, curve } => PSeg::Line {
            a: DVec2::new(a[0], a[1]),
            b: DVec2::new(b[0], b[1]),
            tag: *curve,
        },
        Seg::Arc { c, r, a0, a1, curve } => PSeg::Arc {
            c: DVec2::new(c[0], c[1]),
            r: *r,
            a0: *a0,
            a1: *a1,
            tag: *curve,
        },
        Seg::Circle { c, r, curve } => PSeg::Circle {
            c: DVec2::new(c[0], c[1]),
            r: *r,
            tag: *curve,
        },
        Seg::Spline { n, curve } => PSeg::Spline {
            degree: n.degree,
            knots: n.knots.clone(),
            ctrl: n.ctrl.iter().map(|c| DVec2::new(c[0], c[1])).collect(),
            weights: n.weights.clone(),
            tag: *curve,
        },
    }
}

pub fn to_pregion(r: &Region) -> PRegion {
    PRegion {
        outer: r.outer.segs.iter().map(to_pseg).collect(),
        holes: r.holes.iter().map(|h| h.segs.iter().map(to_pseg).collect()).collect(),
    }
}

/// The closed 2D band of a contour flange: the chain filleted at each corner (bends), offset
/// by the thickness to one side, and capped at both ends.
fn flange_region(chain: &[Seg], t: f64, r: f64, flip: bool) -> Result<PRegion, String> {
    let mut pts: Vec<DVec2> = Vec::new();
    for s in chain {
        match s {
            Seg::Line { a, b, .. } => {
                if pts.is_empty() {
                    pts.push(DVec2::new(a[0], a[1]));
                }
                pts.push(DVec2::new(b[0], b[1]));
            }
            _ => return Err("a contour flange is drawn with lines only; bends are added at the corners".into()),
        }
    }
    if pts.len() < 2 || (pts[0] - pts[pts.len() - 1]).length() < 1e-9 {
        return Err("a contour flange needs an open chain of lines".into());
    }
    // the sheet lies to the left of travel (or right when flipped): d is the signed offset
    let d = if flip { -t } else { t };
    let mut side_a: Vec<PSeg> = Vec::new();
    let mut side_b: Vec<PSeg> = Vec::new();
    let left = |u: DVec2| DVec2::new(-u.y, u.x);
    let mut start = pts[0];
    let mut tag = 1u32;
    for i in 1..pts.len() {
        let p = pts[i];
        let dir_in = (p - pts[i - 1]).normalize();
        let (end, arc) = if i + 1 < pts.len() {
            let dir_out = (pts[i + 1] - p).normalize();
            let turn = dir_in.perp_dot(dir_out);
            if turn.abs() < 1e-9 {
                return Err("two lines of the chain are in line: join them".into());
            }
            // the inside of the bend: a left turn bends toward the left side
            let sheet_inside = (turn > 0.0) != flip;
            let ra = if sheet_inside { r + t } else { r };
            let (u1, u2) = (-dir_in, dir_out);
            let half = u1.dot(u2).clamp(-1.0, 1.0).acos() / 2.0;
            let dist = ra / half.tan();
            if dist > (p - pts[i - 1]).length() + 1e-9 || dist > (pts[i + 1] - p).length() + 1e-9 {
                return Err("a line is too short for its bend radius".into());
            }
            let (t1, t2) = (p + u1 * dist, p + u2 * dist);
            let c = p + (u1 + u2).normalize() * (ra / half.sin());
            let a0 = (t1 - c).y.atan2((t1 - c).x);
            let sweep = (std::f64::consts::PI - 2.0 * half) * turn.signum();
            (t1, Some((c, ra, a0, sweep, t2, turn > 0.0)))
        } else {
            (p, None)
        };
        let n = left(dir_in) * d;
        side_a.push(PSeg::Line { a: start, b: end, tag });
        side_b.push(PSeg::Line { a: start + n, b: end + n, tag: tag + 1000 });
        tag += 1;
        if let Some((c, ra, a0, sweep, t2, left_turn)) = arc {
            side_a.push(PSeg::Arc { c, r: ra, a0, a1: a0 + sweep, tag });
            // the offset side shares the centre; it is nearer it on the turn's inside
            let rb = if left_turn { ra - d } else { ra + d };
            side_b.push(PSeg::Arc { c, r: rb, a0, a1: a0 + sweep, tag: tag + 1000 });
            tag += 1;
            start = t2;
        }
    }
    let rev = |s: &PSeg| match *s {
        PSeg::Line { a, b, tag } => PSeg::Line { a: b, b: a, tag },
        PSeg::Arc { c, r, a0, a1, tag } => PSeg::Arc { c, r, a0: a1, a1: a0, tag },
        ref o => o.clone(),
    };
    let end = |s: &PSeg| match *s {
        PSeg::Line { b, .. } => b,
        PSeg::Arc { c, r, a1, .. } => c + DVec2::new(a1.cos(), a1.sin()) * r,
        PSeg::Circle { c, .. } => c,
        PSeg::Spline { ref ctrl, .. } => ctrl[ctrl.len() - 1],
    };
    let begin = |s: &PSeg| match *s {
        PSeg::Line { a, .. } => a,
        PSeg::Arc { c, r, a0, .. } => c + DVec2::new(a0.cos(), a0.sin()) * r,
        PSeg::Circle { c, .. } => c,
        PSeg::Spline { ref ctrl, .. } => ctrl[0],
    };
    let mut outer = side_a.clone();
    outer.push(PSeg::Line { a: end(side_a.last().unwrap()), b: end(side_b.last().unwrap()), tag: 2000 });
    outer.extend(side_b.iter().rev().map(rev));
    outer.push(PSeg::Line { a: begin(&side_b[0]), b: begin(&side_a[0]), tag: 2001 });
    // counter-clockwise outer loop
    let mut area = 0.0;
    for s in &outer {
        let (a, b) = (begin(s), end(s));
        area += a.perp_dot(b);
        if let PSeg::Arc { c, r, a0, a1, .. } = *s {
            // the arc's bulge beyond its chord
            area += r * r * ((a1 - a0) - (a1 - a0).sin());
            let _ = c;
        }
    }
    if area < 0.0 {
        outer = outer.iter().rev().map(rev).collect();
    }
    Ok(PRegion { outer, holes: vec![] })
}

/// The listed curves, or every non-construction curve when the list is empty.
/// What the kernel says of rails, in words that say what to do.
fn loft_error(e: String, how: &LoftHow) -> String {
    let more = if how.rails.is_empty() {
        ""
    } else if e.contains("corner") {
        ". Profiles with corners need a rail through every corner, in the same order on each"
    } else if e.contains("misses") {
        ". A rail has to cross the outline of every profile: hold its ends or points on them"
    } else {
        ""
    };
    e + more
}

fn all_if_empty(s: &construct_sketch::Sketch2d, curves: &[u32]) -> Vec<u32> {
    if curves.is_empty() {
        s.curves.iter().filter(|c| !c.construction).map(|c| c.id).collect()
    } else {
        curves.to_vec()
    }
}

/// A closed polygon profile (local 2D points) with tags 1..n.
/// The sketch points picked as centres, or every one that is not part of a curve.
fn centres(sketch: &construct_sketch::Sketch2d, picked: &[u32]) -> Vec<u32> {
    if !picked.is_empty() {
        return picked.to_vec();
    }
    let used: BTreeSet<u32> = sketch.curves.iter().flat_map(|c| construct_sketch::curve_points(&c.geom)).collect();
    sketch.points.iter().map(|p| p.id).filter(|id| !used.contains(id)).collect()
}

fn polygon_region(pts: &[DVec2]) -> PRegion {
    let n = pts.len();
    PRegion {
        outer: (0..n).map(|i| PSeg::Line { a: pts[i], b: pts[(i + 1) % n], tag: i as u32 + 1 }).collect(),
        holes: vec![],
    }
}

pub fn vertex_normals(p: &[[f32; 3]], idx: &[u32]) -> Vec<[f32; 3]> {
    let mut n = vec![glam::Vec3::ZERO; p.len()];
    for t in idx.chunks_exact(3) {
        let (a, b, c) = (
            glam::Vec3::from(p[t[0] as usize]),
            glam::Vec3::from(p[t[1] as usize]),
            glam::Vec3::from(p[t[2] as usize]),
        );
        let fnrm = (b - a).cross(c - a);
        for &i in t {
            n[i as usize] += fnrm;
        }
    }
    n.into_iter()
        .map(|v| v.normalize_or_zero().to_array())
        .collect()
}

/// A face extruded or revolved into its own body: Join and Intersect act on that body unless
/// others are named.
fn face_targets(op: BodyOp, targets: &[BodyId], faces: &[FaceRef]) -> Vec<BodyId> {
    let mut v = targets.to_vec();
    if v.is_empty() && matches!(op, BodyOp::Join | BodyOp::Intersect) {
        for f in faces {
            if !v.contains(&f.body) {
                v.push(f.body);
            }
        }
    }
    v
}

fn to_proj(p: &construct_geom::Projected2) -> construct_sketch::import::Proj {
    use construct_geom::Projected2 as P;
    use construct_sketch::import::Proj;
    match p {
        P::Line(a, b) => Proj::Line([a.x, a.y], [b.x, b.y]),
        P::Arc { c, r, a0, a1 } => Proj::Arc([c.x, c.y], *r, *a0, *a1),
        P::Circle { c, r } => Proj::Circle([c.x, c.y], *r),
        P::Chain(v) => Proj::Chain(v.iter().map(|q| [q.x, q.y]).collect()),
    }
}

/// The curves grouped into chains that meet end to end (by end point position); a closed
/// curve is a group of its own.
fn connected_curves(s: &construct_sketch::Sketch2d, ids: &[u32]) -> Vec<Vec<u32>> {
    let key = |p: [f64; 2]| ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64);
    let ends: Vec<(u32, Option<((i64, i64), (i64, i64))>)> = ids
        .iter()
        .filter_map(|id| s.curve(*id).map(|c| (*id, c)))
        .map(|(id, c)| {
            let e = c.geom.ends().and_then(|(a, b)| Some((key(s.pos(a)?), key(s.pos(b)?))));
            (id, e)
        })
        .collect();
    let mut parent: Vec<usize> = (0..ends.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for i in 0..ends.len() {
        for j in i + 1..ends.len() {
            if let (Some((a0, a1)), Some((b0, b1))) = (ends[i].1, ends[j].1)
                && (a0 == b0 || a0 == b1 || a1 == b0 || a1 == b1)
            {
                let (ri, rj) = (root(&mut parent, i), root(&mut parent, j));
                parent[ri] = rj;
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<u32>> = std::collections::BTreeMap::new();
    for i in 0..ends.len() {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(ends[i].0);
    }
    groups.into_values().collect()
}

/// The rigid motion taking a face at `cf` with normal `nf` onto one at `ct` with normal `nt`:
/// normals opposed (mated) or the same way (`flush`), centres together, then `offset` along
/// `nt` and turned `angle` about it.
pub fn align_matrix(cf: DVec3, nf: DVec3, ct: DVec3, nt: DVec3, flush: bool, offset: f64, angle: f64) -> DMat4 {
    let nt = nt.normalize();
    let want = if flush { nt } else { -nt };
    let nf = nf.normalize();
    // a half turn about any axis square to the normal when the two are exactly opposite
    let q = if nf.dot(want) < -1.0 + 1e-12 {
        glam::DQuat::from_axis_angle(nf.any_orthonormal_vector(), std::f64::consts::PI)
    } else {
        glam::DQuat::from_rotation_arc(nf, want)
    };
    DMat4::from_translation(ct + nt * offset) * DMat4::from_axis_angle(nt, angle) * DMat4::from_quat(q) * DMat4::from_translation(-cf)
}

/// From the world to a plane that something stands on.
fn stands(f: &Frame3) -> DMat4 {
    DMat4::from_cols(f.x.normalize().extend(0.0), f.y.normalize().extend(0.0), f.z().normalize().extend(0.0), f.origin.extend(1.0))
}

/// A value as text that reads back as the same.
fn plainly(q: construct_params::Quantity) -> String {
    use construct_params::Dim;
    if q.dim == Dim::LENGTH {
        format!("{} mm", q.value)
    } else if q.dim == Dim::ANGLE {
        format!("{} rad", q.value)
    } else {
        q.value.to_string()
    }
}
