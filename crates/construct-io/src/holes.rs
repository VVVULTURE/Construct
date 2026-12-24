//! The round holes of the bodies, found from their faces, so that a hole counts however it was
//! made: drilled, extruded, cut with a cylinder or imported.

use construct_drawing::sheet::Hole;
use construct_geom::{EdgeInfo, FaceH, Quality, SurfaceKind};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use glam::{DVec2, DVec3};
use std::collections::{BTreeMap, BTreeSet};

use crate::drawing::DrawEdge;

/// How close counts as the same place, in mm: mesh points are single precision.
const NEAR: f64 = 1e-3;

/// A line in space with a direction.
#[derive(Clone, Copy)]
struct Axis {
    on: DVec3,
    dir: DVec3,
}

impl Axis {
    fn along(&self, p: DVec3) -> f64 {
        (p - self.on).dot(self.dir)
    }
    fn off(&self, p: DVec3) -> f64 {
        (p - self.on).cross(self.dir).length()
    }
    fn same(&self, on: DVec3, dir: DVec3) -> bool {
        self.dir.cross(dir).length() < 1e-6 && self.off(on) < 1e-6
    }
    /// A circle about this axis: how far along, and its radius.
    fn rim(&self, e: &EdgeInfo) -> Option<(f64, f64)> {
        e.circle.filter(|c| self.same(c.0, c.1)).map(|c| (self.along(c.0), c.2))
    }
}

struct Face {
    kind: SurfaceKind,
    /// Axis and radius of a cylinder whose wall faces its own axis.
    bore: Option<(Axis, f64)>,
    tris: Vec<[DVec3; 3]>,
    edges: Vec<usize>,
}

/// What lies past one end of a cylinder.
#[derive(Default)]
struct Past {
    /// Something closes it off.
    floor: bool,
    planes: BTreeSet<usize>,
    bores: BTreeSet<usize>,
    /// The circles of the cones, and of the rounded edges, that widen or narrow it.
    cones: Vec<(f64, f64)>,
    rounds: Vec<(f64, f64)>,
    /// The faces of it that belong to the hole: what widens, narrows or closes it.
    own: BTreeSet<usize>,
    /// The whole angle of a drill's point that closes it, in degrees; 0 for a flat, none for
    /// anything else.
    point: Option<f64>,
}

/// A whole cylinder of a hole: one diameter of it.
struct Step {
    axis: Axis,
    radius: f64,
    faces: BTreeSet<usize>,
    /// Its near and far end along the axis, and what is past each.
    ends: [f64; 2],
    past: [Past; 2],
}

/// A hole with its faces.
pub(crate) struct Bore {
    pub hole: Hole,
    pub faces: Vec<FaceH>,
    /// The flat it goes into, where that is one.
    pub into: Option<FaceH>,
    /// The angle of the drill's point at its end in degrees, 0 where it is flat or goes through.
    pub tip: f64,
}

/// The holes of a body with their faces, the widened end first.
pub(crate) fn bores(engine: &mut Engine, h: construct_geom::BodyH) -> Result<Vec<Bore>, String> {
    let Some((faces, handles, edges)) = looked_at(engine, h)? else { return Ok(vec![]) };
    let steps = steps(&faces, &edges);
    let mut out = Vec::new();
    for (i, s) in steps.iter().enumerate() {
        for end in 0..2 {
            if s.past[end].floor || next(&steps, i, end).is_some() {
                continue;
            }
            let hole = from(&steps, i, end);
            let mut own: BTreeSet<usize> = &s.faces | &s.past[end].own;
            let mut tip = Some(0.0);
            let (mut at, mut far) = (i, 1 - end);
            let mut been = BTreeSet::new();
            while been.insert(at) {
                let o = &steps[at];
                own.extend(&o.faces);
                own.extend(&o.past[far].own);
                match next(&steps, at, far) {
                    Some((j, into)) => {
                        own.extend(o.past[far].planes.intersection(&steps[j].past[into].planes));
                        own.extend(&steps[j].past[into].own);
                        (at, far) = (j, 1 - into);
                    }
                    None => {
                        if o.past[far].floor {
                            tip = o.past[far].point;
                        }
                        break;
                    }
                }
            }
            let mouth: Vec<usize> = s.past[end].planes.iter().copied().filter(|p| !own.contains(p)).collect();
            let Some(tip) = tip else { continue };
            out.push(Bore {
                into: if let [one] = mouth[..] && s.past[end].rounds.is_empty() { Some(handles[one]) } else { None },
                faces: own.iter().map(|f| handles[*f]).collect(),
                hole,
                tip,
            });
        }
    }
    out.sort_by_key(|b| b.hole.wider.is_empty() && b.hole.sink.is_none());
    Ok(out)
}

