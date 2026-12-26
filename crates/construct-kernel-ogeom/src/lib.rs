//! [`KernelSession`] on ogeom.
//!
//! ogeom (<https://github.com/gilbertorconde/ogeom-rs>, LGPL-2.1-only) is a pure-Rust B-rep
//! kernel whose operations return a history of generated, modified and deleted entities. This
//! adapter interns ogeom shapes behind integer handles and turns that history into the
//! backend-neutral [`Lineage`] Construct's naming layer consumes.

mod pool;
mod blend;
mod facets;
mod rounds;
mod seams;

mod weigh;
mod wrap;

mod stepfile;

use construct_geom::*;
use glam::{DMat4, DVec2, DVec3};
use ogeom::algo::{Built, History};
use ogeom::core::Tolerances;
use ogeom::geom::{Curve, SurfaceGeometry};
use ogeom::math::{Axis, Direction, Frame, Point, Point2, Vector};
use ogeom::mesh::Deflection;
use ogeom::topo::{Model, PartnerKey, SameKey, Shape, ShapeType, explore_unique};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const T: Tolerances = Tolerances::millimetres();

/// Ends what runs under it early, from any thread. Not every step listens all the way through:
/// finding which way the faces of a solid look ends only when it is done.
#[derive(Clone)]
pub struct Stop {
    watch: std::sync::Arc<ogeom::core::progress::Watch>,
    asked: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Default for Stop {
    fn default() -> Self {
        Stop { watch: std::sync::Arc::new(ogeom::core::progress::Watch::new()), asked: Default::default() }
    }
}

impl Stop {
    pub fn stop(&self) {
        // the engine's first: what fails from here on is thrown away
        self.asked.store(true, std::sync::atomic::Ordering::SeqCst);
        self.watch.canceller().cancel();
    }

    /// For `Engine::stop`.
    pub fn asked(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        self.asked.clone()
    }

    /// Runs `f`, which this can end: kernel calls in it then fail.
    pub fn over<R>(&self, f: impl FnOnce() -> R) -> R {
        ogeom::core::progress::watched(&self.watch, f)
    }
}

/// An ogeom-backed kernel session.
pub struct OgeomSession {
    model: Model,
    shapes: Vec<Shape>,
    index: HashMap<SameKey, u32>,
    /// See `KernelSession::left_out`.
    left_out: Vec<String>,
    /// The annotations of the file read last, until they are asked for.
    notes: (StepNotes, Vec<String>),
    /// What bodies are known to weigh already.
    known: HashMap<u32, MassProps>,
    /// The areas of faces that have no exact sum, and what bodies with such a face weigh: it takes long to measure them.
    measured: Measured,
    weighed: std::sync::Mutex<HashMap<BodyH, MassProps>>,
    /// Solids put together from patches side by side, every edge between two that run along it
    /// opposite ways, and more than nothing inside.
    joined: std::collections::HashSet<BodyH>,
    /// Whether the rounds beside faces of a body can be taken off and put back as they were.
    put_back: HashMap<(BodyH, Vec<FaceH>, bool), bool>,
    /// See `KernelSession::mended`.
    mended: Vec<(u32, String)>,
}

/// What Split Face did wrong at corners up to 0.1.0.245.
const CORNERS: (u32, &str) = (1, "Older versions of Construct cut faces wrongly here: where the cut runs through a corner of a face, that face was left whole or its pieces lay over each other. It is cut right now; look at the steps after this one");

/// What Split Face did up to 0.1.0.245 with a curve that turns back or turns sharply on a bent face.
const FOLLOWED: (u32, &str) = (1, "Older versions of Construct refused this cut, or did not cut along the curve all the way. The faces are cut along it now; look at the steps after this one");

/// Where Split Face cuts a face at one of two places.
const AGAIN: &str = "The curves pass over a face a second time further on, and it is not cut there. To cut it at both places, extrude the curves as a surface and split the face with that body";

/// What Split Face by a plane and Silhouette Split did with rings up to 0.1.0.260.
const ACROSS: (u32, &str) = (2, "Older versions of Construct divided a round face at the wrong place here: a part of the line was missing. It is divided along all of the line now; look at the steps after this one");

/// What cutting the faces of a hollow body did up to 0.1.0.245.
const OUTSIDE: (u32, &str) = (1, "Older versions of Construct turned the body inside out here, which spoiled what was added to it or cut from it afterwards. It is right now; look at the steps after this one");

/// How many steps a ruled strip is read in along its edge.
const STEPS: usize = 96;

/// An edge on one of its faces: the face's surface, and which way round each is used.
/// How a face beside a flat one goes on past an edge of it, as far for every step up from the flat
/// face as it leans.
struct Way {
    seat: Seat,
    up: DVec3,
    /// How far along the edge it goes besides, for each step up, at both ends of the edge.
    ends: [f64; 2],
}

impl Way {
    fn square_to(&self, t: DVec3, n: DVec3) -> KResult<DVec3> {
        let out = t.cross(n).normalize_or_zero();
        let rise = out.dot(self.up);
        if rise < 0.02 {
            return Err(KernelError::Invalid("a face beside this one does not go on past it: it lies in its plane or turns back".into()));
        }
        Ok(out / rise)
    }
    fn at(&self, f: f64) -> KResult<DVec3> {
        let (_, t, n) = self.seat.at(f)?;
        Ok(self.square_to(t, n)? + t * (self.ends[0] * (1.0 - f) + self.ends[1] * f))
    }
}

/// How a skin goes on from the faces round a flat face; square to it where there are none.
struct Outward {
    ways: Vec<Way>,
    square: DVec3,
}

/// Where a stretch of a curve is nearest to a place, and how far from it.
fn nearest(curve: &Curve, (lo, hi): (f64, f64), q: ogeom::math::Point) -> Result<(f64, f64), ogeom::core::OgeomError> {
    use ogeom::geom::Curve3d as _;
    const N: usize = 64;
    let far = |u: f64| curve.point_at(u, T).map(|p| (g(p) - g(q)).length());
    let mut best = (lo, far(lo)?);
    for i in 1..=N {
        let u = lo + (hi - lo) * i as f64 / N as f64;
        let d = far(u)?;
        if d < best.1 {
            best = (u, d);
        }
    }
    for _ in 0..20 {
        let d = curve.derivatives_at(best.0, 2, T)?;
        let (off, d1, d2) = (gv(d[0]) - g(q), gv(d[1]), gv(d[2]));
        let slope = d1.dot(d1) + off.dot(d2);
        if slope <= 0.0 {
            break;
        }
        let u = (best.0 - off.dot(d1) / slope).clamp(lo, hi);
        let now = far(u)?;
        if now >= best.1 {
            break;
        }
        best = (u, now);
    }
    Ok(best)
}

impl Outward {
    fn at(&self, q: ogeom::math::Point) -> Result<DVec3, ogeom::core::OgeomError> {
        let mut best: Option<(f64, &Way, f64)> = None;
        for w in &self.ways {
            let (u, far) = nearest(&w.seat.curve, w.seat.range, q)?;
            if best.is_none_or(|b| far < b.0) {
                best = Some((far, w, (u - w.seat.range.0) / (w.seat.range.1 - w.seat.range.0)));
            }
        }
        let Some((_, w, f)) = best else { return Ok(self.square) };
        w.at(f.clamp(0.0, 1.0)).map_err(|e| ogeom::core::ogeom_err!(Construction, "{e}"))
    }
}

struct Seat {
    edge: Shape,
    surface: ogeom::geom::SurfaceGeometry,
    curve: Curve,
    range: (f64, f64),
    /// 1, or -1 where the face walks the edge backwards.
    ahead: f64,
    /// 1, or -1 where the face looks against its surface's normal.
    side: f64,
}

impl Seat {
    /// The point a fraction along, the way the face walks the edge there (the face on its
    /// left), and the way the face looks.
    fn at(&self, f: f64) -> KResult<(DVec3, DVec3, DVec3)> {
        use ogeom::geom::{Curve3d as _, Surface as _};
        let u = self.range.0 + (self.range.1 - self.range.0) * f;
        let q = self.curve.point_at(u, T).map_err(err)?;
        let t = gv(self.curve.tangent_at(u, T).map_err(err)?.vector()) * self.ahead;
        let (a, b) = ogeom::algo::project_on_surface(&self.surface, q, 32, T).map_err(err)?.parameters;
        let (du, dv) = self.surface.d1_at(a, b, T).map_err(err)?;
        let n = gv(du).cross(gv(dv)).normalize_or_zero() * self.side;
        if n == DVec3::ZERO {
            return Err(KernelError::Invalid("the edge runs through the tip of its face".into()));
        }
        Ok((g(q), t, n))
    }
}

/// The way a curve bends, as long as its curvature, from its first two derivatives.
fn bend(d1: DVec3, d2: DVec3) -> DVec3 {
    let v = d1.length_squared();
    if v < 1e-24 { DVec3::ZERO } else { (d2 - d1 * (d2.dot(d1) / v)) / v }
}

/// An edge a ruled strip stands on, read at even steps along it.
struct Strip {
    edge: Shape,
    curve: Curve,
    range: (f64, f64),
    at: Vec<DVec3>,
    /// The way off the edge, of length 1.
    off: Vec<DVec3>,
    /// The way the strip faces there.
    facing: Vec<DVec3>,
    /// The way the edge's own curve runs.
    run: Vec<DVec3>,
}

impl Strip {
    /// Whether it stands the same way all along.
    fn steady(&self) -> bool {
        self.off.iter().all(|d| (*d - self.off[0]).length() < 1e-7)
    }
    fn flat(&self) -> bool {
        matches!(self.curve, Curve::Line(_)) && self.steady()
    }
}

impl Default for OgeomSession {
    fn default() -> Self {
        Self::new()
    }
}

fn err(e: ogeom::core::OgeomError) -> KernelError {
    KernelError::Failed(e.to_string())
}
fn p(v: DVec3) -> Point {
    Point::new(v.x, v.y, v.z)
}
fn v3(v: DVec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}
fn g(p: Point) -> DVec3 {
    DVec3::new(p.x, p.y, p.z)
}
fn gv(v: Vector) -> DVec3 {
    DVec3::new(v.x, v.y, v.z)
}
fn dir(v: DVec3) -> KResult<Direction> {
    Direction::new(v3(v), T).map_err(|e| KernelError::Invalid(e.to_string()))
}
fn frame(f: &Frame3) -> KResult<Frame> {
    let f = f.normalized();
    Frame::new(p(f.origin), dir(f.z())?, dir(f.x)?, T)
        .map_err(|e| KernelError::Invalid(e.to_string()))
}

impl OgeomSession {
    pub fn new() -> Self {
        pool::lend();
        OgeomSession {
            model: Model::new(),
            shapes: Vec::new(),
            index: HashMap::new(),
            left_out: Vec::new(),
            notes: Default::default(),
            known: HashMap::new(),
            measured: Measured::default(),
            weighed: Default::default(),
            joined: Default::default(),
            put_back: HashMap::new(),
            mended: vec![],
        }
    }

    fn intern(&mut self, s: &Shape) -> u32 {
        let key = SameKey(s.clone());
        if let Some(h) = self.index.get(&key) {
            return *h;
        }
        let h = self.shapes.len() as u32;
        self.shapes.push(s.clone());
        self.index.insert(key, h);
        h
    }
    /// Interns a result body and all its faces and edges, so queries by handle work.
    fn intern_body(&mut self, s: &Shape) -> KResult<u32> {
        for f in self.faces_of(s)? {
            self.intern(&f);
        }
        for e in self.edges_of(s)? {
            self.intern(&e);
        }
        Ok(self.intern(s))
    }
    fn shape(&self, h: u32) -> KResult<&Shape> {
        self.shapes.get(h as usize).ok_or(KernelError::Handle(h))
    }
    fn faces_of(&self, s: &Shape) -> KResult<Vec<Shape>> {
        explore_unique(&self.model, s, ShapeType::Face).map_err(err)
    }
    fn edges_of(&self, s: &Shape) -> KResult<Vec<Shape>> {
        explore_unique(&self.model, s, ShapeType::Edge).map_err(err)
    }

    /// The edges where a face closes on itself, as a cylinder's does, with that face: the
    /// surface goes smoothly on across them, and nothing is there to see.
    fn seams_of(&self, s: &Shape) -> KResult<HashMap<SameKey, Shape>> {
        let mut out = HashMap::new();
        for f in self.faces_of(s)? {
            let mut once = std::collections::HashSet::new();
            for e in ogeom::topo::explore(&self.model, &f, ogeom::topo::Filter::OfType(ShapeType::Edge)).map_err(err)? {
                if !once.insert(SameKey(e.clone())) {
                    out.insert(SameKey(e), f.clone());
                }
            }
        }
        Ok(out)
    }

    /// The lines of a drawing without the seams, but for one that is the outline of its face
    /// in this view: the projection draws no other line there.
    fn view_curves(&self, s: &Shape, d: &ogeom::hlr::Drawing, toward_eye: DVec3) -> KResult<Vec<ViewCurve>> {
        let fine = Deflection { chord: 0.02, angular: 0.1, ..Deflection::default() };
        let eye = toward_eye.normalize();
        let mut drop = std::collections::HashSet::new();
        for (e, f) in self.seams_of(s)? {
            let line = ogeom::mesh::polyline_of_edge(&self.model, &e.0, fine, T).map_err(err)?;
            let m = ogeom::mesh::triangulate(&self.model, &f, fine, T).map_err(err)?;
            if m.normals.len() != m.positions.len() || line.is_empty() {
                continue;
            }
            // as the facets turn away in steps of up to 0.1, the outline is within half a step
            let edge_on = line.iter().filter(|q| {
                let near = (0..m.positions.len()).min_by(|a, b| g(m.positions[*a]).distance_squared(g(**q)).total_cmp(&g(m.positions[*b]).distance_squared(g(**q))));
                near.is_some_and(|k| DVec3::new(m.normals[k].x, m.normals[k].y, m.normals[k].z).normalize_or_zero().dot(eye).abs() < 0.06)
            });
            if 2 * edge_on.count() < line.len() {
                drop.insert(e);
            }
        }
        Ok(d.curves()
            .filter(|c| !matches!(&c.source, ogeom::hlr::Source::Edge(e) if drop.contains(&SameKey(e.clone()))))
            .map(|c| ViewCurve { points: c.points.iter().map(|p| DVec2::new(p.x, p.y)).collect(), hidden: c.visibility == ogeom::hlr::Visibility::Hidden })
            .collect())
    }

    /// Lineage of `out` from input faces and edges through `hist`.
    fn lineage(
        &mut self,
        out: &Shape,
        hist: &History,
        in_faces: &[(Shape, u32)],
        in_edges: &[(Shape, u32)],
    ) -> KResult<Lineage> {
        let mut lin = Lineage::default();
        let outs = self.faces_of(out)?;
        for f in outs {
            let key = SameKey(f.clone());
            let mut parents = Vec::new();
            for (s, h) in in_faces {
                let same = SameKey(s.clone()) == key;
                let modified = hist.modified(s).iter().any(|m| SameKey(m.clone()) == key);
                let generated = hist.generated(s).iter().any(|m| SameKey(m.clone()) == key);
                if same || modified {
                    parents.push(Parent::Face(*h));
                } else if generated {
                    parents.push(Parent::FromFace(*h));
                }
            }
            for (s, h) in in_edges {
                if hist.generated(s).iter().any(|m| SameKey(m.clone()) == key)
                    || hist.modified(s).iter().any(|m| SameKey(m.clone()) == key)
                {
                    parents.push(Parent::Edge(*h));
                }
            }
            let fh = self.intern(&f);
            lin.faces.push((fh, parents));
        }
        Ok(lin)
    }

    /// Sheets that cross a ball or a ring where it turns away from `dir`; none for any other face. And
    /// whether it is a ring seen aslant.
    fn round_cutters(&mut self, f: &Shape, dir: DVec3) -> KResult<Option<(Vec<Shape>, bool)>> {
        let Some(surf) = self.model.node(f).and_then(|n| n.data().as_face()).and_then(|d| self.model.geometry().surface(d.surface)).cloned() else { return Ok(None) };
        let at = f.transform(self.model.datums()).map_err(err)?;
        let z = dir.normalize();
        match ogeom::geom::Transformable::transformed(&surf, &at, T).map_err(err)? {
            SurfaceGeometry::Sphere(b) => Ok(Some((vec![self.disk(g(b.sphere().centre()), z, b.sphere().radius() * 1.5)?], false))),
            SurfaceGeometry::Torus(t) => {
                let t = t.torus();
                let (o, axis, major, minor) = (g(t.frame().origin()), gv(t.frame().z().vector()), t.major_radius(), t.minor_radius());
                let flat = self.disk(o, z, (major + minor) * 1.5)?;
                if axis.cross(z).length() < 1e-9 {
                    Ok(Some((vec![flat], false)))
                } else if axis.dot(z).abs() < 1e-9 {
                    // the top and bottom circles, and the two where it goes out of sight
                    let rim = self.circle(o - axis * minor * 1.5, axis, major)?;
                    let drum = ogeom::algo::make_prism(&mut self.model, &rim, v3(axis * minor * 3.0), T).map_err(err)?.shape;
                    Ok(Some((vec![flat, drum], false)))
                } else if major <= minor {
                    Ok(None)
                } else {
                    // Aslant: in each half plane from the axis the tube turns away at the two ends of one line through its
                    // middle, square to `dir`. Those lines run from an ellipse within the ring to one outside it.
                    let side = (z - axis * axis.dot(z)).normalize();
                    let reach = minor * ((1.0 + major / minor) / 2.0).min(1.2);
                    let rise = reach * axis.cross(z).length() / axis.dot(z);
                    let mut rims = Vec::new();
                    for way in [1.0, -1.0] {
                        let (long, short) = (side * (major + way * reach) - axis * (way * rise), major + way * reach);
                        let fr = frame(&Frame3 { origin: o, x: long.normalize(), y: axis.cross(side) })?;
                        let e = ogeom::math::Ellipse::new(fr, long.length(), short, T).map_err(err)?;
                        let e = Curve::Ellipse(ogeom::geom::EllipseCurve::new(e));
                        rims.push(ogeom::algo::make_edge(&mut self.model, e, (0.0, std::f64::consts::TAU), T).map_err(err)?.shape);
                    }
                    Ok(Some((vec![ogeom::offset::make_ruled(&mut self.model, &rims[0], &rims[1], T).map_err(err)?.shape], true)))
                }
            }
            _ => Ok(None),
        }
    }

    fn circle(&mut self, o: DVec3, z: DVec3, r: f64) -> KResult<Shape> {
        let x = z.any_orthonormal_vector();
        let circle = ogeom::math::Circle::new(frame(&Frame3 { origin: o, x, y: z.cross(x) })?, r, T).map_err(err)?;
        Ok(ogeom::algo::make_edge(&mut self.model, Curve::Circle(ogeom::geom::CircleCurve::new(circle)), (0.0, std::f64::consts::TAU), T).map_err(err)?.shape)
    }

    fn disk(&mut self, o: DVec3, z: DVec3, r: f64) -> KResult<Shape> {
        let rim = self.circle(o, z, r)?;
        let wire = ogeom::algo::make_wire(&mut self.model, &[rim], T).map_err(err)?.shape;
        let x = z.any_orthonormal_vector();
        let plane = SurfaceGeometry::Plane(ogeom::geom::PlaneSurface::new(ogeom::math::Plane::new(frame(&Frame3 { origin: o, x, y: z.cross(x) })?)));
        Ok(ogeom::algo::make_face(&mut self.model, plane, &[wire], T).map_err(err)?.shape)
    }

    /// Cuts the balls and rings of a shape with sheets crossing them, keeping whose face each
    /// piece is, and tells which handles are done. (Splitting along the line itself goes wrong
    /// in the kernel where it meets a pole or a piece reaches across a seam.)
    fn split_rounds(&mut self, shape: &mut Shape, faces: &mut Vec<(Shape, u32)>, dir: DVec3, merge: bool) -> KResult<(bool, Vec<u32>)> {
        let mut pieces = Vec::new();
        let (mut cut, mut done) = (false, Vec::new());
        for (f, h) in faces.iter() {
            if let Some((cutters, aslant)) = self.round_cutters(f, dir)? {
                done.push(*h);
                let mut parts = vec![f.clone()];
                for by in &cutters {
                    let mut next = Vec::new();
                    for q in &parts {
                        let got = ogeom::boolean::split_sheet(&mut self.model, q, by, T).map_err(err)?;
                        let got = self.faces_of(&got.shape)?;
                        if got.len() > 1 { next.extend(got) } else { next.push(q.clone()) }
                    }
                    parts = next;
                }
                if merge && parts.len() > 2 {
                    parts = self.rejoin(parts, !aslant, |m, q, at| m.looks_at(q, at).map(|n| n.dot(dir)), |i| i.normal.dot(dir))?;
                }
                if parts.len() > 1 {
                    cut = true;
                    pieces.extend(parts.into_iter().map(|q| (q, *h)));
                    continue;
                }
            }
            pieces.push((f.clone(), *h));
        }
        if cut {
            (*shape, *faces) = self.put_back(shape, faces, pieces)?;
        }
        Ok((cut, done))
    }

    /// A ring also comes apart along its own seams: the pieces on the same side are made one. The side is read all over a
    /// piece. Up to 0.1.0.260 it was read at one point, `was`, which for a thin or bent piece need not lie on it: pieces from
    /// both sides were made one then. Where that was so it is said, if older versions made the cut at all (`known`).
    fn rejoin(
        &mut self,
        parts: Vec<Shape>,
        known: bool,
        side: impl Fn(&Self, &Shape, DVec3) -> Option<f64>,
        was: impl Fn(&FaceInfo) -> f64,
    ) -> KResult<Vec<Shape>> {
        let over = |m: &Self, q: &Shape| -> KResult<Vec<f64>> {
            let mesh = ogeom::mesh::triangulate(&m.model, q, Deflection::default(), T).map_err(err)?;
            Ok(mesh.positions.iter().filter_map(|at| side(m, q, g(*at))).collect())
        };
        let (mut before, mut then) = (Vec::new(), Vec::new());
        for q in &parts {
            before.push(over(self, q)?.iter().sum::<f64>() > 0.0);
            then.push(was(&face_info_of(&self.model, Some(&self.measured), q)?) > 0.0);
        }
        if known && before != then && let Ok(old) = self.one_each_side(parts.clone(), &then) {
            for q in &old {
                let all = over(self, q)?;
                let far = all.iter().fold(0.0f64, |a, x| a.max(x.abs())) * 0.05;
                if all.iter().any(|x| *x > far) && all.iter().any(|x| *x < -far) {
                    self.now_right(ACROSS);
                    break;
                }
            }
        }
        self.one_each_side(parts, &before)
    }

    fn one_each_side(&mut self, parts: Vec<Shape>, before: &[bool]) -> KResult<Vec<Shape>> {
        let mut sides = [Vec::new(), Vec::new()];
        for (q, side) in parts.into_iter().zip(before) {
            sides[*side as usize].push(q);
        }
        let mut out = Vec::new();
        for s in sides.iter().filter(|s| !s.is_empty()) {
            for shell in ogeom::algo::sew(&mut self.model, s, T).map_err(err)?.shells {
                let faces = self.faces_of(&shell)?;
                if faces.len() > 1 {
                    self.on_own_surfaces(&faces)?;
                }
                let one = ogeom::heal::unify_same_domain(&mut self.model, &shell, T).map_err(err)?.0.shape;
                out.extend(self.faces_of(&one)?);
            }
        }
        Ok(out)
    }

    /// Puts pieces of one face on a copy of its surface. An edge has one trace for each surface, and where they are made one
    /// it may have to lie a turn further on than for the pieces across it.
    fn on_own_surfaces(&mut self, faces: &[Shape]) -> KResult<()> {
        use ogeom::topo::{EdgeRepr, NodeData, SurfaceId};
        let mut copies: HashMap<SurfaceId, SurfaceId> = HashMap::new();
        for f in faces {
            let Some(was) = self.model.node(f).and_then(|n| n.data().as_face()).map(|d| d.surface) else { continue };
            if !copies.contains_key(&was) {
                let Some(s) = self.model.geometry().surface(was).cloned() else { continue };
                let new = self.model.geometry_mut().add_surface(s);
                copies.insert(was, new);
            }
            if let Some(NodeData::Face(d)) = self.model.node_mut(f).map(|n| n.data_mut()) {
                d.surface = copies[&was];
            }
        }
        let mut done: Vec<SameKey> = vec![];
        for f in faces {
            for e in explore_unique(&self.model, f, ShapeType::Edge).map_err(err)? {
                let key = SameKey(e.oriented(ogeom::topo::Orientation::Forward));
                if done.contains(&key) {
                    continue;
                }
                done.push(key);
                if let Some(NodeData::Edge(d)) = self.model.node_mut(&e).map(|n| n.data_mut()) {
                    let mut more = d.representations.clone();
                    more.retain_mut(|r| match r {
                        EdgeRepr::PCurve { surface, .. } | EdgeRepr::Seam { surface, .. } => copies.get(surface).map(|new| *surface = *new).is_some(),
                        _ => false,
                    });
                    d.representations.extend(more);
                }
            }
        }
        Ok(())
    }

    /// A shape built anew from its faces, some of them now in pieces; every piece goes by its
    /// face's handle.
    fn put_back(&mut self, shape: &Shape, faces: &[(Shape, u32)], pieces: Vec<(Shape, u32)>) -> KResult<(Shape, Vec<(Shape, u32)>)> {
        let solids = explore_unique(&self.model, shape, ShapeType::Solid).map_err(err)?;
        let mut groups = Vec::new();
        for s in &solids {
            let own: Vec<SameKey> = self.faces_of(s)?.into_iter().map(SameKey).collect();
            let own: Vec<u32> = faces.iter().filter(|(f, _)| own.contains(&SameKey(f.clone()))).map(|f| f.1).collect();
            groups.push(pieces.iter().filter(|p| own.contains(&p.1)).cloned().collect::<Vec<_>>());
        }
        if solids.is_empty() {
            groups.push(pieces);
        }
        let (mut made, mut tags) = (Vec::new(), Vec::new());
        for pieces in groups {
            let all: Vec<Shape> = pieces.iter().map(|p| p.0.clone()).collect();
            // the neighbours' edges are cut where the new corners stand on them
            let sewn = ogeom::algo::sew_within(&mut self.model, &all, 1e-6, T).map_err(err)?;
            for s in &sewn.shells {
                self.one_trace_each(s)?;
            }
            let mut now = sewn.shells.clone();
            if !solids.is_empty() {
                if !sewn.free_edges.is_empty() {
                    return Err(KernelError::Failed("the divided faces do not close up again".into()));
                }
                // the outer shell first: the one that reaches furthest. (Truly: the loose box round a freeform skin holds
                // its control points too, and that of a hollow can be larger than the one round the body.)
                let mut shells = Vec::new();
                for s in &sewn.shells {
                    let loose = ogeom::algo::shape_bounds(&self.model, s, T).map_err(err)?.diagonal();
                    let true_size = if sewn.shells.len() < 2 { loose } else { ogeom::algo::tight_bounds(&self.model, s, T).map_or(loose, |b| b.diagonal()) };
                    shells.push((true_size, s.clone(), loose));
                }
                shells.sort_by(|a, b| b.0.total_cmp(&a.0));
                if shells.iter().any(|s| s.2 > shells[0].2) {
                    self.now_right(OUTSIDE);
                }
                let shells: Vec<Shape> = shells.into_iter().map(|s| s.1).collect();
                now = vec![ogeom::algo::make_solid(&mut self.model, &shells).map_err(err)?.shape];
            }
            for s in &now {
                for q in self.faces_of(s)? {
                    let key = SameKey(q.clone());
                    let Some((_, h)) = pieces.iter().find(|(s, _)| SameKey(s.clone()) == key || sewn.history.modified(s).iter().any(|m| SameKey(m.clone()) == key)) else {
                        return Err(KernelError::Failed("a face was lost while dividing others".into()));
                    };
                    tags.push((q, *h));
                }
            }
            made.extend(now);
        }
        let built = match made.as_slice() {
            [one] => one.clone(),
            many => ogeom::algo::make_compound(&mut self.model, many).map_err(err)?.shape,
        };
        Ok((built, tags))
    }

    /// Where two pieces of one face are sewn, the edge between them has its trace on their surface from both of them, the same
    /// one twice. One is enough: a piece of a cone cut again over the seam was taken for one that does not close in its chart.
    /// Nor is one a turn over of use to anybody: every face reads the first.
    fn one_trace_each(&mut self, shape: &Shape) -> KResult<()> {
        use ogeom::geom::Curve2d as _;
        use ogeom::topo::{EdgeRepr, NodeData};
        for edge in explore_unique(&self.model, shape, ShapeType::Edge).map_err(err)? {
            let Some(NodeData::Edge(data)) = self.model.node(&edge).map(|n| n.data()) else { continue };
            let traces: Vec<_> = data.representations.iter().enumerate().filter_map(|(i, r)| if let EdgeRepr::PCurve { curve, range, surface, location } = r { Some((i, *curve, *range, *surface, location.clone())) } else { None }).collect();
            let same = |a: ogeom::topo::PCurveId, b: ogeom::topo::PCurveId, range: (f64, f64)| {
                let (Some(a), Some(b)) = (self.model.geometry().pcurve(a), self.model.geometry().pcurve(b)) else { return false };
                // (or as far apart all along: a turn round the surface)
                let off = |k: i32| {
                    let t = range.0 + (range.1 - range.0) * f64::from(k) / 8.0;
                    match (a.point_at(t, T), b.point_at(t, T)) {
                        (Ok(p), Ok(q)) => Some(q - p),
                        _ => None,
                    }
                };
                off(0).is_some_and(|by| (0..=8).all(|k| off(k).is_some_and(|d| (d - by).magnitude() <= T.parametric())))
            };
            let mut spare = Vec::new();
            for (n, b) in traces.iter().enumerate() {
                if traces[..n].iter().any(|a| !spare.contains(&a.0) && a.3 == b.3 && a.4 == b.4 && a.2 == b.2 && same(a.1, b.1, b.2)) {
                    spare.push(b.0);
                }
            }
            if !spare.is_empty()
                && let Some(NodeData::Edge(data)) = self.model.node_mut(&edge).map(|n| n.data_mut())
            {
                let mut i = 0;
                data.representations.retain(|_| { i += 1; !spare.contains(&(i - 1)) });
            }
        }
        Ok(())
    }

    /// Notes, once for each step, that something is made otherwise than by older versions, which made it wrongly.
    fn now_right(&mut self, (mend, what): (u32, &str)) {
        if !self.mended.iter().any(|m| m.1 == what) {
            self.mended.push((mend, what.into()));
        }
    }

    /// Refuses a body whose volume or outside is not what it was: dividing faces changes neither.
    fn unharmed(&self, out: OpOut, was: &MassProps) -> KResult<OpOut> {
        let now = self.mass(out.body)?;
        if (now.volume - was.volume).abs() > 1e-5 * was.volume.abs() || (now.area - was.area).abs() > 1e-5 * was.area {
            return Err(KernelError::Failed("the faces could not be divided without damaging the body".into()));
        }
        Ok(out)
    }

    /// Cuts faces where a plane or other faces cross them.
    fn divide_by(&mut self, body: BodyH, faces: &[FaceH], by: &FaceCut, merge: bool) -> KResult<OpOut> {
        let was = self.mass(body)?;
        let (tool, plane) = match by {
            FaceCut::Plane(fr) => {
                let fr = fr.normalized();
                let reach = (was.bbox_max - was.bbox_min).length();
                let mid = (was.bbox_min + was.bbox_max) / 2.0;
                let o = mid - fr.z() * (mid - fr.origin).dot(fr.z());
                (self.disk(o, fr.z(), reach + 1.0)?, Some(fr))
            }
            FaceCut::Faces(hs) => {
                let own: Vec<Shape> = hs.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
                (ogeom::algo::make_compound(&mut self.model, &own).map_err(err)?.shape, None)
            }
        };
        self.divide_by_tool(body, faces, &tool, plane, merge)
    }

    fn divide_by_tool(&mut self, body: BodyH, faces: &[FaceH], tool: &Shape, plane: Option<Frame3>, merge: bool) -> KResult<OpOut> {
        let was = self.mass(body)?;
        let (s0, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<SameKey> = faces.iter().map(|h| self.shape(*h).cloned().map(SameKey)).collect::<KResult<_>>()?;
        let (mut pieces, mut cut) = (Vec::new(), false);
        for (f, h) in &fs {
            if picked.contains(&SameKey(f.clone())) {
                let got = ogeom::boolean::split_sheet(&mut self.model, f, tool, T).map_err(|e| {
                    if e.to_string().contains("overlap") {
                        KernelError::Invalid("a face to split lies in the surface that should split it".into())
                    } else {
                        err(e)
                    }
                })?;
                let mut parts = self.faces_of(&got.shape)?;
                if let (true, Some(fr), true) = (merge, &plane, parts.len() > 2) {
                    let over = |at: DVec3| (at - fr.origin).dot(fr.z());
                    parts = self.rejoin(parts, true, |_, _, at| Some(over(at)), |i| over(i.point))?;
                }
                if parts.len() > 1 {
                    cut = true;
                    pieces.extend(parts.into_iter().map(|q| (q, *h)));
                    continue;
                }
            }
            pieces.push((f.clone(), *h));
        }
        if !cut {
            return Err(KernelError::Invalid("it does not cross any of the faces all the way: nothing to split".into()));
        }
        let (shape, tags) = self.put_back(&s0, &fs, pieces)?;
        let out = self.finish(Built { shape, history: History::default() }, &tags, &es)?;
        self.unharmed(out, &was)
    }

    /// `split_by_faces` by sweeping the surface into a solid that is all that lies before it, or behind.
    fn split_by_sweep(&mut self, body: BodyH, faces: &[FaceH]) -> KResult<[OpOut; 2]> {
        let (s, fs, es) = self.body_faces_edges(body)?;
        let mut sheet = Vec::new();
        for h in faces {
            // placements written into the geometry: an extruded sheet's top corners are its
            // bottom ones moved, and the sweep below would take the two for one
            let f = self.shape(*h)?.clone();
            sheet.push((ogeom::algo::baked_where_placed(&mut self.model, &f, T).map_err(err)?.shape, *h));
        }
        let (mut lo, mut hi) = self.bounds(body)?;
        let (mut tris, mut mean, mut each) = (Vec::new(), DVec3::ZERO, Vec::new());
        for (f, _) in &sheet {
            let m = ogeom::mesh::triangulate(&self.model, f, Deflection::default(), T).map_err(err)?;
            let before = mean;
            for t in &m.triangles {
                let [a, b, c] = t.map(|i| g(m.positions[i as usize]));
                for p in [a, b, c] {
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
                let n = (b - a).cross(c - a);
                if n.length() > 1e-12 {
                    mean += n;
                    tris.push(n.normalize());
                }
            }
            each.push((mean - before).normalize_or_zero());
        }
        // Where every line along a direction crosses the surface once, the surface swept along
        // it bounds everything on one side. The sides of the sweep must miss the body, which
        // one direction may manage and another not: straight back and forth, then tilted
        // towards each face.
        let out = mean.normalize_or_zero();
        let mut ways = vec![out];
        if each.len() > 1 {
            ways.extend(each.iter().take(6).map(|n| (out + *n).normalize_or_zero()));
        }
        ways.retain(|w| !tris.is_empty() && tris.iter().all(|n| n.dot(*w) > 0.02));
        if ways.is_empty() {
            let [(f, h)] = sheet.as_slice() else {
                return Err(KernelError::Unsupported("splitting by a surface that folds back on itself".into()));
            };
            let info = face_info_of(&self.model, Some(&self.measured), f)?;
            let all = ogeom::topo::explore(&self.model, f, ogeom::topo::Filter::OfType(ShapeType::Edge)).map_err(err)?.len();
            let closed = all > explore_unique(&self.model, f, ShapeType::Edge).map_err(err)?.len();
            let axis = match info.kind {
                SurfaceKind::Cylinder | SurfaceKind::Sphere | SurfaceKind::Cone if closed => info.axis,
                _ => None,
            };
            let Some((o, d, _)) = axis else {
                return Err(KernelError::Unsupported("splitting by a surface that folds back on itself".into()));
            };
            // a point inside the round: on its axis, level with its middle
            let d = d.normalize();
            let at = if info.kind == SurfaceKind::Sphere { o } else { o + d * (info.centroid - o).dot(d) };
            let tool = ogeom::algo::make_half_space(&mut self.model, f, p(at), T).map_err(err)?.shape;
            let mut tags = fs.clone();
            tags.push((f.clone(), *h));
            let Some([within, outside]) = self.halves(&s, &tool, &tags, &es, &[])? else {
                return Err(KernelError::Invalid("the surface does not cross the body".into()));
            };
            return Ok([outside, within]);
        }
        let open = self.is_sheet(body);
        let mut failed = None;
        for (way, sign) in ways.iter().flat_map(|w| [(*w, -1.0), (*w, 1.0)]) {
            let mut walls = Vec::new();
            let along = v3(way * sign * 2.0 * ((hi - lo).length() + 1.0));
            let mut tool: Option<(Shape, Vec<(Shape, u32)>)> = None;
            for (f, h) in &sheet {
                let prism = ogeom::algo::make_prism(&mut self.model, f, along, T).map_err(err)?;
                // what neither an edge nor the face itself generated is the near end
                let mut made: Vec<SameKey> = prism.history.generated(f).iter().cloned().map(SameKey).collect();
                for e in explore_unique(&self.model, f, ShapeType::Edge).map_err(err)? {
                    made.extend(prism.history.generated(&e).iter().cloned().map(SameKey));
                }
                let mut tags = Vec::new();
                for q in self.faces_of(&prism.shape)? {
                    let tag = if made.contains(&SameKey(q.clone())) {
                        let w = self.intern(&q);
                        walls.push(w);
                        w
                    } else {
                        *h
                    };
                    tags.push((q, tag));
                }
                tool = Some(match tool {
                    None => (prism.shape, tags),
                    Some((t, mut known)) => {
                        let b = ogeom::boolean::fuse(&mut self.model, &t, &prism.shape, T).map_err(err)?;
                        known.extend(tags);
                        let lin = self.lineage(&b.shape, &b.history, &known, &[])?;
                        let mut now = Vec::new();
                        for (q, ps) in lin.faces {
                            let q = self.shape(q)?.clone();
                            now.extend(ps.iter().filter_map(|p| if let Parent::Face(h) = p { Some((q.clone(), *h)) } else { None }));
                        }
                        (b.shape, now)
                    }
                });
            }
            let (tool, mut tags) = tool.expect("there are faces");
            tags.extend(fs.iter().cloned());
            match self.halves(&s, &tool, &tags, &es, &walls) {
                // a sheet cut by the side of the sweep has no face to show for it
                Ok(Some(two)) if open && !self.cut_lies_on(&two, &es, faces)? => {}
                Ok(Some([swept, other])) => return Ok(if sign > 0.0 { [swept, other] } else { [other, swept] }),
                Ok(None) => {}
                Err(e) => failed = Some(e),
            }
        }
        if let Some(e) = failed {
            return Err(e);
        }
        Err(KernelError::Invalid("the surface does not cross the body, or stops inside it or too close to it: extend it past the body first".into()))
    }

    /// The two parts of a solid on the two sides of a surface that no direction crosses once only: before it (where its
    /// faces look) and behind. The solid's faces are cut where the surface crosses them, and fall into those before it and
    /// those behind; what of the surface is in the solid closes both.
    fn split_by_folded(&mut self, body: BodyH, faces: &[FaceH]) -> KResult<[OpOut; 2]> {
        if self.is_sheet(body) {
            return Err(KernelError::Unsupported("splitting a surface by one that folds back on itself".into()));
        }
        let was = self.mass(body)?;
        let (s, _, es) = self.body_faces_edges(body)?;
        let mut sheet = Vec::new();
        for h in faces {
            let f = self.shape(*h)?.clone();
            sheet.push((ogeom::algo::baked_where_placed(&mut self.model, &f, T).map_err(err)?.shape, *h));
        }
        let tool: Vec<Shape> = sheet.iter().map(|f| f.0.clone()).collect();
        let tool = ogeom::algo::make_compound(&mut self.model, &tool).map_err(err)?.shape;
        let all = self.faces(body)?;
        let stops = || KernelError::Invalid("the surface does not cross the body, or stops inside it or too close to it: extend it past the body first".into());
        let cut = match self.divide_by_tool(body, &all, &tool, None, false) {
            Err(KernelError::Invalid(why)) if why.contains("nothing to split") => return Err(stops()),
            done => done?,
        };
        // the solid's faces in their pieces, and whose they are
        let mut skin: Vec<(Shape, u32)> = Vec::new();
        for (f, from) in &cut.lineage.faces {
            let Some(h) = from.iter().find_map(|p| if let Parent::Face(h) = p { Some(*h) } else { None }) else { return Err(KernelError::Failed("a face was lost while dividing the body".into())) };
            skin.push((self.shape(*f)?.clone(), h));
        }
        let mut within: Vec<(Shape, u32)> = Vec::new();
        for (f, h) in &sheet {
            let part = ogeom::boolean::common(&mut self.model, f, &s, T).map_err(err)?.shape;
            within.extend(self.faces_of(&part)?.into_iter().map(|q| (q, *h)));
        }
        if within.is_empty() {
            return Err(stops());
        }
        let parts: Vec<Shape> = within.iter().map(|q| q.0.clone()).collect();
        let sewn = ogeom::algo::sew_within(&mut self.model, &parts, 1e-6, T).map_err(err)?;
        let parts: Vec<Shape> = sewn.shells.iter().map(|s| self.faces_of(s)).collect::<KResult<Vec<_>>>()?.concat();
        let rim = ogeom::algo::make_compound(&mut self.model, &sewn.free_edges).map_err(err)?.shape;

        // The pieces that touch along an edge the surface did not make are on one side of it.
        let mut uses: Vec<(Shape, Vec<(usize, bool)>)> = Vec::new();
        let mut at: HashMap<SameKey, usize> = HashMap::new();
        for (i, (f, _)) in skin.iter().enumerate() {
            for e in ogeom::topo::explore(&self.model, f, ogeom::topo::Filter::OfType(ShapeType::Edge)).map_err(err)? {
                let forward = e.orientation() == ogeom::topo::Orientation::Forward;
                let e = e.oriented(ogeom::topo::Orientation::Forward);
                let k = *at.entry(SameKey(e.clone())).or_insert_with(|| {
                    uses.push((e, vec![]));
                    uses.len() - 1
                });
                uses[k].1.push((i, forward));
            }
        }
        let mut lump: Vec<usize> = (0..skin.len()).collect();
        fn root(lump: &mut [usize], mut i: usize) -> usize {
            while lump[i] != i {
                lump[i] = lump[lump[i]];
                i = lump[i];
            }
            i
        }
        let mut made = Vec::new();
        for (e, by) in &uses {
            let h = self.intern(e);
            let points = self.points_along(h)?;
            let far = |p0: &DVec3, m: &mut Self| -> KResult<bool> {
                let v = ogeom::algo::make_vertex(&mut m.model, p(*p0)).shape;
                ogeom::algo::distance_between_shapes(&m.model, &v, &rim, ogeom::intersect::ExtremaOptions::default(), T).map(|d| d.distance > 1e-4).map_err(err)
            };
            if points.is_empty() || far(&points[1], self)? || far(&points[4], self)? || far(&points[7], self)? {
                for w in by.windows(2) {
                    let (a, b) = (root(&mut lump, w[0].0), root(&mut lump, w[1].0));
                    lump[a] = b;
                }
            } else {
                made.push((points, by.clone()));
            }
        }
        if made.is_empty() {
            return Err(stops());
        }
        // Before the surface or behind it: where a piece goes on from the edge.
        let mut before: HashMap<usize, bool> = HashMap::new();
        for (points, by) in &made {
            // (the points run as the curve does, and so does an edge walked forward)
            let (m, t) = (points[4], points[5] - points[3]);
            let v = ogeom::algo::make_vertex(&mut self.model, p(m)).shape;
            let mut near: Option<(f64, DVec3)> = None;
            for q in &parts {
                let d = ogeom::algo::distance_between_shapes(&self.model, &v, q, ogeom::intersect::ExtremaOptions::default(), T).map_err(err)?.distance;
                if near.is_none_or(|n| d < n.0) && let Some(n) = self.looks_at(q, m) {
                    near = Some((d, n));
                }
            }
            let Some((_, n)) = near else { continue };
            for (i, forward) in by {
                let Some(w) = self.looks_at(&skin[*i].0, m) else { continue };
                let on = w.cross(if *forward { t } else { -t }).normalize_or_zero().dot(n);
                if on.abs() < 1e-3 {
                    continue;
                }
                if *before.entry(root(&mut lump, *i)).or_insert(on > 0.0) != (on > 0.0) {
                    return Err(stops());
                }
            }
        }
        let mut out = Vec::new();
        for front in [true, false] {
            let mut faces: Vec<(Shape, u32)> = Vec::new();
            for (i, piece) in skin.iter().enumerate() {
                match before.get(&root(&mut lump, i)) {
                    Some(side) if *side == front => faces.push(piece.clone()),
                    Some(_) => {}
                    None => return Err(KernelError::Unsupported("splitting a body with a part the surface does not touch by one that folds back on itself".into())),
                }
            }
            let own = faces.len();
            faces.extend(within.iter().map(|(q, h)| (if front { q.reversed() } else { q.clone() }, *h)));
            let shapes: Vec<Shape> = faces.iter().map(|f| f.0.clone()).collect();
            let sewn = ogeom::algo::sew_within(&mut self.model, &shapes, 1e-5, T).map_err(err)?;
            if own == 0 || !sewn.free_edges.is_empty() {
                return Err(stops());
            }
            let mut solids = Vec::new();
            for shell in &sewn.shells {
                solids.push(ogeom::algo::make_solid(&mut self.model, std::slice::from_ref(shell)).map_err(err)?.shape);
            }
            let shape = match solids.as_slice() {
                [one] => one.clone(),
                many => ogeom::algo::make_compound(&mut self.model, many).map_err(err)?.shape,
            };
            let mut tags = Vec::new();
            for q in self.faces_of(&shape)? {
                let is = |o: &Shape| o.node() == q.node() && o.location() == q.location();
                let Some((_, h)) = faces.iter().find(|(f, _)| is(f) || sewn.history.modified(f).iter().any(is)) else {
                    return Err(KernelError::Failed("a face was lost while dividing the body".into()));
                };
                tags.push((q, *h));
            }
            out.push(self.finish(Built { shape, history: History::default() }, &tags, &es)?);
        }
        let mut volume = 0.0;
        for o in &out {
            let v = self.mass(o.body)?.volume;
            if v <= 0.0 || !self.check(o.body)?.is_empty() {
                return Err(KernelError::Failed("the parts do not close where the surface cuts".into()));
            }
            volume += v;
        }
        if (volume - was.volume).abs() > 1e-5 * was.volume {
            return Err(KernelError::Failed("the parts are not together what the body was".into()));
        }
        <[OpOut; 2]>::try_from(out).map_err(|_| stops())
    }

    /// Cuts faces along curves carried onto them.
    fn split_by_curves(&mut self, body: BodyH, faces: &[FaceH], plane: &Frame3, chains: &[Vec<PSeg>], along: Option<DVec3>) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("no faces to split".into()));
        }
        if chains.is_empty() {
            return Err(KernelError::Invalid("no splitting curves".into()));
        }
        let fr = plane.normalized();
        let way = match along {
            Some(d) => ogeom::heal::Projection::Along(Direction::new(v3(d), T).map_err(err)?),
            None => ogeom::heal::Projection::AlongNormals,
        };
        let was = self.mass(body)?;
        let mut tools = Vec::new();
        for chain in chains {
            let (edges, _) = self.loop_edges(&fr, chain)?;
            let w = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?;
            tools.push(w.shape);
        }
        let (s0, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = faces.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        let mut cur = s0;
        let mut hist: Option<History> = None;
        let mut cut_any = false;
        for f0 in picked {
            let f = match &hist {
                None => vec![f0.clone()],
                Some(h) => {
                    let m = h.modified(&f0);
                    if m.is_empty() { vec![f0.clone()] } else { m.to_vec() }
                }
            };
            for face in f {
                let opts = ogeom::heal::SplitOptions { skip_misses: true, ..Default::default() };
                let sp = ogeom::heal::split_face_with(&mut self.model, &cur, &face, &tools, way, opts, T).map_err(err)?;
                if sp.corners > 0 {
                    self.now_right(CORNERS);
                }
                if sp.missed.len() < tools.len() {
                    cut_any = true;
                }
                hist = Some(match hist {
                    None => sp.built.history.clone(),
                    Some(h) => h.then(&sp.built.history),
                });
                cur = sp.built.shape;
            }
        }
        if !cut_any {
            return Err(KernelError::Invalid("the curves cross none of the faces where they are carried to".into()));
        }
        let built = Built { shape: cur, history: hist.unwrap_or_default() };
        let out = self.finish(built, &fs, &es)?;
        self.unharmed(out, &was)
    }

    /// Whether curves carried along `d` onto faces cross what these were cut into once more: each point of a curve was taken
    /// to one place of a face, and the line through it can meet that face again further on.
    fn crossed_again(&mut self, out: &OpOut, faces: &[FaceH], plane: &Frame3, chains: &[Vec<PSeg>], d: DVec3) -> bool {
        // (a line meets a plane once)
        let bent: Vec<FaceH> = out.lineage.faces.iter().filter(|(f, from)| from.iter().any(|p| matches!(p, Parent::Face(p) if faces.contains(p))) && self.face_info(*f).is_ok_and(|i| i.kind != SurfaceKind::Plane)).map(|(f, _)| *f).collect();
        if bent.is_empty() {
            return false;
        }
        let Ok(tool) = self.swept_curves(out.body, plane, chains, d) else { return false };
        bent.iter().any(|f| {
            let Ok(f) = self.shape(*f).cloned() else { return false };
            let Ok(got) = ogeom::boolean::split_sheet(&mut self.model, &f, &tool, T) else { return false };
            // (along the cut just made a sliver can come off, as wide as that is fitted)
            let parts = self.faces_of(&got.shape).unwrap_or_default();
            // (it can be long: what tells it is how wide it is, 0.0015 mm at most in 400 cuts)
            let wide = |q: &Shape| {
                let area = ogeom::algo::surface_properties(&self.model, q, Deflection::default(), T).ok()?.mass;
                let round = ogeom::algo::linear_properties(&self.model, q, Deflection::default(), T).ok()?.mass;
                Some(2.0 * area / round)
            };
            parts.len() > 1 && parts.iter().filter(|q| wide(q).is_some_and(|w| w > 0.01)).count() > 1
        })
    }

    /// The way a face looks at a point of it.
    fn looks(&self, f: FaceH, p: DVec3) -> Option<DVec3> {
        self.looks_at(self.shape(f).ok()?, p)
    }

    /// Whether two faces look the same way at places of the edge between them.
    fn goes_on(&self, [a, b]: [FaceH; 2], at: [DVec3; 3]) -> bool {
        at.into_iter().all(|p| self.looks(a, p).zip(self.looks(b, p)).is_some_and(|(n, m)| n.normalize_or_zero().dot(m.normalize_or_zero()) > 1.0 - 1e-6))
    }

    /// Whether a cut of bent faces by curves carried along `d` ends where the face turns away from `d`: the curve goes past the
    /// side of the face, and on at the back. (A curve that only touches the side goes on there, and does not end.)
    fn ends_at_the_side(&mut self, out: &OpOut, faces: &[FaceH], d: DVec3) -> bool {
        let d = d.normalize_or_zero();
        let of: HashMap<FaceH, FaceH> = out.lineage.faces.iter().filter_map(|(f, from)| from.iter().find_map(|p| match p {
            Parent::Face(p) if faces.contains(p) => Some((*f, *p)),
            _ => None,
        })).filter(|(f, _)| self.face_info(*f).is_ok_and(|i| i.kind != SurfaceKind::Plane)).collect();
        let mut ends: Vec<(DVec3, u32)> = vec![];
        for e in self.edges(out.body).unwrap_or_default() {
            // between two pieces of one face
            let at = self.edge_faces(out.body, e).unwrap_or_default();
            let [a, b] = at[..] else { continue };
            if a == b || !of.contains_key(&a) || of.get(&a) != of.get(&b) {
                continue;
            }
            let Ok(i) = self.edge_info(e) else { continue };
            let aside = |p: DVec3| self.looks(a, p).is_some_and(|n| n.dot(d).abs() < 1e-3);
            // (the seam can lie along the side: that is no cut)
            if aside(i.mid) {
                continue;
            }
            for p in [i.start, i.end].into_iter().filter(|p| aside(*p)) {
                match ends.iter_mut().find(|x| x.0.distance(p) < 1e-5) {
                    Some(x) => x.1 += 1,
                    None => ends.push((p, 1)),
                }
            }
        }
        ends.iter().any(|x| x.1 % 2 == 1)
    }

    /// Cuts faces by what curves pass over when they are moved along `d`, through all of the body.
    fn split_by_swept_curves(&mut self, body: BodyH, faces: &[FaceH], plane: &Frame3, chains: &[Vec<PSeg>], d: DVec3) -> KResult<OpOut> {
        let tool = self.swept_curves(body, plane, chains, d)?;
        let out = self.divide_by_tool(body, faces, &tool, None, false)?;
        if self.check(out.body)?.is_empty() { Ok(out) } else { Err(KernelError::Failed("the faces could not be divided along the curves".into())) }
    }

    fn swept_curves(&mut self, body: BodyH, plane: &Frame3, chains: &[Vec<PSeg>], d: DVec3) -> KResult<Shape> {
        let (lo, hi) = self.bounds(body)?;
        let (fr, d) = (plane.normalized(), d.normalize_or_zero());
        let mut sheet = Vec::new();
        for chain in chains {
            // from before the body to behind it, from anywhere on the curve
            let (at, _) = self.loop_edges(&fr, chain)?;
            let at = ogeom::algo::make_compound(&mut self.model, &at).map_err(err)?.shape;
            let at = ogeom::algo::shape_bounds(&self.model, &at, T).map_err(err)?;
            let (Some(a), Some(b)) = (at.low().map(g), at.high().map(g)) else { continue };
            let reach = (hi - lo).length() + (b - a).length() + 1.0;
            let from = ((lo + hi) / 2.0 - (a + b) / 2.0).dot(d) - reach;
            let (edges, _) = self.loop_edges(&Frame3 { origin: fr.origin + d * from, ..fr }, chain)?;
            for e in edges {
                sheet.push(ogeom::algo::make_prism(&mut self.model, &e, v3(d * 2.0 * reach), T).map_err(err)?.shape);
            }
        }
        Ok(ogeom::algo::make_compound(&mut self.model, &sheet).map_err(err)?.shape)
    }

    /// Cuts the faces of a body where they turn away from `dir`.
    fn divide_at_silhouette(&mut self, body: BodyH, dir: DVec3, merge: bool) -> KResult<OpOut> {
        let was = self.mass(body)?;
        let (mut s0, mut fs, es) = self.body_faces_edges(body)?;
        let (mut cut_any, done) = self.split_rounds(&mut s0, &mut fs, dir, merge)?;
        let found = ogeom::hlr::exact::silhouettes(&self.model, &s0, v3(dir), T).map_err(err)?;
        let mut cur = s0;
        let mut hist: Option<History> = None;
        for (f0, h0) in &fs {
            if done.contains(h0) {
                continue;
            }
            let mut tools = Vec::new();
            for s in found.iter().filter(|s| s.face.node() == f0.node()) {
                // a straight one goes on past the face, where it is cut off exactly
                let range = match &s.curve {
                    Curve::Line(_) => (s.range.0 - 1.0, s.range.1 + 1.0),
                    _ => s.range,
                };
                tools.push(ogeom::algo::make_edge(&mut self.model, s.curve.clone(), range, T).map_err(err)?.shape);
            }
            if tools.is_empty() {
                continue;
            }
            let now = match &hist {
                None => vec![f0.clone()],
                Some(h) => match h.modified(f0) {
                    [] => vec![f0.clone()],
                    m => m.to_vec(),
                },
            };
            for face in now {
                let opts = ogeom::heal::SplitOptions { skip_misses: true, ..Default::default() };
                // exact curves lie on the face; fitted ones are taken to it
                let sp = match ogeom::heal::split_face_with(&mut self.model, &cur, &face, &tools, ogeom::heal::Projection::OnFace, opts, T) {
                    Ok(sp) => sp,
                    Err(_) => ogeom::heal::split_face_with(&mut self.model, &cur, &face, &tools, ogeom::heal::Projection::AlongNormals, opts, T)
                        .map_err(|e| KernelError::Unsupported(format!("dividing one of the round faces along its line, such as a ring seen aslant ({e})")))?,
                };
                if sp.corners > 0 {
                    self.now_right(CORNERS);
                }
                if sp.missed.len() < tools.len() {
                    cut_any = true;
                    hist = Some(match hist {
                        None => sp.built.history.clone(),
                        Some(h) => h.then(&sp.built.history),
                    });
                    cur = sp.built.shape;
                }
            }
        }
        if !cut_any {
            return Err(KernelError::Invalid("no round face turns away from that direction part of the way across it: there is nothing to split".into()));
        }
        let out = self.finish(Built { shape: cur, history: hist.unwrap_or_default() }, &fs, &es)?;
        self.unharmed(out, &was)
    }

    /// Do the edges a cut made in a sheet, those not on one of its own, all lie on `faces`?
    fn cut_lies_on(&mut self, pieces: &[OpOut; 2], own: &[(Shape, u32)], faces: &[FaceH]) -> KResult<bool> {
        let own: Vec<Shape> = own.iter().map(|e| e.0.clone()).collect();
        let own = ogeom::algo::make_compound(&mut self.model, &own).map_err(err)?.shape;
        let by: Vec<Shape> = faces.iter().map(|f| self.shape(*f).cloned()).collect::<KResult<_>>()?;
        let by = ogeom::algo::make_compound(&mut self.model, &by).map_err(err)?.shape;
        for piece in pieces {
            let s = self.shape(piece.body)?.clone();
            for e in self.edges_of(&s)? {
                let h = self.intern(&e);
                let mid = p(self.edge_info(h)?.mid);
                let at = ogeom::algo::make_vertex(&mut self.model, mid).shape;
                let far = |o: &Shape| ogeom::algo::distance_between_shapes(&self.model, &at, o, ogeom::intersect::ExtremaOptions::default(), T).map(|d| d.distance > 1e-3).map_err(err);
                if far(&own)? && far(&by)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Faces that touch, as one sheet.
    fn one_sheet(&mut self, faces: &[FaceH], what: &str) -> KResult<(Vec<Shape>, Shape, Option<History>)> {
        let fs: Vec<Shape> = faces.iter().map(|f| self.shape(*f).cloned()).collect::<KResult<_>>()?;
        if fs.len() == 1 {
            let one = fs[0].clone();
            return Ok((fs, one, None));
        }
        let sewn = ogeom::algo::sew(&mut self.model, &fs, T).map_err(err)?;
        if sewn.shells.len() != 1 {
            return Err(KernelError::Invalid(format!("the faces make {} separate pieces; {what} faces that touch", sewn.shells.len())));
        }
        let sheet = sewn.shells[0].clone();
        Ok((fs, sheet, Some(sewn.history)))
    }

    /// `s` without what stands in front of a plane at these bands, each next to the last and
    /// cut at its own depth.
    fn cut_steps(&mut self, s: &Shape, fr: &Frame3, bands: &[(f64, f64, f64)], far: f64) -> KResult<Shape> {
        let n = fr.z();
        let mut pts: Vec<DVec2> = Vec::new();
        for &(a, b, z) in bands {
            // two bands as deep as each other are one
            if pts.last().is_some_and(|q| (q.y - z).abs() < 1e-9) {
                pts.pop();
            } else {
                pts.push(DVec2::new(a, z));
            }
            pts.push(DVec2::new(b, z));
        }
        pts.extend([DVec2::new(bands[bands.len() - 1].1, far), DVec2::new(bands[0].0, far)]);
        let segs: Vec<PSeg> = (0..pts.len()).map(|i| PSeg::Line { a: pts[i], b: pts[(i + 1) % pts.len()], tag: 0 }).collect();
        let side = self.flat_face(&Frame3 { origin: fr.origin + fr.y * far, x: fr.x, y: n }, &segs)?;
        let tool = ogeom::algo::make_prism(&mut self.model, &side, v3(fr.y * (-2.0 * far)), T).map_err(err)?;
        Ok(ogeom::boolean::cut(&mut self.model, s, &tool.shape, T).map_err(err)?.shape)
    }

    /// The outlines of a shape's flat faces that lie in front of a plane by each band's depth,
    /// in the plane's x and y, as far as the band goes.
    fn faces_at(&self, s: &Shape, fr: &Frame3, bands: &[(f64, f64, f64)], fine: Deflection) -> KResult<Vec<Vec<DVec2>>> {
        use ogeom::geom::Surface as _;
        let n = fr.z();
        let mut out = Vec::new();
        for f in self.faces_of(s)? {
            let data = self.model.node(&f).and_then(|n| n.data().as_face().cloned());
            let Some(surface) = data.and_then(|d| self.model.geometry().surface(d.surface).cloned()) else { continue };
            let SurfaceGeometry::Plane(flat) = &surface else { continue };
            let place = f.transform(self.model.datums()).map_err(err)?;
            let own = flat.plane().frame();
            if gv(place.apply_vector(own.z().vector())).cross(n).length() > 1e-9 {
                continue;
            }
            let z = (g(place.apply(own.origin())) - fr.origin).dot(n);
            for &(a, b, _) in bands.iter().filter(|x| (x.2 - z).abs() < 1e-4) {
                for ring in ogeom::mesh::face_boundary(&self.model, &f, fine, T).map_err(err)? {
                    let mut pts = Vec::with_capacity(ring.len());
                    for uv in ring {
                        let d = g(place.apply(surface.point_at(uv.x, uv.y, T).map_err(err)?)) - fr.origin;
                        pts.push(DVec2::new(d.dot(fr.x), d.dot(fr.y)));
                    }
                    let pts = beyond(&beyond(&pts, a, 1.0), b, -1.0);
                    let area: f64 = (0..pts.len()).map(|i| pts[i].perp_dot(pts[(i + 1) % pts.len()])).sum();
                    if area.abs() > 1e-6 {
                        out.push(pts);
                    }
                }
            }
        }
        Ok(out)
    }

    /// `s` within `tool` and outside it; none when either is empty or is bounded by a face the
    /// tool only has to close it (`walls`).
    fn halves(&mut self, s: &Shape, tool: &Shape, faces: &[(Shape, u32)], edges: &[(Shape, u32)], walls: &[u32]) -> KResult<Option<[OpOut; 2]>> {
        let mut got = Vec::new();
        for common in [true, false] {
            let op = if common { ogeom::boolean::common } else { ogeom::boolean::cut };
            let built = op(&mut self.model, s, tool, T).map_err(err)?;
            let out = self.finish(built, faces, edges)?;
            let wall = |p: &Parent| matches!(p, Parent::Face(h) if walls.contains(h));
            if out.lineage.faces.is_empty() || out.lineage.faces.iter().any(|(_, ps)| ps.iter().any(wall)) {
                return Ok(None);
            }
            got.push(out);
        }
        Ok(<[OpOut; 2]>::try_from(got).ok())
    }

    fn finish(
        &mut self,
        built: Built,
        in_faces: &[(Shape, u32)],
        in_edges: &[(Shape, u32)],
    ) -> KResult<OpOut> {
        let mut lineage = self.lineage(&built.shape, &built.history, in_faces, in_edges)?;
        let apart = self.a_turn_apart(&built.shape)?;
        if apart || self.runs_twice_on_one_curve(&built.shape)? {
            ogeom::algo::join_seam_columns(&mut self.model, &built.shape, T).map_err(err)?;
            if apart {
                self.one_trace_each(&built.shape)?;
            }
            // what other bodies hold as well was copied for that: the same faces in the same order
            for (known, f) in lineage.faces.iter_mut().zip(self.faces_of(&built.shape)?) {
                known.0 = self.intern(&f);
            }
        }
        let body = self.intern_body(&built.shape)?;
        // Validity is checked once per final body by the model (KernelSession::check), not
        // after every operation: a full check per step made long timelines quadratic.
        Ok(OpOut {
            body,
            lineage,
            warnings: Vec::new(),
        })
    }

    /// Whether an edge between two pieces of one closed wall has a trace for each of them, a turn or so apart: a cut lays out
    /// the rings of the two for itself. Both pieces would read the first.
    fn a_turn_apart(&self, s: &Shape) -> KResult<bool> {
        use ogeom::geom::Curve2d as _;
        use ogeom::topo::EdgeRepr;
        for e in explore_unique(&self.model, s, ShapeType::Edge).map_err(err)? {
            let Some(data) = self.model.node(&e).and_then(|n| n.data().as_edge()) else { continue };
            let mut met: Vec<(ogeom::topo::SurfaceId, &ogeom::topo::Location, Point2)> = vec![];
            for repr in &data.representations {
                let EdgeRepr::PCurve { curve, surface, location, range } = repr else { continue };
                let Some(at) = self.model.geometry().pcurve(*curve) else { continue };
                let at = at.point_at((range.0 + range.1) / 2.0, T).map_err(err)?;
                if met.iter().any(|m| m.0 == *surface && m.1 == location && m.2.distance(at) > 1.0) {
                    return Ok(true);
                }
                met.push((*surface, location, at));
            }
        }
        Ok(false)
    }

    /// Whether a face goes along an edge there and back, as a ring does along its seam, and has only
    /// one curve for both. The rounding leaves that at a ring that closes the other way round, and
    /// such a body cannot be cut.
    fn runs_twice_on_one_curve(&self, s: &Shape) -> KResult<bool> {
        for f in self.faces_of(s)? {
            let Some(surface) = self.model.node(&f).and_then(|n| n.data().as_face()).map(|d| d.surface) else { continue };
            for wire in self.model.ordered_children_of(&f).map_err(err)? {
                let mut met = std::collections::HashSet::new();
                for e in self.model.ordered_children_of(&wire).map_err(err)? {
                    let plain = |d: &ogeom::topo::EdgeData| d.representations.iter().any(|r| matches!(r, ogeom::topo::EdgeRepr::PCurve { surface: on, .. } if *on == surface));
                    if !met.insert(e.node()) && self.model.node(&e).and_then(|n| n.data().as_edge()).is_some_and(plain) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// The wire's own edges, tagged as the profile edges they came from.
    fn through_weld(&self, w: &Built, tagged: &[(Shape, u32)]) -> Vec<(Shape, u32)> {
        let mut out = Vec::new();
        for (e, t) in tagged {
            let mut any = false;
            for m in w.history.modified(e).iter().chain(w.history.generated(e).iter()) {
                out.push((m.clone(), *t));
                any = true;
            }
            if !any {
                out.push((e.clone(), *t));
            }
        }
        out
    }

    /// Lineage of a sheet swept from tagged profile edges: each face from the edge that made it.
    fn sheet_out(&mut self, built: Built, tagged: &[(Shape, u32)]) -> KResult<OpOut> {
        let mut lineage = Lineage::default();
        for f in self.faces_of(&built.shape)? {
            let key = SameKey(f.clone());
            let parents: Vec<Parent> = tagged
                .iter()
                .filter(|(e, _)| built.history.generated(e).iter().any(|m| SameKey(m.clone()) == key))
                .map(|(_, t)| Parent::ProfileSeg(*t))
                .collect();
            let h = self.intern(&f);
            lineage.faces.push((h, parents));
        }
        let body = self.intern_body(&built.shape)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    /// The flat face inside a closed loop of edges that all lie in one plane, facing away from
    /// the first edge's body; none when they do not, or do not close.
    fn flat_cap(&mut self, body_edges: &[(BodyH, EdgeH)]) -> KResult<Option<OpOut>> {
        let edges = body_edges.iter().map(|(_, e)| self.shape(*e).cloned()).collect::<KResult<Vec<_>>>()?;
        let (lo, hi) = self.bounds(body_edges[0].0)?;
        let Some(plane) = self.ring_plane(&edges, (lo + hi) / 2.0)? else { return Ok(None) };
        let made = self.lids(plane, &[edges])?;
        let [face] = &made[..] else { return Ok(None) };
        let h = self.intern(face);
        let body = self.intern_body(face)?;
        Ok(Some(OpOut { body, lineage: Lineage { faces: vec![(h, vec![Parent::Role("fill".into())])], ..Default::default() }, warnings: vec![] }))
    }

    /// The plane a ring of edges lies in, facing away from `from`.
    fn ring_plane(&self, edges: &[Shape], from: DVec3) -> KResult<Option<Frame3>> {
        let mut pts: Vec<DVec3> = Vec::new();
        let fine = Deflection { chord: 0.01, angular: 0.1, min_segments: 8, ..Deflection::default() };
        for e in edges {
            pts.extend(ogeom::mesh::polyline_of_edge(&self.model, e, fine, T).map_err(err)?.into_iter().map(g));
        }
        // the plane through three points well apart
        let Some(&a) = pts.first() else { return Ok(None) };
        let far = |f: &dyn Fn(DVec3) -> f64| pts.iter().copied().max_by(|p, q| f(*p).total_cmp(&f(*q))).unwrap_or(a);
        let b = far(&|p| (p - a).length());
        let c = far(&|p| (p - a).cross(b - a).length());
        let size = (b - a).length();
        let n = (b - a).cross(c - a);
        if n.length() < 1e-9 * size * size || size < 1e-9 {
            return Ok(None);
        }
        let mut n = n.normalize();
        if pts.iter().any(|p| (*p - a).dot(n).abs() > 1e-6) {
            return Ok(None);
        }
        if n.dot(a - from) < 0.0 {
            n = -n;
        }
        let x = (b - a).normalize();
        Ok(Some(Frame3 { origin: a, x, y: n.cross(x) }))
    }

    /// The flat faces inside rings of edges in one plane, a ring within another being its
    /// hole; none where the rings cross or touch.
    fn lids(&mut self, plane: Frame3, rings: &[Vec<Shape>]) -> KResult<Vec<Shape>> {
        let mut wires = Vec::new();
        for r in rings {
            let Ok(w) = ogeom::algo::make_wire_welded(&mut self.model, r, 1e-6, T) else { return Ok(vec![]) };
            wires.push(w.shape);
        }
        let plane = ogeom::math::Plane::new(frame(&plane)?);
        Ok(ogeom::algo::faces_from_planar_wires(&mut self.model, plane, &wires, T).map(|m| m.faces).unwrap_or_default())
    }

    /// Turns the faces of a solid that are said to face its material while their edges run
    /// the right way round; only where fewer things are wrong with it afterwards.
    fn turn_faces(&mut self, shape: &Shape) -> KResult<Option<(Shape, History, usize)>> {
        let d = ogeom::algo::check(&self.model, shape, T).map_err(err)?;
        let inward = |p: &&ogeom::algo::Problem| p.what.contains("points into the material");
        let faces: Vec<_> = d.problems.iter().filter(|p| p.kind == ShapeType::Face).collect();
        if !faces.iter().any(inward) {
            return Ok(None);
        }
        // a face whose seam reads wrong as well is the likelier culprit: it misleads the
        // reading of its neighbours
        let wrong: Vec<Shape> = faces.iter().filter(|p| !inward(p)).chain(faces.iter().filter(|p| inward(p))).map(|p| p.at.clone()).collect();
        let mut seen: Vec<SameKey> = Vec::new();
        let (mut now, mut hist, mut count, mut turned) = (shape.clone(), History::new(), d.problems.len(), 0);
        for f in wrong {
            if seen.contains(&SameKey(f.clone())) {
                continue;
            }
            seen.push(SameKey(f.clone()));
            // the face may have been rebuilt around a neighbour turned before it
            let at = match hist.modified(&f) {
                [m] => m.clone(),
                _ => f.clone(),
            };
            let Some((mut next, mut step)) = self.turn_face(&now, &at)? else { continue };
            let mut left = ogeom::algo::check(&self.model, &next, T).map_err(err)?.problems.len();
            // one wrong face can have had the whole skin read inside out when it was made
            if left >= count && matches!(self.model.kind_of(&next), Ok(ShapeType::Solid)) {
                let shells = explore_unique(&self.model, &next, ShapeType::Shell).map_err(err)?;
                if let Ok(made) = ogeom::algo::make_solid(&mut self.model, &shells) {
                    left = ogeom::algo::check(&self.model, &made.shape, T).map_err(err)?.problems.len();
                    step = step.then(&made.history);
                    next = made.shape;
                }
            }
            if left < count {
                (now, count, turned) = (next, left, turned + 1);
                hist = hist.then(&step);
                if left == 0 {
                    break;
                }
            }
        }
        Ok((turned > 0).then_some((now, hist, turned)))
    }

    /// The shape with one face on the other side of its surface, its edges walked as before.
    fn turn_face(&mut self, shape: &Shape, f: &Shape) -> KResult<Option<(Shape, History)>> {
        use ogeom::topo::{Location, Orientation};
        let Some(mut data) = self.model.node(f).and_then(|n| n.data().as_face().cloned()) else { return Ok(None) };
        let Some(surface) = self.model.geometry().surface(data.surface).cloned() else { return Ok(None) };
        // where the edges run on the surface is worked out afresh, as a seam is read from
        // the side the face lies on
        data.surface = self.model.geometry_mut().add_surface(surface);
        data.triangulation = None;
        let raw = f.located(Location::identity()).oriented(Orientation::Forward);
        let rings: Vec<Shape> = self.model.children_of(&raw).map_err(err)?.iter().map(Shape::reversed).collect();
        let face = self.model.add_face(data, &rings).map_err(err)?;
        if ogeom::heal::fix_face_pcurves(&mut self.model, &face, 1e-3, T).is_err() {
            return Ok(None);
        }
        let mut reshape = ogeom::heal::Reshape::new();
        reshape.replace(f, face.located(f.location().clone()).oriented(Orientation::Reversed));
        let Ok(built) = reshape.apply(&mut self.model, shape) else { return Ok(None) };
        if ogeom::algo::join_seam_columns(&mut self.model, &built.shape, T).is_err() {
            return Ok(None);
        }
        Ok(Some((built.shape, built.history)))
    }

    /// Whether a flat lid over an opening would lie back on a face beside it: the opening is
    /// then that face's own outline, not a hole in a skin.
    fn lid_folds(&self, faces: &[Shape], ring: &[Shape]) -> KResult<bool> {
        let fine = Deflection { chord: 0.01, angular: 0.1, min_segments: 8, ..Deflection::default() };
        let mut pts: Vec<DVec3> = Vec::new();
        for e in ring {
            let line = ogeom::mesh::polyline_of_edge(&self.model, e, fine, T).map_err(err)?;
            pts.extend(line.into_iter().map(g));
        }
        let Some(&o) = pts.first() else { return Ok(true) };
        // twice the ring's area, to the left of the way its faces walk it
        let area: DVec3 = pts.iter().zip(pts.iter().cycle().skip(1)).map(|(a, b)| (*a - o).cross(*b - o)).sum();
        for f in faces {
            if !self.edges_of(f)?.iter().any(|e| ring.iter().any(|r| r.is_partner(e))) {
                continue;
            }
            let i = face_info_of(&self.model, Some(&self.measured), f)?;
            if i.kind == SurfaceKind::Plane && i.normal.dot(area.normalize_or_zero()) > 1.0 - 1e-6 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The strip itself: flat on a straight edge, swept or turned where it stands the same way
    /// all along, and otherwise ruled between the edge and a curve through its far points.
    fn strip_face(&mut self, s: &Strip, far: [DVec3; 2], distance: f64) -> KResult<Shape> {
        use ogeom::geom::Curve3d as _;
        let bad = |t: &str| KernelError::Invalid(t.into());
        let one = |me: &Self, s: &Shape| -> KResult<Shape> { me.faces_of(s)?.into_iter().next().ok_or_else(|| KernelError::Failed("a strip came out empty".into())) };
        if s.flat() {
            let x = s.run[0];
            let fr = Frame3 { origin: s.at[0], x, y: (s.off[0] - x * x.dot(s.off[0])).normalize() };
            let at = |q: DVec3| DVec2::new((q - fr.origin).dot(fr.x), (q - fr.origin).dot(fr.y));
            let c = [s.at[0], s.at[STEPS], far[1], far[0]].map(at);
            if c[2].x - c[3].x < 1e-6 {
                return Err(bad("the distance is too long for an edge between two inward corners"));
            }
            return self.flat_face(&fr, &[0, 1, 2, 3].map(|i| PSeg::Line { a: c[i], b: c[(i + 1) % 4], tag: i as u32 }));
        }
        if s.steady() {
            let made = ogeom::algo::make_prism(&mut self.model, &s.edge, v3(s.off[0] * distance), T).map_err(err)?.shape;
            return one(self, &made);
        }
        if let Curve::Circle(c) = &s.curve {
            let fr = c.circle().frame();
            let (o, z) = (g(fr.origin()), gv(fr.z().vector()));
            let parts = |i: usize| {
                let out = s.at[i] - o;
                let out = (out - z * out.dot(z)).normalize();
                DVec3::new(s.off[i].dot(out), s.off[i].dot(z.cross(out)), s.off[i].dot(z))
            };
            if (1..=STEPS).all(|i| (parts(i) - parts(0)).length() < 1e-7) && parts(0).y.abs() < 1e-7 {
                if c.circle().radius() + parts(0).x * distance < 1e-6 {
                    return Err(bad("the distance reaches past the middle of a round edge"));
                }
                let side = Frame3 { origin: s.at[0], x: s.off[0], y: z.cross(s.off[0]).normalize_or(DVec3::X) };
                let (line, _) = self.loop_edges(&side, &[PSeg::Line { a: DVec2::ZERO, b: DVec2::new(distance, 0.0), tag: 0 }])?;
                let made = ogeom::algo::make_revolution(&mut self.model, &line[0], Axis::new(p(o), dir(z)?), s.range.1 - s.range.0, T).map_err(err)?.shape;
                return one(self, &made);
            }
        }
        // evenly spaced along the edge, so that both sides run together
        let pts: Vec<Point> = (0..=STEPS).map(|i| p(s.at[i] + s.off[i] * distance)).collect();
        let c = ogeom::algo::interpolate(&pts, 3, ogeom::algo::Spacing::Uniform, T).map_err(err)?;
        let range = c.domain();
        let edge = ogeom::algo::make_edge(&mut self.model, Curve::BSpline(c), range, T).map_err(err)?.shape;
        let made = ogeom::offset::make_ruled(&mut self.model, &s.edge, &edge, T).map_err(err)?.shape;
        one(self, &made)
    }

    /// The face each edge is taken with: the one all of them share, if there is one, else its
    /// first; or the other one where asked.
    fn beside(&self, sides: &[FillSide]) -> KResult<Vec<Option<FaceH>>> {
        let all: Vec<Vec<FaceH>> = sides.iter().map(|s| self.edge_faces(s.body, s.edge)).collect::<KResult<_>>()?;
        let shared = all.first().and_then(|f| f.iter().find(|h| all.iter().all(|g| g.contains(h)))).copied();
        Ok(sides.iter().zip(&all).map(|(s, f)| {
            let first = shared.or(f.first().copied())?;
            if s.other { f.iter().find(|h| **h != first).copied().or(Some(first)) } else { Some(first) }
        }).collect())
    }

    /// A flat face inside a closed run of segments in a frame.
    fn flat_face(&mut self, fr: &Frame3, segs: &[PSeg]) -> KResult<Shape> {
        let (edges, _) = self.loop_edges(fr, segs)?;
        let w = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?.shape;
        let plane = ogeom::math::Plane::new(frame(fr)?);
        let made = ogeom::algo::faces_from_planar_wires(&mut self.model, plane, &[w], T).map_err(err)?;
        match &made.faces[..] {
            [f] => Ok(f.clone()),
            _ => Err(KernelError::Failed("a strip runs through itself".into())),
        }
    }

    /// The ways an edge runs at its two ends, the first being the one at `start`; nothing where it
    /// has none.
    fn edge_ways(&self, e: &Shape, start: DVec3) -> [DVec3; 2] {
        use ogeom::geom::Curve3d as _;
        let Ok(Some((curve, (lo, hi)))) = ogeom::algo::placed_edge_curve(&self.model, &e.oriented(ogeom::topo::Orientation::Forward), T) else { return [DVec3::ZERO; 2] };
        let way = |u: f64| curve.tangent_at(u, T).map_or(DVec3::ZERO, |t| gv(t.vector()));
        let far = |u: f64| curve.point_at(u, T).map_or(f64::INFINITY, |p| g(p).distance(start));
        if far(lo) <= far(hi) { [way(lo), way(hi)] } else { [-way(hi), -way(lo)] }
    }

    /// How far apart the normals of the two faces at an edge are, which must be the same all along
    /// it.
    fn edge_turn(&self, body: BodyH, edge: EdgeH) -> KResult<f64> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let [a, b] = self.edge_faces(body, edge)?[..] else { return Err(bad("a round needs an edge between two faces")) };
        let i = self.edge_info(edge)?;
        let at = [i.start, i.mid, i.end];
        let (n, m) = (self.normals_at(a, &at)?, self.normals_at(b, &at)?);
        let turns: Vec<f64> = n.iter().zip(&m).map(|(n, m)| n.angle_between(*m)).collect();
        if turns.iter().any(|t| !(*t > 1e-4) || (t - turns[1]).abs() > 1e-4) {
            return Err(bad("the angle between the faces changes along the edge, and with it the radius for one chord length: give a radius"));
        }
        Ok(turns[1])
    }

    /// The radius of the ball that touches a face and those on two opposite sides of it, and the
    /// edges between them. Edges to other `picked` faces are no sides.
    fn ball_between(&mut self, body: BodyH, face: FaceH, picked: &[FaceH], other: bool) -> KResult<(f64, Vec<EdgeH>)> {
        let solid = self.shape(body)?.clone();
        let mut left: Vec<EdgeH> = Vec::new();
        for e in self.face_edges(face)? {
            // (a seam has the face on both sides)
            let on = self.edge_faces(body, e)?;
            if on.len() == 2 && !on.iter().all(|f| picked.contains(f)) && !left.contains(&e) {
                left.push(e);
            }
        }
        // sides: edges that run on into each other without a corner
        let mut sides: Vec<(f64, Vec<EdgeH>)> = Vec::new();
        while let Some(first) = left.first().copied() {
            let run = ogeom::fillet::tangent_chain(&self.model, &solid, &[self.shape(first)?.clone()], 1e-3, T).map_err(err)?;
            let run: Vec<EdgeH> = run.iter().map(|e| self.intern(e)).collect();
            let (own, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|e| *e == first || run.contains(e));
            left = rest;
            let length = own.iter().map(|e| self.edge_info(*e).map(|i| i.length)).sum::<KResult<f64>>()?;
            sides.push((length, own));
        }
        let mut pairs: Vec<(f64, f64, Vec<EdgeH>)> = Vec::new();
        for (i, (la, a)) in sides.iter().enumerate() {
            for (lb, b) in &sides[i + 1..] {
                let (sa, sb) = (self.shapes(a)?, self.shapes(b)?);
                let [sa, sb] = [ogeom::algo::make_compound(&mut self.model, &sa).map_err(err)?.shape, ogeom::algo::make_compound(&mut self.model, &sb).map_err(err)?.shape];
                let wide = ogeom::algo::distance_between_shapes(&self.model, &sa, &sb, ogeom::intersect::ExtremaOptions::default(), T).map_err(err)?.distance;
                if wide < 1e-6 {
                    continue;
                }
                // the ball touches the face this many radii from an edge
                let half = |me: &Self, side: &[EdgeH]| -> KResult<Option<f64>> {
                    let turns = side.iter().map(|e| me.edge_turn(body, *e).ok()).collect::<Option<Vec<f64>>>();
                    Ok(turns.filter(|t| t.iter().all(|x| (x - t[0]).abs() < 1e-4)).map(|t| (t[0] / 2.0).tan()))
                };
                if let (Some(x), Some(y)) = (half(self, a)?, half(self, b)?) {
                    pairs.push((la + lb, wide / (x + y), [a.as_slice(), b].concat()));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        match pairs.into_iter().nth(usize::from(other)) {
            Some((_, r, edges)) => Ok((r, edges)),
            None => Err(KernelError::Invalid(if other { "the face has only two sides that a round could run between" } else { "a full round needs a face between two opposite sides" }.into())),
        }
    }

    fn fillet_once(&mut self, body: BodyH, edges: &[EdgeH], radius: f64) -> KResult<OpOut> {
        if !(radius > 0.0) {
            return Err(KernelError::Invalid(
                "fillet radius must be positive".into(),
            ));
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = edges
            .iter()
            .map(|h| self.shape(*h).cloned())
            .collect::<KResult<_>>()?;
        let built = ogeom::fillet::BlendRequest::new()
            .round(picked, radius)
            .build(&mut self.model, &s, T)
            .map_err(err)?;
        let out = self.finish(built, &fs, &es)?;
        self.without_rings(body, edges, out)
    }

    fn chamfer_once(&mut self, body: BodyH, edges: &[EdgeH], distance: f64) -> KResult<OpOut> {
        if !(distance > 0.0) {
            return Err(KernelError::Invalid(
                "chamfer distance must be positive".into(),
            ));
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = edges
            .iter()
            .map(|h| self.shape(*h).cloned())
            .collect::<KResult<_>>()?;
        let built = ogeom::fillet::BlendRequest::new()
            .chamfer(picked, distance)
            .build(&mut self.model, &s, T)
            .map_err(err)?;
        let out = self.finish(built, &fs, &es)?;
        self.without_rings(body, edges, out)
    }

    fn round_edges_once(&mut self, body: BodyH, sets: &[RoundSet], rolling: bool) -> KResult<OpOut> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let mut ask = ogeom::fillet::BlendRequest::new().round_corner(if rolling { ogeom::fillet::FilletCorner::Rolling } else { ogeom::fillet::FilletCorner::Setback });
        for set in sets {
            match set.how {
                EdgeRound::Ball(r) | EdgeRound::Chord(r) if !(r > 0.0) => return Err(bad("the size of a round must be above nothing")),
                EdgeRound::Ball(r) => {
                    let e: Vec<Shape> = set.edges.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
                    ask = ask.round(e, r);
                }
                EdgeRound::Chord(c) => {
                    // (the arcs of one rim get one radius, to the last digit: the engine takes them for
                    // different rounds otherwise)
                    let mut had: Vec<f64> = Vec::new();
                    for e in &set.edges {
                        // a ball between two planes whose normals are `turn` apart touches them
                        // 2 r sin(turn / 2) from each other
                        let turn = self.edge_turn(body, *e)?;
                        let r = c / (2.0 * (turn / 2.0).sin());
                        let r = had.iter().copied().find(|h| (h - r).abs() < 1e-9).unwrap_or(r);
                        had.push(r);
                        ask = ask.round([self.shape(*e)?.clone()], r);
                    }
                }
                EdgeRound::Sides { near, far, rho } => {
                    if !(near > 0.0 && far > 0.0) {
                        return Err(bad("both distances of a round must be above nothing"));
                    }
                    let profile = rho.map_or(ogeom::fillet::RoundProfile::Elliptical, ogeom::fillet::RoundProfile::Conic);
                    for (e, face) in self.same_side(body, &set.edges, set.flip)? {
                        let (edge, face) = (self.shape(e)?.clone(), self.shape(face)?.clone());
                        ask = ask.edge(edge, ogeom::fillet::BlendSection::RoundDistances { face, on_face: near, on_other: far, profile });
                    }
                }
            }
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let built = match (ask.build(&mut self.model, &s, T), sets) {
            (Ok(b), _) => b,
            // a run with arcs in it takes two distances only as one, by laws that stay the same
            (Err(e), [RoundSet { edges, how: EdgeRound::Sides { near, far, rho }, flip }]) if edges.len() > 1 => {
                let profile = rho.map_or(ogeom::fillet::RoundProfile::Elliptical, ogeom::fillet::RoundProfile::Conic);
                let same = |d: f64| ogeom::fillet::RadiusLaw::Linear { start: d, end: d };
                let run = self.same_side(body, edges, *flip)?;
                // the face that all of them share, on the one side or the other
                let mut both: Vec<[FaceH; 2]> = Vec::new();
                for (e, f) in &run {
                    let other = self.edge_faces(body, *e)?.into_iter().find(|x| x != f);
                    both.push([*f, other.unwrap_or(*f)]);
                }
                let Some(side) = (0..2).find(|i| both.iter().all(|b| b[*i] == both[0][*i])) else { return Err(err(e)) };
                let (near, far) = if side == 0 { (near, far) } else { (far, near) };
                let face = self.shape(both[0][side])?.clone();
                let chain: Vec<Shape> = run.iter().map(|r| self.shape(r.0).cloned()).collect::<KResult<_>>()?;
                let ask = ogeom::fillet::BlendRequest::new().chain(chain, ogeom::fillet::BlendSection::DistanceLaws { face, on_face: same(*near), on_other: same(*far), profile });
                ask.build(&mut self.model, &s, T).map_err(|_| err(e))?
            }
            (Err(e), _) => return Err(err(e)),
        };
        let out = self.finish(built, &fs, &es)?;
        let edges: Vec<EdgeH> = sets.iter().flat_map(|s| s.edges.iter().copied()).collect();
        self.without_rings(body, &edges, out)
    }

    /// The edges without the seams, which are no edges of the body, and whether there were any: a selection of all
    /// lines of a body has them in it. Refused where nothing else is selected.
    fn but_seams(&self, body: BodyH, edges: &[EdgeH]) -> KResult<(Vec<EdgeH>, bool)> {
        let seams = self.seams_of(self.shape(body)?)?;
        let mut out = Vec::with_capacity(edges.len());
        for e in edges {
            if !seams.contains_key(&SameKey(self.shape(*e)?.clone())) {
                out.push(*e);
            }
        }
        if out.is_empty() && !edges.is_empty() {
            return Err(KernelError::Invalid("a round face closes on itself along this line: there is no edge".into()));
        }
        let some = out.len() < edges.len();
        Ok((out, some))
    }

    /// The edges, and with an arc the rest of its circle between the same faces: a rim that is in
    /// several arcs is one to whoever clicks it. None of those in `but`.
    fn whole_rims(&mut self, body: BodyH, edges: &[EdgeH], but: &[EdgeH]) -> KResult<Vec<EdgeH>> {
        const NEAR: f64 = 1e-7;
        let arc = |k: &Self, e: EdgeH| k.edge_info(e).ok().and_then(|i| i.circle.map(|c| (i.start, i.end, c))).filter(|a| a.0.distance(a.1) > NEAR);
        let mut out = edges.to_vec();
        let picked: Vec<EdgeH> = edges.iter().copied().filter(|e| arc(self, *e).is_some()).collect();
        if picked.is_empty() {
            return Ok(out);
        }
        let others: Vec<EdgeH> = self.edges(body)?.into_iter().filter(|e| arc(self, *e).is_some()).collect();
        for first in picked {
            let Some((_, _, (c, axis, r))) = arc(self, first) else { continue };
            let between = |k: &mut Self, e: EdgeH| -> KResult<Vec<FaceH>> {
                let mut f = k.edge_faces(body, e)?;
                f.sort();
                Ok(f)
            };
            let faces = between(self, first)?;
            let mut run = vec![first];
            let mut at = 0;
            while at < run.len() {
                let Some((a, b, _)) = arc(self, run[at]) else { break };
                for e in &others {
                    let Some((p, q, (c2, axis2, r2))) = arc(self, *e) else { continue };
                    let same = c.distance(c2) < NEAR && (r - r2).abs() < NEAR && axis.cross(axis2).length() < NEAR;
                    if same && !run.contains(e) && [a, b].iter().any(|x| x.distance(p) < NEAR || x.distance(q) < NEAR) && between(self, *e)? == faces {
                        run.push(*e);
                    }
                }
                at += 1;
            }
            for e in run {
                if !out.contains(&e) && !but.contains(&e) {
                    out.push(e);
                }
            }
        }
        Ok(out)
    }

    /// What was refused for all edges at once, for those that hang together one after the other. The
    /// faces come from the edges and faces of `body` as if it had been one step. `once` gets the
    /// edges of a run as they were asked for, and as they are in the body it is to work on, and by how
    /// much to stay below the size: where two rounds just meet, the engine refuses the second for some
    /// radii and not for others, and takes it when it is a tenth of the tolerance smaller.
    fn in_turn(&mut self, body: BodyH, edges: &[EdgeH], refused: KernelError, once: impl Fn(&mut Self, BodyH, &[(EdgeH, EdgeH)], f64) -> KResult<OpOut>) -> KResult<OpOut> {
        const MOST: usize = 32;
        const HAIR: f64 = 1e-8;
        const NEAR: f64 = 1e-7;
        if !matches!(refused, KernelError::Failed(_)) {
            return Err(refused);
        }
        let Ok(infos) = edges.iter().map(|e| self.edge_info(*e)).collect::<KResult<Vec<_>>>() else { return Err(refused) };
        let meet = |a: &EdgeInfo, b: &EdgeInfo| [a.start, a.end].iter().any(|p| [b.start, b.end].iter().any(|q| p.distance(*q) < NEAR));
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for i in 0..edges.len() {
            let (with, mut rest): (Vec<_>, Vec<_>) = runs.into_iter().partition(|r| r.iter().any(|k| meet(&infos[*k], &infos[i])));
            let mut run = with.concat();
            run.push(i);
            rest.push(run);
            runs = rest;
        }
        if runs.is_empty() || runs.len() > MOST {
            return Err(refused);
        }
        runs.sort_by_key(|r| r.iter().min().copied());
        // (all at once is what was refused)
        let alone = runs.len() == 1;
        let mut done: Option<OpOut> = None;
        for run in runs {
            let on = done.as_ref().map_or(body, |d| d.body);
            let now: Vec<(EdgeH, EdgeInfo)> = self.edges(on)?.into_iter().filter_map(|e| Some((e, self.edge_info(e).ok()?))).collect();
            let mut pairs = Vec::new();
            for i in run {
                let was = &infos[i];
                let same: Vec<EdgeH> = now.iter().filter(|(_, e)| e.mid.distance(was.mid) < NEAR && (e.length - was.length).abs() < NEAR && meet(e, was)).map(|(e, _)| *e).collect();
                let [e] = same[..] else { return Err(refused) };
                pairs.push((edges[i], e));
            }
            let exact = if alone { None } else { once(self, on, &pairs, 0.0).ok() };
            let Some(mut next) = exact.or_else(|| once(self, on, &pairs, HAIR).ok()) else { return Err(refused) };
            if let Some(before) = &done {
                for (_, from) in &mut next.lineage.faces {
                    for p in std::mem::take(from) {
                        let came = match p {
                            Parent::Face(f) => before.lineage.faces.iter().find(|(g, _)| *g == f).map(|(_, q)| q.clone()).unwrap_or_default(),
                            Parent::Edge(e) => pairs.iter().filter(|(_, now)| *now == e).map(|(was, _)| Parent::Edge(*was)).collect(),
                            other => vec![other],
                        };
                        for q in came {
                            if !from.contains(&q) {
                                from.push(q);
                            }
                        }
                    }
                }
                next.warnings.splice(0..0, before.warnings.iter().cloned());
            }
            done = Some(next);
        }
        match done {
            Some(out) if self.check(out.body)?.is_empty() => Ok(out),
            _ => Err(refused),
        }
    }

    /// The two parts of a round that goes on along a rim in two pieces may each come closed by an end of its own, the
    /// two back to back: a skin of no thickness inside the body, which is taken out.
    fn without_caps(&mut self, out: OpOut) -> KResult<OpOut> {
        // (only what is new: a face the body had is not one)
        let mut ends: Vec<(FaceH, FaceInfo)> = vec![];
        for (f, from) in &out.lineage.faces {
            if !from.iter().any(|p| matches!(p, Parent::Face(_))) {
                let i = self.face_info(*f)?;
                if i.kind == SurfaceKind::Plane {
                    ends.push((*f, i));
                }
            }
        }
        let mut gone = vec![];
        for (n, (f, i)) in ends.iter().enumerate() {
            for (g, j) in &ends[n + 1..] {
                let back = i.normal.dot(j.normal) < 0.0 && i.normal.cross(j.normal).length() < 1e-5 && (i.centroid - j.centroid).length() < 1e-5 && (i.area - j.area).abs() < 1e-5 * i.area;
                if back && self.face_edges(*f)?.iter().any(|e| self.face_edges(*g).is_ok_and(|o| o.contains(e))) {
                    gone.extend([*f, *g]);
                }
            }
        }
        if gone.is_empty() {
            return Ok(out);
        }
        let was = self.mass(out.body)?.volume;
        match self.closed_over(&out, &gone, 1e-5) {
            Ok(one) if (self.mass(one.body)?.volume - was).abs() < 1e-6 * was => Ok(one),
            _ => Err(KernelError::Failed("the two parts of the round along the rim do not join".into())),
        }
    }

    /// Rounds or bevels on both rims of a wall that just meet leave a ring of no width between
    /// them, which is taken out. The other rim may have been rounded by a step before.
    fn without_rings(&mut self, body: BodyH, edges: &[EdgeH], out: OpOut) -> KResult<OpOut> {
        let out = self.without_caps(out)?;
        let mut beside: HashMap<FaceH, usize> = HashMap::new();
        for e in edges {
            for f in self.edge_faces(body, *e)? {
                *beside.entry(f).or_default() += 1;
            }
        }
        let mut gone = vec![];
        let mut both = false;
        for (f, from) in &out.lineage.faces {
            let Some(rims) = from.iter().filter_map(|p| if let Parent::Face(f) = p { beside.get(f) } else { None }).max() else { continue };
            // (the seam of such a ring has no length, and nothing to say)
            let round: f64 = self.face_edges(*f)?.iter().filter_map(|e| self.edge_info(*e).ok()).map(|i| i.length).sum();
            if self.face_info(*f)?.area < 1e-6 * round {
                gone.push(*f);
                both |= *rims > 1;
            }
        }
        if gone.is_empty() {
            return Ok(out);
        }
        match self.closed_over(&out, &gone, 0.0) {
            // (a wall used up to nothing cannot always be left there: nothing draws such a body)
            Err(_) if !both && self.tessellate(out.body, Quality::default()).is_ok() => Ok(out),
            Err(_) if !both => Err(KernelError::Failed("a face beside the edges is used up exactly".into())),
            closed => closed,
        }
    }

    /// The balls and rods that stand out of a flat face of the body by more than walls inward are thick, but not by so much
    /// that what is left of them inside still meets the moved face.
    /// Each with what it is.
    fn low_bumps(&mut self, body: BodyH, thick: f64) -> KResult<Vec<(Shape, String)>> {
        let mut low = vec![];
        if thick < 0.0 {
            return Ok(low);
        }
        let infos: Vec<(FaceH, FaceInfo)> = self.faces(body)?.into_iter().map(|f| Ok((f, self.face_info(f)?))).collect::<KResult<_>>()?;
        let edges = self.edge_face_map(body)?;
        for (f, i) in &infos {
            let (SurfaceKind::Sphere | SurfaceKind::Cylinder, Some((c, a, r))) = (i.kind, i.axis) else { continue };
            let out = i.point - c;
            let out = if i.kind == SurfaceKind::Sphere { out } else { out - a * out.dot(a) };
            if out.dot(i.normal) < 0.0 || r <= thick {
                continue;
            }
            let beside = edges.iter().filter(|(_, fs)| fs.contains(f)).flat_map(|(_, fs)| fs).filter(|g| *g != f);
            let far = beside.filter_map(|g| infos.iter().find(|i| i.0 == *g)).any(|(_, g)| {
                let along = i.kind == SurfaceKind::Sphere || g.normal.dot(a).abs() < 1e-9;
                // (a round along an edge of the face has its middle as far below it as it is large)
                g.kind == SurfaceKind::Plane && along && (c - g.point).dot(g.normal) + thick >= r - thick
            });
            if far {
                let what = if i.kind == SurfaceKind::Sphere { "ball" } else { "rod" };
                let at = |v: f64| (v * 1e3).round() / 1e3 + 0.0;
                low.push((self.shape(*f)?.clone(), format!("the {what} of {} mm radius at ({}, {}, {})", at(r), at(i.point.x), at(i.point.y), at(i.point.z))));
            }
        }
        Ok(low)
    }

    /// Whether a flat face that was to be open is covered by walls all over: a wall ends where its outside meets the
    /// plane of the opening, and one that leans only a little against it does not get there. Whatever is left open, and
    /// be it a slit, counts as open. Faces in one plane that touch, all to be open, are one opening.
    fn covered(&mut self, body: BodyH, open: &[FaceH], shell: BodyH, thick: f64) -> KResult<bool> {
        let i = self.face_info(open[0])?;
        if i.kind != SurfaceKind::Plane {
            return Ok(false);
        }
        let x = i.normal.any_orthonormal_vector();
        let y = i.normal.cross(x);
        // the triangles in the plane of the opening, all wound the same way
        let flat = |m: &BodyMesh, of: Option<&[FaceH]>| -> Vec<[DVec2; 3]> {
            let at = |n: u32| DVec3::from(m.positions[n as usize].map(f64::from)) - i.point;
            let tris = m.indices.chunks_exact(3).zip(&m.tri_face).filter(|(_, f)| of.is_none_or(|o| o.contains(&m.faces[**f as usize])));
            let tris = tris.map(|(t, _)| [at(t[0]), at(t[1]), at(t[2])]).filter(|t| t.iter().all(|q| q.dot(i.normal).abs() < 1e-4));
            tris.map(|t| t.map(|q| DVec2::new(q.dot(x), q.dot(y))))
                .filter_map(|[a, b, c]| match (b - a).perp_dot(c - a) { d if d > 0.0 => Some([a, b, c]), d if d < 0.0 => Some([a, c, b]), _ => None })
                .collect()
        };
        let size = |p: &[DVec2]| (1..p.len().max(2) - 1).map(|n| (p[n] - p[0]).perp_dot(p[n + 1] - p[0]) / 2.0).sum::<f64>();
        let hole = flat(&self.tessellate(body, Quality::default())?, Some(open));
        let walls = flat(&self.tessellate(shell, Quality::default())?, None);
        let (mut all, mut left) = (0.0, 0.0);
        for t in &hole {
            all += size(t);
            left += size(t);
            for w in &walls {
                // what is left of the wall's triangle inside the other
                let mut p = w.to_vec();
                for n in 0..3 {
                    let (a, along) = (t[n], t[(n + 1) % 3] - t[n]);
                    let side = |q: DVec2| along.perp_dot(q - a);
                    let mut cut = Vec::with_capacity(p.len() + 1);
                    for k in 0..p.len() {
                        let (q, r) = (p[k], p[(k + 1) % p.len()]);
                        let (u, v) = (side(q), side(r));
                        if u >= 0.0 {
                            cut.push(q);
                        }
                        if (u > 0.0 && v < 0.0) || (u < 0.0 && v > 0.0) {
                            cut.push(q + (r - q) * (u / (u - v)));
                        }
                    }
                    p = cut;
                }
                left -= size(&p);
            }
        }
        if all == 0.0 || left > 1e-5 * all {
            return Ok(false);
        }
        // the drawing of an arc is a little beside it, and a slit may be narrower than that: walls inward end in the plane,
        // and what they leave of it is known exactly
        let there = |b: BodyH| -> KResult<f64> {
            let all = self.faces(b)?.into_iter().map(|f| self.face_info(f)).collect::<KResult<Vec<_>>>()?;
            Ok(all.iter().filter(|j| j.kind == SurfaceKind::Plane && j.normal.dot(i.normal) > 1.0 - 1e-9 && (j.point - i.point).dot(i.normal).abs() < 1e-6).map(|j| j.area).sum())
        };
        Ok(thick < 0.0 || there(body)? - there(shell)? < 1e-6)
    }

    /// The faces, those together that lie in one plane and touch.
    fn openings(&self, body: BodyH, faces: &[FaceH]) -> KResult<Vec<Vec<FaceH>>> {
        let beside = self.edge_face_map(body)?;
        let mut left = faces.to_vec();
        let mut out = vec![];
        while let Some(first) = left.pop() {
            let i = self.face_info(first)?;
            let (mut run, mut at) = (vec![first], 0);
            while at < run.len() {
                let here = run[at];
                for g in beside.iter().filter(|(_, f)| f.contains(&here)).flat_map(|(_, f)| f) {
                    let Some(n) = left.iter().position(|f| f == g) else { continue };
                    let j = self.face_info(*g)?;
                    if i.kind == SurfaceKind::Plane && j.kind == i.kind && j.normal.dot(i.normal) > 1.0 - 1e-9 && (j.point - i.point).dot(i.normal).abs() < 1e-6 {
                        run.push(left.swap_remove(n));
                    }
                }
                at += 1;
            }
            out.push(run);
        }
        Ok(out)
    }

    /// Whether walls of this thickness meet exactly somewhere, back to back: what is between two faces is as thick as the
    /// walls that grow from them.
    fn walls_meet(&self, body: BodyH, open: &[FaceH], thick: f64) -> KResult<bool> {
        const NEAR: f64 = 1e-6;
        let all: Vec<(f64, FaceInfo)> = self.faces(body)?.into_iter().map(|f| Ok((if open.contains(&f) { 0.0 } else { thick }, self.face_info(f)?))).collect::<KResult<_>>()?;
        // (outward, its radius; into the hole, that less than nothing)
        let round = |i: &FaceInfo| i.axis.map(|(c, a, r)| {
            let q = i.point - c;
            let q = if i.kind == SurfaceKind::Sphere { q } else { q - a * q.dot(a) };
            (c, a, if q.dot(i.normal) < 0.0 { -r } else { r })
        });
        for (n, (t, i)) in all.iter().enumerate() {
            for (u, j) in &all[..n] {
                let walls = t + u;
                if walls == 0.0 || i.kind != j.kind {
                    continue;
                }
                let between = match i.kind {
                    SurfaceKind::Plane if i.normal.dot(j.normal) < -1.0 + 1e-12 => (i.point - j.point).dot(i.normal),
                    SurfaceKind::Cylinder | SurfaceKind::Sphere => match (round(i), round(j)) {
                        (Some((c, a, r)), Some((d, b, q))) if r * q < 0.0 => {
                            let off = if i.kind == SurfaceKind::Sphere { (c - d).length() } else { (c - d).cross(a).length().max(a.cross(b).length()) };
                            if off > NEAR { continue }
                            r + q
                        }
                        _ => continue,
                    },
                    _ => continue,
                };
                if (between - walls).abs() < NEAR {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// A moved body as it is, or refused where the outline of a flat face runs back over itself: a short curved edge that
    /// the move used up comes out the other way round, and nothing else says so. The face is not drawn as large then as
    /// its outline says. (Where such an edge goes with its whole strip the outline is sound.)
    fn unfolded(&mut self, out: OpOut) -> KResult<OpOut> {
        const NEAR: f64 = 1e-3;
        for f in self.faces(out.body)? {
            let edges = self.face_edges(f)?.into_iter().filter_map(|e| self.edge_info(e).ok()).collect::<Vec<_>>();
            if edges.iter().all(|e| matches!(e.kind, CurveKind::Line | CurveKind::Circle)) {
                continue;
            }
            let i = self.face_info(f)?;
            if i.kind != SurfaceKind::Plane || i.about {
                continue;
            }
            let m = ogeom::mesh::triangulate(&self.model, self.shape(f)?, Deflection { chord: NEAR, angular: 0.05, ..Deflection::default() }, T).map_err(err)?;
            let drawn: f64 = m.triangles.iter().map(|t| { let [a, b, c] = t.map(|n| g(m.positions[n as usize])); (b - a).cross(c - a).length() / 2.0 }).sum();
            // what the chords leave out
            if (i.area - drawn).abs() > 2.0 * NEAR * edges.iter().map(|e| e.length).sum::<f64>() {
                return Err(KernelError::Failed("the outline of a face runs through each other".into()));
            }
        }
        Ok(out)
    }

    /// A tool that only touches a face leaves its outline on it, and one face is two that go on into each other: pieces of
    /// one face with an edge between them. Those are one face again.
    fn unmarked(&mut self, out: OpOut) -> KResult<OpOut> {
        let mut pieces: HashMap<FaceH, Vec<FaceH>> = HashMap::new();
        for (f, from) in &out.lineage.faces {
            for p in from {
                if let Parent::Face(p) = p {
                    pieces.entry(*p).or_default().push(*f);
                }
            }
        }
        // (where two bodies go on into each other in one plane each has a piece of its own, and keeps it)
        let all = pieces.clone();
        pieces.retain(|_, f| f.len() > 1 && all.values().all(|g| !g.iter().any(|x| f.contains(x)) || g.iter().all(|x| f.contains(x))));
        if pieces.is_empty() {
            return Ok(out);
        }
        // each face with its own pieces: one that was in pieces before stays so
        let mut marked: BTreeMap<Vec<FaceH>, BTreeSet<FaceH>> = BTreeMap::new();
        for (_, beside) in self.edge_face_map(out.body)? {
            if let [a, b] = beside[..] && let Some(f) = pieces.values().find(|f| f.contains(&a) && f.contains(&b)) {
                marked.entry(f.clone()).or_default().extend([a, b]);
            }
        }
        if marked.is_empty() {
            return Ok(out);
        }
        let (s, fs, _) = self.body_faces_edges(out.body)?;
        let marked = marked.into_values().map(|f| self.shapes(&f.into_iter().collect::<Vec<_>>())).collect::<KResult<Vec<_>>>()?;
        // (what cannot be put together stays as it is: it is no worse than it was)
        let Ok((mut one, _)) = ogeom_algo::unify_same_domain_within(&mut self.model, &s, &marked, T) else { return Ok(out) };
        if self.faces_of(&one.shape)?.len() >= fs.len() {
            return Ok(out);
        }
        // nor does it leave its corners on the edges of the face
        if let Ok(Some(whole)) = seams::edges_in_one(&mut self.model, &one.shape) {
            one = Built::new(whole.shape, one.history.then(&whole.history));
        }
        let mut next = self.finish(one, &fs, &[])?;
        let was = self.mass(out.body)?.volume;
        if (self.mass(next.body)?.volume - was).abs() > 1e-9 * was.abs() || (!self.check(next.body)?.is_empty() && self.check(out.body)?.is_empty()) {
            return Ok(out);
        }
        // from what those came from
        for (_, from) in &mut next.lineage.faces {
            let mut each = std::mem::take(from).into_iter().filter_map(|p| match p {
                Parent::Face(h) => out.lineage.faces.iter().find(|(g, _)| *g == h).map(|(_, q)| q.clone()),
                _ => None,
            });
            // the pieces have the face in common that they were; what only touched there is not in it
            let mut all = each.next().unwrap_or_default();
            for more in each {
                all.retain(|q| more.contains(q));
            }
            *from = all;
        }
        next.warnings = out.warnings.clone();
        Ok(next)
    }

    /// Whether a body has a face of no width, or a flat one that is not drawn as large as it is.
    fn has_folded_faces(&mut self, body: BodyH) -> KResult<bool> {
        let m = self.tessellate(body, Quality::default())?;
        let mut drawn = vec![0.0; m.faces.len()];
        let at = |n: u32| DVec3::from(m.positions[n as usize].map(f64::from));
        for (t, f) in m.indices.chunks_exact(3).zip(&m.tri_face) {
            drawn[*f as usize] += (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0])).length() / 2.0;
        }
        for (f, d) in m.faces.iter().zip(drawn) {
            let i = self.face_info(*f)?;
            if i.area < 1e-5 || (i.kind == SurfaceKind::Plane && (i.area - d).abs() > 0.05 * i.area) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A solid with the pieces of each divided face joined.
    fn joined_faces(&mut self, s: &Shape) -> Option<Built> {
        let mut way = seams::walls_in_one(&mut self.model, s).ok().flatten();
        if let Ok(Some(next)) = seams::pieces_in_one(&mut self.model, way.as_ref().map_or(s, |w| &w.shape)) {
            way = Some(match way {
                Some(way) => Built::new(next.shape, way.history.then(&next.history)),
                None => next,
            });
        }
        let Ok((mut one, _)) = ogeom::heal::unify_same_domain(&mut self.model, way.as_ref().map_or(s, |w| &w.shape), T) else { return None };
        if let Some(way) = way {
            one = Built::new(one.shape, way.history.then(&one.history));
        }
        for join in [seams::in_one, seams::edges_in_one] {
            if let Ok(Some(next)) = join(&mut self.model, &one.shape) {
                one = Built::new(next.shape, one.history.then(&next.history));
            }
        }
        Some(one)
    }

    /// What moves the faces of a solid, and where that is refused, the same on the solid with the pieces of each flat or
    /// round face joined: a strip of a wall narrower than the move has no place of its own in the result.
    fn or_in_one_piece(&mut self, s: &Shape, picked: &[Shape], mut make: impl FnMut(&mut ogeom::topo::Model, &Shape, &[Shape]) -> ogeom::core::OgeomResult<Built>) -> KResult<Built> {
        let refused = match make(&mut self.model, s, picked) {
            Ok(built) => return Ok(built),
            Err(e) => err(e),
        };
        let Some(one) = self.joined_faces(s) else { return Err(refused) };
        let faces = |m: &ogeom::topo::Model, s: &Shape| ogeom::topo::explore_unique(m, s, ShapeType::Face).map_err(err);
        let (was, now) = (faces(&self.model, s)?, faces(&self.model, &one.shape)?);
        if now.len() >= was.len() {
            return Err(refused);
        }
        let mut open: Vec<Shape> = vec![];
        for f in &was {
            let [to] = one.history.trace(f) else { return Err(refused) };
            let mine = picked.iter().any(|p| p.is_same(f));
            // (a face with one piece picked and another not is two faces)
            if was.iter().any(|g| picked.iter().any(|p| p.is_same(g)) != mine && matches!(one.history.trace(g), [t] if t.is_same(to))) {
                return Err(refused);
            }
            if mine && !open.iter().any(|o| o.is_same(to)) {
                open.push(to.clone());
            }
        }
        match make(&mut self.model, &one.shape, &open) {
            Ok(built) => Ok(Built::new(built.shape, one.history.then(&built.history))),
            Err(_) => Err(refused),
        }
    }

    /// `shell`, and `shell_following`.
    fn shelled(&mut self, body: BodyH, open: &[FaceH], thickness: f64, following: bool) -> KResult<OpOut> {
        if thickness == 0.0 || !thickness.is_finite() {
            return Err(KernelError::Invalid(
                "shell thickness must be non-zero".into(),
            ));
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let removed: Vec<Shape> = open.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        let whole = if following { self.joined_faces(&s).map(|b| b.shape) } else { None };
        let (built, low) = match self.or_in_one_piece(&s, &removed, |m, s, removed| if following { ogeom_offset::make_thick_solid_following(m, s, removed, thickness, whole.as_ref(), T) } else { ogeom::offset::make_thick_solid(m, s, removed, thickness, T) }) {
            Ok(built) => (built, vec![]),
            Err(e) if following => return Err(e),
            Err(e) => {
                let (bumps, which): (Vec<Shape>, Vec<String>) = self.low_bumps(body, thickness)?.into_iter().unzip();
                let past = if bumps.is_empty() { None } else { ogeom_offset::make_thick_solid_past(&mut self.model, &s, &removed, thickness, &bumps, T).ok() };
                (past.ok_or(e)?, which)
            }
        };
        let out = self.finish(built, &fs, &es)?;
        let mut out = self.unfolded(out)?;
        for bump in low {
            out.warnings.push(format!("the hollow does not reach into a small bump, {bump}: the wall is thicker there"));
        }
        for f in self.openings(body, open)? {
            if self.covered(body, &f, out.body, thickness)? {
                return Err(KernelError::Failed("a wall covers an opening all over".into()));
            }
        }
        if self.walls_meet(body, open, thickness)? && self.has_folded_faces(out.body)? {
            return Err(KernelError::Failed("walls that meet exactly run through each other".into()));
        }
        Ok(out)
    }

    /// `looks` for a face that has no handle.
    fn looks_at(&self, face: &Shape, at: DVec3) -> Option<DVec3> {
        use ogeom::geom::Surface as _;
        let data = self.model.node(face)?.data().as_face()?;
        let placed = face.transform(self.model.datums()).ok()?;
        let surface = self.model.geometry().surface(data.surface)?;
        let (u, v) = ogeom::algo::project_on_surface(surface, placed.inverse().ok()?.apply(p(at)), 32, T).ok()?.parameters;
        let n = g(Point::ORIGIN + placed.apply_vector(surface.normal_at(u, v, T).ok()?.vector()));
        let turned = (face.orientation() == ogeom::topo::Orientation::Reversed) != !placed.preserves_handedness();
        Some(if turned { -n } else { n })
    }

    /// Nine points along an edge.
    fn points_along(&self, e: EdgeH) -> KResult<Vec<DVec3>> {
        use ogeom::geom::Curve3d as _;
        let s = self.shape(e)?;
        let Some((curve, range)) = self.model.node(s).and_then(|n| n.data().as_edge()).and_then(|d| match d.curve3d() {
            Some(ogeom::topo::EdgeRepr::Curve3d { curve, range, .. }) => Some((self.model.geometry().curve(*curve)?, *range)),
            _ => None,
        }) else { return Ok(vec![]) };
        let placed = s.transform(self.model.datums()).map_err(err)?;
        (0..9).map(|i| curve.point_at(range.0 + (range.1 - range.0) * (f64::from(i) + 0.5) / 9.0, T).map(|p| g(placed.apply(p))).map_err(err)).collect()
    }

    /// A step just as high as a rounded offset is wide has a wall of no height left beside the
    /// round, which is taken out.
    fn without_used_up(&mut self, out: OpOut) -> KResult<OpOut> {
        let mut gone = vec![];
        for (f, _) in &out.lineage.faces {
            let round: f64 = self.face_edges(*f)?.iter().filter_map(|e| self.edge_info(*e).ok()).map(|i| i.length).sum();
            if self.face_info(*f)?.area < 1e-6 * round {
                gone.push(*f);
            }
        }
        if gone.is_empty() {
            return Ok(out);
        }
        match self.closed_over(&out, &gone, 0.0) {
            Err(_) if self.tessellate(out.body, Quality::default()).is_ok() => Ok(out),
            Err(_) => Err(KernelError::Failed("a face beside the edges is used up exactly".into())),
            closed => closed,
        }
    }

    /// A solid without some faces of no width, sewn together where they were, over a gap of so much.
    fn closed_over(&mut self, out: &OpOut, gone: &[FaceH], gap: f64) -> KResult<OpOut> {
        let kept: Vec<(Shape, u32)> = out.lineage.faces.iter().filter(|(f, _)| !gone.contains(f)).map(|(f, _)| Ok((self.shape(*f)?.clone(), *f))).collect::<KResult<_>>()?;
        let faces: Vec<Shape> = kept.iter().map(|k| k.0.clone()).collect();
        let sewn = ogeom::algo::sew_within(&mut self.model, &faces, gap, T).map_err(err)?;
        if sewn.shells.len() != 1 || !sewn.free_edges.is_empty() {
            return Err(KernelError::Failed("the rounds on both sides did not close".into()));
        }
        let solid = ogeom::algo::make_solid(&mut self.model, &sewn.shells).map_err(err)?;
        let (one, _) = ogeom::heal::unify_same_domain(&mut self.model, &solid.shape, T).map_err(err)?;
        let history = sewn.history.then(&solid.history).then(&one.history);
        let mut next = self.finish(Built::new(one.shape, history), &kept, &[])?;
        // from what those came from
        for (_, from) in &mut next.lineage.faces {
            let all = std::mem::take(from);
            for p in all {
                let Parent::Face(f) = p else { continue };
                for q in out.lineage.faces.iter().filter(|(g, _)| *g == f).flat_map(|(_, q)| q) {
                    if !from.contains(q) {
                        from.push(q.clone());
                    }
                }
            }
        }
        next.warnings = out.warnings.clone();
        Ok(next)
    }

    fn shapes(&self, of: &[u32]) -> KResult<Vec<Shape>> {
        of.iter().map(|h| self.shape(*h).cloned()).collect()
    }

    /// The edges with the face of each that is on one side of the whole run: on edges that share a
    /// face it is the same one, or none of them has it.
    fn same_side(&self, body: BodyH, edges: &[EdgeH], flip: bool) -> KResult<Vec<(EdgeH, FaceH)>> {
        let mut all: Vec<(EdgeH, [FaceH; 2])> = Vec::new();
        for e in edges {
            let [a, b] = self.edge_faces(body, *e)?[..] else { return Err(KernelError::Invalid("two distances need an edge between two faces".into())) };
            all.push((*e, [a, b]));
        }
        let mut side: HashMap<FaceH, bool> = HashMap::new();
        let mut out: Vec<Option<bool>> = vec![None; all.len()];
        // from edge to edge over the faces they share; a new run starts with its first face
        while let Some(first) = out.iter().position(Option::is_none) {
            let mut next = Some((first, false));
            while let Some((i, second)) = next {
                out[i] = Some(second);
                let [a, b] = all[i].1;
                side.entry(a).or_insert(!second);
                side.entry(b).or_insert(second);
                next = (0..all.len()).filter(|i| out[*i].is_none()).find_map(|i| {
                    let [a, b] = all[i].1;
                    side.get(&a).map(|s| !s).or(side.get(&b).copied()).map(|second| (i, second))
                });
            }
        }
        Ok(all.iter().zip(out).map(|((e, f), second)| (*e, f[usize::from(second.unwrap_or(false) != flip)])).collect())
    }

    /// An edge as it lies on one of its faces.
    fn seat(&mut self, edge: EdgeH, face: FaceH) -> KResult<Seat> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let (e0, f0) = (self.shape(edge)?.clone(), self.shape(face)?.clone());
        let baked = ogeom::algo::baked_where_placed(&mut self.model, &f0, T).map_err(err)?;
        let now = |s: &Shape| baked.history.modified(s).first().cloned().unwrap_or_else(|| s.clone());
        let (edge, face) = (now(&e0), if baked.history.modified(&f0).is_empty() { baked.shape.clone() } else { now(&f0) });
        let uses: Vec<Shape> = ogeom::topo::explore(&self.model, &face, ogeom::topo::Filter::OfType(ShapeType::Edge)).map_err(err)?.into_iter().filter(|e| e.is_same(&edge)).collect();
        let [seen] = &uses[..] else {
            return Err(bad(if uses.is_empty() { "the edge is not on its face" } else { "that is the line where a round face closes on itself, not an edge" }));
        };
        use ogeom::topo::Orientation::{Forward, Reversed};
        let ahead = if seen.orientation() == Reversed { -1.0 } else { 1.0 };
        let side = if face.orientation() == Reversed { -1.0 } else { 1.0 };
        let data = self.model.node(&face).and_then(|n| n.data().as_face().cloned()).ok_or_else(|| bad("not a face"))?;
        let surface = self.model.geometry().surface(data.surface).cloned().ok_or_else(|| bad("the face has no surface"))?;
        let (curve, range) = ogeom::algo::placed_edge_curve(&self.model, &edge.oriented(Forward), T).map_err(err)?.ok_or_else(|| bad("the edge has no curve"))?;
        Ok(Seat { edge: edge.oriented(Forward), surface, curve, range, ahead, side })
    }

    /// How the faces round a flat face go on past its edges.
    fn outward(&mut self, body: BodyH, face: FaceH) -> KResult<Outward> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let up = self.face_info(face)?.normal.normalize();
        let mut ways = Vec::new();
        for edge in self.face_edges(face)? {
            let beside = self.edge_faces(body, edge)?.into_iter().find(|f| *f != face).ok_or_else(|| bad("an edge of the face has no other face beside it to go on from"))?;
            ways.push(Way { seat: self.seat(edge, beside)?, up, ends: [0.0; 2] });
        }
        // where two of them meet both go on along the line their planes share there
        let ends: Vec<[(DVec3, DVec3, DVec3); 2]> = ways.iter().map(|w| Ok([w.seat.at(0.0)?, w.seat.at(1.0)?])).collect::<KResult<_>>()?;
        for i in 0..ways.len() {
            for a in 0..2 {
                let (q, t, n) = ends[i][a];
                if (ends[i][0].0 - ends[i][1].0).length() < 1e-6 {
                    continue;
                }
                let mate = (0..ways.len()).filter(|j| *j != i).flat_map(|j| [ends[j][0], ends[j][1]]).find(|e| (e.0 - q).length() < 1e-5);
                let Some((_, _, other)) = mate else { continue };
                let line = n.cross(other);
                if line.length() < 1e-6 {
                    continue;
                }
                let rise = line.normalize().dot(up);
                if rise.abs() < 0.02 {
                    return Err(bad("two faces beside this one meet along a line in its plane, so a loft cannot go on from both"));
                }
                ways[i].ends[a] = (line.normalize() / rise - ways[i].square_to(t, n)?).dot(t);
            }
        }
        Ok(Outward { ways, square: up })
    }

    /// An edge as a ruled strip reads it: the curve, and along it the way off and the way the
    /// strip is to face.
    fn strip(&mut self, side: &FillSide, face: Option<FaceH>, way: RuledAlong, angle: f64) -> KResult<Strip> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let seat = self.seat(side.edge, face.ok_or_else(|| bad("an edge on no face"))?)?;
        let (range, ahead) = (seat.range, seat.ahead);
        let mut s = Strip { edge: seat.edge.clone(), curve: seat.curve.clone(), range, at: vec![], off: vec![], facing: vec![], run: vec![] };
        for i in 0..=STEPS {
            let (q, t, n) = seat.at(i as f64 / STEPS as f64)?;
            // the face lies on the left of its edges, so out of it is to the right
            let out = t.cross(n).normalize_or_zero();
            let (sin, cos) = angle.sin_cos();
            let off = match way {
                RuledAlong::Tangent => out * cos + n * sin,
                RuledAlong::Normal => n * cos + out * sin,
                RuledAlong::Along(v) => glam::DQuat::from_axis_angle(t, angle) * v.normalize(),
            };
            let facing = off.cross(t);
            if facing.length() < 1e-6 {
                return Err(bad("the direction runs along an edge, so no strip can stand on it"));
            }
            s.at.push(q);
            s.off.push(off);
            s.facing.push(facing.normalize());
            s.run.push(t * ahead);
        }
        Ok(s)
    }

    /// The face on the same surface as `f` that reaches as far as its outer edge does, and
    /// `grow` further, every way: a rectangle on a plane, a full band or a window of one on a
    /// cylinder or cone, and the whole patch of a free-form surface.
    fn whole_face(&mut self, f: &Shape, on: ogeom::topo::SurfaceId, holes: &[Shape], grow: f64) -> KResult<Shape> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let surface = self.model.geometry().surface(on).cloned().ok_or_else(|| bad("the face has no surface"))?;
        let (fr, radius, lean) = match &surface {
            SurfaceGeometry::Plane(s) => (s.plane().frame(), 0.0, 0.0),
            SurfaceGeometry::Cylinder(s) => (s.cylinder().frame(), s.cylinder().radius(), 0.0),
            SurfaceGeometry::Cone(s) => (s.cone().frame(), s.cone().reference_radius(), s.cone().half_angle()),
            SurfaceGeometry::BSpline(s) => {
                if grow > 0.0 {
                    return Err(KernelError::Unsupported("growing a free-form face while untrimming it; untrim it, then Extend its edges".into()));
                }
                use ogeom::geom::Surface as _;
                let ((u0, u1), (v0, v1)) = s.domain();
                let at = |u: f64, v: f64| s.point_at(u, v, T).map_err(err);
                let corners = [at(u0, v0)?, at(u1, v0)?, at(u1, v1)?, at(u0, v1)?];
                if (0..4).any(|i| corners[i].distance(corners[(i + 1) % 4]) < 1e-6) {
                    return Err(KernelError::Unsupported("untrimming the outside of a free-form surface that closes on itself or runs to a point".into()));
                }
                let vs = corners.map(|q| ogeom::algo::make_vertex(&mut self.model, q).shape);
                let mut edges = Vec::new();
                // each side with its straight line in the surface's own parameters
                for (along_u, fixed, (a, b), from, to, turned) in [(true, v0, (u0, u1), 0, 1, false), (false, u1, (v0, v1), 1, 2, false), (true, v1, (u0, u1), 3, 2, true), (false, u0, (v0, v1), 0, 3, true)] {
                    let c = if along_u { s.iso_v_curve(fixed, T) } else { s.iso_u_curve(fixed, T) }.map_err(err)?;
                    let e = ogeom::algo::make_edge_between(&mut self.model, Curve::BSpline(c), (a, b), &vs[from], &vs[to], T).map_err(err)?.shape;
                    let q = |t: f64| if along_u { ogeom::math::Point2::new(t, fixed) } else { ogeom::math::Point2::new(fixed, t) };
                    let line = ogeom::geom::Line2d::segment(q(0.0), q(1.0), T).map_err(err)?;
                    ogeom::algo::attach_pcurve(&mut self.model, &e, ogeom::geom::PlanarCurve::Line(line), on, ogeom::topo::Location::identity(), (a, b)).map_err(err)?;
                    edges.push(if turned { e.reversed() } else { e });
                }
                let mut ws = vec![ogeom::algo::make_wire(&mut self.model, &edges, T).map_err(err)?.shape];
                ws.extend(holes.iter().cloned());
                return Ok(ogeom::algo::make_face_on(&mut self.model, on, &ws, T).map_err(err)?.shape);
            }
            _ => return Err(KernelError::Unsupported("untrimming the outside of a ball, a ring or such a surface (its holes can be filled)".into())),
        };
        let at = Frame3 { origin: g(fr.origin()), x: gv(fr.x().vector()), y: gv(fr.y().vector()) };
        // where it reaches, read square to the surface's own axes
        let back = DMat4::from_cols(at.x.extend(0.0), at.y.extend(0.0), at.z().extend(0.0), at.origin.extend(1.0)).inverse();
        let c = |i: usize| Vector::new(back.col(i).x, back.col(i).y, back.col(i).z);
        let tr = ogeom::math::Transform::from_parts(ogeom::math::Matrix3::from_columns(c(0), c(1), c(2)), 1.0, c(3), 1e-9).map_err(err)?;
        let moved = ogeom::algo::transformed(&mut self.model, f, tr).map_err(err)?.shape;
        let moved = ogeom::algo::baked_where_placed(&mut self.model, &moved, T).map_err(err)?.shape;
        let (lo, hi) = {
            let bb = ogeom::algo::tight_bounds(&self.model, &moved, T).map_err(err)?;
            bb.corners().iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), q| (a.min(g(*q)), b.max(g(*q))))
        };
        if let SurfaceGeometry::Plane(s) = &surface {
            let (a, b) = (DVec2::new(lo.x - grow, lo.y - grow), DVec2::new(hi.x + grow, hi.y + grow));
            let corners = [a, DVec2::new(b.x, a.y), b, DVec2::new(a.x, b.y)];
            let segs: Vec<PSeg> = (0..4).map(|i| PSeg::Line { a: corners[i], b: corners[(i + 1) % 4], tag: i as u32 }).collect();
            let (edges, _) = self.loop_edges(&at, &segs)?;
            let mut ws = vec![ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?.shape];
            ws.extend(holes.iter().cloned());
            let made = ogeom::algo::faces_from_planar_wires(&mut self.model, s.plane(), &ws, T).map_err(err)?;
            return match &made.faces[..] {
                [face] => Ok(face.clone()),
                _ => Err(bad("the rectangle round the face meets its holes")),
            };
        }
        if !holes.is_empty() {
            return Err(KernelError::Unsupported("untrimming only the outside of a round face with holes in it; fill its holes as well".into()));
        }
        // the part of the turn it takes up: all but the widest gap between its points
        let mesh = ogeom::mesh::triangulate_with_faces(&self.model, &moved, Deflection { chord: 1e-3 * radius.max(1e-3), angular: 0.05, ..Deflection::default() }, None, T).map_err(err)?;
        let mut turns: Vec<f64> = mesh.mesh.positions.iter().map(|q| q.y.atan2(q.x)).collect();
        turns.sort_by(f64::total_cmp);
        let full = std::f64::consts::TAU;
        let (gap, from) = (0..turns.len())
            .map(|i| if i + 1 < turns.len() { (turns[i + 1] - turns[i], turns[i + 1]) } else { (turns[0] + full - turns[i], turns[0]) })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .ok_or_else(|| bad("the face is empty"))?;
        let whole = gap < 0.2;
        if !whole && lean != 0.0 && grow > 0.0 {
            return Err(KernelError::Unsupported("growing part of a cone while untrimming it; untrim it, then Extend its edges".into()));
        }
        let (mut from, mut turn) = if whole { (0.0, full) } else { (from, full - gap) };
        if !whole && grow > 0.0 {
            from -= grow / radius;
            turn = (turn + 2.0 * grow / radius).min(full);
        }
        let (z0, z1) = (lo.z - grow * lean.cos(), hi.z + grow * lean.cos());
        let r = |z: f64| radius + z * lean.tan();
        if r(z0).min(r(z1)) < 1e-9 {
            return Err(bad("the cone ends before that: it cannot grow past its tip"));
        }
        let along = at.x * from.cos() + at.y * from.sin();
        let side = Frame3 { origin: at.origin, x: along, y: at.z() };
        let (edges, _) = self.loop_edges(&side, &[PSeg::Line { a: DVec2::new(r(z0), z0), b: DVec2::new(r(z1), z1), tag: 0 }])?;
        let axis = Axis::new(p(at.origin), dir(at.z())?);
        let made = ogeom::algo::make_revolution(&mut self.model, &edges[0], axis, turn, T).map_err(err)?.shape;
        let new = self.faces_of(&made)?.into_iter().next().ok_or_else(|| bad("the face could not be made whole"))?;
        // out or in, as the old one faces
        let out = |me: &Self, q: &Shape| -> KResult<bool> {
            let i = face_info_of(&me.model, Some(&me.measured), q)?;
            let d = i.point - at.origin;
            Ok(i.normal.dot(d - at.z() * d.dot(at.z())) > 0.0)
        };
        let forward = f.oriented(ogeom::topo::Orientation::Forward);
        let new = new.oriented(ogeom::topo::Orientation::Forward);
        Ok(if out(self, &new)? == out(self, &forward)? { new } else { new.reversed() })
    }

    /// True when the shape holds a solid anywhere inside (a compound of solids).
    fn has_solid(&self, s: &Shape) -> bool {
        explore_unique(&self.model, s, ShapeType::Solid).map(|v| !v.is_empty()).unwrap_or(false)
    }

    fn body_faces_edges(
        &mut self,
        body: u32,
    ) -> KResult<(Shape, Vec<(Shape, u32)>, Vec<(Shape, u32)>)> {
        let s = self.shape(body)?.clone();
        let fs: Vec<Shape> = self.faces_of(&s)?;
        let es: Vec<Shape> = self.edges_of(&s)?;
        let fs = fs
            .into_iter()
            .map(|f| {
                let h = self.intern(&f);
                (f, h)
            })
            .collect();
        let es = es
            .into_iter()
            .map(|e| {
                let h = self.intern(&e);
                (e, h)
            })
            .collect();
        Ok((s, fs, es))
    }

    /// Edges of one profile loop, in the frame, with each edge's segment tag.
    fn loop_edges(
        &mut self,
        fr: &Frame3,
        segs: &[PSeg],
    ) -> KResult<(Vec<Shape>, Vec<(Shape, u32)>)> {
        let mut edges = Vec::new();
        let mut tagged = Vec::new();
        for s in segs {
            let e = match s {
                PSeg::Line { a, b, .. } => {
                    let (pa, pb) = (fr.to_world(*a), fr.to_world(*b));
                    let len = (pb - pa).length();
                    if len < 1e-9 {
                        return Err(KernelError::Invalid(
                            "a profile line has zero length".into(),
                        ));
                    }
                    let axis = Axis::new(p(pa), dir(pb - pa)?);
                    ogeom::algo::make_edge(
                        &mut self.model,
                        Curve::Line(ogeom::geom::LineCurve::new(axis)),
                        (0.0, len),
                        T,
                    )
                    .map_err(err)?
                    .shape
                }
                PSeg::Arc { c, r, a0, a1, .. } => {
                    let (lo, hi) = if a1 > a0 { (*a0, *a1) } else { (*a1, *a0) };
                    // its circle starts where the arc does: on one that crosses the circle's
                    // start, the kernel misreads which way the face swept from it looks
                    let (sin, cos) = lo.sin_cos();
                    let cf = Frame3 {
                        origin: fr.to_world(*c),
                        x: fr.x * cos + fr.y * sin,
                        y: fr.y * cos - fr.x * sin,
                    };
                    let circle = ogeom::math::Circle::new(frame(&cf)?, *r, T)
                        .map_err(|e| KernelError::Invalid(e.to_string()))?;
                    ogeom::algo::make_edge(
                        &mut self.model,
                        Curve::Circle(ogeom::geom::CircleCurve::new(circle)),
                        (0.0, hi - lo),
                        T,
                    )
                    .map_err(err)?
                    .shape
                }
                PSeg::Circle { c, r, .. } => {
                    let cf = Frame3 {
                        origin: fr.to_world(*c),
                        x: fr.x,
                        y: fr.y,
                    };
                    let circle = ogeom::math::Circle::new(frame(&cf)?, *r, T)
                        .map_err(|e| KernelError::Invalid(e.to_string()))?;
                    ogeom::algo::make_edge(
                        &mut self.model,
                        Curve::Circle(ogeom::geom::CircleCurve::new(circle)),
                        (0.0, std::f64::consts::TAU),
                        T,
                    )
                    .map_err(err)?
                    .shape
                }
                PSeg::Spline { degree, knots, ctrl, weights, .. } => {
                    let kv = ogeom::math::KnotVector::new(knots.clone(), *degree)
                        .map_err(|e| KernelError::Invalid(e.to_string()))?;
                    let pts = ctrl
                        .iter()
                        .zip(weights)
                        .map(|(c, w)| ogeom::math::Weighted::new(p(fr.to_world(*c)), *w, T))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| KernelError::Invalid(e.to_string()))?;
                    let curve = ogeom::geom::BSplineCurve::rational(kv, pts)
                        .map_err(|e| KernelError::Invalid(e.to_string()))?;
                    let range = (knots[*degree], knots[knots.len() - 1 - *degree]);
                    ogeom::algo::make_edge(&mut self.model, Curve::BSpline(curve), range, T)
                        .map_err(err)?
                        .shape
                }
            };
            tagged.push((e.clone(), s.tag()));
            edges.push(e);
        }
        Ok((edges, tagged))
    }

    /// Planar faces for the regions; also returns every profile edge with its tag.
    fn region_faces(
        &mut self,
        fr: &Frame3,
        regions: &[PRegion],
    ) -> KResult<(Vec<Shape>, Vec<(Shape, u32)>)> {
        if regions.is_empty() {
            return Err(KernelError::Invalid("no profile selected".into()));
        }
        let plane = ogeom::math::Plane::new(frame(fr)?);
        let mut faces = Vec::new();
        let mut tags = Vec::new();
        for r in regions {
            let mut wires = Vec::new();
            for lp in std::iter::once(&r.outer).chain(r.holes.iter()) {
                let (edges, t) = self.loop_edges(fr, lp)?;
                let wb =
                    ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?;
                for (e, tag) in t {
                    let mut images = wb.history.modified(&e).to_vec();
                    images.extend(wb.history.generated(&e).iter().cloned());
                    tags.push((e, tag));
                    for im in images {
                        tags.push((im, tag));
                    }
                }
                wires.push(wb.shape);
            }
            let pf = ogeom::algo::faces_from_planar_wires(&mut self.model, plane, &wires, T)
                .map_err(err)?;
            if pf.faces.len() != 1 {
                return Err(KernelError::Failed(format!(
                    "a profile region produced {} faces, expected 1",
                    pf.faces.len()
                )));
            }
            faces.push(pf.faces[0].clone());
        }
        Ok((faces, tags))
    }

    /// Fuses several solids into one (used for multi-region extrudes).
    /// Curves joined end to end as one path.
    fn path_wire(&mut self, fr: &Frame3, segs: &[PSeg]) -> KResult<Shape> {
        let mut fr = fr.normalized();
        let mut segs = segs.to_vec();
        // an edge runs the way its circle does: an arc run clockwise is counter-clockwise as seen
        // from behind. In a wire the others tell which way it goes
        if let [PSeg::Arc { c, a0, a1, .. }] = &mut segs[..]
            && *a1 < *a0
        {
            fr.y = -fr.y;
            (c.y, *a0, *a1) = (-c.y, -*a0, -*a1);
        }
        let (edges, _) = self.loop_edges(&fr, &segs)?;
        match &edges[..] {
            [one] => Ok(one.clone()),
            all => Ok(ogeom::algo::make_wire_welded(&mut self.model, all, 1e-6, T).map_err(err)?.shape),
        }
    }

    fn fuse_all(&mut self, solids: Vec<Shape>) -> KResult<Shape> {
        // only those that may touch are fused; it takes longer the more there is already
        let mut boxes: Vec<(DVec3, DVec3)> = Vec::with_capacity(solids.len());
        for s in &solids {
            let b = ogeom::algo::shape_bounds(&self.model, s, T).map_err(err)?;
            let (lo, hi) = b.corners().iter().map(|c| g(*c)).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), c| (lo.min(c), hi.max(c)));
            boxes.push((lo - DVec3::splat(1e-3), hi + DVec3::splat(1e-3)));
        }
        let mut done = vec![false; solids.len()];
        let mut lumps = vec![];
        for first in 0..solids.len() {
            if done[first] {
                continue;
            }
            // all it can be reached from, over others
            done[first] = true;
            let (mut all, mut k) = (vec![first], 0);
            while let Some(&i) = all.get(k) {
                k += 1;
                for j in 0..solids.len() {
                    if !done[j] && boxes[i].0.cmple(boxes[j].1).all() && boxes[j].0.cmple(boxes[i].1).all() {
                        done[j] = true;
                        all.push(j);
                    }
                }
            }
            all.sort_unstable();
            let mut acc = solids[first].clone();
            for i in &all[1..] {
                acc = ogeom::boolean::fuse(&mut self.model, &acc, &solids[*i], T).map_err(err)?.shape;
            }
            // (some may only have been near each other: no compound within the compound)
            if all.len() > 1 {
                lumps.extend(explore_unique(&self.model, &acc, ShapeType::Solid).map_err(err)?);
            } else {
                lumps.push(acc);
            }
        }
        match &lumps[..] {
            [] => Err(KernelError::Invalid("nothing to fuse".into())),
            [one] => Ok(one.clone()),
            many => Ok(ogeom::algo::make_compound(&mut self.model, many).map_err(err)?.shape),
        }
    }

    fn classify_sweep(
        &mut self,
        out: &Shape,
        hists: &[History],
        tags: &[(Shape, u32)],
        start: (DVec3, DVec3),
        end: Option<(DVec3, DVec3)>,
    ) -> KResult<Lineage> {
        let mut lin = Lineage::default();
        // what came of each part of the profile, in the order of the parts
        let mut came: HashMap<SameKey, Vec<(usize, u32)>> = HashMap::new();
        for (i, (e, tag)) in tags.iter().enumerate() {
            for m in hists.iter().flat_map(|h| h.generated(e).iter().chain(h.modified(e).iter())) {
                let of = came.entry(SameKey(m.clone())).or_default();
                if of.last().is_none_or(|l| l.0 != i) {
                    of.push((i, *tag));
                }
            }
        }
        for f in self.faces_of(out)? {
            let mut parents: Vec<Parent> = came.get(&SameKey(f.clone())).into_iter().flatten().map(|(_, tag)| Parent::ProfileSeg(*tag)).collect();
            if parents.is_empty()
                && let Ok((pt, _)) = ogeom::algo::face_normal(&self.model, &f, T)
            {
                let pt = g(pt);
                if ((pt - start.0).dot(start.1)).abs() < 1e-6 {
                    parents.push(Parent::Cap(false));
                } else if let Some((o, n)) = end
                    && ((pt - o).dot(n)).abs() < 1e-6
                {
                    parents.push(Parent::Cap(true));
                }
            }
            if parents.is_empty()
                && let Some(t) = self.nearest_seg_tag(&f, tags, start)
            {
                parents.push(Parent::ProfileSeg(t));
            }
            let h = self.intern(&f);
            lin.faces.push((h, parents));
        }
        Ok(lin)
    }

    /// Fallback for sweep side faces the history does not name: the profile edge that the
    /// face's sample point, projected onto the base plane, lies on. A polyline tells which of
    /// several it is, and the curve itself whether it is on it.
    fn nearest_seg_tag(
        &self,
        f: &Shape,
        tags: &[(Shape, u32)],
        base: (DVec3, DVec3),
    ) -> Option<u32> {
        let (pt, _) = ogeom::algo::face_normal(&self.model, f, T).ok()?;
        let q = g(pt);
        let q = q - base.1 * (q - base.0).dot(base.1);
        let mut best: Option<(f64, &Shape, u32)> = None;
        for (e, tag) in tags {
            // some of them are points or areas, not edges
            let Ok(pts) = ogeom::mesh::polyline_of_edge(
                &self.model,
                e,
                Deflection {
                    chord: 0.01,
                    angular: 0.05,
                    min_segments: 8,
                    ..Deflection::default()
                },
                T,
            ) else {
                continue;
            };
            for w in pts.windows(2) {
                let (a, b) = (g(w[0]), g(w[1]));
                let ab = b - a;
                let t = if ab.length_squared() > 0.0 {
                    ((q - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let d = (a + ab * t - q).length();
                if best.is_none_or(|(bd, ..)| d < bd) {
                    best = Some((d, e, *tag));
                }
            }
        }
        let (d, e, tag) = best?;
        // a point on a round edge is as far from its polyline as the chord allows
        let on = d < 1e-4
            || d < 0.011
                && ogeom::algo::placed_edge_curve(&self.model, &e.oriented(ogeom::topo::Orientation::Forward), T).ok().flatten()
                    .and_then(|(c, _)| ogeom::algo::project_on_curve(&c, p(q), 64, T).ok())
                    .is_some_and(|n| n.distance < 1e-4);
        on.then_some(tag)
    }
}

/// The same curve as a cubic without weights, to a billionth or so of its size: a rail's weights
/// would push a loft's skin about away from the rail.
fn unweighted(s: &PSeg) -> PSeg {
    // places and speeds at even steps, as a cubic from each to the next
    let through = |at: &dyn Fn(usize) -> (DVec2, DVec2), n: usize, tag: u32| {
        let mut ctrl = vec![at(0).0];
        let mut knots = vec![0.0; 4];
        for k in 0..n {
            let ((p, u), (q, v)) = (at(k), at(k + 1));
            ctrl.extend([p + u / 3.0, q - v / 3.0]);
            if k + 1 < n {
                knots.extend([(k + 1) as f64 / n as f64; 2]);
            }
        }
        ctrl.push(at(n).0);
        knots.extend([1.0; 4]);
        PSeg::Spline { degree: 3, knots, weights: vec![1.0; ctrl.len()], ctrl, tag }
    };
    match s {
        PSeg::Arc { c, r, a0, a1, tag } => {
            // the handles that put the middle of each piece on the arc too
            let n = ((a1 - a0).abs() / 0.1).ceil().max(1.0) as usize;
            let step = (a1 - a0) / n as f64;
            let speed = 4.0 * (step / 4.0).tan();
            through(&|k| { let (sin, cos) = (a0 + step * k as f64).sin_cos(); (*c + DVec2::new(cos, sin) * *r, DVec2::new(-sin, cos) * *r * speed) }, n, *tag)
        }
        PSeg::Spline { degree, knots, ctrl, weights, tag } if weights.iter().any(|w| (w - weights[0]).abs() > 1e-12 * weights[0].abs()) => {
            let (lo, hi) = (knots[*degree], knots[knots.len() - 1 - degree]);
            let spans = knots.windows(2).filter(|w| w[1] > w[0]).count();
            let n = 32 * spans;
            // de Boor's points one level before the last give the place and the speed, coming from
            // the one side or the other
            let side = |k: usize, before: bool| {
                let t = if k == n { hi } else { lo + (hi - lo) * k as f64 / n as f64 };
                let span = (*degree..ctrl.len()).rev().find(|i| knots[*i] < knots[*i + 1] && if before { knots[*i] < t - 1e-9 * (hi - lo) } else { knots[*i] <= t + 1e-9 * (hi - lo) }).unwrap_or(*degree);
                let mut d: Vec<DVec3> = (span - degree..=span).map(|i| (ctrl[i] * weights[i]).extend(weights[i])).collect();
                for r in 1..=*degree {
                    if r == *degree {
                        break;
                    }
                    for j in (r..=*degree).rev() {
                        let i = span - degree + j;
                        let a = (t - knots[i]) / (knots[i + degree + 1 - r] - knots[i]);
                        d[j] = d[j - 1] * (1.0 - a) + d[j] * a;
                    }
                }
                let (a, b, w) = (d[degree - 1], d[*degree], knots[span + 1] - knots[span]);
                let h = a.lerp(b, (t - knots[span]) / w);
                let dh = (b - a) * (*degree as f64 / w);
                let p = h.truncate() / h.z;
                (p, (dh.truncate() - p * dh.z) / h.z * ((hi - lo) / n as f64))
            };
            // where its speed jumps it cannot be had this way
            let on = |v: f64| { let k = (v - lo) / (hi - lo) * n as f64; (k - k.round()).abs() < 1e-9 };
            let even = (1..n).all(|k| { let (a, b) = (side(k, true).1, side(k, false).1); (a - b).length() <= 1e-9 * a.length() });
            if even && knots[*degree..knots.len() - degree].iter().all(|v| on(*v)) { through(&|k| side(k, k == n), n, *tag) } else { s.clone() }
        }
        s => s.clone(),
    }
}

/// Whether patches hang together in one, and every edge is run along once each way.
fn in_one_way(of: &construct_geom::Patchwork) -> bool {
    let mut beside = vec![[usize::MAX; 2]; of.curves.len()];
    for (k, f) in of.faces.iter().enumerate() {
        for (e, along) in f.sides {
            let to = &mut beside[e][usize::from(along)];
            if *to != usize::MAX {
                return false;
            }
            *to = k;
        }
    }
    let (mut seen, mut next, mut n) = (vec![false; of.faces.len()], vec![0], 0);
    while let Some(k) = next.pop() {
        if std::mem::replace(&mut seen[k], true) {
            continue;
        }
        n += 1;
        for (e, _) in of.faces[k].sides {
            if beside[e].contains(&usize::MAX) {
                return false;
            }
            next.extend(beside[e].iter().filter(|o| !seen[**o]));
        }
    }
    n == of.faces.len()
}

impl KernelSession for OgeomSession {
    fn name(&self) -> &'static str {
        "ogeom 0.24.3"
    }

    fn primitive(&mut self, prim: &Primitive, at: &Frame3) -> KResult<OpOut> {
        let fr = frame(at)?;
        let built = match *prim {
            Primitive::Box { dx, dy, dz } => {
                ogeom::algo::make_box(&mut self.model, fr, (dx, dy, dz), T)
            }
            Primitive::Cylinder { r, h } => {
                ogeom::algo::make_cylinder(&mut self.model, fr, r, h, T)
            }
            Primitive::Sphere { r } => ogeom::algo::make_sphere(&mut self.model, fr, r, T),
            Primitive::Cone { r1, r2, h } => {
                ogeom::algo::make_cone(&mut self.model, fr, r1, r2, h, T)
            }
            Primitive::Torus { major, minor } => {
                ogeom::algo::make_torus(&mut self.model, fr, major, minor, T)
            }
        }
        .map_err(|e| KernelError::Invalid(e.to_string()))?;
        let body = self.intern_body(&built.shape)?;
        let z = at.normalized().z();
        let x = at.normalized().x;
        let y = z.cross(x);
        let mut lin = Lineage::default();
        for f in self.faces_of(&built.shape)? {
            let info = face_info_of(&self.model, Some(&self.measured), &f)?;
            let n = info.normal;
            let role: &'static str = match prim {
                Primitive::Box { .. } => {
                    let c = [
                        (n.dot(x), "+x", "-x"),
                        (n.dot(y), "+y", "-y"),
                        (n.dot(z), "+z", "-z"),
                    ];
                    let best = c
                        .iter()
                        .max_by(|a, b| a.0.abs().partial_cmp(&b.0.abs()).unwrap())
                        .unwrap();
                    if best.0 > 0.0 { best.1 } else { best.2 }
                }
                Primitive::Cylinder { .. } | Primitive::Cone { .. } => match info.kind {
                    SurfaceKind::Plane => {
                        if n.dot(z) > 0.0 {
                            "top"
                        } else {
                            "bottom"
                        }
                    }
                    _ => "side",
                },
                Primitive::Sphere { .. } | Primitive::Torus { .. } => "surface",
            };
            let h = self.intern(&f);
            lin.faces.push((h, vec![Parent::Role(role.to_string())]));
        }
        Ok(OpOut {
            body,
            lineage: lin,
            warnings: vec![],
        })
    }

    fn extrude(
        &mut self,
        plane: &Frame3,
        regions: &[PRegion],
        start: f64,
        end: f64,
    ) -> KResult<OpOut> {
        if !(start.is_finite() && end.is_finite()) || (end - start).abs() < 1e-9 {
            return Err(KernelError::Invalid(
                "extrude distance must be non-zero".into(),
            ));
        }
        let (lo, hi) = if end > start {
            (start, end)
        } else {
            (end, start)
        };
        let n = plane.normalized().z();
        let base = plane.normalized().translated(n * lo);
        let (faces, tags) = self.region_faces(&base, regions)?;
        let mut solids = Vec::new();
        let mut hists = Vec::new();
        for f in &faces {
            let b =
                ogeom::algo::make_prism(&mut self.model, f, v3(n * (hi - lo)), T).map_err(err)?;
            solids.push(b.shape);
            hists.push(b.history);
        }
        let fused = self.fuse_all(solids)?;
        let lineage = self.classify_sweep(
            &fused,
            &hists,
            &tags,
            (base.origin, n),
            Some((base.origin + n * (hi - lo), n)),
        )?;
        // ProfileSeg lineage through the fuse of several regions is lost; recover by geometry
        // is not needed for one region. Report it for multi-region extrudes.
        let mut warnings = Vec::new();
        if faces.len() > 1 && lineage.faces.iter().any(|(_, p)| p.is_empty()) {
            warnings.push("some faces of a multi-region extrude have no recorded origin".into());
        }
        let body = self.intern_body(&fused)?;
        Ok(OpOut {
            body,
            lineage,
            warnings,
        })
    }

    fn revolve(
        &mut self,
        plane: &Frame3,
        regions: &[PRegion],
        axis_origin: DVec3,
        axis_dir: DVec3,
        angle: f64,
    ) -> KResult<OpOut> {
        let (faces, tags) = self.region_faces(&plane.normalized(), regions)?;
        let axis = Axis::new(p(axis_origin), dir(axis_dir)?);
        let mut solids = Vec::new();
        let mut hists = Vec::new();
        for f in &faces {
            let b = ogeom::algo::make_revolution(&mut self.model, f, axis, angle.abs(), T)
                .map_err(|e| KernelError::Invalid(e.to_string()))?;
            solids.push(b.shape);
            hists.push(b.history);
        }
        let fused = self.fuse_all(solids)?;
        let n0 = plane.normalized().z();
        let rot = glam::DQuat::from_axis_angle(axis_dir.normalize(), angle.abs());
        let n1 = rot * n0;
        let o1 = axis_origin + rot * (plane.origin - axis_origin);
        let full = (angle.abs() - std::f64::consts::TAU).abs() < 1e-9;
        let lineage = self.classify_sweep(
            &fused,
            &hists,
            &tags,
            (plane.origin, n0),
            if full { None } else { Some((o1, n1)) },
        )?;
        let body = self.intern_body(&fused)?;
        Ok(OpOut {
            body,
            lineage,
            warnings: vec![],
        })
    }

    fn without_marks(&mut self, out: OpOut) -> KResult<OpOut> {
        self.unmarked(out)
    }

    fn boolean(&mut self, a: BodyH, b: BodyH, op: BoolOp) -> KResult<OpOut> {
        let (sa, mut fa, ea) = self.body_faces_edges(a)?;
        let (sb, fb, eb) = self.body_faces_edges(b)?;
        let built = match op {
            BoolOp::Union => ogeom::boolean::fuse(&mut self.model, &sa, &sb, T),
            BoolOp::Subtract => ogeom::boolean::cut(&mut self.model, &sa, &sb, T),
            BoolOp::Intersect => ogeom::boolean::common(&mut self.model, &sa, &sb, T),
        }
        .map_err(err)?;
        fa.extend(fb);
        let mut edges = ea;
        edges.extend(eb);
        let out = self.finish(built, &fa, &edges)?;
        // An empty result is a failure the user must see, not a silent nothing.
        if self.faces_of(self.shape(out.body)?)?.is_empty() {
            return Err(KernelError::Failed(
                "the boolean produced an empty result".into(),
            ));
        }
        Ok(out)
    }

    fn fillet(&mut self, body: BodyH, edges: &[EdgeH], radius: f64) -> KResult<OpOut> {
        let (edges, seams) = self.but_seams(body, edges)?;
        let edges = &self.whole_rims(body, &edges, &[])?;
        let made = match self.fillet_once(body, edges, radius) {
            Err(refused) => self.in_turn(body, edges, refused, |k, b, run, less| k.fillet_once(b, &run.iter().map(|r| r.1).collect::<Vec<_>>(), radius - less)),
            made => made,
        };
        made.map(|o| seams_told(o, seams))
    }

    fn chamfer(&mut self, body: BodyH, edges: &[EdgeH], distance: f64) -> KResult<OpOut> {
        let (edges, seams) = self.but_seams(body, edges)?;
        let edges = &self.whole_rims(body, &edges, &[])?;
        let made = match self.chamfer_once(body, edges, distance) {
            Err(refused) => self.in_turn(body, edges, refused, |k, b, run, less| k.chamfer_once(b, &run.iter().map(|r| r.1).collect::<Vec<_>>(), distance - less)),
            made => made,
        };
        made.map(|o| seams_told(o, seams))
    }

    fn chamfer_asym(&mut self, body: BodyH, edges: &[EdgeH], d1: f64, second: ChamferSecond, flip: bool) -> KResult<OpOut> {
        if !(d1 > 0.0) {
            return Err(KernelError::Invalid("chamfer distance must be positive".into()));
        }
        let (edges, seams) = self.but_seams(body, edges)?;
        let edges = &self.whole_rims(body, &edges, &[])?;
        match second {
            ChamferSecond::Distance(d) if !(d > 0.0) => {
                return Err(KernelError::Invalid("the second chamfer distance must be positive".into()));
            }
            ChamferSecond::Angle(a) if !(a > 0.0 && a < std::f64::consts::FRAC_PI_2) => {
                return Err(KernelError::Invalid("the chamfer angle must be between 0 and 90 degrees".into()));
            }
            _ => {}
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let mut req = ogeom::fillet::BlendRequest::new();
        for (h, face) in self.same_side(body, edges, flip)? {
            let (e, face) = (self.shape(h)?.clone(), self.shape(face)?.clone());
            let spec = match second {
                ChamferSecond::Distance(d) => ogeom::fillet::Chamfer::Distances { face, on_face: d1, on_other: d },
                ChamferSecond::Angle(a) => ogeom::fillet::Chamfer::Angle { face, distance: d1, angle: a },
            };
            req = req.edge(e, spec);
        }
        let built = req.build(&mut self.model, &s, T).map_err(err)?;
        let out = self.finish(built, &fs, &es)?;
        self.without_rings(body, edges, out).map(|o| seams_told(o, seams))
    }

    fn round_edges(&mut self, body: BodyH, sets: &[RoundSet], rolling: bool) -> KResult<OpOut> {
        // (an arc that another set asks for stays there)
        let mut taken: Vec<EdgeH> = sets.iter().flat_map(|s| s.edges.iter().copied()).collect();
        let (edges, seams) = self.but_seams(body, &taken)?;
        let mut sets = sets.to_vec();
        if seams {
            sets.iter_mut().for_each(|s| s.edges.retain(|e| edges.contains(e)));
            sets.retain(|s| !s.edges.is_empty());
        }
        for s in &mut sets {
            s.edges = self.whole_rims(body, &s.edges, &taken)?;
            taken.extend(s.edges.iter().copied());
        }
        let sets = &sets[..];
        let edges: Vec<EdgeH> = sets.iter().flat_map(|s| s.edges.iter().copied()).collect();
        let made = match self.round_edges_once(body, sets, rolling) {
            // (which side of two is which goes by all edges together)
            Err(refused) if !sets.iter().any(|s| matches!(s.how, EdgeRound::Sides { .. })) => self.in_turn(body, &edges, refused, |k, b, run, less| {
                let some = |s: &RoundSet| RoundSet {
                    edges: s.edges.iter().filter_map(|e| run.iter().find(|r| r.0 == *e).map(|r| r.1)).collect(),
                    how: match s.how { EdgeRound::Ball(r) => EdgeRound::Ball(r - less), EdgeRound::Chord(c) => EdgeRound::Chord(c - less), ref other => other.clone() },
                    ..s.clone()
                };
                k.round_edges_once(b, &sets.iter().map(some).filter(|s| !s.edges.is_empty()).collect::<Vec<_>>(), rolling)
            }),
            made => made,
        };
        made.map(|o| seams_told(o, seams))
    }

    fn full_rounds(&mut self, body: BodyH, faces: &[FaceH], other: bool) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("no faces selected".into()));
        }
        // the ball that touches a face and those on both sides of it rounds both edges, and
        // nothing is left between the two rounds
        let mut sets: Vec<RoundSet> = Vec::new();
        for f in faces {
            let (r, edges) = self.ball_between(body, *f, faces, other)?;
            match sets.iter_mut().find(|s| matches!(s.how, EdgeRound::Ball(q) if (q - r).abs() < 1e-7)) {
                Some(s) => s.edges.extend(edges.into_iter().filter(|e| !s.edges.contains(e)).collect::<Vec<_>>()),
                None => sets.push(RoundSet { edges, how: EdgeRound::Ball(r), flip: false }),
            }
        }
        let out = self.round_edges(body, &sets, false)?;
        if out.lineage.faces.iter().any(|(_, from)| from.iter().any(|p| matches!(p, Parent::Face(f) if faces.contains(f)))) {
            return Err(KernelError::Failed("no ball touches the face and both sides of it all along: they must keep the same distance and angle".into()));
        }
        Ok(out)
    }

    fn fillet_variable(&mut self, body: BodyH, edges: &[EdgeH], start: f64, end: f64) -> KResult<OpOut> {
        if !(start > 0.0 && end > 0.0) {
            return Err(KernelError::Invalid("fillet radii must be positive".into()));
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let mut req = ogeom::fillet::BlendRequest::new();
        for h in edges {
            let e = self.shape(*h)?.clone();
            req = req.edge(e, ogeom::fillet::BlendSection::RoundLaw(ogeom::fillet::RadiusLaw::Linear { start, end }));
        }
        let built = req.build(&mut self.model, &s, T).map_err(err)?;
        let out = self.finish(built, &fs, &es)?;
        self.without_rings(body, edges, out)
    }

    fn shell(&mut self, body: BodyH, open: &[FaceH], thickness: f64) -> KResult<OpOut> {
        self.shelled(body, open, thickness, false)
    }

    fn shell_following(&mut self, body: BodyH, open: &[FaceH], thickness: f64) -> KResult<OpOut> {
        self.shelled(body, open, thickness, true)
    }

    fn shell_beside_opening(&mut self, body: BodyH, open: &[FaceH], thickness: f64) -> KResult<Option<f64>> {
        let all = self.faces(body)?;
        let (mut on, mut round): (HashMap<EdgeH, Vec<FaceH>>, HashMap<FaceH, Vec<EdgeH>>) = Default::default();
        for f in all {
            let edges = self.face_edges(f)?;
            edges.iter().for_each(|e| on.entry(*e).or_default().push(f));
            round.insert(f, edges);
        }
        let mut worst: Option<f64> = None;
        // (only such openings are opened straight on, and then all of them)
        let mut goes_on = false;
        for f in open.iter().filter(|f| self.face_info(**f).is_ok_and(|i| i.kind == SurfaceKind::Plane)) {
            for e in round.get(f).into_iter().flatten() {
                for other in on.get(e).into_iter().flatten().filter(|o| !open.contains(o)) {
                    for p in self.points_along(*e)? {
                        let (Some(n), Some(w)) = (self.looks(*f, p), self.looks(*other, p)) else { continue };
                        if n.cross(w).length() < 1e-6 {
                            goes_on |= n.dot(w) > 0.0;
                            continue;
                        }
                        let is = thickness.abs() * (1.0 - n.dot(w));
                        if (is - thickness.abs()).abs() > 1e-6 && worst.is_none_or(|t| (t - thickness.abs()).abs() < (is - thickness.abs()).abs()) {
                            worst = Some(is);
                        }
                    }
                }
            }
        }
        Ok(worst.filter(|_| goes_on))
    }

    fn transform(&mut self, body: BodyH, m: &DMat4) -> KResult<OpOut> {
        let (s, fs, _) = self.body_faces_edges(body)?;
        let c = |i: usize| {
            let col = m.col(i);
            Vector::new(col.x, col.y, col.z)
        };
        let lin = ogeom::math::Matrix3::from_columns(c(0), c(1), c(2));
        let t = m.col(3);
        let built =
            match ogeom::math::Transform::from_parts(lin, 1.0, Vector::new(t.x, t.y, t.z), 1e-9) {
                Ok(tr) => ogeom::algo::transformed(&mut self.model, &s, tr).map_err(err)?,
                Err(_) => {
                    let gt = ogeom::math::GeneralTransform {
                        linear: lin,
                        translation: Vector::new(t.x, t.y, t.z),
                    };
                    ogeom::algo::general_transformed_shape(&mut self.model, &s, &gt, T)
                        .map_err(err)?
                }
            };
        // Bake placements so every later read of geometry is in world coordinates.
        let baked =
            ogeom::algo::baked_where_placed(&mut self.model, &built.shape, T).map_err(err)?;
        let hist = built.history.then(&baked.history);
        let shape = baked.shape;
        let lineage = self.lineage(&shape, &hist, &fs, &[])?;
        let body = self.intern_body(&shape)?;
        Ok(OpOut {
            body,
            lineage,
            warnings: vec![],
        })
    }

    fn faces(&self, body: BodyH) -> KResult<Vec<FaceH>> {
        let s = self.shape(body)?;
        Ok(self
            .faces_of(s)?
            .iter()
            .filter_map(|f| self.index.get(&SameKey(f.clone())).copied())
            .collect())
    }

    fn edges(&self, body: BodyH) -> KResult<Vec<EdgeH>> {
        let s = self.shape(body)?;
        Ok(self
            .edges_of(s)?
            .iter()
            .filter_map(|e| self.index.get(&SameKey(e.clone())).copied())
            .collect())
    }

    fn edge_faces(&self, body: BodyH, edge: EdgeH) -> KResult<Vec<FaceH>> {
        let s = self.shape(body)?;
        let e = self.shape(edge)?;
        let fs = ogeom::topo::ancestors_of(&self.model, s, e, ShapeType::Face).map_err(err)?;
        let mut out: Vec<FaceH> = fs
            .iter()
            .filter_map(|f| self.index.get(&SameKey(f.clone())).copied())
            .collect();
        out.sort();
        out.dedup();
        Ok(out)
    }

    fn edge_face_map(&self, body: BodyH) -> KResult<Vec<(EdgeH, Vec<FaceH>)>> {
        let s = self.shape(body)?;
        let mut map: std::collections::BTreeMap<EdgeH, Vec<FaceH>> =
            std::collections::BTreeMap::new();
        for f in self.faces_of(s)? {
            let Some(fh) = self.index.get(&SameKey(f.clone())).copied() else {
                continue;
            };
            for e in self.edges_of(&f)? {
                if let Some(eh) = self.index.get(&SameKey(e.clone())).copied() {
                    let v = map.entry(eh).or_default();
                    if !v.contains(&fh) {
                        v.push(fh);
                    }
                }
            }
        }
        for v in map.values_mut() {
            v.sort();
        }
        Ok(map.into_iter().collect())
    }

    fn bounds(&self, body: BodyH) -> KResult<(DVec3, DVec3)> {
        let s = self.shape(body)?;
        let bb = ogeom::algo::tight_bounds(&self.model, s, T).or_else(|_| ogeom::algo::shape_bounds(&self.model, s, T)).map_err(err)?;
        let (mut mn, mut mx) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for c in bb.corners() {
            mn = mn.min(g(c));
            mx = mx.max(g(c));
        }
        Ok((mn, mx))
    }

    fn face_sample(&self, face: FaceH) -> KResult<(DVec3, DVec3)> {
        let (p, n) = ogeom::algo::face_normal(&self.model, self.shape(face)?, T).map_err(err)?;
        let n = gv(n);
        Ok((g(p), if n.length() > 0.0 { n.normalize() } else { n }))
    }

    fn face_info(&self, face: FaceH) -> KResult<FaceInfo> {
        face_info_of(&self.model, Some(&self.measured), self.shape(face)?)
    }

    fn covers(&self, face: FaceH, q: DVec3, off: f64) -> KResult<bool> {
        use ogeom::geom::Surface as _;
        let f = self.shape(face)?;
        let bad = |t: &str| KernelError::Invalid(t.into());
        let data = self.model.node(f).and_then(|n| n.data().as_face()).ok_or_else(|| bad("not a face"))?;
        let surface = self.model.geometry().surface(data.surface).ok_or_else(|| bad("the face has no surface"))?;
        let placed = f.transform(self.model.datums()).map_err(err)?;
        let (u, v) = ogeom::algo::project_on_surface(surface, placed.inverse().map_err(err)?.apply(p(q)), 16, T).map_err(err)?.parameters;
        let on = placed.apply(surface.point_at(u, v, T).map_err(err)?);
        if g(on).distance(q) > off {
            return Ok(false);
        }
        Ok(ogeom::algo::classify_on_face(&self.model, f, on, Deflection::default(), T).map_err(err)?.is_inside_or_on())
    }

    fn edge_distance(&self, edge: EdgeH, q: DVec3) -> KResult<f64> {
        let fine = Deflection { chord: 0.01, angular: 0.1, min_segments: 4, ..Deflection::default() };
        let pts: Vec<DVec3> = ogeom::mesh::polyline_of_edge(&self.model, self.shape(edge)?, fine, T).map_err(err)?.into_iter().map(g).collect();
        let off = |w: &[DVec3]| {
            let d = w[1] - w[0];
            let t = if d == DVec3::ZERO { 0.0 } else { ((q - w[0]).dot(d) / d.length_squared()).clamp(0.0, 1.0) };
            (w[0] + d * t).distance(q)
        };
        Ok(pts.windows(2).map(off).fold(f64::INFINITY, f64::min))
    }

    fn edge_info(&self, edge: EdgeH) -> KResult<EdgeInfo> {
        edge_info_of(&self.model, self.shape(edge)?)
    }

    fn mass(&self, body: BodyH) -> KResult<MassProps> {
        if let Some(m) = self.known.get(&body) {
            return Ok(m.clone());
        }
        if let Some(m) = self.weighed.lock().ok().and_then(|w| w.get(&body).cloned()) {
            return Ok(m);
        }
        let s = self.shape(body)?;
        if self.is_sheet(body) {
            let (area, centre, about) = area_of(&self.model, Some(&self.measured), s)?;
            let (mn, mx) = self.bounds(body)?;
            return Ok(MassProps { volume: 0.0, area, centroid: centre, bbox_min: mn, bbox_max: mx, inertia: [[0.0; 3]; 3], about });
        }
        if let Some(m) = self.flat_mass(s)? {
            return Ok(m);
        }
        // (exactly where that can be done: the fineness is for the rest)
        let vp = ogeom::algo::volume_properties(&self.model, s, fine(), T).map_err(err)?;
        let (area, _, about) = area_of(&self.model, Some(&self.measured), s)?;
        let about = about || vp.deflection > 0.0;
        let bb = ogeom::algo::tight_bounds(&self.model, s, T).or_else(|_| ogeom::algo::shape_bounds(&self.model, s, T)).map_err(err)?;
        let corners = bb.corners();
        let (mut mn, mut mx) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for c in corners {
            mn = mn.min(g(c));
            mx = mx.max(g(c));
        }
        let all = MassProps {
            volume: vp.mass,
            area,
            about,
            centroid: g(vp.centre),
            bbox_min: mn,
            bbox_max: mx,
            inertia: vp.inertia.rows,
        };
        if about && let Ok(mut w) = self.weighed.lock() {
            w.insert(body, all.clone());
        }
        Ok(all)
    }

    fn face_curvature(&self, face: FaceH, density: usize) -> KResult<Vec<(DVec3, f64, f64)>> {
        let s = self.shape(face)?;
        let v = ogeom::fillet::face_curvature_samples(&self.model, s, density.max(1), T).map_err(err)?;
        Ok(v.into_iter().map(|(p, c)| (g(p), c.min, c.max)).collect())
    }

    fn curvature_at(&self, face: FaceH, points: &[DVec3]) -> KResult<Vec<(f64, f64)>> {
        use ogeom::geom::{Surface as _, SurfaceGeometry as Sg};
        let f = self.shape(face)?;
        let bad = |t: &str| KernelError::Invalid(t.into());
        let data = self.model.node(f).and_then(|n| n.data().as_face()).ok_or_else(|| bad("not a face"))?;
        let surface = self.model.geometry().surface(data.surface).ok_or_else(|| bad("the face has no surface"))?;
        let placed = f.transform(self.model.datums()).map_err(err)?;
        let back = placed.inverse().map_err(err)?;
        let by = if f.orientation() == ogeom::topo::Orientation::Reversed { -1.0 } else { 1.0 } / placed.scale_factor();
        // the same all over
        let even = matches!(surface, Sg::Plane(_) | Sg::Cylinder(_) | Sg::Sphere(_));
        let mut out: Vec<(f64, f64)> = Vec::with_capacity(points.len());
        for q in points {
            if even && let Some(c) = out.iter().find(|c| c.0.is_finite()).copied() {
                out.push(c);
                continue;
            }
            let (u, v) = ogeom::algo::project_on_surface(surface, back.apply(p(*q)), 16, T).map_err(err)?.parameters;
            out.push(match surface.curvature_at(u, v, T) {
                Ok(c) => ((c.min * by).min(c.max * by), (c.min * by).max(c.max * by)),
                Err(_) => (f64::NAN, f64::NAN),
            });
        }
        Ok(out)
    }

    fn normals_at(&self, face: FaceH, points: &[DVec3]) -> KResult<Vec<DVec3>> {
        use ogeom::geom::Surface as _;
        let f = self.shape(face)?;
        let bad = |t: &str| KernelError::Invalid(t.into());
        let data = self.model.node(f).and_then(|n| n.data().as_face()).ok_or_else(|| bad("not a face"))?;
        let surface = self.model.geometry().surface(data.surface).ok_or_else(|| bad("the face has no surface"))?;
        let placed = f.transform(self.model.datums()).map_err(err)?;
        let back = placed.inverse().map_err(err)?;
        let side = if f.orientation() == ogeom::topo::Orientation::Reversed { -1.0 } else { 1.0 };
        points
            .iter()
            .map(|q| {
                let (u, v) = ogeom::algo::project_on_surface(surface, back.apply(p(*q)), 16, T).map_err(err)?.parameters;
                let (du, dv) = surface.d1_at(u, v, T).map_err(err)?;
                // (turned as the normal itself is: a mirror would turn it over otherwise)
                Ok(gv(placed.apply_vector(v3(gv(du).cross(gv(dv)).normalize_or_zero() * side))).normalize_or_zero())
            })
            .collect()
    }

    fn edge_comb(&self, edge: EdgeH, teeth: usize) -> KResult<Vec<(DVec3, DVec3)>> {
        use ogeom::geom::Curve3d as _;
        let e = self.shape(edge)?.oriented(ogeom::topo::Orientation::Forward);
        let (curve, range) = ogeom::algo::placed_edge_curve(&self.model, &e, T).map_err(err)?.ok_or_else(|| KernelError::Invalid("the edge has no curve".into()))?;
        let n = teeth.max(2) - 1;
        (0..=n)
            .map(|i| {
                let d = curve.derivatives_at(range.0 + (range.1 - range.0) * i as f64 / n as f64, 2, T).map_err(err)?;
                Ok((gv(d[0]), bend(gv(d[1]), gv(d[2]))))
            })
            .collect()
    }

    fn isolines(&self, face: FaceH, u: usize, v: usize, teeth: usize) -> KResult<Vec<Vec<(DVec3, DVec3)>>> {
        use ogeom::geom::Surface as _;
        let f = self.shape(face)?;
        let bad = |t: &str| KernelError::Invalid(t.into());
        let data = self.model.node(f).and_then(|n| n.data().as_face()).ok_or_else(|| bad("not a face"))?;
        let surface = self.model.geometry().surface(data.surface).ok_or_else(|| bad("the face has no surface"))?;
        let placed = f.transform(self.model.datums()).map_err(err)?;
        let rings = ogeom::mesh::face_boundary_in_chart(&self.model, f, Deflection { chord: 1e-3, angular: 0.05, min_segments: 8, ..Deflection::default() }, T).map_err(err)?;
        let rings: Vec<Vec<[f64; 2]>> = rings.iter().map(|r| r.iter().map(|q| [q.x, q.y]).collect()).collect();
        let mut out = Vec::new();
        // `on`: the parameter held still
        for (on, count) in [(0, u), (1, v)] {
            let span = |k: usize| rings.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |a, q| (a.0.min(q[k]), a.1.max(q[k])));
            let (lo, hi) = span(on);
            if !(lo.is_finite() && hi.is_finite()) {
                return Err(bad("the face has no bounds"));
            }
            for i in 0..count {
                let at = lo + (hi - lo) * (i as f64 + 0.5) / count as f64;
                // where the line goes in and out of the face
                let mut cuts = Vec::new();
                for ring in &rings {
                    for (k, a) in ring.iter().enumerate() {
                        let b = ring[(k + 1) % ring.len()];
                        if (a[on] < at) != (b[on] < at) {
                            cuts.push(a[1 - on] + (b[1 - on] - a[1 - on]) * (at - a[on]) / (b[on] - a[on]));
                        }
                    }
                }
                cuts.sort_by(f64::total_cmp);
                for w in cuts.chunks_exact(2) {
                    if w[1] - w[0] < 1e-9 * (1.0 + w[0].abs()) {
                        continue;
                    }
                    let n = teeth.max(2) - 1;
                    let line: KResult<Vec<(DVec3, DVec3)>> = (0..=n)
                        .map(|j| {
                            let t = w[0] + (w[1] - w[0]) * j as f64 / n as f64;
                            let (a, b) = if on == 0 { (at, t) } else { (t, at) };
                            let j = surface.jet_at(a, b, T).map_err(err)?;
                            let (d1, d2) = if on == 0 { (j.dv, j.d2v) } else { (j.du, j.d2u) };
                            Ok((g(placed.apply(j.point)), bend(gv(placed.apply_vector(d1)), gv(placed.apply_vector(d2)))))
                        })
                        .collect();
                    out.push(line?);
                }
            }
        }
        Ok(out)
    }

    fn edge_fold(&mut self, body: BodyH, edge: EdgeH) -> KResult<Option<f64>> {
        let [a, b] = self.edge_faces(body, edge)?[..] else {
            return Ok(None);
        };
        let (a, b) = (self.seat(edge, a)?, self.seat(edge, b)?);
        let mut most = 0.0f64;
        for f in [0.25, 0.5, 0.75] {
            let ((_, t, n), (_, _, m)) = (a.at(f)?, b.at(f)?);
            // the first face lies to the left of its edge: the second one leaning that way
            // closes a corner in on it
            let turn = n.angle_between(m) * if m.dot(n.cross(t)) > 0.0 { 1.0 } else { -1.0 };
            if turn.abs() > most.abs() {
                most = turn;
            }
        }
        Ok(Some(most))
    }

    fn edge_tolerance(&self, edge: EdgeH) -> f64 {
        self.shape(edge).ok().and_then(|e| self.model.node(e)).and_then(|n| n.data().tolerance()).map_or(0.0, |t| t.get())
    }

    fn check(&self, body: BodyH) -> KResult<Vec<String>> {
        let s = self.shape(body)?;
        // of what closes and looks outwards by the way it was made, only this is left to ask
        let d = if self.joined.contains(&body) { ogeom_algo::check_crossings(&self.model, s, T) } else { ogeom::algo::check(&self.model, s, T) }.map_err(err)?;
        let sheet = self.is_sheet(body);
        Ok(d
            .problems
            .iter()
            // a surface is open by design
            .filter(|p| !(sheet && p.kind == ShapeType::Shell && p.what.contains("shell is open")))
            .map(|p| format!("{:?}: {}", p.kind, p.what))
            .collect())
    }

    fn tessellate(&mut self, body: BodyH, q: Quality) -> KResult<BodyMesh> {
        let s = self.shape(body)?.clone();
        let defl = Deflection {
            chord: q.chord,
            angular: q.angle,
            min_segments: 8,
            ..Deflection::default()
        };
        let welded =
            ogeom::mesh::triangulate_with_faces(&self.model, &s, defl, None, T).map_err(err)?;
        let mut mesh = BodyMesh::default();
        let tri = &welded.mesh;
        mesh.positions = tri
            .positions
            .iter()
            .map(|p| [p.x as f32, p.y as f32, p.z as f32])
            .collect();
        mesh.normals = if tri.normals.len() == tri.positions.len() {
            tri.normals
                .iter()
                .map(|n| [n.x as f32, n.y as f32, n.z as f32])
                .collect()
        } else {
            vec![[0.0, 0.0, 1.0]; tri.positions.len()]
        };
        mesh.indices = tri
            .triangles
            .iter()
            .flat_map(|t| t.iter().copied())
            .collect();
        // Map exploration-order face indices to handles.
        let face_handles: Vec<u32> = welded.faces.iter().map(|(f, _)| self.intern(f)).collect();
        mesh.faces = face_handles.clone();
        mesh.tri_face = welded.triangle_faces.clone();
        let seams = self.seams_of(&s)?;
        let mut beside: HashMap<EdgeH, Vec<u32>> = HashMap::new();
        for (i, f) in face_handles.iter().enumerate() {
            let f = self.shape(*f)?.clone();
            for e in self.edges_of(&f)? {
                let v = beside.entry(self.intern(&e)).or_default();
                if !v.contains(&(i as u32)) {
                    v.push(i as u32);
                }
            }
        }
        for e in self.edges_of(&s)? {
            let eh = self.intern(&e);
            if seams.contains_key(&SameKey(e.clone())) {
                continue;
            }
            // the pole of a ball is an edge without points
            if let Ok(pts) = ogeom::mesh::polyline_of_edge(&self.model, &e, defl, T)
                && !pts.is_empty()
            {
                mesh.edges.push((
                    eh,
                    pts.iter()
                        .map(|p| [p.x as f32, p.y as f32, p.z as f32])
                        .collect(),
                ));
                mesh.ends.push(self.edge_ways(&e, g(pts[0])).map(|w| w.as_vec3().to_array()));
                if let Some(two) = beside.get(&eh).and_then(|f| <[u32; 2]>::try_from(&f[..]).ok())
                    && self.goes_on(two.map(|i| face_handles[i as usize]), [pts.len() / 2, 0, pts.len() - 1].map(|i| g(pts[i])))
                {
                    mesh.smooth.push(two);
                }
            }
        }
        Ok(mesh)
    }

    fn extrude_tapered(
        &mut self,
        plane: &Frame3,
        regions: &[PRegion],
        start: f64,
        end: f64,
        taper: f64,
    ) -> KResult<OpOut> {
        if taper == 0.0 {
            return self.extrude(plane, regions, start, end);
        }
        if !taper.is_finite() || taper.abs() >= std::f64::consts::FRAC_PI_2 {
            return Err(KernelError::Invalid("the taper angle must be between -90 and 90 degrees".into()));
        }
        let fr = plane.normalized();
        let n = fr.z();
        let (faces, tags) = self.region_faces(&fr, regions)?;
        let mut solids = Vec::new();
        let mut hists = Vec::new();
        // Each side grows from the sketch plane, so the taper narrows away from it both ways.
        for len in [end, start] {
            if len.abs() < 1e-12 {
                continue;
            }
            for f in &faces {
                let b = ogeom::algo::make_prism_tapered(&mut self.model, f, v3(n * len), -taper, T).map_err(err)?;
                solids.push(b.shape);
                hists.push(b.history);
            }
        }
        let fused = self.fuse_all(solids)?;
        let lineage = self.classify_sweep(&fused, &hists, &tags, (fr.origin + n * start.min(0.0), n), Some((fr.origin + n * end, n)))?;
        let body = self.intern_body(&fused)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn extrude_to_faces(&mut self, plane: &Frame3, regions: &[PRegion], limits: &[FaceH], reverse: bool, taper: f64) -> KResult<OpOut> {
        if limits.is_empty() {
            return Err(KernelError::Invalid("pick the face to extrude to".into()));
        }
        let fr = plane.normalized();
        let n = if reverse { -fr.z() } else { fr.z() };
        let (faces, tags) = self.region_faces(&fr, regions)?;
        let lim: Vec<Shape> = limits.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        let mut solids = Vec::new();
        let mut hists = Vec::new();
        for f in &faces {
            let b = ogeom::offset::make_prism_until_tapered(&mut self.model, f, dir(n)?, -taper, &lim, 0.0, T).map_err(err)?;
            solids.push(b.shape);
            hists.push(b.history);
        }
        let fused = self.fuse_all(solids)?;
        let lineage = self.classify_sweep(&fused, &hists, &tags, (fr.origin, n), None)?;
        let body = self.intern_body(&fused)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn draft(&mut self, body: BodyH, faces: &[FaceH], neutral: &Frame3, pull: DVec3, angle: f64) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("no faces to draft".into()));
        }
        // rounds beside the faces would stay where they are and hang over
        let lean = rounds::Act::Lean { neutral, pull, angle };
        if let Some(out) = self.with_rounds(body, faces, &lean)? {
            return Ok(out);
        }
        let out = self.lean(body, faces, neutral, pull, angle)?;
        let mut out = self.unfolded(out)?;
        if self.rounds_beside(body, faces)? {
            out.warnings.push("rounded edges beside the drafted faces stayed where they were: draft first and round the edges after it".into());
        }
        Ok(out)
    }

    fn offset_faces(&mut self, body: BodyH, faces: &[FaceH], distance: f64) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("no faces selected".into()));
        }
        match self.move_plainly(body, faces, distance) {
            Ok(out) => Ok(out),
            Err(e) => self.with_rounds(body, faces, &rounds::Act::Push(distance))?.ok_or(e),
        }
    }

    fn move_faces(&mut self, body: BodyH, faces: &[FaceH], m: &DMat4) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("no faces selected".into()));
        }
        if let Some(out) = self.with_rounds(body, faces, &rounds::Act::Carry(m))? {
            return Ok(out);
        }
        let mut out = self.carry(body, faces, m)?;
        if self.rounds_beside(body, faces)? {
            out.warnings.push("rounded edges beside the moved faces stayed where they were".into());
        }
        Ok(out)
    }

    fn remove_faces(&mut self, body: BodyH, faces: &[FaceH]) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("no faces selected".into()));
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = faces.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        let built = ogeom::boolean::remove_faces(&mut self.model, &s, &picked, T).map_err(err)?;
        self.finish(built, &fs, &es)
    }

    fn loft(&mut self, sections: &[(Frame3, Vec<PSeg>)], how: &LoftHow) -> KResult<OpOut> {
        if sections.len() < 2 {
            return Err(KernelError::Invalid("a loft needs at least two profiles".into()));
        }
        if how.closed && sections.len() < 3 {
            return Err(KernelError::Invalid("a loft that closes on itself needs at least three profiles".into()));
        }
        let (free, straight) = (how.ends == [None, None] && how.on == [None, None], how.rails.is_empty() && how.centre.is_none());
        if how.ruled && !(free && straight) {
            return Err(KernelError::Invalid("a ruled loft has straight sides: it takes no rails, centreline or directions at its ends".into()));
        }
        if !how.rails.is_empty() && !(free && !how.closed && how.centre.is_none()) {
            return Err(KernelError::Invalid("with rails a loft takes no centreline or directions at its ends, and does not close on itself".into()));
        }
        if how.centre.is_some() && !(free && !how.closed) {
            return Err(KernelError::Invalid("with a centreline a loft takes no directions at its ends, and does not close on itself".into()));
        }
        if how.closed && !free {
            return Err(KernelError::Invalid("a loft that closes on itself has no ends to give a direction".into()));
        }
        let mut wires = Vec::new();
        let mut first = Vec::new();
        for (k, (fr, segs)) in sections.iter().enumerate() {
            let (edges, tagged) = self.loop_edges(&fr.normalized(), segs)?;
            let w = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?;
            if k == 0 {
                first = self.through_weld(&w, &tagged);
                first.extend(tagged);
            }
            wires.push(w.shape);
        }
        let mut rails = Vec::new();
        for (fr, segs) in &how.rails {
            let segs: Vec<PSeg> = segs.iter().map(unweighted).collect();
            rails.push(self.path_wire(fr, &segs)?);
        }
        let built = if let Some((fr, segs)) = &how.centre {
            let spine = self.path_wire(fr, segs)?;
            ogeom::offset::make_pipe_sections(&mut self.model, &wires, &spine, false, 1e-4, T).map_err(err)?
        } else if how.closed {
            let sheet = ogeom::offset::make_loft_surface(&mut self.model, &wires, true, &[], how.ruled, T).map_err(err)?;
            let faces = self.faces_of(&sheet.shape)?;
            let sewn = ogeom::algo::sew(&mut self.model, &faces, T).map_err(err)?;
            if sewn.shells.len() != 1 || !sewn.free_edges.is_empty() {
                return Err(KernelError::Failed("the walls of the loft did not close".into()));
            }
            let solid = ogeom::algo::make_solid(&mut self.model, &sewn.shells).map_err(err)?;
            Built { shape: solid.shape, history: sheet.history.then(&sewn.history).then(&solid.history) }
        } else if how.on != [None, None] {
            let mut ways = [None, None];
            for k in 0..2 {
                let (fr, weight) = (&sections[k * (sections.len() - 1)].0, how.ends[k].unwrap_or(1.0));
                ways[k] = match (how.on[k], how.ends[k]) {
                    (Some((body, face)), _) => Some((self.outward(body, face)?, weight)),
                    (None, Some(_)) => {
                        // square to its plane, the way the loft goes
                        let mid = |s: &(Frame3, Vec<PSeg>)| s.0.origin;
                        let n = fr.normalized().z();
                        let ahead = mid(&sections[sections.len() - 1]) - mid(&sections[0]);
                        Some((Outward { ways: vec![], square: if n.dot(ahead) < 0.0 { -n } else { n } }, weight))
                    }
                    _ => None,
                };
            }
            // into the loft at its start; at its end into the body it arrives at
            let at = |k: usize, sign: f64| ways[k].as_ref().map(|(o, w)| move |q: ogeom::math::Point| o.at(q).map(|d| v3(d * if o.ways.is_empty() { *w } else { sign * w })));
            let (a, b) = (at(0, 1.0), at(1, -1.0));
            let slopes: [Option<ogeom_offset::SlopeAt>; 2] = [a.as_ref().map(|f| f as _), b.as_ref().map(|f| f as _)];
            ogeom_offset::make_loft_solid_with_slopes(&mut self.model, &wires, slopes, T).map_err(err)?
        } else if !free {
            use ogeom::offset::{LoftEnd, LoftEnds};
            let end = |e: Option<f64>| e.map_or(LoftEnd::Free, LoftEnd::Normal);
            ogeom::offset::make_loft_solid_with_ends(&mut self.model, &wires, LoftEnds::new(end(how.ends[0]), end(how.ends[1])), T).map_err(err)?
        } else {
            ogeom::offset::make_loft_solid(&mut self.model, &wires, &rails, how.ruled, T).map_err(err)?
        };
        let (f0, fl) = (sections[0].0.normalized(), sections[sections.len() - 1].0.normalized());
        // one that closes on itself has no ends: nothing lies on a plane this far off
        let lost = (f0.origin + f0.z() * 1e9, f0.z());
        let (start, end) = if how.closed { (lost, None) } else { ((f0.origin, f0.z()), Some((fl.origin, fl.z()))) };
        let lineage = self.classify_sweep(&built.shape, std::slice::from_ref(&built.history), &first, start, end)?;
        let body = self.intern_body(&built.shape)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn sweep(&mut self, plane: &Frame3, regions: &[PRegion], path: &(Frame3, Vec<PSeg>), how: &SweepHow) -> KResult<OpOut> {
        use ogeom::offset::{PipeCorners, PipeLaw, PipeLaws, SpineLaw};
        if path.1.is_empty() {
            return Err(KernelError::Invalid("the sweep path is empty".into()));
        }
        let fr = plane.normalized();
        let (faces, tags) = self.region_faces(&fr, regions)?;
        let spine = self.path_wire(&path.0, &path.1)?;
        let guide = match &how.guide {
            Some((f, s)) => Some(self.path_wire(f, s)?),
            None => None,
        };
        let law = match &guide {
            Some(_) if how.parallel => return Err(KernelError::Invalid("a profile that keeps its direction cannot turn with a guide".into())),
            Some(guide) => PipeLaw::Auxiliary { guide },
            None if how.parallel => PipeLaw::Fixed,
            None => PipeLaw::RotationMinimizing,
        };
        let scale = match how.scales.as_slice() {
            [] => SpineLaw::Linear(1.0),
            [(_, s)] => SpineLaw::Linear(*s),
            many => SpineLaw::Through(many.to_vec()),
        };
        let mut laws = PipeLaws::default();
        (laws.scale, laws.twist) = (scale, SpineLaw::Linear(how.twist));
        let plain = guide.is_none() && *how == SweepHow::default();
        let mut solids = Vec::new();
        let mut hists = Vec::new();
        for f in &faces {
            let b = if plain {
                ogeom::offset::make_pipe_shell(&mut self.model, f, &spine, false, 1e-4, T)
            } else {
                ogeom::offset::make_pipe_shell_laws(&mut self.model, f, &spine, &law, &laws, PipeCorners::Mitre, 1e-4, T)
            }
            .map_err(err)?;
            solids.push(b.shape);
            hists.push(b.history);
        }
        let fused = self.fuse_all(solids)?;
        let lineage = self.classify_sweep(&fused, &hists, &tags, (fr.origin, fr.z()), None)?;
        let body = self.intern_body(&fused)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn coil(
        &mut self,
        plane: &Frame3,
        regions: &[PRegion],
        axis_origin: DVec3,
        axis_dir: DVec3,
        pitch: f64,
        turns: f64,
        left_handed: bool,
        outwards: f64,
    ) -> KResult<OpOut> {
        let fr = plane.normalized();
        let (faces, tags) = self.region_faces(&fr, regions)?;
        let axis = Axis::new(p(axis_origin), dir(axis_dir)?);
        let mut solids = Vec::new();
        let mut hists = Vec::new();
        for f in &faces {
            let b = ogeom::offset::make_helical_sweep(&mut self.model, f, axis, pitch, turns, left_handed, outwards, T).map_err(err)?;
            solids.push(b.shape);
            hists.push(b.history);
        }
        let fused = self.fuse_all(solids)?;
        let lineage = self.classify_sweep(&fused, &hists, &tags, (fr.origin, fr.z()), None)?;
        let body = self.intern_body(&fused)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn thread(&mut self, body: BodyH, face: FaceH, pitch: f64, left_handed: bool) -> KResult<OpOut> {
        if !(pitch > 0.0) {
            return Err(KernelError::Invalid("the thread pitch must be positive".into()));
        }
        let (s, fs, es) = self.body_faces_edges(body)?;
        let f = self.shape(face)?.clone();
        let mut form = ogeom::offset::ThreadForm::metric(pitch);
        form.left_handed = left_handed;
        let built = ogeom::offset::make_thread(&mut self.model, &s, &f, &form, T).map_err(err)?;
        self.finish(built, &fs, &es)
    }

    fn export_step(&mut self, bodies: &[(String, BodyH)]) -> KResult<String> {
        let mut doc = ogeom::doc::Document::over(self.model.clone());
        for (name, b) in bodies {
            doc.add_part(name.clone(), self.shape(*b)?.clone());
        }
        ogeom::io::write_step(&doc, T).map_err(err)
    }

    fn export_step_noted(&mut self, bodies: &[(String, BodyH)], notes: &StepNotes) -> KResult<String> {
        if notes.is_empty() {
            return self.export_step(bodies);
        }
        use ogeom::doc::{DatumReference, Dimension, GeometricTolerance, MeasureKind};
        let mut doc = ogeom::doc::Document::over(self.model.clone());
        for (name, b) in bodies {
            doc.add_part(name.clone(), self.shape(*b)?.clone());
        }
        let node = |on: &StepOn| self.shape(match on { StepOn::Face(h) | StepOn::Edge(h) => *h }).map(|s| s.node());
        for d in &notes.datums {
            doc.pmi_mut().datums.push(ogeom::doc::Datum { label: d.letter.clone(), items: vec![node(&d.on)?] });
        }
        for s in &notes.sizes {
            doc.pmi_mut().dimensions.push(Dimension {
                name: s.what.clone(),
                values: vec![s.value],
                kind: if s.angle { MeasureKind::Angle } else { MeasureKind::Length },
                plus: s.bounds.map(|b| b.0),
                minus: s.bounds.map(|b| b.1),
                features: s.on.iter().map(|g| g.iter().map(&node).collect()).collect::<KResult<_>>()?,
                location: s.on.len() > 1,
            });
        }
        for t in &notes.tolerances {
            doc.pmi_mut().tolerances.push(GeometricTolerance {
                kind: t.kind.clone(),
                name: t.name.clone(),
                magnitude: t.size,
                modifiers: t.condition.iter().cloned().collect(),
                datums: t.datums.iter().map(|d| DatumReference::new(d.clone())).collect(),
                datum_system: !t.datums.is_empty(),
                items: vec![node(&t.on)?],
            });
        }
        stepfile::as_ap242(ogeom::io::write_step(&doc, T).map_err(err)?, notes)
    }

    fn left_out(&self) -> &[String] {
        &self.left_out
    }

    fn mended(&mut self) -> Vec<(u32, String)> {
        std::mem::take(&mut self.mended)
    }

    fn write_bodies(&self, bodies: &[BodyH]) -> KResult<String> {
        let shapes = bodies.iter().map(|b| self.shape(*b).cloned()).collect::<KResult<Vec<_>>>()?;
        ogeom::io::native::write(&self.model, &shapes, ogeom::io::native::WriteOptions { triangulations: false }).map_err(err)
    }

    fn read_bodies(&mut self, text: &str) -> KResult<Vec<BodyH>> {
        // read by itself first, so that a damaged file leaves nothing behind in the session
        unbroken("body", || ogeom::io::native::read(text))?;
        let model = &mut self.model;
        let shapes = unbroken("body", || ogeom::io::native::read_into(model, text))?.shapes;
        shapes.iter().map(|s| self.intern_body(s)).collect()
    }

    fn import_step(&mut self, text: &str) -> KResult<Vec<(String, BodyH)>> {
        self.left_out.clear();
        self.notes = Default::default();
        let tied = stepfile::tied(text);
        let imp = unbroken("STEP", || ogeom::io::read_step(tied.as_deref().unwrap_or(text), T))?;
        let doc = &imp.document;
        let mut named: Vec<(String, Shape)> = Vec::new();
        for root in doc.roots() {
            for occ in doc.occurrences_of(root).map_err(err)? {
                let name = occ
                    .path
                    .rsplit('/')
                    .next()
                    .unwrap_or("Imported")
                    .to_string();
                named.push((name, occ.shape));
            }
        }
        // a solid or surface that no product of the file has is still in the file
        let faces = |s: &Shape| explore_unique(doc.model(), s, ShapeType::Face).map_err(err);
        let mut have = std::collections::HashSet::new();
        for (_, s) in &named {
            have.extend(faces(s)?.into_iter().map(PartnerKey));
        }
        for (what, list) in [("Solid", &imp.solids), ("Surface", &imp.shells)] {
            for (i, s) in list.iter().enumerate() {
                if !faces(s)?.into_iter().any(|f| have.contains(&PartnerKey(f))) {
                    named.push((format!("{what} {}", i + 1), s.clone()));
                }
            }
        }
        if named.is_empty() {
            return Err(KernelError::Failed(
                "the STEP file contains no solids".into(),
            ));
        }
        let shapes = ["ADVANCED_FACE", "FACE_SURFACE", "CLOSED_SHELL", "OPEN_SHELL", "MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS", "FACETED_BREP", "SHELL_BASED_SURFACE_MODEL", "TRIANGULATED_FACE", "COMPLEX_TRIANGULATED_FACE", "TESSELLATED_SOLID", "TESSELLATED_SHELL"];
        let unread: Vec<String> = shapes.iter().filter_map(|k| imp.report.skipped.get(*k).map(|n| format!("{n} {k}"))).collect();
        let notes = notes(&imp.report.warnings, &unread);
        let placed: Vec<Shape> = if doc.pmi().is_empty() { vec![] } else { named.iter().map(|n| n.1.clone()).collect() };
        let out = self.absorb(doc.model(), named)?;
        if !placed.is_empty() {
            self.notes = self.notes_of(doc, &placed, &out, stepfile::figures(text));
        }
        self.left_out = notes;
        Ok(out)
    }

    fn take_notes(&mut self) -> (StepNotes, Vec<String>) {
        std::mem::take(&mut self.notes)
    }

    fn rib(&mut self, body: BodyH, plane: &Frame3, chain: &[PSeg], thickness: f64, along_normal: bool) -> KResult<OpOut> {
        if chain.is_empty() {
            return Err(KernelError::Invalid("the rib needs curves".into()));
        }
        let fr = plane.normalized();
        let (s, fs, es) = self.body_faces_edges(body)?;
        let (edges, _) = self.loop_edges(&fr, chain)?;
        let wire = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?.shape;
        let pl = ogeom::math::Plane::new(frame(&fr)?);
        let built = ogeom::offset::make_rib(&mut self.model, &s, &wire, pl, (thickness / 2.0, thickness / 2.0), along_normal, T).map_err(err)?;
        self.finish(built, &fs, &es)
    }

    fn face_edges(&mut self, face: FaceH) -> KResult<Vec<EdgeH>> {
        let f = self.shape(face)?.clone();
        let es = self.edges_of(&f)?;
        Ok(es.iter().map(|e| self.intern(e)).collect())
    }

    fn project_edges(&mut self, edges: &[EdgeH], plane: &Frame3) -> KResult<Vec<Projected2>> {
        use ogeom::algo::ProjectedCurve as P;
        let fr = plane.normalized();
        let pl = ogeom::math::Plane::new(frame(&fr)?);
        let local = |p: DVec3| DVec2::new((p - fr.origin).dot(fr.x.normalize()), (p - fr.origin).dot(fr.y.normalize()));
        let mut out = Vec::new();
        for e in edges {
            let s = self.shape(*e)?.clone();
            let pr = ogeom::algo::project_edge_onto_plane(&self.model, &s, &pl, T).map_err(err)?;
            let p2 = |p: ogeom::math::Point2| DVec2::new(p.x, p.y);
            match pr {
                P::Point(_) => {}
                P::Line { start, end } => out.push(Projected2::Line(p2(start), p2(end))),
                P::Circle { centre, radius, range } => {
                    if range.1 - range.0 >= std::f64::consts::TAU - 1e-9 {
                        out.push(Projected2::Circle { c: p2(centre), r: radius });
                    } else {
                        out.push(Projected2::Arc { c: p2(centre), r: radius, a0: range.0, a1: range.1 });
                    }
                }
                _ => {
                    // anything else: the edge's own polyline, projected
                    let pts = ogeom::mesh::polyline_of_edge(&self.model, &s, Deflection { chord: 0.01, angular: 0.05, min_segments: 8, ..Deflection::default() }, T).map_err(err)?;
                    out.push(Projected2::Chain(pts.iter().map(|q| local(g(*q))).collect()));
                }
            }
        }
        Ok(out)
    }

    fn point(&mut self, at: DVec3) -> KResult<u32> {
        let v = ogeom::algo::make_vertex(&mut self.model, p(at)).shape;
        Ok(self.intern(&v))
    }

    fn distance(&self, a: BodyH, b: BodyH) -> KResult<(f64, DVec3, DVec3)> {
        let (sa, sb) = (self.shape(a)?.clone(), self.shape(b)?.clone());
        let d = ogeom::algo::distance_between_shapes(&self.model, &sa, &sb, ogeom::intersect::ExtremaOptions::default(), T).map_err(err)?;
        let p = d.pairs.first().ok_or_else(|| KernelError::Invalid("no nearest points".into()))?;
        Ok((d.distance, g(p.point_a), g(p.point_b)))
    }

    fn wrap(&mut self, face: FaceH, plane: &Frame3, region: &PRegion, way: DVec3, reach: [f64; 2]) -> KResult<OpOut> {
        self.wrapped(face, plane, region, way, reach)
    }

    fn thicken(&mut self, faces: &[FaceH], thickness: f64, both_sides: bool) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("pick faces to thicken".into()));
        }
        let (fs, sheet, sewn) = self.one_sheet(faces, "thicken")?;
        let mut built = ogeom::offset::make_thick_sheet(&mut self.model, &sheet, thickness, both_sides, T).map_err(err)?;
        if let Some(h) = sewn {
            // sewing copies a face that something else holds as well, such as an earlier result
            built = Built::new(built.shape, h.then(&built.history));
        }
        let inf: Vec<(Shape, u32)> = fs.into_iter().zip(faces.iter().copied()).collect();
        self.finish(built, &inf, &[])
    }

    fn offset_sheet(&mut self, faces: &[FaceH], distance: f64) -> KResult<OpOut> {
        if faces.is_empty() {
            return Err(KernelError::Invalid("pick faces to offset".into()));
        }
        let (fs, sheet, sewn) = self.one_sheet(faces, "offset")?;
        let mut built = match ogeom::offset::offset_sheet(&mut self.model, &sheet, distance, T) {
            Ok(b) => b,
            // at a sharp edge the offsets part or cross: the far side of the thickened sheet has
            // them mitred, and is listed after or before the near one by the side it lies on
            Err(e) if e.to_string().contains("crease") => {
                let thick = ogeom::offset::make_thick_sheet(&mut self.model, &sheet, distance, false, T).map_err(err)?;
                let mut far = Vec::new();
                for f in explore_unique(&self.model, &sheet, ShapeType::Face).map_err(err)? {
                    let both = thick.history.generated(&f);
                    if both.len() != 2 {
                        return Err(KernelError::Invalid("the offset of a face was not found".into()));
                    }
                    far.push(if distance > 0.0 { both[0].clone() } else { both[1].reversed() });
                }
                let shape = ogeom::algo::make_shell(&mut self.model, &far).map_err(err)?.shape;
                Built::new(shape, thick.history)
            }
            Err(e) => return Err(err(e)),
        };
        if fs.len() == 1 {
            built.shape = ogeom::algo::make_shell(&mut self.model, std::slice::from_ref(&built.shape)).map_err(err)?.shape;
        }
        if let Some(h) = sewn {
            built = Built::new(built.shape, h.then(&built.history));
        }
        let inf: Vec<(Shape, u32)> = fs.into_iter().zip(faces.iter().copied()).collect();
        self.finish(built, &inf, &[])
    }

    fn sheet_extrude(&mut self, plane: &Frame3, chain: &[PSeg], start: f64, end: f64) -> KResult<OpOut> {
        if chain.is_empty() {
            return Err(KernelError::Invalid("pick curves to extrude".into()));
        }
        if !(start.is_finite() && end.is_finite()) || (end - start).abs() < 1e-9 {
            return Err(KernelError::Invalid("extrude distance must be non-zero".into()));
        }
        let (lo, hi) = if end > start { (start, end) } else { (end, start) };
        let fr = plane.normalized();
        let n = fr.z();
        let base = fr.translated(n * lo);
        let (edges, tagged) = self.loop_edges(&base, chain)?;
        let w = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?;
        let built = ogeom::algo::make_prism(&mut self.model, &w.shape, v3(n * (hi - lo)), T).map_err(err)?;
        let tagged = self.through_weld(&w, &tagged);
        self.sheet_out(built, &tagged)
    }

    fn sheet_loft(&mut self, sections: &[(Frame3, Vec<PSeg>)], how: &LoftHow) -> KResult<OpOut> {
        if sections.len() < 2 {
            return Err(KernelError::Invalid("a loft needs at least two sections".into()));
        }
        if how.closed && sections.len() < 3 {
            return Err(KernelError::Invalid("a loft that closes on itself needs at least three sections".into()));
        }
        if !how.rails.is_empty() && (how.ruled || how.closed) {
            return Err(KernelError::Invalid("with rails a loft is neither ruled nor closed on itself".into()));
        }
        if how.ends != [None, None] || how.on != [None, None] || how.centre.is_some() {
            return Err(KernelError::Invalid("a loft of surfaces takes no centreline or directions at its ends".into()));
        }
        let mut wires = Vec::new();
        let mut first = Vec::new();
        for (k, (fr, chain)) in sections.iter().enumerate() {
            if chain.is_empty() {
                return Err(KernelError::Invalid(format!("section {} has no curves", k + 1)));
            }
            let (edges, tagged) = self.loop_edges(&fr.normalized(), chain)?;
            let w = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?;
            if k == 0 {
                first = self.through_weld(&w, &tagged);
            }
            wires.push(w.shape);
        }
        let mut rails = Vec::new();
        for (fr, segs) in &how.rails {
            let segs: Vec<PSeg> = segs.iter().map(unweighted).collect();
            rails.push(self.path_wire(fr, &segs)?);
        }
        let built = ogeom::offset::make_loft_surface(&mut self.model, &wires, how.closed, &rails, how.ruled, T).map_err(err)?;
        self.sheet_out(built, &first)
    }

    fn sheet_sweep(&mut self, plane: &Frame3, chain: &[PSeg], path_plane: &Frame3, path: &[PSeg]) -> KResult<OpOut> {
        if chain.is_empty() || path.is_empty() {
            return Err(KernelError::Invalid("pick a profile and a path".into()));
        }
        let (edges, tagged) = self.loop_edges(&plane.normalized(), chain)?;
        let w = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?;
        let (pedges, _) = self.loop_edges(&path_plane.normalized(), path)?;
        let spine = if pedges.len() == 1 { pedges[0].clone() } else { ogeom::algo::make_wire_welded(&mut self.model, &pedges, 1e-6, T).map_err(err)?.shape };
        let built = ogeom::offset::make_sweep_surface(&mut self.model, &w.shape, &spine, &ogeom::offset::PipeLaw::RotationMinimizing, T).map_err(err)?;
        let tagged = self.through_weld(&w, &tagged);
        self.sheet_out(built, &tagged)
    }

    fn sheet_revolve(&mut self, plane: &Frame3, chain: &[PSeg], axis_origin: DVec3, axis_dir: DVec3, angle: f64) -> KResult<OpOut> {
        if chain.is_empty() {
            return Err(KernelError::Invalid("pick curves to revolve".into()));
        }
        let fr = plane.normalized();
        let (edges, tagged) = self.loop_edges(&fr, chain)?;
        let w = ogeom::algo::make_wire_welded(&mut self.model, &edges, 1e-6, T).map_err(err)?;
        let axis = Axis::new(p(axis_origin), dir(axis_dir)?);
        let built = ogeom::algo::make_revolution(&mut self.model, &w.shape, axis, angle.abs(), T).map_err(err)?;
        let tagged = self.through_weld(&w, &tagged);
        self.sheet_out(built, &tagged)
    }

    fn patch(&mut self, plane: &Frame3, regions: &[PRegion]) -> KResult<OpOut> {
        let (faces, _) = self.region_faces(&plane.normalized(), regions)?;
        let shape = if faces.len() == 1 {
            faces[0].clone()
        } else {
            ogeom::algo::make_shell(&mut self.model, &faces).map_err(err)?.shape
        };
        let mut lineage = Lineage::default();
        for (i, f) in self.faces_of(&shape)?.iter().enumerate() {
            let h = self.intern(f);
            lineage.faces.push((h, vec![Parent::Role(if i == 0 { "patch".into() } else { format!("patch{i}") })]));
        }
        let body = self.intern_body(&shape)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn stitch(&mut self, bodies: &[BodyH], gap: f64) -> KResult<(OpOut, bool)> {
        let mut faces = Vec::new();
        let mut inf = Vec::new();
        for b in bodies {
            let (_, fs, _) = self.body_faces_edges(*b)?;
            for (f, h) in fs {
                faces.push(f.clone());
                inf.push((f, h));
            }
        }
        if faces.is_empty() {
            return Err(KernelError::Invalid("pick bodies to stitch".into()));
        }
        let sewn = ogeom::algo::sew_within(&mut self.model, &faces, gap.max(0.0), T).map_err(err)?;
        if sewn.shells.len() != 1 {
            return Err(KernelError::Invalid(format!(
                "the faces make {} separate pieces; stitch surfaces whose edges meet (or raise the tolerance)",
                sewn.shells.len()
            )));
        }
        let shell = sewn.shells[0].clone();
        let closed = sewn.free_edges.is_empty() && ogeom::algo::is_shell_closed(&self.model, &shell).map_err(err)?;
        let (shape, hist) = if closed {
            let solid = ogeom::algo::make_solid(&mut self.model, &[shell]).map_err(err)?;
            (solid.shape, sewn.history)
        } else {
            (shell, sewn.history)
        };
        let lineage = self.lineage(&shape, &hist, &inf, &[])?;
        let body = self.intern_body(&shape)?;
        // faces that lie on each other can leave no edge free and still enclose nothing
        if closed && !self.check(body)?.is_empty() {
            let mut sound = true;
            for b in bodies {
                sound &= self.check(*b)?.is_empty();
            }
            if sound {
                return Err(KernelError::Invalid("the faces do not enclose one solid: some of them lie on each other or cross. Stitch surfaces that meet at their edges; to join solids, use Combine".into()));
            }
        }
        let mut warnings = Vec::new();
        if !closed {
            warnings.push(format!("{} open edges remain: the result is a surface, not a solid", sewn.free_edges.len()));
        }
        Ok((OpOut { body, lineage, warnings }, closed))
    }

    fn repair(&mut self, bodies: &[BodyH], gap: f64, close: bool) -> KResult<(OpOut, Mended)> {
        if bodies.is_empty() {
            return Err(KernelError::Invalid("pick the body to repair".into()));
        }
        if bodies.len() > 1 && bodies.iter().any(|b| !self.is_sheet(*b)) {
            return Err(KernelError::Invalid("repair solids one at a time; only surfaces are taken together".into()));
        }
        // mending widens tolerances where it finds the faces, so it works on a copy
        let (mut was, mut copies, mut hist) = (Vec::new(), Vec::new(), History::new());
        let mut spread = (DVec3::INFINITY, DVec3::NEG_INFINITY);
        for b in bodies {
            let (s, fs, _) = self.body_faces_edges(*b)?;
            was.extend(fs);
            let (lo, hi) = self.bounds(*b)?;
            spread = (spread.0.min(lo), spread.1.max(hi));
            let c = ogeom::algo::copied(&mut self.model, &s).map_err(err)?;
            hist = if copies.is_empty() { c.history } else { hist.joined(c.history) };
            copies.push(c.shape);
        }
        let start = if copies.len() == 1 { copies.remove(0) } else { ogeom::algo::make_compound(&mut self.model, &copies).map_err(err)?.shape };
        let mut did = Vec::new();
        let mut first = start.clone();
        let mut turned = 0;
        if let Some((s, h, n)) = self.turn_faces(&start)? {
            hist = hist.then(&h);
            first = s;
            turned += n;
        }
        let fixed = ogeom::heal::fix_shape(&mut self.model, &first, T).map_err(err)?;
        hist = hist.then(&fixed.history);
        let mut shape = fixed.shape;
        let r = &fixed.report;
        let mut say = |n: usize, one: &str, many: &str| {
            if n > 0 {
                did.push(if n == 1 { one.to_string() } else { format!("{n} {many}") });
            }
        };
        say(r.wires_reordered, "the edges round a face put in order", "faces had their edges put in order");
        say(r.edges_collapsed + r.gap_vertices_merged, "a gap or speck between two edges closed", "gaps or specks between edges closed");
        say(r.lacking_edges_made + r.pole_edges_made, "a missing edge made", "missing edges made");
        say(r.edges_trimmed, "an edge fitted to its face", "edges fitted to their faces");
        say(r.tails_stripped + r.notches_cut, "a stray tail cut off", "stray tails cut off");
        say(r.small_wires_removed, "a hole of no size removed", "holes of no size removed");
        say(r.crossings_trimmed + r.faces_split_at_crossings, "an outline that crossed itself put right", "outlines that crossed themselves put right");
        say(r.natural_bounds_made + r.natural_bounds_marked, "a face with no outline given one", "faces with no outline given one");
        say(r.pcurve_gaps_stated + r.curve_ends_stated + r.free_gaps_stated, "a small misfit allowed for", "small misfits allowed for");

        let open = |k: &Self, s: &Shape| ogeom::heal::free_bounds(&k.model, s).map_err(err);
        let loose = |b: &ogeom::heal::FreeBounds| b.closed.iter().chain(&b.open).map(Vec::len).sum::<usize>();
        let before = open(self, &start)?;
        let mut rims = open(self, &shape)?;
        let mut faces = self.faces_of(&shape)?;
        let was_solid = self.has_solid(&start) || matches!(self.model.kind_of(&start), Ok(ShapeType::Solid));
        let mut shells = Vec::new();
        if !(rims.is_empty() && was_solid) {
            // sewn within the gap asked for, then again with the openings covered
            for round in 0..2 {
                if round == 1 {
                    let mut covers = Vec::new();
                    let mut flat: Vec<(Frame3, Vec<Vec<Shape>>)> = Vec::new();
                    for ring in rims.closed.iter().filter(|_| close) {
                        if self.lid_folds(&faces, ring)? {
                            continue;
                        }
                        let Some(p) = self.ring_plane(ring, (spread.0 + spread.1) / 2.0)? else { continue };
                        let n = p.x.cross(p.y);
                        match flat.iter_mut().find(|(q, _)| q.x.cross(q.y).cross(n).length() < 1e-6 && (q.origin - p.origin).dot(n).abs() < 1e-5) {
                            Some((_, with)) => with.push(ring.clone()),
                            None => flat.push((p, vec![ring.clone()])),
                        }
                    }
                    for (p, rings) in flat {
                        covers.extend(self.lids(p, &rings)?);
                    }
                    if covers.is_empty() {
                        break;
                    }
                    say_more(&mut did, covers.len(), "a flat opening closed", "flat openings closed");
                    faces.extend(covers);
                }
                let sewn = ogeom::algo::sew_within(&mut self.model, &faces, gap.max(0.0), T).map_err(err)?;
                hist = hist.then(&sewn.history);
                shells = sewn.shells.clone();
                shape = if let [one] = &shells[..] { one.clone() } else { ogeom::algo::make_compound(&mut self.model, &shells).map_err(err)?.shape };
                rims = open(self, &shape)?;
                faces = self.faces_of(&shape)?;
                if round == 0 {
                    let gone = loose(&before).saturating_sub(loose(&rims));
                    say_more(&mut did, gone / 2, "a pair of edges sewn together", "pairs of edges sewn together");
                }
            }
            let (mut shut, mut rest) = (Vec::new(), Vec::new());
            for s in &shells {
                if ogeom::algo::is_shell_closed(&self.model, s).map_err(err)? { shut.push(s.clone()) } else { rest.push(s.clone()) }
            }
            if !shut.is_empty() {
                let made = ogeom::heal::solids_from_shells(&mut self.model, &shut, T).map_err(err)?;
                hist = hist.then(&made.history);
                if rest.is_empty() {
                    shape = made.shape;
                } else {
                    rest.insert(0, made.shape);
                    shape = ogeom::algo::make_compound(&mut self.model, &rest).map_err(err)?.shape;
                }
                if !was_solid {
                    did.push("a closed skin made into a solid".into());
                }
            }
        }
        // which way a face looks can't be told before the skin is shut
        if let Some((s, h, n)) = self.turn_faces(&shape)? {
            hist = hist.then(&h);
            shape = s;
            turned += n;
        }
        say_more(&mut did, turned + fixed.report.faces_turned, "a face turned the right way out", "faces turned the right way out");
        let lineage = self.lineage(&shape, &hist, &was, &[])?;
        let body = self.intern_body(&shape)?;
        let solid = !self.is_sheet(body) && rims.is_empty();
        let left = self.check(body)?;
        Ok((OpOut { body, lineage, warnings: vec![] }, Mended { did, left, openings: rims.closed.len() + rims.open.len(), solid }))
    }

    fn fill(&mut self, sides: &[FillSide], curves: &[(Frame3, Vec<PSeg>)], points: &[DVec3]) -> KResult<OpOut> {
        use ogeom::algo::FillBoundary;
        use ogeom::geom::Continuity;
        if sides.is_empty() {
            return Err(KernelError::Invalid("pick the edges around the opening".into()));
        }
        let mut inside = Vec::new();
        for (fr, chain) in curves {
            inside.extend(self.loop_edges(&fr.normalized(), chain)?.0);
        }
        for at in points {
            inside.push(ogeom::algo::make_vertex(&mut self.model, p(*at)).shape);
        }
        let touching = sides.iter().all(|s| s.how == Meeting::Touch);
        if touching && inside.is_empty() && let Some(out) = self.flat_cap(&sides.iter().map(|s| (s.body, s.edge)).collect::<Vec<_>>())? {
            return Ok(out);
        }
        let beside = self.beside(sides)?;
        let mut given = Vec::new();
        for s in sides {
            let edge = self.shape(s.edge)?.clone();
            let support = beside[given.len()].map(|f| self.shape(f).cloned()).transpose()?;
            let continuity = match s.how {
                _ if support.is_none() => Continuity::C0,
                Meeting::Touch => Continuity::C0,
                Meeting::Tangent => Continuity::G1,
                Meeting::Curvature => Continuity::G2,
            };
            given.push(FillBoundary { edge, continuity, support });
        }
        let filled = ogeom::algo::make_filling_n(&mut self.model, &given, &inside, 1e-3, T).map_err(|e| {
            let m = e.to_string();
            let say = if m.contains("lies outside the hole") {
                "a point or curve to pass through lies outside the opening"
            } else if m.contains("places no interior constraints") {
                "this opening cannot be patched smoothly and through points or curves as well; let the patch only touch its edges, or leave out what it passes through"
            } else if m.contains("chain into one") || m.contains("does not close") {
                "the edges do not close an opening: pick the rest of the edges around it"
            } else if m.contains("misses its tolerance") && sides.iter().any(|s| s.how == Meeting::Curvature) {
                "no patch was found that bends with its faces here; let it be tangent to them instead"
            } else {
                return err(e);
            };
            KernelError::Invalid(say.into())
        })?;
        let mut warnings = Vec::new();
        let gap = filled.sides.iter().map(|s| s.gap).fold(0.0, f64::max);
        if gap > 1e-4 {
            warnings.push(format!("the patch stands up to {gap:.4} mm off its edges"));
        }
        if filled.constraint_gap > 1e-3 {
            warnings.push(format!("the patch passes {:.4} mm beside what it should go through", filled.constraint_gap));
        }
        let angle = filled.sides.iter().zip(&given).filter(|(_, g)| g.continuity != Continuity::C0).filter_map(|(s, _)| s.angle).fold(0.0, f64::max);
        if angle > 2e-3 {
            warnings.push(format!("the patch leaves its faces at up to {:.2} degrees", angle.to_degrees()));
        }
        let bend = filled.sides.iter().zip(&given).filter(|(_, g)| g.continuity == Continuity::G2).filter_map(|(s, _)| s.curvature).fold(0.0, f64::max);
        if bend > 5e-3 {
            warnings.push(format!("the patch bends otherwise than its faces at its edges, by up to {bend:.4} per mm"));
        }
        let shape = filled.built.shape.clone();
        let mut lineage = Lineage::default();
        for f in self.faces_of(&shape)? {
            let h = self.intern(&f);
            lineage.faces.push((h, vec![Parent::Role("fill".into())]));
        }
        let body = self.intern_body(&shape)?;
        Ok(OpOut { body, lineage, warnings })
    }

    fn ruled(&mut self, sides: &[FillSide], way: RuledAlong, distance: f64, angle: f64, mitred: bool) -> KResult<Vec<OpOut>> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        if sides.is_empty() {
            return Err(bad("pick the edges for the surface to stand on"));
        }
        if !(distance > 0.0 && distance.is_finite()) {
            return Err(bad("the distance must be positive"));
        }
        let beside = self.beside(sides)?;
        let strips: Vec<Strip> = sides.iter().zip(beside).map(|(s, f)| self.strip(s, f, way, angle)).collect::<KResult<_>>()?;
        // where each strip's far side starts and ends, moved on or back to a mitre at corners
        let mut far: Vec<[DVec3; 2]> = strips.iter().map(|s| [0, STEPS].map(|i| s.at[i] + s.off[i] * distance)).collect();
        let mut wedges = Vec::new();
        let end = |k: usize| [0, STEPS][k];
        for i in 0..strips.len() {
            for a in 0..2 {
                let p0 = strips[i].at[end(a)];
                if (strips[i].at[0] - strips[i].at[STEPS]).length() < 1e-6 {
                    continue;
                }
                let mates: Vec<(usize, usize)> = (0..strips.len())
                    .filter(|j| *j != i && (strips[*j].at[0] - strips[*j].at[STEPS]).length() > 1e-6)
                    .flat_map(|j| [(j, 0), (j, 1)])
                    .filter(|(j, b)| (strips[*j].at[end(*b)] - p0).length() < 1e-5)
                    .collect();
                let (j, b) = match mates[..] {
                    [] => continue,
                    [m] => m,
                    _ => return Err(bad("more than two of the edges meet at one corner; take them in two goes")),
                };
                let (d1, d2) = (strips[i].off[end(a)], strips[j].off[end(b)]);
                if j < i || (d1 - d2).length() * distance < 1e-5 {
                    continue;
                }
                // away from the corner, along each strip
                let w = |k: usize, e: usize| strips[k].run[end(e)] * if e == 0 { 1.0 } else { -1.0 };
                let (w1, w2) = (w(i, a), w(j, b));
                let into = d2.dot(w1) > 1e-9 || d1.dot(w2) > 1e-9;
                if into || mitred {
                    if !(strips[i].flat() && strips[j].flat()) {
                        return Err(bad(if into { "strips run into each other at a corner with a curved edge; take the edges one at a time" } else { "only corners between straight edges can be mitred; let them be rounded" }));
                    }
                    let (q1, q2) = (p0 + d1 * distance, p0 + d2 * distance);
                    let (c, gap) = (w1.dot(w2), q2 - q1);
                    let den = 1.0 - c * c;
                    if den < 1e-12 {
                        return Err(bad("the strips at a corner never meet, so it cannot be mitred"));
                    }
                    let s1 = (gap.dot(w1) - c * gap.dot(w2)) / den;
                    let s2 = (c * gap.dot(w1) - gap.dot(w2)) / den;
                    let (m1, m2) = (q1 + w1 * s1, q2 + w2 * s2);
                    if (m1 - m2).length() > 1e-5 {
                        return Err(bad("the strips at a corner pass each other by, so it cannot be mitred"));
                    }
                    far[i][a] = m1;
                    far[j][b] = m1;
                } else {
                    wedges.push((p0, d1, d2, strips[i].facing[end(a)] + strips[j].facing[end(b)]));
                }
            }
        }
        let mut faces: Vec<(Shape, String)> = Vec::new();
        for (k, (s, f)) in strips.iter().zip(&far).enumerate() {
            let new = self.strip_face(s, *f, distance)?;
            // it faces as its edge's face does
            let i = face_info_of(&self.model, Some(&self.measured), &new)?;
            let near = (0..=STEPS).min_by(|a, b| {
                let d = |k: usize| (s.at[k] + s.off[k] * (distance / 2.0) - i.point).length();
                d(*a).total_cmp(&d(*b))
            }).unwrap_or(0);
            faces.push((if i.normal.dot(s.facing[near]) < 0.0 { new.reversed() } else { new }, format!("ruled{}", k + 1)));
        }
        for (k, (o, d1, d2, up)) in wedges.into_iter().enumerate() {
            let turn = d1.angle_between(d2);
            let y = (d2 - d1 * d1.dot(d2)).normalize_or_zero();
            if y == DVec3::ZERO {
                return Err(bad("the strips at a corner stand back to back; mitre it or take the edges one at a time"));
            }
            let fr = Frame3 { origin: o, x: d1, y };
            let (a, b) = (DVec2::new(distance, 0.0), DVec2::new(distance * turn.cos(), distance * turn.sin()));
            let new = self.flat_face(&fr, &[
                PSeg::Line { a: DVec2::ZERO, b: a, tag: 0 },
                PSeg::Arc { c: DVec2::ZERO, r: distance, a0: 0.0, a1: turn, tag: 1 },
                PSeg::Line { a: b, b: DVec2::ZERO, tag: 2 },
            ])?;
            let i = face_info_of(&self.model, Some(&self.measured), &new)?;
            faces.push((if i.normal.dot(up) < 0.0 { new.reversed() } else { new }, format!("corner{}", k + 1)));
        }
        let shapes: Vec<Shape> = faces.iter().map(|f| f.0.clone()).collect();
        let sewn = ogeom::algo::sew_within(&mut self.model, &shapes, 1e-5, T).map_err(err)?;
        let mut out = Vec::new();
        for shell in &sewn.shells {
            let mut lineage = Lineage::default();
            for f in self.faces_of(shell)? {
                let of = faces.iter().find(|(o, _)| o.is_same(&f) || sewn.history.modified(o).iter().any(|m| m.is_same(&f)));
                let h = self.intern(&f);
                lineage.faces.push((h, of.map(|(_, n)| Parent::Role(n.clone())).into_iter().collect()));
            }
            let body = self.intern_body(shell)?;
            out.push(OpOut { body, lineage, warnings: vec![] });
        }
        Ok(out)
    }

    fn untrim(&mut self, body: BodyH, faces: &[FaceH], only: &[EdgeH], holes: bool, outside: bool, grow: f64) -> KResult<OpOut> {
        let bad = |t: &str| KernelError::Invalid(t.into());
        let (s0, fs, _) = self.body_faces_edges(body)?;
        let baked = ogeom::algo::baked_where_placed(&mut self.model, &s0, T).map_err(err)?;
        let now = |s: &Shape| baked.history.modified(s).first().cloned().unwrap_or_else(|| s.clone());
        let only: Vec<SameKey> = only.iter().map(|e| Ok(SameKey(now(self.shape(*e)?)))).collect::<KResult<_>>()?;
        let mut rs = ogeom::algo::Reshape::new();
        let mut opened = 0;
        for h in faces {
            let f = now(self.shape(*h)?);
            let wires = self.model.children_of(&f.oriented(ogeom::topo::Orientation::Forward)).map_err(err)?;
            let Some((outer, inner)) = wires.split_first() else { continue };
            let takes = |me: &Self, w: &Shape, kind: bool| -> KResult<bool> {
                let es = me.edges_of(w)?;
                if !(if only.is_empty() { kind } else { es.iter().any(|e| only.contains(&SameKey(e.clone()))) }) {
                    return Ok(false);
                }
                for e in &es {
                    if ogeom::topo::ancestors_of(&me.model, &baked.shape, e, ShapeType::Face).map_err(err)?.len() != 1 {
                        return Err(bad("another face is joined on there: only free edges can be untrimmed (Unstitch the body first)"));
                    }
                }
                Ok(true)
            };
            let mut kept = Vec::new();
            for w in inner {
                if takes(self, w, holes)? {
                    opened += 1;
                } else {
                    kept.push(w.clone());
                }
            }
            let data = self.model.node(&f).and_then(|n| n.data().as_face().cloned()).ok_or_else(|| bad("not a face"))?;
            let new = if takes(self, outer, outside)? {
                opened += 1;
                self.whole_face(&f, data.surface, &kept, grow)?
            } else if kept.len() < inner.len() {
                let mut ws = vec![outer.clone()];
                ws.extend(kept);
                ogeom::algo::make_face_on(&mut self.model, data.surface, &ws, T).map_err(err)?.shape
            } else {
                continue;
            };
            // it faces as it did
            rs.replace(&f, new.oriented(f.orientation()));
        }
        if opened == 0 {
            return Err(bad(if only.is_empty() { "there is nothing to fill: these faces have no such opening" } else { "these edges go round no opening of the faces" }));
        }
        let applied = rs.apply(&mut self.model, &baked.shape).map_err(err)?;
        let history = baked.history.then(&applied.history);
        self.finish(Built { shape: applied.shape, history }, &fs, &[])
    }

    fn solids(&mut self, body: BodyH) -> KResult<Vec<OpOut>> {
        let s = self.shape(body)?.clone();
        let solids = explore_unique(&self.model, &s, ShapeType::Solid).map_err(err)?;
        let parts = if solids.len() <= 1 { vec![s] } else { solids };
        let mut out = Vec::new();
        for p in parts {
            let b = self.intern_body(&p)?;
            let mut lineage = Lineage::default();
            for f in self.faces_of(&p)? {
                let h = self.intern(&f);
                lineage.faces.push((h, vec![Parent::Face(h)]));
            }
            out.push(OpOut { body: b, lineage, warnings: vec![] });
        }
        Ok(out)
    }

    fn unstitch(&mut self, body: BodyH) -> KResult<Vec<OpOut>> {
        let (_, fs, _) = self.body_faces_edges(body)?;
        let mut out = Vec::new();
        for (f, h) in fs {
            let copy = ogeom::algo::copied(&mut self.model, &f).map_err(err)?;
            let c = copy.shape.clone();
            let mut lineage = Lineage::default();
            for g in self.faces_of(&c)? {
                let gh = self.intern(&g);
                lineage.faces.push((gh, vec![Parent::Face(h)]));
            }
            let b = self.intern_body(&c)?;
            out.push(OpOut { body: b, lineage, warnings: vec![] });
        }
        Ok(out)
    }

    fn reverse(&mut self, body: BodyH) -> KResult<OpOut> {
        let (_, fs, _) = self.body_faces_edges(body)?;
        // each face turned round, gathered back into one shell
        let flipped: Vec<Shape> = fs.iter().map(|(f, _)| f.reversed()).collect();
        let r = if flipped.len() == 1 { flipped[0].clone() } else { ogeom::algo::make_shell(&mut self.model, &flipped).map_err(err)?.shape };
        let mut lineage = Lineage::default();
        for f in self.faces_of(&r)? {
            let h = self.intern(&f);
            let key = SameKey(f.clone());
            let parents = fs
                .iter()
                .filter(|(o, _)| SameKey(o.clone()) == key || SameKey(o.reversed()) == key)
                .map(|(_, oh)| Parent::Face(*oh))
                .collect();
            lineage.faces.push((h, parents));
        }
        let body = self.intern_body(&r)?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn split_faces_by(&mut self, body: BodyH, faces: &[FaceH], by: &FaceCut) -> KResult<OpOut> {
        if let Ok(out) = self.divide_by(body, faces, by, true)
            && self.check(out.body)?.is_empty()
        {
            return Ok(out);
        }
        self.divide_by(body, faces, by, false)
    }

    fn split_faces(&mut self, body: BodyH, faces: &[FaceH], plane: &Frame3, chains: &[Vec<PSeg>], along: Option<DVec3>) -> KResult<OpOut> {
        let said = self.mended.len();
        let why = match self.split_by_curves(body, faces, plane, chains, along) {
            Err(why @ KernelError::Failed(_)) => why,
            Ok(mut out) => {
                if let Some(d) = along
                    && self.crossed_again(&out, faces, plane, chains, d)
                {
                    out.warnings.push(AGAIN.into());
                }
                return Ok(out);
            }
            Err(why) => return Err(why),
        };
        // A curve carried along a line turns back on a bent face where that stands upright to it, and was given up there:
        // then the faces are cut by the curve swept along that line, which follows it round.
        self.mended.truncate(said);
        let Some(d) = along else { return Err(why) };
        let out = self.split_by_swept_curves(body, faces, plane, chains, d).map_err(|_| why)?;
        self.now_right(FOLLOWED);
        Ok(out)
    }

    fn split_faces_round(&mut self, body: BodyH, faces: &[FaceH], plane: &Frame3, chains: &[Vec<PSeg>], along: Option<DVec3>) -> KResult<OpOut> {
        let said = self.mended.len();
        let out = self.split_faces(body, faces, plane, chains, along)?;
        if let Some(d) = along
            && self.ends_at_the_side(&out, faces, d)
            && let Ok(whole) = self.split_by_swept_curves(body, faces, plane, chains, d)
        {
            self.mended.truncate(said);
            return Ok(whole);
        }
        Ok(out)
    }

    fn silhouette_points(&self, body: BodyH, dir: DVec3) -> KResult<Vec<DVec3>> {
        let mut out = Vec::new();
        for s in ogeom::hlr::exact::silhouettes(&self.model, self.shape(body)?, v3(dir), T).map_err(err)? {
            let line = ogeom::mesh::discretize(&s.curve, s.range, Deflection { chord: 0.01, angular: 0.1, min_segments: 4, ..Deflection::default() }, T).map_err(err)?;
            out.extend(line.points.into_iter().map(g));
        }
        Ok(out)
    }

    fn split_silhouette(&mut self, body: BodyH, dir: DVec3) -> KResult<OpOut> {
        // a ring's pieces may not go together again across its seams: then they stay apart
        if let Ok(out) = self.divide_at_silhouette(body, dir, true) {
            if self.check(out.body)?.is_empty() {
                return Ok(out);
            }
        }
        self.divide_at_silhouette(body, dir, false)
    }

    fn split_by_faces(&mut self, body: BodyH, faces: &[FaceH]) -> KResult<[OpOut; 2]> {
        let why = match self.split_by_sweep(body, faces) {
            Err(why @ (KernelError::Failed(_) | KernelError::Invalid(_) | KernelError::Unsupported(_))) => why,
            done => return done,
        };
        // Where no direction crosses the surface once only, or the sides of the sweep are in the way whichever it takes.
        self.split_by_folded(body, faces).map_err(|e| if matches!(why, KernelError::Invalid(_)) { why } else { e })
    }

    fn extend(&mut self, body: BodyH, edges: &[EdgeH], length: f64, natural: bool) -> KResult<OpOut> {
        if !(length > 0.0 && length.is_finite()) {
            return Err(KernelError::Invalid("the extension must be positive".into()));
        }
        if edges.is_empty() {
            return Err(KernelError::Invalid("no edges to extend".into()));
        }
        let (s0, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = edges.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        let mode = if natural {
            ogeom::algo::Extension::Natural
        } else {
            ogeom::algo::Extension::Linear { continuity: ogeom::geom::Continuity::G1 }
        };
        let mut cur = s0;
        let mut hist: Option<History> = None;
        for e0 in picked {
            // the edge as it stands in the shape so far
            let e = match &hist {
                None => e0.clone(),
                Some(h) => h.modified(&e0).first().cloned().unwrap_or(e0.clone()),
            };
            let faces = ogeom::topo::ancestors_of(&self.model, &cur, &e, ShapeType::Face).map_err(err)?;
            if faces.len() != 1 {
                return Err(KernelError::Invalid(
                    "only free edges of a surface can be extended (this edge is shared by two faces, or is not on the body)".into(),
                ));
            }
            let grown = ogeom::algo::extend_face(&mut self.model, &faces[0], &e, length, mode, T).map_err(|x| {
                let m = x.to_string();
                if m.contains("curved parameter line") {
                    KernelError::Unsupported(
                        "a tangent extension of a cylinder, cone, sphere or torus across its curved direction; use Natural there".into(),
                    )
                } else {
                    err(x)
                }
            })?;
            let mut rs = ogeom::algo::Reshape::new();
            rs.replace(&faces[0], grown.shape.clone());
            let applied = rs.apply(&mut self.model, &cur).map_err(err)?;
            let step = grown.history.then(&applied.history);
            hist = Some(match hist {
                None => step,
                Some(h) => h.then(&step),
            });
            cur = applied.shape;
        }
        let built = Built { shape: cur, history: hist.unwrap_or_default() };
        self.finish(built, &fs, &es)
    }

    fn is_sheet(&self, body: BodyH) -> bool {
        match self.shape(body) {
            Ok(s) => !matches!(self.model.kind_of(s), Ok(ShapeType::Solid) | Ok(ShapeType::CompSolid)) && !self.has_solid(s),
            Err(_) => false,
        }
    }

    fn offset_body(&mut self, body: BodyH, distance: f64, rounded: bool) -> KResult<OpOut> {
        let (s, fs, es) = self.body_faces_edges(body)?;
        let join = if rounded { ogeom::offset::Join::Arc } else { ogeom::offset::Join::Intersection };
        let built = self.or_in_one_piece(&s, &[], |m, s, _| ogeom::offset::offset_shape_with(m, s, distance, join, T))?;
        let out = self.finish(built, &fs, &es)?;
        let out = if rounded { self.without_used_up(out)? } else { out };
        self.unfolded(out)
    }

    fn text_solid(&mut self, plane: &Frame3, text: &str, height: f64, stroke: f64, depth: f64) -> KResult<OpOut> {
        if text.trim().is_empty() {
            return Err(KernelError::Invalid("the text is empty".into()));
        }
        let fr = plane.normalized();
        let faces = ogeom::offset::make_text_faces(&mut self.model, text, &frame(&fr)?, height, stroke, T).map_err(err)?;
        let n = fr.z().normalize() * depth;
        let built = ogeom::algo::make_prism(&mut self.model, &faces.shape, v3(n), T).map_err(err)?;
        self.finish(built, &[], &[])
    }

    fn project_view(&mut self, bodies: &[BodyH], toward_eye: DVec3, up: DVec3) -> KResult<Vec<ViewCurve>> {
        let shapes: Vec<Shape> = bodies.iter().map(|b| self.shape(*b).cloned()).collect::<KResult<_>>()?;
        let shape = if shapes.len() == 1 {
            shapes[0].clone()
        } else {
            ogeom::algo::make_compound(&mut self.model, &shapes).map_err(err)?.shape
        };
        let view = ogeom::hlr::View::looking(v3(-toward_eye), v3(up), T).map_err(err)?;
        let d = ogeom::hlr::project(&self.model, &shape, &view, Deflection { chord: 0.02, angular: 0.1, ..Deflection::default() }, T).map_err(err)?;
        self.view_curves(&shape, &d, toward_eye)
    }

    fn section_bodies(&mut self, bodies: &[BodyH], plane: &Frame3, bands: &[CutBand]) -> KResult<(Vec<Vec<Vec<DVec2>>>, Vec<ViewCurve>)> {
        let fr = plane.normalized();
        let n = fr.z();
        let fine = Deflection { chord: 0.02, angular: 0.1, ..Deflection::default() };
        let (mut cuts, mut left) = (Vec::new(), Vec::new());
        for b in bodies {
            let s = self.shape(*b)?.clone();
            // how far it reaches either side of the plane, and along it
            let m = self.tessellate(*b, Quality::default())?;
            let (mut low, mut high, mut far) = (DVec3::INFINITY, DVec3::NEG_INFINITY, 1.0f64);
            for p in &m.positions {
                let d = DVec3::from(p.map(|v| v as f64)) - fr.origin;
                let d = DVec3::new(d.dot(fr.x), d.dot(fr.y), d.dot(n));
                (low, high, far) = (low.min(d), high.max(d), far.max(d.abs().max_element()));
            }
            far = bands.iter().filter_map(|b| b.2).fold(far, |f, z| f.max(z.abs())) * 2.0 + 10.0;
            let here: Vec<CutBand> = bands.iter().filter(|b| b.1 > low.x + 1e-4 && b.0 < high.x - 1e-4).map(|b| (b.0.max(-far), b.1.min(far), b.2)).collect();
            if here.iter().all(|b| b.2.is_some_and(|z| low.z >= z - 1e-4)) {
                // all of it stands in front
                cuts.push(vec![]);
                continue;
            }
            // runs of bands next to each other that take something away
            let mut runs: Vec<Vec<(f64, f64, f64)>> = Vec::new();
            for &(a, b, z) in &here {
                let Some(z) = z.filter(|z| high.z > z + 1e-4) else { continue };
                match runs.last_mut().filter(|r| r.last().is_some_and(|l| l.1 == a)) {
                    Some(r) => r.push((a, b, z)),
                    None => runs.push(vec![(a, b, z)]),
                }
            }
            let mut rest = s;
            for r in &runs {
                rest = self.cut_steps(&rest, &fr, r, far)?;
            }
            cuts.push(if runs.is_empty() { vec![] } else { self.faces_at(&rest, &fr, &runs.concat(), fine)? });
            if !self.faces_of(&rest)?.is_empty() {
                left.push(rest);
            }
        }
        if left.is_empty() {
            return Ok((cuts, vec![]));
        }
        // what remains is drawn together, so one part can hide another
        let shape = if left.len() == 1 { left.remove(0) } else { ogeom::algo::make_compound(&mut self.model, &left).map_err(err)?.shape };
        let view = ogeom::hlr::View::looking(v3(-n), v3(fr.y), T).map_err(err)?;
        let d = ogeom::hlr::project(&self.model, &shape, &view, fine, T).map_err(err)?;
        Ok((cuts, self.view_curves(&shape, &d, n)?))
    }

    fn mesh_to_brep(&mut self, positions: &[DVec3], triangles: &[[usize; 3]], merge: bool) -> KResult<OpOut> {
        let pts: Vec<Point> = positions.iter().map(|v| p(*v)).collect();
        let mut made = None;
        if merge && let Some(f) = facets::together(positions, triangles).map_err(err)? {
            made = ogeom::algo::make_faceted_solid_with_holes(&mut self.model, &pts, &f.rings, &f.planes, T).map(|b| b.0.shape).ok();
            if f.straight && let Some(s) = &made {
                made = ogeom::heal::merge_edges(&mut self.model, s, T).map(|b| b.0.shape).ok();
            }
            // (stopped, and not in need of the other way)
            ogeom::core::progress::checkpoint().map_err(err)?;
        }
        let shape = match made {
            Some(s) => s,
            None => {
                let rings: Vec<Vec<usize>> = triangles.iter().map(|t| t.to_vec()).collect();
                let (built, _) = ogeom::algo::make_faceted_solid(&mut self.model, &pts, &rings, &[], T).map_err(err)?;
                if merge { ogeom::heal::unify_same_domain(&mut self.model, &built.shape, T).map_err(err)?.0.shape } else { built.shape }
            }
        };
        let body = self.intern_body(&shape)?;
        let faces = self.faces(body)?;
        Ok(OpOut { body, lineage: Lineage { faces: faces.into_iter().map(|f| (f, vec![])).collect() }, warnings: vec![] })
    }

    fn patchwork(&mut self, of: &construct_geom::Patchwork) -> KResult<OpOut> {
        use ogeom::math::{ControlGrid, KnotVector, Point2};
        let knots = |spans: usize| KnotVector::new((0..spans + 7).map(|i| (i as f64 - 3.0).clamp(0.0, spans as f64)).collect(), 3).map_err(err);
        self.model.begin_operation();
        let points: Vec<Shape> = of.points.iter().map(|q| self.model.add_vertex(ogeom::topo::VertexData::new_in(p(*q), T))).collect();
        let mut edges = Vec::with_capacity(of.curves.len());
        for (ends, ctrl) in &of.curves {
            let spans = ctrl.len().checked_sub(3).filter(|s| *s > 0).ok_or_else(|| KernelError::Invalid("a curve of a patch has too few points".into()))?;
            let [a, b] = ends.map(|e| points.get(e));
            let (Some(a), Some(b)) = (a, b) else { return Err(KernelError::Invalid("a curve of a patch ends nowhere".into())) };
            // a straight one run through evenly is a line
            let (from, to) = (ctrl[0], ctrl[ctrl.len() - 1]);
            let long = from.distance(to);
            let even = |i: usize| (0..3).map(|k| (i as f64 - k as f64).clamp(0.0, spans as f64)).sum::<f64>() / 3.0 / spans as f64;
            let straight = long > 1e-6 && ctrl.iter().enumerate().all(|(i, c)| c.distance(from.lerp(to, even(i))) < 1e-9);
            let (curve, end) = if straight {
                (Curve::from(ogeom::geom::LineCurve::segment(p(from), p(to), T).map_err(err)?), long)
            } else {
                (Curve::BSpline(ogeom::geom::BSplineCurve::new(knots(spans)?, ctrl.iter().map(|c| p(*c)).collect(), T).map_err(err)?), spans as f64)
            };
            edges.push((ogeom::algo::make_edge_between(&mut self.model, curve, (0.0, end), a, b, T).map_err(err)?.shape, end, straight));
        }
        let mut used = vec![0; edges.len()];
        let mut faces = Vec::with_capacity(of.faces.len());
        for f in &of.faces {
            let ([l, w], [mu, mv]) = (f.spans.map(|s| s + 3), f.spans.map(|s| s as f64));
            if f.net.len() != l * w {
                return Err(KernelError::Invalid("a patch has too few points or too many".into()));
            }
            let grid = ControlGrid::new(f.net.iter().map(|c| p(*c)).collect(), l, w).map_err(err)?;
            // a flat one is a plane, whatever it does within itself
            let area: DVec3 = {
                let at = |i: usize, j: usize| f.net[i * w + j];
                let rim: Vec<DVec3> = (0..l - 1).map(|k| at(k, 0)).chain((0..w - 1).map(|k| at(l - 1, k))).chain((1..l).rev().map(|k| at(k, w - 1))).chain((1..w).rev().map(|k| at(0, k))).collect();
                (1..rim.len() - 1).map(|k| (rim[k] - rim[0]).cross(rim[k + 1] - rim[0])).sum()
            };
            let flat = area.try_normalize().filter(|n| f.net.iter().all(|q| (*q - f.net[0]).dot(*n).abs() < 1e-9));
            let plane = match flat {
                Some(n) => {
                    let x = n.any_orthonormal_vector();
                    Some(Frame3 { origin: f.net[0], x, y: n.cross(x) })
                }
                None => None,
            };
            let surface = match &plane {
                Some(fr) => ogeom::geom::SurfaceGeometry::Plane(ogeom::geom::PlaneSurface::new(ogeom::math::Plane::new(frame(fr)?))),
                None => ogeom::geom::SurfaceGeometry::BSpline(ogeom::geom::BSplineSurface::new(knots(f.spans[0])?, knots(f.spans[1])?, &grid, T).map_err(err)?),
            };
            let id = self.model.geometry_mut().add_surface(surface);
            let corner = [Point2::new(0.0, 0.0), Point2::new(mu, 0.0), Point2::new(mu, mv), Point2::new(0.0, mv)];
            let mut ring = Vec::with_capacity(4);
            for (k, (e, along)) in f.sides.iter().enumerate() {
                let (edge, long, straight) = edges.get(*e).ok_or_else(|| KernelError::Invalid("a patch has a side that is not there".into()))?.clone();
                let (a, b) = if *along { (corner[k], corner[(k + 1) % 4]) } else { (corner[(k + 1) % 4], corner[k]) };
                let line: ogeom::geom::PlanarCurve = match &plane {
                    Some(fr) => {
                        let on: Vec<Point2> = of.curves[*e].1.iter().map(|q| { let q = fr.to_local(*q); Point2::new(q.x, q.y) }).collect();
                        if straight {
                            ogeom::geom::Line2d::segment(on[0], on[on.len() - 1], T).map_err(err)?.into()
                        } else {
                            ogeom::geom::BSpline2d::new(knots(on.len() - 3)?, on, T).map_err(err)?.into()
                        }
                    }
                    // the line is run through by its length
                    None if straight => ogeom::geom::BSpline2d::new(KnotVector::new(vec![0.0, 0.0, long, long], 1).map_err(err)?, vec![a, b], T).map_err(err)?.into(),
                    None => ogeom::geom::Line2d::segment(a, b, T).map_err(err)?.into(),
                };
                ogeom::algo::build::attach_pcurve(&mut self.model, &edge, line, id, ogeom::topo::Location::identity(), (0.0, long)).map_err(err)?;
                ring.push(if *along { edge } else { edge.reversed() });
                used[*e] += 1;
            }
            let wire = ogeom::algo::make_wire(&mut self.model, &ring, T).map_err(err)?.shape;
            faces.push(ogeom::algo::build::make_face_on(&mut self.model, id, &[wire], T).map_err(err)?.shape);
        }
        let shell = ogeom::algo::make_shell(&mut self.model, &faces).map_err(err)?.shape;
        let shape = if used.iter().all(|n| *n == 2) { ogeom::algo::make_solid(&mut self.model, &[shell]).map_err(err)?.shape } else { shell };
        let body = self.intern_body(&shape)?;
        if !self.is_sheet(body) && let Some(m) = weigh::weigh(of) {
            // (inside out, the kernel turns it round, and is asked for all of it)
            if m.volume > 0.0 {
                if in_one_way(of) {
                    self.joined.insert(body);
                }
                self.known.insert(body, m);
            }
        }
        // a shell used the other way round has its faces so too
        let faces = self.faces(body)?;
        Ok(OpOut { body, lineage: Lineage { faces: faces.into_iter().map(|f| (f, vec![])).collect() }, warnings: vec![] })
    }

    fn blend(&mut self, from: &BlendSide, to: &BlendSide) -> KResult<OpOut> {
        self.blend_edges([from, to])
    }

    fn unify(&mut self, body: BodyH) -> KResult<OpOut> {
        let s = self.shape(body)?.clone();
        let mut was = Vec::new();
        for f in self.faces_of(&s)? {
            let h = self.intern(&f);
            was.push((f, h));
        }
        let (u, _) = ogeom::heal::unify_same_domain(&mut self.model, &s, T).map_err(err)?;
        let body = self.intern_body(&u.shape)?;
        let lineage = self.lineage(&u.shape, &u.history, &was, &[])?;
        Ok(OpOut { body, lineage, warnings: vec![] })
    }

    fn unfold(&mut self, body: BodyH, fixed_face: FaceH, k_factor: f64) -> KResult<(OpOut, Vec<FlatBend>)> {
        let s = self.shape(body)?.clone();
        let f = self.shape(fixed_face)?.clone();
        let u = ogeom::offset::unfold_sheet(&mut self.model, &s, &f, k_factor, T).map_err(err)?;
        let bends = u
            .bends
            .iter()
            .map(|b| FlatBend { angle: b.angle, inner_radius: b.inner_radius, lines: b.lines.map(|(a, c)| (g(a), g(c))) })
            .collect();
        let body = self.intern_body(&u.shape)?;
        let faces = self.faces(body)?;
        Ok((OpOut { body, lineage: Lineage { faces: faces.into_iter().map(|f| (f, vec![])).collect() }, warnings: vec![] }, bends))
    }

    fn export_iges(&mut self, bodies: &[(String, BodyH)]) -> KResult<String> {
        let mut doc = ogeom::doc::Document::over(self.model.clone());
        for (name, b) in bodies {
            doc.add_part(name.clone(), self.shape(*b)?.clone());
        }
        ogeom::io::write_iges(&doc, T).map_err(err)
    }

    fn import_iges(&mut self, text: &str) -> KResult<Vec<(String, BodyH)>> {
        self.left_out.clear();
        let imp = unbroken("IGES", || ogeom::io::read_iges(text, T))?;
        let named: Vec<(String, Shape)> = imp
            .solids
            .iter()
            .enumerate()
            .map(|(i, s)| (format!("Solid {}", i + 1), s.clone()))
            .chain(imp.sheets.iter().enumerate().map(|(i, s)| (format!("Surface {}", i + 1), s.clone())))
            .collect();
        if named.is_empty() {
            return Err(KernelError::Failed(format!("the IGES file contains no solids or surfaces ({} wires)", imp.wires.len())));
        }
        // trimmed and bounded surfaces, solids, shells and faces
        let shapes = ["type 143", "type 144", "type 186", "type 510", "type 514"];
        let unread: Vec<String> = imp.report.skipped.iter().filter(|(k, _)| shapes.iter().any(|s| *k == s || k.strip_prefix(s).is_some_and(|r| r.starts_with(' ')))).map(|(k, n)| format!("{n} of {k}")).collect();
        let mut notes = notes(&imp.report.warnings, &unread);
        notes.splice(0..0, iges_lines_missing(text));
        if !imp.wires.is_empty() {
            notes.push(format!("{} curves of the file were left out: only solids and surfaces are brought in", imp.wires.len()));
        }
        let out = self.absorb(imp.document.model(), named)?;
        self.left_out = notes;
        Ok(out)
    }
}

/// Runs a reader so that a fault in it is an error like any other: it is given nothing but the
/// text, so there is nothing it could leave half done.
fn unbroken<R>(what: &str, read: impl FnOnce() -> ogeom::core::OgeomResult<R>) -> KResult<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_else(|_| Err(ogeom::core::OgeomError::Construction(format!("the {what} reader broke down on this file").into()))).map_err(err)
}

/// What a reader reports, short enough to show: the first few warnings and how many more.
fn notes(warnings: &[String], unread: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if !unread.is_empty() {
        out.push(format!("part of the file could not be read, and something may be missing: {}", unread.join(", ")));
    }
    let mut once = std::collections::HashSet::new();
    let list: Vec<&String> = warnings.iter().filter(|w| once.insert(*w)).collect();
    out.extend(list.iter().take(5).map(|w| format!("the file was not read exactly: {w}")));
    if list.len() > 5 {
        out.push(format!("and {} more like it", list.len() - 5));
    }
    out
}

/// An IGES file ends with the number of lines in each of its sections: what is wrong where they
/// are not all there, such as a unit that is read as another.
fn iges_lines_missing(text: &str) -> Option<String> {
    let of = |l: &str| l.as_bytes().get(72).copied();
    let last = text.lines().rev().find(|l| of(l) == Some(b'T')).and_then(|l| l.get(..72));
    let Some(last) = last else { return Some("the file is cut short: its last line is missing".into()) };
    let says = |k: u8| last.as_bytes().chunks_exact(8).find(|c| c[0] == k).and_then(|c| std::str::from_utf8(&c[1..]).ok()?.trim().parse::<usize>().ok());
    [(b'S', "start"), (b'G', "global"), (b'D', "directory"), (b'P', "parameter")].into_iter().find_map(|(k, name)| {
        let (want, got) = (says(k)?, text.lines().filter(|l| of(l) == Some(k)).count());
        (want != got).then(|| format!("the file is damaged: its {name} section should have {want} lines and has {got}. Check the size and the number of bodies"))
    })
}

fn say_more(did: &mut Vec<String>, n: usize, one: &str, many: &str) {
    if n > 0 {
        did.push(if n == 1 { one.to_string() } else { format!("{n} {many}") });
    }
}

/// What a closed line keeps beyond an x, on the side `way` points to.
fn beyond(pts: &[DVec2], x: f64, way: f64) -> Vec<DVec2> {
    let off = |p: DVec2| (p.x - x) * way;
    let mut out = Vec::with_capacity(pts.len() + 2);
    for (i, &p) in pts.iter().enumerate() {
        let q = pts[(i + 1) % pts.len()];
        let (a, b) = (off(p), off(q));
        if a >= -1e-9 {
            out.push(p);
        }
        if (a > 1e-9 && b < -1e-9) || (a < -1e-9 && b > 1e-9) {
            out.push(p + (q - p) * (a / (a - b)));
        }
    }
    out
}

impl OgeomSession {
    /// The mass of a solid with only flat faces and straight edges, summed over its triangles:
    /// exact for those, and far quicker than integrating every face of a converted mesh.
    /// None for any other solid.
    fn flat_mass(&self, s: &Shape) -> KResult<Option<MassProps>> {
        for f in self.faces_of(s)? {
            let data = self.model.node(&f).and_then(|n| n.data().as_face().cloned());
            if !data.is_some_and(|d| matches!(self.model.geometry().surface(d.surface), Some(SurfaceGeometry::Plane(_)))) {
                return Ok(None);
            }
        }
        for e in self.edges_of(s)? {
            let data = self.model.node(&e).and_then(|n| n.data().as_edge().cloned());
            let straight = match data.as_ref().and_then(|d| d.curve3d()) {
                Some(ogeom::topo::EdgeRepr::Curve3d { curve, .. }) => matches!(self.model.geometry().curve(*curve), Some(Curve::Line(_))),
                _ => false,
            };
            if !straight {
                return Ok(None);
            }
        }
        let Ok(w) = ogeom::mesh::triangulate_with_faces(&self.model, s, Deflection::default(), None, T) else { return Ok(None) };
        let pts: Vec<DVec3> = w.mesh.positions.iter().map(|q| g(*q)).collect();
        Ok(triangles_mass(&pts, &w.mesh.triangles))
    }

    /// Copies shapes from another model into this session (through the native format, so
    /// nothing of the other model is shared) and bakes their placements.
    /// The annotations of a file on the bodies made from it. `placed` are those as the file has
    /// them, `made` as they are here; ogeom says what they are on, `figures` what they say.
    fn notes_of(&mut self, doc: &ogeom::doc::Document, placed: &[Shape], made: &[(String, BodyH)], figures: (Vec<stepfile::SizeFigures>, Vec<stepfile::ToleranceFigures>)) -> (StepNotes, Vec<String>) {
        // what each face and edge has become: the same in the order of its body, and in its place
        let mut now: HashMap<ogeom::topo::TShapeId, StepOn> = HashMap::new();
        for (was, (_, h)) in placed.iter().zip(made) {
            let Ok((_, fs, es)) = self.body_faces_edges(*h) else { continue };
            for (kind, list) in [(ShapeType::Face, fs), (ShapeType::Edge, es)] {
                let Ok(own) = explore_unique(doc.model(), was, kind) else { continue };
                if own.len() != list.len() {
                    continue;
                }
                for (a, (b, h)) in own.iter().zip(&list) {
                    let same = if kind == ShapeType::Face {
                        face_info_of(doc.model(), None, a).ok().zip(face_info_of(&self.model, Some(&self.measured), b).ok()).is_some_and(|(a, b)| a.kind == b.kind && a.centroid.distance(b.centroid) < 1e-4)
                    } else {
                        edge_info_of(doc.model(), a).ok().zip(edge_info_of(&self.model, b).ok()).is_some_and(|(a, b)| a.mid.distance(b.mid) < 1e-4)
                    };
                    if same {
                        now.entry(a.node()).or_insert(if kind == ShapeType::Face { StepOn::Face(*h) } else { StepOn::Edge(*h) });
                    }
                }
            }
        }
        let group = |items: &[ogeom::topo::TShapeId]| {
            let all: Vec<StepOn> = items.iter().filter_map(|i| now.get(i).copied()).collect();
            if all.is_empty() { Err("the face or edge it was on was not found".to_string()) } else { Ok(all) }
        };
        // (a feature may have several faces, such as the halves of a hole: one of them has it)
        let on = |items: &[ogeom::topo::TShapeId]| group(items).map(|g| g.iter().find(|i| matches!(i, StepOn::Face(_))).copied().unwrap_or(g[0]));
        let (mut out, mut left) = (StepNotes::default(), vec![]);
        let pmi = doc.pmi();
        for d in &pmi.datums {
            match on(&d.items) {
                Ok(on) => out.datums.push(StepDatum { letter: d.label.clone(), on }),
                Err(e) => left.push(format!("datum {}: {e}", d.label)),
            }
        }
        let (sizes, tolerances) = figures;
        if (sizes.len(), tolerances.len()) != (pmi.dimensions.len(), pmi.tolerances.len()) {
            left.push("its sizes and tolerances: their figures could not be told apart".into());
            return (out, left);
        }
        for (d, f) in pmi.dimensions.iter().zip(sizes) {
            let what = if d.name.is_empty() { "a size".to_string() } else { d.name.clone() };
            let made = d.features.iter().map(|g| group(g)).collect::<Result<Vec<_>, _>>().and_then(|on| {
                if let Some(odd) = f.odd {
                    return Err(format!("it has {odd}"));
                }
                if on.is_empty() || on.len() > 2 {
                    return Err("it is on nothing, or on more than two".into());
                }
                let value = f.value.ok_or("it has no figure")?;
                // (three places are usual)
                Ok(StepSize { what: d.name.clone(), value, angle: d.kind == ogeom::doc::MeasureKind::Angle, bounds: f.bounds, class: f.class, aside: f.aside, about: 0.51e-3 * f.unit, on })
            });
            match made {
                Ok(s) => out.sizes.push(s),
                Err(e) => left.push(format!("{what}: {e}")),
            }
        }
        for (t, f) in pmi.tolerances.iter().zip(tolerances) {
            let known = [ogeom::doc::MAXIMUM_MATERIAL, ogeom::doc::LEAST_MATERIAL];
            let more = t.modifiers.len() > 1 || t.modifiers.iter().any(|m| !known.contains(&m.as_str())) || t.datums.iter().any(|d| !d.modifiers.is_empty());
            let datums: Option<Vec<String>> = match f.datums {
                Some(own) if own.iter().all(|l| !l.is_empty()) => Some(own),
                Some(own) if own.len() == t.datums.len() => Some(own.into_iter().zip(&t.datums).map(|(l, d)| if l.is_empty() { d.label.clone() } else { l }).collect()),
                _ => None,
            };
            // (a round zone is about an axis: of a counterbore its wall has it, not its floor)
            // and of a drilled one its wall before its tip
            let round = |o: &StepOn, wall: bool| matches!(o, StepOn::Face(h) if self.face_info(*h).is_ok_and(|i| i.axis.is_some() && (!wall || i.kind == SurfaceKind::Cylinder)));
            let place = group(&t.items).and_then(|g| match g.iter().find(|o| round(o, true)).or_else(|| g.iter().find(|o| round(o, false))) {
                Some(o) if f.round => Ok(*o),
                _ => on(&t.items),
            });
            let made = place.and_then(|on| match f.odd {
                Some(odd) => Err(odd),
                // (one that ogeom could not read is missing without a word)
                None if datums.is_none() => Err("not all of its datums could be read".into()),
                None if more => Err("it has modifiers that are not known here".into()),
                None => Ok((on, f.size.ok_or("it has no figure in a unit known here")?)),
            });
            match made {
                Ok((on, size)) => out.tolerances.push(StepTolerance { name: t.name.clone(), kind: t.kind.clone(), size, round: f.round, condition: t.modifiers.first().cloned(), datums: datums.unwrap_or_default(), on }),
                Err(e) => left.push(format!("{}: {e}", t.kind.replace('_', " "))),
            }
        }
        (out, left)
    }

    fn absorb(&mut self, from: &Model, named: Vec<(String, Shape)>) -> KResult<Vec<(String, BodyH)>> {
        let shapes: Vec<Shape> = named.iter().map(|(_, s)| s.clone()).collect();
        let text = ogeom::io::native::write(
            from,
            &shapes,
            ogeom::io::native::WriteOptions {
                triangulations: false,
            },
        )
        .map_err(err)?;
        let absorbed = ogeom::io::native::read_into(&mut self.model, &text).map_err(err)?;
        let mut out = Vec::new();
        for ((name, _), s) in named.into_iter().zip(absorbed.shapes) {
            let baked = ogeom::algo::baked_where_placed(&mut self.model, &s, T)
                .map_err(err)?
                .shape;
            let h = self.intern_body(&baked)?;
            out.push((name, h));
        }
        Ok(out)
    }
}

/// Volume, area, centroid, box and inertia inside a closed, outward-wound triangle mesh.
fn triangles_mass(pts: &[DVec3], tris: &[[u32; 3]]) -> Option<MassProps> {
    let (mut mn, mut mx) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for q in pts {
        mn = mn.min(*q);
        mx = mx.max(*q);
    }
    let o = (mn + mx) * 0.5; // near the solid, so little is lost to cancellation
    let (mut vol, mut area, mut first, mut second) = (0.0, 0.0, DVec3::ZERO, [[0.0f64; 3]; 3]);
    for t in tris {
        let [a, b, c] = t.map(|i| pts[i as usize] - o);
        area += (b - a).cross(c - a).length() / 2.0;
        // the signed tetrahedron from `o`
        let d = a.dot(b.cross(c));
        let sum = a + b + c;
        vol += d / 6.0;
        first += sum * (d / 24.0);
        for (i, row) in second.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += d / 120.0 * (sum[i] * sum[j] + a[i] * a[j] + b[i] * b[j] + c[i] * c[j]);
            }
        }
    }
    if !(vol > 0.0 && vol.is_finite()) {
        return None;
    }
    let c = first / vol;
    for (i, row) in second.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v -= vol * c[i] * c[j];
        }
    }
    let trace = second[0][0] + second[1][1] + second[2][2];
    let mut inertia = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            inertia[i][j] = if i == j { trace } else { 0.0 } - second[i][j];
        }
    }
    Some(MassProps { volume: vol, area, centroid: c + o, bbox_min: mn, bbox_max: mx, inertia, about: false })
}

fn edge_info_of(model: &Model, edge: &Shape) -> KResult<EdgeInfo> {
    let e = edge;
    let pts = ogeom::mesh::polyline_of_edge(
        model,
        e,
        Deflection {
            chord: 0.01,
            angular: 0.1,
            min_segments: 4,
            ..Deflection::default()
        },
        T,
    )
    .map_err(err)?;
    if pts.is_empty() {
        return Err(KernelError::Failed("edge has no points".into()));
    }
    let pts: Vec<DVec3> = pts.into_iter().map(g).collect();
    let length: f64 = pts.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    // middle by arc length
    let mut acc = 0.0;
    let mut mid = pts[0];
    for w in pts.windows(2) {
        let l = (w[1] - w[0]).length();
        if acc + l >= length / 2.0 {
            let t = if l > 0.0 {
                (length / 2.0 - acc) / l
            } else {
                0.0
            };
            mid = w[0] + (w[1] - w[0]) * t;
            break;
        }
        acc += l;
    }
    let data = model.node(e).and_then(|n| n.data().as_edge().cloned());
    let kind = match data.as_ref().and_then(|d| d.curve3d()) {
        Some(ogeom::topo::EdgeRepr::Curve3d { curve, .. }) => {
            match model.geometry().curve(*curve) {
                Some(Curve::Line(_)) => CurveKind::Line,
                Some(Curve::Circle(_)) => CurveKind::Circle,
                _ => CurveKind::Other,
            }
        }
        _ => CurveKind::Other,
    };
    // a circle's centre and axis from three of its (world) points
    let circle = if kind == CurveKind::Circle && pts.len() >= 4 {
        let n = pts.len() - 1;
        let (a, b, c) = (pts[0], pts[n / 3], pts[2 * n / 3]);
        let (ab, ac) = (b - a, c - a);
        let nrm = ab.cross(ac);
        let l2 = nrm.length_squared();
        (l2 > 1e-24).then(|| {
            let centre = a + (nrm.cross(ab) * ac.length_squared() + ac.cross(nrm) * ab.length_squared()) / (2.0 * l2);
            (centre, nrm.normalize(), (a - centre).length())
        })
    } else {
        None
    };
    // the length of the curve itself: chords cut every corner
    let length = match (&circle, data.as_ref().and_then(|d| d.curve3d())) {
        (Some((_, _, r)), _) => pts.windows(2).map(|w| 2.0 * r * ((w[1] - w[0]).length() / (2.0 * r)).min(1.0).asin()).sum(),
        (None, Some(ogeom::topo::EdgeRepr::Curve3d { curve, range, .. })) if kind == CurveKind::Other => model
            .geometry()
            .curve(*curve)
            .and_then(|c| ogeom::algo::curve_length(c, *range, T).ok())
            // chords are never longer, and only a little shorter
            .filter(|l| *l >= length * (1.0 - 1e-9) && *l <= length * 1.02)
            .unwrap_or(length),
        _ => length,
    };
    Ok(EdgeInfo {
        kind,
        start: pts[0],
        end: *pts.last().unwrap(),
        mid,
        length,
        circle,
    })
}

/// What is measured on a mesh because a face of it has no exact sum. The usual mesh stands off by a tenth of
/// a millimetre, which made a ball's cap 2 % too small.
fn fine() -> Deflection {
    Deflection { chord: 0.002, angular: 0.08, ..Deflection::default() }
}

/// The areas and centres of faces that were measured finely.
type Measured = std::sync::Mutex<HashMap<SameKey, (f64, DVec3)>>;

/// The area of a shape, its centre, and whether that is not exact: faces that have no exact sum are measured
/// finely, each once.
fn area_of(model: &Model, measured: Option<&Measured>, s: &Shape) -> KResult<(f64, DVec3, bool)> {
    let faces = ogeom::topo::explore(model, s, ogeom::topo::Filter::OfType(ShapeType::Face)).map_err(err)?;
    // (with one of those in it there is no exact sum)
    let blurred = measured.and_then(|m| m.lock().ok()).is_some_and(|m| faces.iter().any(|f| m.contains_key(&SameKey(f.clone()))));
    let mut middle = DVec3::ZERO;
    if !blurred {
        let whole = ogeom::algo::surface_properties(model, s, Deflection::default(), T).map_err(err)?;
        if whole.deflection == 0.0 {
            return Ok((whole.mass, g(whole.centre), false));
        }
        middle = g(whole.centre);
    }
    let (mut area, mut first) = (0.0, DVec3::ZERO);
    for f in faces {
        let key = SameKey(f.clone());
        let had = measured.and_then(|m| m.lock().ok()?.get(&key).copied());
        let (size, centre) = match had {
            Some(had) => had,
            None => {
                // (exactly where that can be done: the fineness is for the rest)
                let one = ogeom::algo::surface_properties(model, &f, fine(), T).map_err(err)?;
                if one.deflection > 0.0 && let Some(mut m) = measured.and_then(|m| m.lock().ok()) {
                    m.insert(key, (one.mass, g(one.centre)));
                }
                (one.mass, g(one.centre))
            }
        };
        area += size;
        first += size * centre;
    }
    Ok((area, if area > 0.0 { first / area } else { middle }, true))
}

fn face_info_of(model: &Model, measured: Option<&Measured>, f: &Shape) -> KResult<FaceInfo> {
    let (pt, n) = ogeom::algo::face_normal(model, f, T).map_err(err)?;
    let (area, centroid, about) = area_of(model, measured, f).unwrap_or((0.0, g(pt), true));
    let data = model
        .node(f)
        .and_then(|n| n.data().as_face().cloned())
        .ok_or_else(|| KernelError::Failed("not a face".into()))?;
    let surf = model.geometry().surface(data.surface);
    let round = |fr: ogeom::math::Frame, r: f64| (g(fr.origin()), gv(fr.z().vector()), r);
    let (kind, axis) = match surf {
        Some(SurfaceGeometry::Plane(_)) => (SurfaceKind::Plane, None),
        Some(SurfaceGeometry::Cylinder(c)) => {
            let cyl = c.cylinder();
            let fr = cyl.frame();
            (
                SurfaceKind::Cylinder,
                Some((g(fr.origin()), gv(fr.z().vector()), cyl.radius())),
            )
        }
        // a cone's radius is the one at the point given on its axis
        Some(SurfaceGeometry::Cone(c)) => (SurfaceKind::Cone, Some(round(c.cone().frame(), c.cone().reference_radius()))),
        Some(SurfaceGeometry::Sphere(b)) => (SurfaceKind::Sphere, Some(round(b.sphere().frame(), b.sphere().radius()))),
        Some(SurfaceGeometry::Torus(t)) => (SurfaceKind::Torus, Some(round(t.torus().frame(), t.torus().major_radius()))),
        _ => (SurfaceKind::Freeform, None),
    };
    let nn = gv(n);
    Ok(FaceInfo {
        kind,
        point: g(pt),
        normal: if nn.length() > 0.0 {
            nn.normalize()
        } else {
            nn
        },
        area,
        axis,
        centroid,
        about,
    })
}

#[allow(dead_code)]
fn v2(v: DVec2) -> [f64; 2] {
    [v.x, v.y]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn rect(w: f64, h: f64) -> PRegion {
        let pts = [
            DVec2::new(0.0, 0.0),
            DVec2::new(w, 0.0),
            DVec2::new(w, h),
            DVec2::new(0.0, h),
        ];
        PRegion {
            outer: (0..4)
                .map(|i| PSeg::Line {
                    a: pts[i],
                    b: pts[(i + 1) % 4],
                    tag: i as u32 + 1,
                })
                .collect(),
            holes: vec![],
        }
    }

    /// The rounded edges of a body are no bumps on it: taken for that, a shell was made as if they were not there, and
    /// parts of its wall were missing.
    #[test]
    fn rounded_edges_are_no_bumps() {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Box { dx: 30.0, dy: 20.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body;
        let edges = k.edges(b).unwrap();
        let round = k.fillet(b, &edges, 1.9).unwrap().body;
        for thick in [0.1, 0.4, 0.9, 1.2, 1.8] {
            assert!(k.low_bumps(round, thick).unwrap().is_empty(), "{thick}");
        }
        for (up, low) in [(0.0, true), (0.5, true), (-0.9, false)] {
            let ball = k.primitive(&Primitive::Sphere { r: 1.9 }, &Frame3::WORLD.translated(DVec3::new(15.0, 10.0, 10.0 + up))).unwrap().body;
            let b = k.boolean(round, ball, BoolOp::Union).unwrap().body;
            assert_eq!(k.low_bumps(b, 1.2).unwrap().len(), usize::from(low), "{up}");
        }
    }

    /// What a face without an exact sum measured is taken wherever the face is asked for again, by itself and on a body;
    /// and a body with something blurred in it is weighed once.
    #[test]
    fn what_was_measured_is_kept() {
        let mut k = OgeomSession::new();
        let post = k.primitive(&Primitive::Cylinder { r: 2.5, h: 14.0 }, &Frame3::WORLD).unwrap().body;
        let side = face_where(&k, post, |i| i.kind == SurfaceKind::Cylinder);
        let p = [DVec2::new(-3.75, 5.0), DVec2::new(3.75, 5.0), DVec2::new(0.0, 7.0)];
        let region = PRegion { outer: (0..3).map(|i| PSeg::Line { a: p[i], b: p[(i + 1) % 3], tag: i as u32 + 1 }).collect(), holes: vec![] };
        let plane = Frame3 { origin: DVec3::new(0.0, -10.0, 0.0), x: DVec3::X, y: DVec3::Z };
        let pad = k.wrap(side, &plane, &region, DVec3::Y, [0.0, 0.7]).unwrap().body;
        let body = k.boolean(post, pad, BoolOp::Union).unwrap().body;
        let right = k.mass(body).unwrap();
        let sum = PI * 2.5 * 2.5 * 14.0 + 7.5 * (3.2 * 3.2 - 2.5 * 2.5) / 5.0;
        assert!(right.about && (right.volume - sum).abs() < 1e-3, "{} for {sum}", right.volume);
        // whoever weighed again would not find this
        k.weighed.lock().unwrap().get_mut(&body).unwrap().volume = 77.0;
        assert_eq!(k.mass(body).unwrap().volume, 77.0);
        // nor this, who measured again; what is exact is not kept
        let block = k.primitive(&Primitive::Box { dx: 4.0, dy: 5.0, dz: 6.0 }, &Frame3::WORLD).unwrap().body;
        let round = k.primitive(&Primitive::Cylinder { r: 1.0, h: 9.0 }, &Frame3::WORLD.translated(DVec3::new(2.0, 2.0, -1.0))).unwrap().body;
        let block = k.boolean(block, round, BoolOp::Subtract).unwrap().body;
        let top = face_where(&k, block, |i| i.normal.z > 0.9);
        let (was, all) = (k.face_info(top).unwrap(), k.mass(block).unwrap());
        assert!(!was.about && !all.about && !k.weighed.lock().unwrap().contains_key(&block));
        let key = SameKey(k.shape(top).unwrap().clone());
        assert!(k.measured.lock().unwrap().insert(key, (1000.0, DVec3::ZERO)).is_none());
        let now = k.face_info(top).unwrap();
        assert_eq!((now.area, now.about), (1000.0, true));
        let now = k.mass(block).unwrap();
        assert!(now.about && (now.area - (all.area - was.area + 1000.0)).abs() < 1e-9 && now.volume == all.volume, "{now:?} {all:?}");
    }

    /// The quick mass of flat solids agrees with the kernel's integration, on a tilted
    /// non-convex solid with a square pocket; solids with any curved face do not use it.
    /// A rail given without weights is the same curve: an arc, and half an oval.
    #[test]
    fn a_curve_without_weights_is_the_same_curve() {
        let place = |s: &PSeg, piece: usize, t: f64| {
            let PSeg::Spline { ctrl, weights, .. } = s else { panic!() };
            assert!(weights.iter().all(|w| *w == 1.0));
            // the pieces' own corners, from the double knots
            let on = |k: usize| if k == 0 { ctrl[0] } else if 2 * k + 1 == ctrl.len() - 1 { ctrl[2 * k + 1] } else { (ctrl[2 * k] + ctrl[2 * k + 1]) / 2.0 };
            let (a, b, c, d) = (on(piece), ctrl[2 * piece + 1], ctrl[2 * piece + 2], on(piece + 1));
            let u = 1.0 - t;
            a * u * u * u + b * 3.0 * u * u * t + c * 3.0 * u * t * t + d * t * t * t
        };
        let pieces = |s: &PSeg| if let PSeg::Spline { ctrl, .. } = s { ctrl.len() / 2 - 1 } else { 0 };
        let c = DVec2::new(3.0, -2.0);
        for (a0, a1) in [(0.3, 2.9), (2.0, -1.5), (0.0, 0.01)] {
            let s = unweighted(&PSeg::Arc { c, r: 40.0, a0, a1, tag: 7 });
            assert_eq!(s.tag(), 7);
            let far = (0..pieces(&s)).flat_map(|k| (0..=10).map(move |t| (k, t as f64 / 10.0))).map(|(k, t)| ((place(&s, k, t) - c).length() - 40.0).abs()).fold(0.0, f64::max);
            assert!(far < 1e-7, "{far}");
            let end = |a: f64| c + 40.0 * DVec2::from_angle(a);
            assert!((place(&s, 0, 0.0) - end(a0)).length() < 1e-12 && (place(&s, pieces(&s) - 1, 1.0) - end(a1)).length() < 1e-12);
        }
        // half an oval, 20 by 10: two quarters
        let half = f64::sqrt(0.5);
        let ctrl = [[20.0, 0.0], [20.0, 10.0], [0.0, 10.0], [-20.0, 10.0], [-20.0, 0.0]].map(DVec2::from).to_vec();
        let oval = |mid: f64| PSeg::Spline { degree: 2, knots: vec![0.0, 0.0, 0.0, mid, mid, 1.0, 1.0, 1.0], ctrl: ctrl.clone(), weights: vec![1.0, half, 1.0, half, 1.0], tag: 1 };
        // the second quarter run three times as fast: left as it is
        assert!(matches!(unweighted(&oval(0.75)), PSeg::Spline { degree: 2, .. }));
        let s = unweighted(&oval(0.5));
        let far = (0..pieces(&s)).flat_map(|k| (0..=10).map(move |t| (k, t as f64 / 10.0))).map(|(k, t)| { let p = place(&s, k, t); (p / DVec2::new(20.0, 10.0)).length() - 1.0 }).fold(0.0, |a: f64, b| a.max(b.abs()));
        assert!(far < 1e-6, "{far}");
    }

    /// A hole in a ball, a cylinder and a ring, its outline stored whole turns off either way, is where it was: the
    /// check says nothing. Moved out of its face, or across its rim, it is reported however many turns off it is.
    #[test]
    fn a_hole_is_where_it_is_however_many_turns_off() {
        use ogeom::geom::Surface as _;
        let at = |x: f64, y: f64, z: f64| Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD };
        for what in ["ball", "cylinder", "ring"] {
            let mut said = Vec::new();
            for (turns, down) in [0, 1, -1, 2, -2, 3, -3].into_iter().flat_map(|t| [0, 1, 2].map(|d| (f64::from(t), d))) {
                let mut k = OgeomSession::new();
                let (body, drill) = match what {
                    "ball" => (Primitive::Sphere { r: 10.0 }, at(0.0, 9.0, 1.0)),
                    "cylinder" => (Primitive::Cylinder { r: 10.0, h: 20.0 }, at(0.0, 9.0, 10.0)),
                    _ => (Primitive::Torus { major: 20.0, minor: 5.0 }, at(0.0, 20.0, 5.0)),
                };
                let b = k.primitive(&body, &Frame3::WORLD).unwrap().body;
                // (a ring has no end that a hole could leave it at)
                if what == "ring" && down > 0 {
                    continue;
                }
                if what == "ball" {
                    // (a flat foot, so that the ball has a rim)
                    let foot = k.primitive(&Primitive::Box { dx: 40.0, dy: 40.0, dz: 10.0 }, &at(-20.0, -20.0, -16.0)).unwrap().body;
                    let cut = k.boolean(b, foot, BoolOp::Subtract).unwrap().body;
                    let c = k.primitive(&Primitive::Sphere { r: 2.0 }, &drill).unwrap().body;
                    said.push((turns, down, turned(&mut k, cut, c, turns, down)));
                } else {
                    let c = k.primitive(&Primitive::Sphere { r: 2.0 }, &drill).unwrap().body;
                    said.push((turns, down, turned(&mut k, b, c, turns, down)));
                }
            }
            for (turns, down, words) in said {
                let says = |t: &str| words.iter().any(|w| w.contains(t));
                assert_eq!((says("lies outside the face"), says("its boundary crosses itself in its surface's chart")), (down == 1, down == 2), "{what} {turns} {down}: {words:?}");
            }
        }
        // cuts the dent, and stores its rim on the round face so many turns off, and moved along the face
        fn turned(k: &mut OgeomSession, b: BodyH, c: BodyH, turns: f64, down: i32) -> Vec<String> {
            let b = k.boolean(b, c, BoolOp::Subtract).unwrap().body;
            let s = k.shape(b).unwrap().clone();
            let mut moved = 0;
            for f in k.faces_of(&s).unwrap() {
                let on = k.model.node(&f).and_then(|n| n.data().as_face()).unwrap().surface;
                let sf = k.model.geometry().surface(on).unwrap().clone();
                let wires = k.model.ordered_children_of(&f).unwrap();
                if wires.len() < 2 || !sf.is_periodic_u() {
                    continue;
                }
                let ((u0, u1), _) = sf.domain();
                // the rim of the dent is the wire that no seam is in
                let rim = wires.iter().find(|w| {
                    let edges = k.model.ordered_children_of(w).unwrap();
                    edges.iter().all(|e| edges.iter().filter(|o| o.node() == e.node()).count() == 1) && edges.iter().map(|e| edge_info_of(&k.model, e).unwrap().length).sum::<f64>() < 20.0
                }).unwrap().clone();
                let off = match (&sf, down) { (_, 0) => 0.0, (SurfaceGeometry::Sphere(_), 1) => 1.2, (SurfaceGeometry::Sphere(_), _) => 0.74, (_, 1) => 14.0, _ => 10.0 };
                for e in k.model.ordered_children_of(&rim).unwrap() {
                    let Some(ogeom::topo::EdgeRepr::PCurve { curve, .. }) = k.model.node(&e).and_then(|n| n.data().as_edge()).unwrap().pcurve_for(on, e.location()) else { panic!() };
                    let id = *curve;
                    let by = ogeom::math::Vector2::new(turns * (u1 - u0), -off);
                    let was = k.model.geometry().pcurve(id).unwrap().clone();
                    *k.model.geometry_mut().pcurve_mut(id).unwrap() = was.transformed(&ogeom::math::Transform2::translation(by), T).unwrap();
                    moved += 1;
                }
            }
            assert!(moved > 0);
            k.check(b).unwrap()
        }
    }

    #[test]
    fn flat_mass_matches_the_integrated_mass() {
        let mut k = OgeomSession::new();
        let z = DVec3::new(1.0, 2.0, 3.0).normalize();
        let fr = Frame3 { origin: DVec3::new(120.0, -40.0, 15.0), x: z.any_orthonormal_vector(), y: z.cross(z.any_orthonormal_vector()) };
        let mut reg = rect(40.0, 20.0);
        let q = [DVec2::new(5.0, 5.0), DVec2::new(5.0, 15.0), DVec2::new(12.0, 15.0), DVec2::new(12.0, 5.0)];
        reg.holes.push((0..4).map(|i| PSeg::Line { a: q[i], b: q[(i + 1) % 4], tag: 10 + i as u32 }).collect());
        let b = k.extrude(&fr, &[reg], 0.0, 7.0).unwrap().body;
        let s = k.shape(b).unwrap().clone();
        let m = k.flat_mass(&s).unwrap().expect("all faces are flat");
        let vp = ogeom::algo::volume_properties(&k.model, &s, Deflection::default(), T).unwrap();
        let sp = ogeom::algo::surface_properties(&k.model, &s, Deflection::default(), T).unwrap();
        let close = |a: f64, b: f64, what: &str| assert!((a - b).abs() < 1e-9 * a.abs().max(b.abs()).max(1.0), "{what}: {a} {b}");
        close(m.volume, (800.0 - 70.0) * 7.0, "volume");
        close(m.volume, vp.mass, "volume");
        close(m.area, sp.mass, "area");
        let c = g(vp.centre);
        for i in 0..3 {
            close(m.centroid[i], c[i], "centroid");
            for j in 0..3 {
                assert!((m.inertia[i][j] - vp.inertia.rows[i][j]).abs() < 1e-8 * vp.inertia.rows[0][0].abs(), "inertia {i}{j}: {} {}", m.inertia[i][j], vp.inertia.rows[i][j]);
            }
        }
        // the box comes from the corners
        let want = k.bounds(b).unwrap();
        assert!((m.bbox_min - want.0).length() < 1e-5 && (m.bbox_max - want.1).length() < 1e-5, "{m:?} {want:?}");
        let cyl = k.primitive(&Primitive::Cylinder { r: 3.0, h: 5.0 }, &Frame3::WORLD).unwrap().body;
        let s = k.shape(cyl).unwrap().clone();
        assert!(k.flat_mass(&s).unwrap().is_none());
    }

    #[test]
    fn edges_are_as_long_as_their_curves() {
        let mut k = OgeomSession::new();
        // a rod scaled to an ellipse keeps its ends' true lengths: round first, then 2 to 1
        let rod = k.extrude(&Frame3::WORLD, &[PRegion { outer: vec![PSeg::Circle { c: DVec2::ZERO, r: 5.0, tag: 1 }], holes: vec![] }], 0.0, 10.0).unwrap();
        let ends = |k: &OgeomSession, b: BodyH| -> f64 { k.edges(b).unwrap().iter().map(|e| k.edge_info(*e).unwrap()).filter(|i| i.kind != CurveKind::Line && i.mid.z > 9.0).map(|i| i.length).sum() };
        let l = ends(&k, rod.body);
        assert!((l - 10.0 * PI).abs() < 1e-9, "{l}");
        let oval = k.transform(rod.body, &DMat4::from_scale(DVec3::new(2.0, 1.0, 1.0))).unwrap();
        // the perimeter of a 10 by 5 ellipse
        let want: f64 = (0..4000).map(|i| (i as f64 + 0.5) / 4000.0 * 2.0 * PI).map(|t| (100.0 * t.sin().powi(2) + 25.0 * t.cos().powi(2)).sqrt()).sum::<f64>() * 2.0 * PI / 4000.0;
        let l = ends(&k, oval.body);
        assert!((l - want).abs() < 1e-4, "{l} {want}");
    }

    #[test]
    fn extrude_rectangle_with_hole_and_lineage() {
        let mut k = OgeomSession::new();
        let mut r = rect(40.0, 20.0);
        r.holes.push(vec![PSeg::Circle {
            c: DVec2::new(20.0, 10.0),
            r: 5.0,
            tag: 9,
        }]);
        let out = k.extrude(&Frame3::WORLD, &[r], 0.0, 10.0).unwrap();
        let m = k.mass(out.body).unwrap();
        let exact = (800.0 - PI * 25.0) * 10.0;
        assert!((m.volume - exact).abs() / exact < 1e-6, "{}", m.volume);
        // 4 sides + hole wall + 2 caps
        assert_eq!(out.lineage.faces.len(), 7);
        let segs: Vec<u32> = out
            .lineage
            .faces
            .iter()
            .flat_map(|(_, p)| {
                p.iter().filter_map(|x| {
                    if let Parent::ProfileSeg(t) = x {
                        Some(*t)
                    } else {
                        None
                    }
                })
            })
            .collect();
        for t in [1, 2, 3, 4, 9] {
            assert!(segs.contains(&t), "seg {t} missing in {:?}", out.lineage);
        }
        let caps = out
            .lineage
            .faces
            .iter()
            .filter(|(_, p)| p.iter().any(|x| matches!(x, Parent::Cap(_))))
            .count();
        assert_eq!(caps, 2);
        assert!(k.check(out.body).unwrap().is_empty());
    }

    #[test]
    fn primitive_roles_and_boolean_lineage() {
        let mut k = OgeomSession::new();
        let b = k
            .primitive(
                &Primitive::Box {
                    dx: 20.0,
                    dy: 20.0,
                    dz: 10.0,
                },
                &Frame3::WORLD,
            )
            .unwrap();
        let roles: Vec<&str> = b
            .lineage
            .faces
            .iter()
            .flat_map(|(_, p)| {
                p.iter().filter_map(|x| {
                    if let Parent::Role(r) = x {
                        Some(r.as_str())
                    } else {
                        None
                    }
                })
            })
            .collect();
        let mut sorted = roles.clone();
        sorted.sort();
        assert_eq!(sorted, vec!["+x", "+y", "+z", "-x", "-y", "-z"]);
        let c = k
            .primitive(
                &Primitive::Cylinder { r: 4.0, h: 12.0 },
                &Frame3::WORLD.translated(DVec3::new(10.0, 10.0, -1.0)),
            )
            .unwrap();
        let cut = k.boolean(b.body, c.body, BoolOp::Subtract).unwrap();
        let vol = k.mass(cut.body).unwrap().volume;
        assert!((vol - (4000.0 - PI * 160.0)).abs() < 1e-6);
        // every result face has a parent: the 6 box faces and the cylinder wall
        assert!(
            cut.lineage.faces.iter().all(|(_, p)| !p.is_empty()),
            "{:?}",
            cut.lineage
        );
    }

    /// A box from any corner shows nine edges and hides three, whatever its proportions: a ray
    /// from the middle of a hidden edge may pass exactly between two of its faces.
    #[test]
    fn hidden_edges_stay_hidden_for_every_proportion() {
        let mut wrong = Vec::new();
        for (x, y, z) in (0..6).flat_map(|x| (0..6).flat_map(move |y| (0..6).map(move |z| (x, y, z)))) {
            let s = [x, y, z].map(|i| [5.0, 10.0, 12.0, 20.0, 30.0, 40.0][i]);
            let mut k = OgeomSession::new();
            let b = k.extrude(&Frame3 { origin: DVec3::new(40.0, 0.0, 0.0), x: DVec3::X, y: DVec3::Y }, &[rect(s[0], s[1])], 0.0, s[2]).unwrap().body;
            for (eye, up, want) in [(DVec3::new(1.0, -1.0, 1.0), DVec3::Z, s[0] + s[1] + s[2]), (DVec3::new(2.0, -1.0, 1.0), DVec3::Z, 0.0)] {
                let eye = eye.normalize();
                let right = up.cross(eye).normalize();
                let up = eye.cross(right);
                // each way is drawn at its own length, and one of the four edges that way is hidden
                let want = if want > 0.0 { want * (2.0f64 / 3.0).sqrt() } else { (0..3).map(|i| DVec3::AXES[i]).zip(s).map(|(a, l)| DVec2::new(a.dot(right), a.dot(up)).length() * l).sum() };
                let curves = k.project_view(&[b], eye, up).unwrap();
                let long = |h: bool| curves.iter().filter(|c| c.hidden == h).flat_map(|c| c.points.windows(2)).map(|w| w[0].distance(w[1])).sum::<f64>();
                if (long(true) - want).abs() > 1e-6 || (long(false) - 3.0 * want).abs() > 1e-6 {
                    wrong.push((s, eye));
                }
            }
        }
        assert!(wrong.is_empty(), "{} wrong: {:?}", wrong.len(), &wrong[..wrong.len().min(5)]);
    }

    #[test]
    fn the_seam_of_a_round_face_is_not_drawn() {
        let mut k = OgeomSession::new();
        let at = |x: f64, y: f64, z: f64| Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD };
        let block = k.primitive(&Primitive::Box { dx: 60.0, dy: 40.0, dz: 20.0 }, &at(0.0, 0.0, 0.0)).unwrap();
        let pin = k.primitive(&Primitive::Cylinder { r: 5.0, h: 20.0 }, &at(30.0, 20.0, 0.0)).unwrap();
        let drilled = k.boolean(block.body, pin.body, BoolOp::Subtract).unwrap();
        // the upright lines of a view: where, and whether hidden
        let mut upright = |b: BodyH, eye: DVec3| {
            let mut out: Vec<(i64, bool)> = Vec::new();
            for c in k.project_view(&[b], eye, DVec3::Z).unwrap() {
                if c.points.windows(2).all(|w| (w[0].x - w[1].x).abs() < 1e-6) && c.points[0].distance(c.points[c.points.len() - 1]) > 1.0 {
                    out.push(((c.points[0].x * 1000.0).round() as i64, c.hidden));
                }
            }
            out.sort();
            out.dedup();
            out
        };
        // each far corner lies behind a near one
        // the seam is toward +x: in the middle seen from there, on the outline from the front
        assert_eq!(upright(drilled.body, DVec3::X), [(0, false), (0, true), (15000, true), (25000, true), (40000, false), (40000, true)]);
        assert_eq!(upright(drilled.body, -DVec3::Y), [(0, false), (0, true), (25000, true), (35000, true), (60000, false), (60000, true)]);
        for eye in [DVec3::X, -DVec3::X, DVec3::Y, -DVec3::Y] {
            let mid = if eye.x == 0.0 { -30.0 * eye.y } else { 20.0 * eye.x };
            let want = [((mid - 5.0) * 1000.0, false), ((mid + 5.0) * 1000.0, false)].map(|x| (x.0 as i64, x.1));
            assert_eq!(upright(pin.body, eye), want, "{eye}");
        }
        // a ball from above is its outline and no line from the middle
        let ball = k.primitive(&Primitive::Sphere { r: 10.0 }, &at(0.0, 0.0, 0.0)).unwrap();
        let c = k.project_view(&[ball.body], DVec3::Z, DVec3::Y).unwrap();
        assert!(!c.is_empty() && c.iter().flat_map(|c| &c.points).all(|p| (p.length() - 10.0).abs() < 0.1), "{c:?}");
        // on screen: the two rims of a pin, and nothing on a ball
        let rims = |m: BodyMesh| m.edges.iter().filter(|e| e.1.iter().all(|p| p[2] == e.1[0][2])).count() == m.edges.len() && m.edges.len() >= 2;
        assert!(rims(k.tessellate(pin.body, Quality::default()).unwrap()));
        let left = k.tessellate(ball.body, Quality::default()).unwrap().edges;
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn fillet_shell_transform_and_mesh() {
        let mut k = OgeomSession::new();
        let b = k
            .primitive(
                &Primitive::Box {
                    dx: 20.0,
                    dy: 20.0,
                    dz: 10.0,
                },
                &Frame3::WORLD,
            )
            .unwrap();
        // the top edge along y=0
        let edges = k.edges(b.body).unwrap();
        let e = *edges
            .iter()
            .find(|e| {
                let i = k.edge_info(**e).unwrap();
                (i.mid - DVec3::new(10.0, 0.0, 10.0)).length() < 1e-6
            })
            .unwrap();
        assert_eq!(k.edge_faces(b.body, e).unwrap().len(), 2);
        let f = k.fillet(b.body, &[e], 2.0).unwrap();
        let exact = 4000.0 - (1.0 - PI / 4.0) * 4.0 * 20.0;
        assert!((k.mass(f.body).unwrap().volume - exact).abs() < 1e-6);
        assert!(
            f.lineage
                .faces
                .iter()
                .any(|(_, p)| p.contains(&Parent::Edge(e))),
            "fillet face from edge"
        );
        let top = b
            .lineage
            .faces
            .iter()
            .find(|(_, p)| p.contains(&Parent::Role("+z".into())))
            .unwrap()
            .0;
        let s = k.shell(b.body, &[top], 1.0).unwrap();
        assert!((k.mass(s.body).unwrap().volume - 1084.0).abs() < 1e-6);
        let m = glam::DMat4::from_translation(DVec3::new(100.0, 0.0, 0.0))
            * glam::DMat4::from_rotation_z(PI / 2.0);
        let t = k.transform(b.body, &m).unwrap();
        let mp = k.mass(t.body).unwrap();
        assert!(
            (mp.volume - 4000.0).abs() < 1e-6
                && (mp.centroid - DVec3::new(90.0, 10.0, 5.0)).length() < 1e-6,
            "{mp:?}"
        );
        assert!(t.lineage.faces.iter().all(|(_, p)| p.len() == 1));
        let mesh = k.tessellate(f.body, Quality::default()).unwrap();
        assert!(mesh.triangle_count() > 12 && mesh.tri_face.len() == mesh.triangle_count());
        assert_eq!(mesh.faces.len(), k.faces(f.body).unwrap().len());
        assert!(!mesh.edges.is_empty());
        // mirrored copy
        let mir = glam::DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0));
        let mm = k.transform(b.body, &mir).unwrap();
        assert!((k.mass(mm.body).unwrap().volume - 4000.0).abs() < 1e-6);
    }

    /// Sizes, tolerances and datums are read back as they were put in, on the faces and edges
    /// they were put on; a file without any is what it always was.
    #[test]
    fn step_has_the_annotations() {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Box { dx: 40.0, dy: 20.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body;
        let faces = k.faces(b).unwrap();
        let find = |k: &OgeomSession, n: DVec3| *faces.iter().find(|f| k.face_info(**f).unwrap().normal.distance(n) < 1e-9).unwrap();
        let (top, left, right) = (find(&k, DVec3::Z), find(&k, -DVec3::X), find(&k, DVec3::X));
        let edge = k.edges(b).unwrap().into_iter().find(|e| (k.edge_info(*e).unwrap().length - 40.0).abs() < 1e-9).unwrap();
        let list = [("block".to_string(), b)];
        let notes = StepNotes {
            sizes: vec![
                StepSize { what: "linear distance".into(), value: 40.0, angle: false, bounds: Some((0.2, -0.1)), class: None, aside: false, about: 0.0, on: vec![vec![StepOn::Face(left)], vec![StepOn::Face(right)]] },
                StepSize { what: "curve length".into(), value: 40.0, angle: false, bounds: None, class: None, aside: false, about: 0.0, on: vec![vec![StepOn::Edge(edge)]] },
                StepSize { what: "angle".into(), value: PI / 2.0, angle: true, bounds: Some((0.01, -0.01)), class: None, aside: false, about: 0.0, on: vec![vec![StepOn::Face(left)], vec![StepOn::Face(top)]] },
            ],
            tolerances: vec![
                StepTolerance { name: "Annotation 4".into(), kind: "flatness".into(), size: 0.05, round: false, condition: None, datums: vec![], on: StepOn::Face(top) },
                StepTolerance { name: "Annotation 5".into(), kind: "position".into(), size: 0.1, round: true, condition: Some("maximum_material_requirement".into()), datums: vec!["A".into()], on: StepOn::Face(left) },
                StepTolerance { name: "Annotation 6".into(), kind: "perpendicularity".into(), size: 0.2, round: true, condition: None, datums: vec!["A".into()], on: StepOn::Face(right) },
            ],
            datums: vec![StepDatum { letter: "A".into(), on: StepOn::Face(top) }],
        };
        let text = k.export_step_noted(&list, &notes).unwrap();
        assert!(text.contains("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF") && !text.contains("AUTOMOTIVE_DESIGN"));
        // each round zone names its own tolerance, and no number is used twice
        let id = |what: &str| text.lines().find(|l| l.contains(what)).unwrap().split_once('=').unwrap().0.to_string();
        let zones: Vec<&str> = text.lines().filter(|l| l.contains("=TOLERANCE_ZONE(")).collect();
        assert!(zones.len() == 2 && zones[0].contains(&format!("({})", id("'Annotation 5'"))) && zones[1].contains(&format!("({})", id("'Annotation 6'"))), "{zones:?}");
        let mut ids: Vec<&str> = text.lines().filter(|l| l.starts_with('#')).map(|l| l.split_once('=').unwrap().0).collect();
        let n = ids.len();
        (ids.sort_unstable(), ids.dedup());
        assert_eq!(ids.len(), n);
        let shape = format!("={}", "PRODUCT_DEFINITION_SHAPE(");
        assert!(text.lines().any(|l| l.contains(&shape) && l.starts_with(&format!("{}=", zones[0].split(',').nth(2).unwrap()))));

        let back = ogeom::io::read_step(&text, T).unwrap();
        let (doc, pmi) = (&back.document, back.document.pmi());
        // what a feature is on: the middles of the faces and edges read, by hand
        let mut read = OgeomSession::new();
        read.model = doc.model().clone();
        let mut middle = |items: &[ogeom::topo::TShapeId]| -> Vec<DVec3> {
            items.iter().map(|i| { let h = read.intern(&Shape::of(*i)); read.face_info(h).unwrap().centroid }).collect()
        };
        let near = |a: Vec<DVec3>, b: [f64; 3]| assert!(a.len() == 1 && a[0].distance(b.into()) < 1e-6, "{a:?} {b:?}");
        let d = &pmi.dimensions;
        assert_eq!(d.iter().map(|d| (d.name.as_str(), d.values.clone(), d.plus, d.minus, d.location)).collect::<Vec<_>>(), [("linear distance", vec![40.0], Some(0.2), Some(-0.1), true), ("curve length", vec![40.0], None, None, false), ("angle", vec![PI / 2.0], Some(0.01), Some(-0.01), true)]);
        near(middle(&d[0].features[0]), [0.0, 10.0, 5.0]);
        near(middle(&d[0].features[1]), [40.0, 10.0, 5.0]);
        let t = &pmi.tolerances;
        assert_eq!(t.iter().map(|t| (t.kind.as_str(), t.magnitude, t.modifiers.len(), t.datums.iter().map(|d| d.label.clone()).collect::<String>())).collect::<Vec<_>>(), [("flatness", 0.05, 0, String::new()), ("position", 0.1, 1, "A".into()), ("perpendicularity", 0.2, 0, "A".into())]);
        near(middle(&t[0].items), [20.0, 10.0, 10.0]);
        assert_eq!((pmi.datums.len(), pmi.datums[0].label.as_str()), (1, "A"));
        near(middle(&pmi.datums[0].items), [20.0, 10.0, 10.0]);
        assert!(text.matches("=DATUM_FEATURE(").count() == 1 && text.matches("=SHAPE_ASPECT_RELATIONSHIP(").count() == 1);
        // the body is the same, and without annotations so is the file
        let again = k.import_step(&text).unwrap();
        assert!((k.mass(again[0].1).unwrap().volume - 8000.0).abs() < 1e-6);
        // and so read as they were written: on the same places of what is made from them
        let (got, left) = k.take_notes();
        assert!(left.is_empty(), "{left:?}");
        assert!(k.take_notes().0.is_empty(), "given once");
        let at = |k: &OgeomSession, on: &StepOn| match on { StepOn::Face(h) => k.face_info(*h).unwrap().centroid, StepOn::Edge(h) => k.edge_info(*h).unwrap().mid };
        assert_eq!((got.sizes.len(), got.tolerances.len(), got.datums.len()), (3, 3, 1));
        for (a, b) in got.sizes.iter().zip(&notes.sizes) {
            assert_eq!((&a.what, a.angle, a.bounds, a.on.len()), (&b.what, b.angle, b.bounds, b.on.len()));
            assert!(a.on.iter().zip(&b.on).all(|(a, b)| at(&k, &a[0]).distance(at(&k, &b[0])) < 1e-6));
        }
        for (a, b) in got.tolerances.iter().zip(&notes.tolerances) {
            assert_eq!((&a.kind, a.size, a.round, &a.condition, &a.datums), (&b.kind, b.size, b.round, &b.condition, &b.datums));
            assert!(at(&k, &a.on).distance(at(&k, &b.on)) < 1e-6);
        }
        assert_eq!(k.export_step_noted(&list, &StepNotes::default()).unwrap(), k.export_step(&list).unwrap());
    }

    #[test]
    fn revolve_and_step_round_trip() {
        let mut k = OgeomSession::new();
        // ring profile on the XZ plane (x right, z up): frame x = X, y = Z
        let plane = Frame3 {
            origin: DVec3::ZERO,
            x: DVec3::X,
            y: DVec3::Z,
        };
        let pts = [
            DVec2::new(10.0, 0.0),
            DVec2::new(15.0, 0.0),
            DVec2::new(15.0, 8.0),
            DVec2::new(10.0, 8.0),
        ];
        let reg = PRegion {
            outer: (0..4)
                .map(|i| PSeg::Line {
                    a: pts[i],
                    b: pts[(i + 1) % 4],
                    tag: i as u32,
                })
                .collect(),
            holes: vec![],
        };
        let r = k
            .revolve(&plane, &[reg.clone()], DVec3::ZERO, DVec3::Z, 2.0 * PI)
            .unwrap();
        let v = k.mass(r.body).unwrap().volume;
        assert!((v - PI * 125.0 * 8.0).abs() / v < 1e-6, "{v}");
        let half = k
            .revolve(&plane, &[reg], DVec3::ZERO, DVec3::Z, PI)
            .unwrap();
        assert!((k.mass(half.body).unwrap().volume - PI * 125.0 * 4.0).abs() < 1e-3);
        let caps = half
            .lineage
            .faces
            .iter()
            .filter(|(_, p)| p.iter().any(|x| matches!(x, Parent::Cap(_))))
            .count();
        assert_eq!(caps, 2);
        let text = k.export_step(&[("ring".into(), r.body)]).unwrap();
        let back = k.import_step(&text).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].0, "ring");
        assert!((k.mass(back[0].1).unwrap().volume - v).abs() / v < 1e-6);
    }

    fn vol(k: &OgeomSession, h: u32) -> f64 {
        k.mass(h).unwrap().volume
    }
    fn centred_rect(w: f64) -> PRegion {
        let mut r = rect(w, w);
        for s in &mut r.outer {
            if let PSeg::Line { a, b, .. } = s {
                *a -= DVec2::splat(w / 2.0);
                *b -= DVec2::splat(w / 2.0);
            }
        }
        r
    }
    fn disc(c: DVec2, r: f64) -> PRegion {
        PRegion { outer: vec![PSeg::Circle { c, r, tag: 1 }], holes: vec![] }
    }
    fn frustum(a1: f64, a2: f64, h: f64) -> f64 {
        h / 3.0 * (a1 + a2 + (a1 * a2).sqrt())
    }
    fn face_where(k: &OgeomSession, body: u32, pred: impl Fn(&FaceInfo) -> bool) -> u32 {
        *k.faces(body).unwrap().iter().find(|f| pred(&k.face_info(**f).unwrap())).expect("face")
    }

    #[test]
    fn tapered_extrude_is_a_frustum_narrowing_away_from_the_plane() {
        let mut k = OgeomSession::new();
        let t = 5f64.to_radians();
        let out = k.extrude_tapered(&Frame3::WORLD, &[centred_rect(20.0)], 0.0, 10.0, t).unwrap();
        let top = 20.0 - 2.0 * 10.0 * t.tan();
        assert!((vol(&k, out.body) - frustum(400.0, top * top, 10.0)).abs() < 1e-6, "{}", vol(&k, out.body));
        assert!(k.check(out.body).unwrap().is_empty());
        // symmetric: both halves narrow away from the sketch plane
        let out = k.extrude_tapered(&Frame3::WORLD, &[centred_rect(20.0)], -10.0, 10.0, t).unwrap();
        assert!((vol(&k, out.body) - 2.0 * frustum(400.0, top * top, 10.0)).abs() < 1e-6, "{}", vol(&k, out.body));
    }

    #[test]
    fn draft_press_pull_and_delete_face() {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Box { dx: 20.0, dy: 20.0, dz: 20.0 }, &Frame3::WORLD).unwrap();
        let px = face_where(&k, b.body, |i| i.normal.x > 0.99);
        // draft the +x side 10 degrees about the bottom (neutral plane z=0, pull +z): the face
        // leans in as it rises, removing a wedge
        let t = 10f64.to_radians();
        let d = k.draft(b.body, &[px], &Frame3::WORLD, DVec3::Z, t).unwrap();
        let wedge = 0.5 * 20.0 * (20.0 * t.tan()) * 20.0;
        assert!((vol(&k, d.body) - (8000.0 - wedge)).abs() < 1e-6, "draft {}", vol(&k, d.body));
        // press-pull the top up by 5
        let top = face_where(&k, b.body, |i| i.normal.z > 0.99);
        let o = k.offset_faces(b.body, &[top], 5.0).unwrap();
        assert!((vol(&k, o.body) - 10000.0).abs() < 1e-6, "offset {}", vol(&k, o.body));
        assert!(o.lineage.faces.iter().any(|(_, p)| p.contains(&Parent::Face(top))));
        // a blind hole, then delete its faces: back to the full box
        let c = k.primitive(&Primitive::Cylinder { r: 3.0, h: 10.0 }, &Frame3::WORLD.translated(DVec3::new(10.0, 10.0, 12.0))).unwrap();
        let holed = k.boolean(b.body, c.body, BoolOp::Subtract).unwrap();
        assert!((vol(&k, holed.body) - (8000.0 - PI * 9.0 * 8.0)).abs() < 1e-6);
        let hole_faces: Vec<u32> = k
            .faces(holed.body)
            .unwrap()
            .into_iter()
            .filter(|f| {
                let i = k.face_info(*f).unwrap();
                i.kind == SurfaceKind::Cylinder || (i.normal.z > 0.99 && (i.point.z - 12.0).abs() < 1e-6)
            })
            .collect();
        assert_eq!(hole_faces.len(), 2);
        let healed = k.remove_faces(holed.body, &hole_faces).unwrap();
        assert!((vol(&k, healed.body) - 8000.0).abs() < 1e-6, "delete {}", vol(&k, healed.body));
    }

    /// A cap on a cone of slope 8/5: tangent to it, it is a paraboloid of a known bend; bent
    /// with it, it leaves the rim as straight as the cone's own rulings.
    #[test]
    fn patches_bend_with_their_faces() {
        let mut k = OgeomSession::new();
        let side = Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z };
        let cone = k.sheet_revolve(&side, &[PSeg::Line { a: DVec2::new(10.0, 0.0), b: DVec2::new(5.0, 8.0), tag: 1 }], DVec3::ZERO, DVec3::Z, std::f64::consts::TAU).unwrap().body;
        let rim: Vec<u32> = k.edges(cone).unwrap().into_iter().filter(|e| {
            let m = k.edge_info(*e).unwrap();
            (m.mid.z - 8.0).abs() < 1e-6
        }).collect();
        assert_eq!(rim.len(), 1);
        let mut bends = vec![];
        for how in [Meeting::Tangent, Meeting::Curvature] {
            let cap = k.fill(&[FillSide { body: cone, edge: rim[0], how, other: false }], &[], &[]).unwrap();
            assert!(k.check(cap.body).unwrap().is_empty());
            let face = k.faces(cap.body).unwrap()[0];
            let at_rim: Vec<f64> = k.face_curvature(face, 240).unwrap().into_iter().filter(|(q, ..)| { let r = q.truncate().length(); r > 4.98 && r < 5.0 }).map(|(_, a, b)| a.abs().min(b.abs())).collect();
            assert!(at_rim.len() > 8, "{}", at_rim.len());
            bends.push(at_rim.iter().fold(0.0, |m: f64, b| m.max(*b)));
        }
        assert!((bends[0] - 0.32 / (1.0f64 + 2.56).powf(1.5)).abs() < 1e-3, "{bends:?}");
        assert!(bends[1] < 0.01, "{bends:?}");
    }

    #[test]
    fn loft_sweep_and_coil_match_closed_forms() {
        let mut k = OgeomSession::new();
        // ruled loft between a 10 square at z=0 and a 20 square at z=10 is a frustum
        let l = k.loft(&[(Frame3::WORLD, centred_rect(10.0).outer), (Frame3::WORLD.translated(DVec3::Z * 10.0), centred_rect(20.0).outer)], &LoftHow { ruled: true, ..Default::default() }).unwrap();
        assert!((vol(&k, l.body) - frustum(100.0, 400.0, 10.0)).abs() < 1e-6, "loft {}", vol(&k, l.body));
        assert!(k.check(l.body).unwrap().is_empty());
        // sweep a radius-1 disc on the XY plane along a path in the XZ plane: up 10, then a
        // quarter arc of radius 10 (Pappus: area times centroid path length)
        let xz = Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z };
        let path = [
            PSeg::Line { a: DVec2::new(0.0, 0.0), b: DVec2::new(0.0, 10.0), tag: 1 },
            PSeg::Arc { c: DVec2::new(10.0, 10.0), r: 10.0, a0: PI, a1: PI / 2.0, tag: 2 },
        ];
        let sw = k.sweep(&Frame3::WORLD, &[disc(DVec2::ZERO, 1.0)], &(xz, path.to_vec()), &SweepHow::default()).unwrap();
        let exact = PI * (10.0 + PI * 10.0 / 2.0);
        assert!((vol(&k, sw.body) - exact).abs() / exact < 1e-4, "sweep {} vs {exact}", vol(&k, sw.body));
        // a coil: radius-1 disc 10 from the Z axis, 2 turns of pitch 5
        let c = k.coil(&xz, &[disc(DVec2::new(10.0, 0.0), 1.0)], DVec3::ZERO, DVec3::Z, 5.0, 2.0, false, 0.0).unwrap();
        let exact = PI * 2.0 * PI * 10.0 * 2.0;
        assert!((vol(&k, c.body) - exact).abs() / exact < 1e-3, "coil {} vs {exact}", vol(&k, c.body));
    }

    #[test]
    fn thread_cuts_a_metric_groove() {
        let mut k = OgeomSession::new();
        let rod = k.primitive(&Primitive::Cylinder { r: 5.0, h: 20.0 }, &Frame3::WORLD).unwrap();
        let side = face_where(&k, rod.body, |i| i.kind == SurfaceKind::Cylinder);
        let th = k.thread(rod.body, side, 1.5, false).unwrap();
        let v0 = PI * 25.0 * 20.0;
        let v = vol(&k, th.body);
        assert!(v < v0 && v > 0.8 * v0, "{v} vs {v0}");
        assert!(k.check(th.body).unwrap().is_empty());
    }
}

#[cfg(test)]
mod repair_tests {
    use super::*;

    fn cube(k: &mut OgeomSession) -> String {
        let b = boxed(k);
        k.export_step(&[("cube".into(), b)]).unwrap()
    }

    fn boxed(k: &mut OgeomSession) -> BodyH {
        k.primitive(&Primitive::Box { dx: 20.0, dy: 20.0, dz: 20.0 }, &Frame3::WORLD).unwrap().body
    }

    /// Reads a STEP text and mends everything in it.
    fn mended(text: &str, close: bool) -> (OgeomSession, usize, OpOut, Mended) {
        let mut k = OgeomSession::new();
        let got: Vec<u32> = k.import_step(text).unwrap().iter().map(|g| g.1).collect();
        let was = got.iter().map(|b| k.check(*b).unwrap().len()).sum();
        let (o, m) = k.repair(&got, 0.01, close).unwrap();
        (k, was, o, m)
    }

    #[test]
    fn a_sound_body_is_left_as_it_is() {
        let mut k = OgeomSession::new();
        let text = cube(&mut k);
        let (k, was, o, m) = mended(&text, true);
        assert_eq!((was, &m), (0, &Mended { solid: true, ..Default::default() }));
        assert!((k.mass(o.body).unwrap().volume - 8000.0).abs() < 1e-6);
        // and every face still goes back to the one it was
        assert!(o.lineage.faces.iter().all(|(_, p)| matches!(p[..], [Parent::Face(_)])), "{:?}", o.lineage);
    }

    #[test]
    fn a_missing_face_is_made_only_when_asked() {
        let mut k = OgeomSession::new();
        let text = cube(&mut k).replace("(#48,#77,", "(#77,");
        let (k, was, o, m) = mended(&text, false);
        assert!(was > 0 && !m.solid && m.openings == 1 && k.is_sheet(o.body), "{m:?}");
        let (k, _, o, m) = mended(&text, true);
        assert!(m.solid && m.left.is_empty() && m.openings == 0, "{m:?}");
        assert_eq!(m.did, ["a flat opening closed"]);
        assert!((k.mass(o.body).unwrap().volume - 8000.0).abs() < 1e-6);
    }

    #[test]
    fn faces_stated_the_wrong_way_round_are_turned() {
        // each face of a box, then of a cylinder with its seam
        for text in [cube(&mut OgeomSession::new()), {
            let mut k = OgeomSession::new();
            let b = k.primitive(&Primitive::Cylinder { r: 5.0, h: 10.0 }, &Frame3::WORLD).unwrap().body;
            k.export_step(&[("cylinder".into(), b)]).unwrap()
        }] {
            let exact = if text.contains("CYLINDRICAL") { 250.0 * std::f64::consts::PI } else { 8000.0 };
            for l in text.lines().filter(|l| l.contains("ADVANCED_FACE")) {
                let other = if l.contains(".T.)") { l.replace(".T.)", ".F.)") } else { l.replace(".F.)", ".T.)") };
                let (k, was, o, m) = mended(&text.replace(l, &other), true);
                assert!(was > 0, "{l}");
                assert_eq!(m, Mended { did: vec!["a face turned the right way out".into()], solid: true, ..Default::default() }, "{l}");
                assert!((k.mass(o.body).unwrap().volume - exact).abs() < 1e-6, "{l}");
            }
        }
    }

    /// A face that looks the wrong way can't be told while the skin is open beside it.
    #[test]
    fn a_missing_face_and_a_turned_one_are_mended_together() {
        let text = cube(&mut OgeomSession::new()).replace("(#48,#77,", "(#77,");
        for n in ["#77", "#92", "#108", "#117", "#126"] {
            let l = text.lines().find(|l| l.starts_with(&format!("{n}=ADVANCED_FACE"))).unwrap();
            let (k, _, o, m) = mended(&text.replace(l, &l.replace(".T.)", ".F.)")), true);
            assert!(m.solid && m.left.is_empty() && m.openings == 0, "{n} {m:?}");
            assert_eq!(m.did, ["a flat opening closed", "a face turned the right way out"], "{n}");
            assert!((k.mass(o.body).unwrap().volume - 8000.0).abs() < 1e-6, "{n}");
        }
    }

    #[test]
    fn surfaces_that_close_become_a_solid() {
        let mut k = OgeomSession::new();
        let text = cube(&mut k)
            .replace("MANIFOLD_SOLID_BREP('',#127)", "SHELL_BASED_SURFACE_MODEL('',(#127))")
            .replace("CLOSED_SHELL", "OPEN_SHELL")
            .replace("ADVANCED_BREP_SHAPE_REPRESENTATION", "MANIFOLD_SURFACE_SHAPE_REPRESENTATION");
        let (k, _, o, m) = mended(&text, false);
        assert!(m.solid && m.left.is_empty() && !k.is_sheet(o.body), "{m:?}");
        assert!((k.mass(o.body).unwrap().volume - 8000.0).abs() < 1e-6);
    }

    #[test]
    fn loose_faces_are_sewn_within_the_gap_and_not_beyond() {
        for (off, gap, solid) in [(0.005, 0.01, true), (0.05, 0.01, false), (0.05, 0.1, true)] {
            let mut k = OgeomSession::new();
            let b = boxed(&mut k);
            let mut loose: Vec<u32> = k.unstitch(b).unwrap().iter().map(|o| o.body).collect();
            loose[0] = k.transform(loose[0], &DMat4::from_translation(DVec3::new(off, 0.0, off))).unwrap().body;
            let (o, m) = k.repair(&loose, gap, false).unwrap();
            assert_eq!((m.solid, m.openings > 0, m.left.is_empty()), (solid, !solid, true), "{off} {gap} {m:?}");
            if solid {
                assert!((k.mass(o.body).unwrap().volume - (8000.0 - 400.0 * off)).abs() < 1e-6);
            }
            // what was given is as it was
            assert!(loose.iter().all(|f| k.check(*f).unwrap().is_empty() && k.edges(*f).unwrap().len() == 4));
        }
    }

    #[test]
    fn openings_are_closed_by_the_face_that_was_there() {
        let mut k = OgeomSession::new();
        let b = boxed(&mut k);
        let c = k.primitive(&Primitive::Cylinder { r: 5.0, h: 20.0 }, &Frame3::WORLD.translated(DVec3::new(10.0, 10.0, 0.0))).unwrap().body;
        let bored = k.boolean(b, c, BoolOp::Subtract).unwrap().body;
        let full = 8000.0 - 500.0 * std::f64::consts::PI;
        for i in 0..7 {
            let mut f: Vec<u32> = k.unstitch(bored).unwrap().iter().map(|o| o.body).collect();
            let wall = k.face_info(f[i]).map(|x| x.kind == SurfaceKind::Cylinder).unwrap_or(false);
            f.remove(i);
            let (o, m) = k.repair(&f, 0.01, true).unwrap();
            assert!(m.solid && m.left.is_empty(), "{i} {m:?}");
            // the face with the hole comes back with its hole; without the bore's wall the
            // two rims are closed and the bore is gone
            let (v, n) = (k.mass(o.body).unwrap().volume, k.faces(o.body).unwrap().len());
            if wall {
                assert!((v - 8000.0).abs() < 1e-6, "{i} {v}");
            } else {
                assert!((v - full).abs() < 1e-6 && n == 7, "{i} {v} {n}");
            }
        }
        // two loose discs are no openings: a lid would lie on the disc itself
        let cyl = k.primitive(&Primitive::Cylinder { r: 5.0, h: 10.0 }, &Frame3::WORLD).unwrap().body;
        let discs: Vec<u32> = k.unstitch(cyl).unwrap().iter().map(|o| o.body).filter(|b| k.edges(*b).unwrap().len() == 1).collect();
        assert_eq!(discs.len(), 2);
        let (_, m) = k.repair(&discs, 0.01, true).unwrap();
        assert!(!m.solid && m.openings == 2 && m.left.is_empty() && m.did.is_empty(), "{m:?}");
    }

    #[test]
    fn iges_surfaces_come_in_and_can_be_made_whole() {
        let mut k = OgeomSession::new();
        let b = boxed(&mut k);
        // one side left out, so that the rest can't be taken for a solid
        let sides: Vec<(String, u32)> = k.unstitch(b).unwrap().iter().skip(1).enumerate().map(|(i, o)| (format!("side {i}"), o.body)).collect();
        let text = k.export_iges(&sides).unwrap();
        let mut k = OgeomSession::new();
        let got: Vec<u32> = k.import_iges(&text).unwrap().iter().map(|g| g.1).collect();
        assert!(!got.is_empty() && got.iter().all(|b| k.is_sheet(*b)));
        let (o, m) = k.repair(&got, 0.01, true).unwrap();
        assert!(m.solid && m.left.is_empty(), "{m:?}");
        assert!((k.mass(o.body).unwrap().volume - 8000.0).abs() < 1e-6);
    }

    #[test]
    fn only_surfaces_are_taken_together() {
        let mut k = OgeomSession::new();
        let (a, b) = (boxed(&mut k), boxed(&mut k));
        assert!(k.repair(&[a, b], 0.01, true).is_err());
        assert!(k.repair(&[], 0.01, true).is_err());
    }
}

/// Says that seams among the edges were left as they are.
fn seams_told(mut out: OpOut, seams: bool) -> OpOut {
    if seams {
        out.warnings.push("a line where a round face closes on itself is no edge: it was left out".into());
    }
    out
}