type Edges = Vec<(EdgeInfo, Vec<usize>)>;

/// The faces of a body, their handles and its edges; none where no face can be a hole's.
fn looked_at(engine: &mut Engine, h: construct_geom::BodyH) -> Result<Option<(Vec<Face>, Vec<FaceH>, Edges)>, String> {
    let k = engine.kernel();
    let mesh = k.tessellate(h, Quality::default()).map_err(|e| e.to_string())?;
    let mut faces = Vec::new();
    for f in &mesh.faces {
        let i = k.face_info(*f).map_err(|e| e.to_string())?;
        let bore = i.axis.filter(|_| i.kind == SurfaceKind::Cylinder).and_then(|(on, dir, r)| {
            let a = Axis { on, dir: dir.normalize() };
            let out = i.point - on - a.dir * a.along(i.point);
            (i.normal.dot(out) < 0.0).then_some((a, r))
        });
        faces.push(Face { kind: i.kind, bore, tris: Vec::new(), edges: Vec::new() });
    }
    if faces.iter().all(|f| f.bore.is_none()) {
        return Ok(None);
    }
    for (t, f) in mesh.indices.chunks_exact(3).zip(&mesh.tri_face) {
        faces[*f as usize].tris.push([0, 1, 2].map(|i| DVec3::from(mesh.positions[t[i] as usize].map(f64::from))));
    }
    let place: BTreeMap<FaceH, usize> = mesh.faces.iter().enumerate().map(|(i, f)| (*f, i)).collect();
    let mut edges: Edges = Vec::new();
    // the tip of a cone is an edge without a line
    let drawn: BTreeSet<_> = mesh.edges.iter().map(|e| e.0).collect();
    for (e, of) in k.edge_face_map(h).map_err(|e| e.to_string())?.into_iter().filter(|e| drawn.contains(&e.0)) {
        let of: Vec<usize> = of.iter().filter_map(|f| place.get(f).copied()).collect();
        for f in &of {
            faces[*f].edges.push(edges.len());
        }
        edges.push((k.edge_info(e).map_err(|e| e.to_string())?, of));
    }
    Ok(Some((faces, mesh.faces.clone(), edges)))
}

/// Every round hole that opens somewhere, once for each end it opens at.
pub(crate) fn find(engine: &mut Engine, scene: &Scene, named: &[DrawEdge]) -> Result<Vec<Hole>, String> {
    let mut out = Vec::new();
    for b in scene.bodies.iter().filter(|b| b.visible) {
        let SceneBodyKind::Solid { h, .. } = b.kind else { continue };
        let Some((faces, _, edges)) = looked_at(engine, h)? else { continue };
        let steps = steps(&faces, &edges);
        for (i, s) in steps.iter().enumerate() {
            for end in 0..2 {
                if !s.past[end].floor && next(&steps, i, end).is_none() {
                    let mut hole = from(&steps, i, end);
                    let a = Axis { on: hole.at, dir: hole.dir };
                    hole.thread = named.iter().find(|e| e.body == b.id && e.thread.is_some() && a.rim(&e.info).is_some_and(|r| (r.1 - hole.radius).abs() < 1e-6)).and_then(|e| e.thread.clone());
                    out.push(hole);
                }
            }
        }
    }
    Ok(out)
}

/// The whole cylinders that face their axis. What is open along a side, such as the end of a slot
/// or a rounded inside corner, is no hole.
fn steps(faces: &[Face], edges: &[(EdgeInfo, Vec<usize>)]) -> Vec<Step> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        let Some((axis, radius)) = f.bore else { continue };
        if !seen.insert(i) {
            continue;
        }
        // its other halves
        let mut own = BTreeSet::from([i]);
        let mut todo = vec![i];
        while let Some(f) = todo.pop() {
            for n in faces[f].edges.iter().flat_map(|e| &edges[*e].1) {
                if faces[*n].bore.is_some_and(|(a, r)| axis.same(a.on, a.dir) && (r - radius).abs() < 1e-6) && own.insert(*n) {
                    todo.push(*n);
                }
            }
        }
        seen.extend(&own);
        let pts = || own.iter().flat_map(|f| &faces[*f].tris).flatten();
        let x = axis.dir.any_orthonormal_vector();
        let y = axis.dir.cross(x);
        let mut turn: Vec<f64> = pts().map(|p| (*p - axis.on).dot(y).atan2((*p - axis.on).dot(x))).collect();
        turn.sort_by(f64::total_cmp);
        let Some((first, last)) = turn.first().copied().zip(turn.last().copied()) else { continue };
        let gap = turn.windows(2).map(|w| w[1] - w[0]).fold(first + std::f64::consts::TAU - last, f64::max);
        if gap > std::f64::consts::FRAC_PI_2 {
            continue;
        }
        let (lo, hi) = pts().fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(axis.along(*p)), b.max(axis.along(*p))));
        // a circle is known more closely than the mesh
        let rims: Vec<f64> = own.iter().flat_map(|f| &faces[*f].edges).filter_map(|e| axis.rim(&edges[*e].0)).map(|r| r.0).collect();
        let ends = [lo, hi].map(|t| rims.iter().copied().find(|r| (r - t).abs() < NEAR).unwrap_or(t));
        let past = [0, 1].map(|end| past(faces, edges, &own, axis, ends, end));
        out.push(Step { axis, radius, faces: own, ends, past });
    }
    out
}

/// What is past an end of a cylinder: through the cones and rounded edges about its axis, as
/// far as the first flat or cylinder.
fn past(faces: &[Face], edges: &[(EdgeInfo, Vec<usize>)], own: &BTreeSet<usize>, axis: Axis, ends: [f64; 2], end: usize) -> Past {
    let mut out = Past::default();
    let middle = (ends[0] + ends[1]) / 2.0;
    // ahead is out of this end
    let ahead = |t: f64| if end == 1 { t - ends[1] } else { ends[0] - t };
    let mut seen = own.clone();
    let mut todo: Vec<usize> = own
        .iter()
        .flat_map(|f| &faces[*f].edges)
        .filter(|e| (axis.along(edges[**e].0.mid) > middle) == (end == 1))
        .flat_map(|e| edges[*e].1.iter().copied())
        .collect();
    while let Some(f) = todo.pop() {
        if !seen.insert(f) {
            continue;
        }
        let face = &faces[f];
        let rims: Vec<(f64, f64)> = face.edges.iter().filter_map(|e| axis.rim(&edges[*e].0)).collect();
        let tip = || face.tris.iter().flatten().filter(|p| axis.off(**p) < NEAR).map(|p| ahead(axis.along(*p))).find(|t| *t > -NEAR);
        match face.kind {
            SurfaceKind::Plane => {
                out.planes.insert(f);
                if face.tris.iter().any(|t| crosses(axis, t).is_some_and(|t| ahead(t) > -NEAR)) {
                    out.floor = true;
                    out.own.insert(f);
                    out.point = out.point.or(Some(0.0));
                }
            }
            SurfaceKind::Cylinder => {
                out.bores.insert(f);
            }
            // a ball end, but not the far side of a hollow ball
            SurfaceKind::Sphere => {
                let r = rims.iter().map(|r| r.1).fold(0.0, f64::max);
                out.floor |= tip().is_some_and(|t| t < r + NEAR);
            }
            SurfaceKind::Cone if !rims.is_empty() && tip().is_some() => {
                out.floor = true;
                out.own.insert(f);
                let (t, r) = rims.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or_default();
                out.point = tip().map(|p| 2.0 * r.atan2((p - ahead(t)).abs()).to_degrees());
            }
            SurfaceKind::Cone | SurfaceKind::Torus if rims.iter().any(|r| (r.1 - rims[0].1).abs() > NEAR) => {
                out.own.insert(f);
                if face.kind == SurfaceKind::Cone { &mut out.cones } else { &mut out.rounds }.extend(&rims);
                todo.extend(face.edges.iter().flat_map(|e| &edges[*e].1));
            }
            _ => {}
        }
    }
    out
}

/// Where along the axis it goes through a triangle.
fn crosses(a: Axis, t: &[DVec3; 3]) -> Option<f64> {
    let x = a.dir.any_orthonormal_vector();
    let y = a.dir.cross(x);
    let [p, q, r] = t.map(|p| DVec2::new((p - a.on).dot(x), (p - a.on).dot(y)));
    let area = (q - p).perp_dot(r - p);
    if area.abs() < 1e-12 {
        return None;
    }
    let w = [q.perp_dot(r), r.perp_dot(p), p.perp_dot(q)].map(|w| w / area);
    // on the line between two triangles is inside
    w.iter().all(|w| *w > -1e-6).then(|| t.iter().zip(w).map(|(p, w)| a.along(*p) * w).sum())
}

/// The step a step goes on into at an end, and the end of that one it comes in by.
fn next(steps: &[Step], i: usize, end: usize) -> Option<(usize, usize)> {
    let s = &steps[i];
    steps.iter().enumerate().filter(|(j, o)| *j != i && s.axis.same(o.axis.on, o.axis.dir)).find_map(|(j, o)| {
        // their axes may point opposite ways
        let into = if s.axis.dir.dot(o.axis.dir) > 0.0 { 1 - end } else { end };
        let meets = !s.past[end].bores.is_disjoint(&o.faces) || !s.past[end].planes.is_disjoint(&o.past[into].planes);
        meets.then_some((j, into))
    })
}

/// The hole as seen at the end it opens by.
fn from(steps: &[Step], first: usize, end: usize) -> Hole {
    let s = &steps[first];
    let dir = if end == 1 { s.axis.dir } else { -s.axis.dir };
    let out = Axis { on: s.axis.on, dir };
    let up = |t: f64| if end == 1 { t } else { -t };
    let widest = |rims: &[(f64, f64)]| rims.iter().copied().map(|(t, r)| (up(t), r)).filter(|r| r.1 > s.radius + NEAR).max_by(|a, b| a.0.total_cmp(&b.0));
    let sink = widest(&s.past[end].cones);
    let top = [sink, widest(&s.past[end].rounds)].into_iter().flatten().map(|r| r.0).fold(up(s.ends[end]), f64::max);
    let sink = sink.and_then(|(t, r)| {
        let (t0, r0) = s.past[end].cones.iter().map(|(t, r)| (up(*t), *r)).min_by(|a, b| a.0.total_cmp(&b.0))?;
        (t - t0 > NEAR).then(|| (r, 2.0 * ((r - r0) / (t - t0)).atan().to_degrees()))
    });
    // inwards: each step's radius, how deep it goes, and whether it is closed there
    let mut walk = Vec::new();
    let (mut i, mut near) = (first, end);
    let mut been = BTreeSet::new();
    while been.insert(i) {
        let far = 1 - near;
        let o = &steps[i];
        walk.push((o.radius, top - out.along(o.axis.on + o.axis.dir * o.ends[far]), o.past[far].floor));
        match next(steps, i, far) {
            Some((j, into)) => (i, near) = (j, into),
            None => break,
        }
    }
    let main = walk.iter().enumerate().min_by(|a, b| a.1.0.total_cmp(&b.1.0)).map_or(0, |m| m.0);
    Hole {
        at: out.on + dir * top,
        dir,
        radius: walk[main].0,
        depth: walk[main].2.then_some(walk[main].1),
        thread: None,
        wider: walk[..main].iter().map(|w| (w.0, w.1)).collect(),
        sink,
    }
}
