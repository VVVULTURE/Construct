//! Features found in a body that has none: holes, chamfers and rounded edges, and what puts them
//! in the place of its faces. A thing is only taken for one when the body comes out the same with
//! it taken off and made again.

use crate::holes;
use construct_geom::{BodyH, CurveKind, EdgeH, EdgeInfo, FaceH, FaceInfo, MassProps, SurfaceKind};
use construct_model::command::Command;
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::{AlignOn, BodyId, ChamferType, Document, EdgeRef, FaceRef, FeatureKind, Hint, HoleAt, HoleDepth, HoleKind, HolePlace};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};

/// Something found in a body.
#[derive(Debug, Clone)]
pub struct Found {
    /// What it is, in words.
    pub what: String,
    /// The faces it consists of.
    pub faces: Vec<FaceRef>,
    /// Small ones at its ends, which may have to go with it.
    caps: Vec<FaceRef>,
    /// Several holes one by one, where they do not go together.
    singly: Vec<Found>,
    make: Make,
}

impl Found {
    /// "Hole", "Chamfer" or "Fillet".
    pub fn sort(&self) -> &'static str {
        match self.make {
            Make::Hole { .. } => "Hole",
            Make::Chamfer { .. } => "Chamfer",
            Make::Round { .. } => "Fillet",
        }
    }
}

#[derive(Debug, Clone)]
enum Make {
    /// Holes of one size into one face.
    Hole { into: FaceInfo, at: Vec<DVec3>, kind: HoleKind, diameter: f64, depth: Option<f64>, tip: f64 },
    /// Between the faces of each pair, near its point.
    Chamfer { edges: Vec<Between>, distance: f64 },
    Round { edges: Vec<Between>, radius: f64 },
}

/// Where the edge was that a blend has taken away.
#[derive(Debug, Clone)]
struct Between {
    sides: [FaceInfo; 2],
    by: DVec3,
}

/// How near figures of a file have to be to count as the same.
const NEAR: f64 = 1e-5;

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= NEAR * a.abs().max(b.abs()).max(1.0)
}

/// Whether two faces lie on the same surface.
fn same_surface(a: &FaceInfo, b: &FaceInfo) -> bool {
    if a.kind != b.kind {
        return false;
    }
    match (a.kind, a.axis, b.axis) {
        (SurfaceKind::Plane, ..) => a.normal.dot(b.normal) > 1.0 - 1e-9 && near((b.point - a.point).dot(a.normal), 0.0),
        (SurfaceKind::Sphere, Some(x), Some(y)) => near(x.0.distance(y.0), 0.0) && near(x.2, y.2),
        (_, Some(x), Some(y)) => x.1.cross(y.1).length() < 1e-6 && near((y.0 - x.0).cross(x.1.normalize()).length(), 0.0) && near(x.2, y.2),
        _ => a.point.distance(b.point) < NEAR,
    }
}

/// A body with its faces and edges looked at.
struct Look {
    faces: Vec<(FaceH, FaceInfo)>,
    place: HashMap<FaceH, usize>,
    edges: Vec<(EdgeH, EdgeInfo, Vec<usize>)>,
    /// The edges of each face.
    of: Vec<Vec<usize>>,
}

impl Look {
    fn new(engine: &mut Engine, h: BodyH) -> Result<Look, String> {
        let e = |e: construct_geom::KernelError| e.to_string();
        let k = engine.kernel();
        let faces = k.faces(h).map_err(e)?.into_iter().map(|f| Ok((f, k.face_info(f).map_err(e)?))).collect::<Result<Vec<_>, String>>()?;
        let place: HashMap<_, _> = faces.iter().enumerate().map(|(i, f)| (f.0, i)).collect();
        let mut of = vec![vec![]; faces.len()];
        let mut edges = vec![];
        for (x, fs) in k.edge_face_map(h).map_err(e)? {
            let fs: Vec<usize> = fs.iter().filter_map(|f| place.get(f).copied()).collect();
            // a seam, or the tip of a cone, is between nothing
            let Ok(i) = k.edge_info(x) else { continue };
            if fs.len() == 2 && fs[0] != fs[1] {
                fs.iter().for_each(|f| of[*f].push(edges.len()));
                edges.push((x, i, fs));
            }
        }
        Ok(Look { faces, place, edges, of })
    }

    fn other(&self, edge: usize, face: usize) -> usize {
        let e = &self.edges[edge].2;
        if e[0] == face { e[1] } else { e[0] }
    }

    /// The angle between the outward normals of the two faces in the middle of an edge.
    fn turn(&self, engine: &mut Engine, edge: usize) -> Option<f64> {
        let (_, i, f) = &self.edges[edge];
        let k = engine.kernel();
        let [a, b] = [f[0], f[1]].map(|f| k.normals_at(self.faces[f].0, &[i.mid]).ok().and_then(|n| n.first().copied()));
        Some(a?.angle_between(b?))
    }
}

fn body_of(scene: &Scene, id: BodyId) -> Result<BodyH, String> {
    match scene.body(id).map(|b| &b.kind) {
        Some(SceneBodyKind::Solid { h, .. }) => Ok(*h),
        Some(_) => Err("features are found in solids only".into()),
        None => Err("the body is not there".into()),
    }
}

/// Everything the body seems to have, before it is tried.
fn guesses(engine: &mut Engine, h: BodyH, id: BodyId) -> Result<Vec<Found>, String> {
    let look = Look::new(engine, h)?;
    let names = engine.face_names(id);
    let refs = |faces: &BTreeSet<usize>| -> Vec<FaceRef> {
        faces.iter().filter_map(|f| {
            let (h, i) = &look.faces[*f];
            Some(FaceRef { body: id, name: names.get(h)?.clone(), hint: Some(Hint { point: i.point, dir: i.normal, of: 0 }) })
        }).collect()
    };
    // what stands beside these faces and is smaller than each of them
    let caps = |faces: &BTreeSet<usize>| -> Vec<FaceRef> {
        let least = faces.iter().map(|f| look.faces[*f].1.area).fold(f64::MAX, f64::min);
        refs(&faces.iter().flat_map(|f| look.of[*f].iter().map(|e| look.other(*e, *f))).filter(|n| !faces.contains(n) && look.faces[*n].1.area < least).collect())
    };
    let mut out = vec![];
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let figure = |v: f64| { let r = (v * 1e3).round() / 1e3; format!("{r}") };

    // holes, those of one size in one face together
    let mut groups: Vec<(BTreeSet<usize>, Make)> = vec![];
    let mut own: Vec<Vec<BTreeSet<usize>>> = vec![];
    for b in holes::bores(engine, h)? {
        let faces: BTreeSet<usize> = b.faces.iter().filter_map(|f| look.place.get(f).copied()).collect();
        let Some(into) = b.into.and_then(|f| look.place.get(&f).copied()) else { continue };
        if !used.is_disjoint(&faces) || look.faces[into].1.kind != SurfaceKind::Plane {
            continue;
        }
        let mm = |v: f64| format!("{v} mm");
        let kind = match (&b.hole.wider[..], b.hole.sink) {
            ([], None) => HoleKind::Simple,
            ([(r, d)], None) => HoleKind::Counterbore { diameter: mm(2.0 * r), depth: mm(*d) },
            ([], Some((r, a))) => HoleKind::Countersink { diameter: mm(2.0 * r), angle: format!("{a} deg") },
            _ => continue,
        };
        used.extend(&faces);
        let (diameter, depth) = (2.0 * b.hole.radius, b.hole.depth);
        let alike = groups.iter_mut().zip(&mut own).find(|(g, _)| matches!(&g.1, Make::Hole { into: i, kind: k, diameter: d, depth: e, tip, .. }
            if same_surface(i, &look.faces[into].1) && alike(k, &kind) && near(*d, diameter) && near(*tip, b.tip) && match (e, depth) { (Some(a), Some(b)) => near(*a, b), (None, None) => true, _ => false }));
        match alike {
            Some(((f, Make::Hole { at, .. }), own)) => {
                f.extend(&faces);
                own.push(faces);
                at.push(b.hole.at);
            }
            _ => {
                own.push(vec![faces.clone()]);
                groups.push((faces, Make::Hole { into: look.faces[into].1.clone(), at: vec![b.hole.at], kind, diameter, depth, tip: b.tip }));
            }
        }
    }
    for ((faces, make), own) in groups.into_iter().zip(own) {
        let Make::Hole { into, at, kind, diameter, depth, tip } = &make else { continue };
        let sort = match kind {
            HoleKind::Simple => "",
            HoleKind::Counterbore { .. } => ", counterbored",
            HoleKind::Countersink { .. } => ", countersunk",
        };
        let deep = depth.map_or("through".into(), |d| format!("{} deep", figure(d)));
        let called = |many: &str| format!("{many} Ø{} {deep}{sort}", figure(*diameter));
        let many = if at.len() > 1 { format!("{} holes", at.len()) } else { "Hole".into() };
        let one = |(p, f): (&DVec3, &BTreeSet<usize>)| {
            let make = Make::Hole { into: into.clone(), at: vec![*p], kind: kind.clone(), diameter: *diameter, depth: *depth, tip: *tip };
            Found { what: called("Hole"), faces: refs(f), caps: vec![], singly: vec![], make }
        };
        let singly = if at.len() > 1 { at.iter().zip(&own).map(one).collect() } else { vec![] };
        out.push(Found { what: called(&many), faces: refs(&faces), caps: vec![], singly, make });
    }

    // rounded edges: tangent to what is on both sides, all of one radius that hang together
    let mut turns: Vec<Option<f64>> = vec![None; look.edges.len()];
    for (i, t) in turns.iter_mut().enumerate() {
        *t = look.turn(engine, i);
    }
    let smooth = |e: usize| turns[e].is_some_and(|t| t < 1e-3);
    let radius = |f: usize| -> Option<f64> {
        let i = &look.faces[f].1;
        let (on, dir, r) = i.axis?;
        match i.kind {
            SurfaceKind::Cylinder | SurfaceKind::Sphere => Some(r),
            SurfaceKind::Torus => {
                // (its axis has the radius of the ring)
                let d = dir.normalize();
                let up = (i.point - on).dot(d);
                let off = ((i.point - on) - d * up).length();
                Some((off - r).hypot(up))
            }
            _ => None,
        }
    };
    // the two faces a blend goes between: across the edges that run along it
    let between = |f: usize| -> Option<Between> {
        let i = &look.faces[f].1;
        let (_, dir, _) = i.axis?;
        let along: Vec<usize> = look.of[f].iter().copied().filter(|e| smooth(*e) && {
            let x = &look.edges[*e].1;
            match i.kind {
                SurfaceKind::Cylinder => x.kind == CurveKind::Line && (x.end - x.start).normalize_or_zero().cross(dir.normalize()).length() < 1e-6,
                SurfaceKind::Torus => x.circle.is_some_and(|c| c.1.cross(dir.normalize()).length() < 1e-6 && near((c.0 - i.axis.unwrap().0).cross(dir.normalize()).length(), 0.0)),
                _ => false,
            }
        }).collect();
        let sides: BTreeSet<usize> = along.iter().map(|e| look.other(*e, f)).collect();
        // (one side in several pieces is one surface)
        let mut two: Vec<usize> = vec![];
        for s in sides {
            if !two.iter().any(|t| same_surface(&look.faces[*t].1, &look.faces[s].1)) {
                two.push(s);
            }
        }
        let [a, b] = two[..] else { return None };
        Some(Between { sides: [look.faces[a].1.clone(), look.faces[b].1.clone()], by: i.point })
    };
    let blends: BTreeMap<usize, (f64, Option<Between>)> = (0..look.faces.len()).filter(|f| !used.contains(f)).filter_map(|f| {
        let (r, b) = (radius(f)?, between(f));
        // a corner is a piece of a ball among rounded edges
        let corner = look.faces[f].1.kind == SurfaceKind::Sphere && !look.of[f].is_empty() && look.of[f].iter().all(|e| smooth(*e));
        (b.is_some() || corner).then_some((f, (r, b)))
    }).collect();
    let mut seen = BTreeSet::new();
    for (&f, (r, _)) in &blends {
        if !seen.insert(f) {
            continue;
        }
        let mut group = BTreeSet::from([f]);
        let mut todo = vec![f];
        while let Some(x) = todo.pop() {
            for n in look.of[x].iter().map(|e| look.other(*e, x)) {
                if blends.get(&n).is_some_and(|b| near(b.0, *r)) && seen.insert(n) {
                    group.insert(n);
                    todo.push(n);
                }
            }
        }
        let edges: Vec<Between> = group.iter().filter_map(|f| blends[f].1.clone()).collect();
        if edges.is_empty() {
            continue;
        }
        let many = if edges.len() > 1 { format!("{} rounded edges", edges.len()) } else { "Rounded edge".into() };
        used.extend(&group);
        out.push(Found { what: format!("{many}, radius {}", figure(*r)), faces: refs(&group), caps: caps(&group), singly: vec![], make: Make::Round { edges, radius: *r } });
    }

    // chamfers: a strip that leans the same way from what is on both its sides
    let mut cut: BTreeMap<usize, (f64, Between)> = BTreeMap::new();
    for f in (0..look.faces.len()).filter(|f| !used.contains(f)) {
        let i = &look.faces[f].1;
        let mut best: Option<(f64, f64, Between)> = None;
        for (n, a) in look.of[f].iter().enumerate() {
            for b in &look.of[f][n + 1..] {
                let (sa, sb) = (look.other(*a, f), look.other(*b, f));
                let (Some(ta), Some(tb)) = (turns[*a], turns[*b]) else { continue };
                if sa == sb || !near(ta, tb) || ta < 0.05 || used.contains(&sa) || used.contains(&sb) {
                    continue;
                }
                let (ea, eb) = (&look.edges[*a].1, &look.edges[*b].1);
                let wide = match i.kind {
                    SurfaceKind::Plane if ea.kind == CurveKind::Line && eb.kind == CurveKind::Line => {
                        let d = (ea.end - ea.start).normalize_or_zero();
                        if d.cross((eb.end - eb.start).normalize_or_zero()).length() > 1e-6 {
                            continue;
                        }
                        (eb.mid - ea.mid).cross(d).length()
                    }
                    SurfaceKind::Cone => {
                        let (Some(x), Some(y)) = (ea.circle, eb.circle) else { continue };
                        (x.2 - y.2).hypot(x.0.distance(y.0))
                    }
                    _ => continue,
                };
                let small = i.area < look.faces[sa].1.area.min(look.faces[sb].1.area);
                // both edges fold the same way, so the faces beside it meet over it at twice the angle
                let far = 2.0 * ta;
                if !small || wide < 1e-6 || far > std::f64::consts::PI - 0.05 {
                    continue;
                }
                let distance = wide / (2.0 * ta.cos());
                if best.as_ref().is_none_or(|w| wide < w.0) {
                    best = Some((wide, distance, Between { sides: [look.faces[sa].1.clone(), look.faces[sb].1.clone()], by: i.point }));
                }
            }
        }
        if let Some((_, d, b)) = best {
            cut.insert(f, (d, b));
        }
    }
    let mut seen = BTreeSet::new();
    for (&f, (d, _)) in &cut {
        if !seen.insert(f) {
            continue;
        }
        let mut group = BTreeSet::from([f]);
        let mut todo = vec![f];
        while let Some(x) = todo.pop() {
            for n in look.of[x].iter().map(|e| look.other(*e, x)) {
                if cut.get(&n).is_some_and(|b| near(b.0, *d)) && seen.insert(n) {
                    group.insert(n);
                    todo.push(n);
                }
            }
        }
        let edges: Vec<Between> = group.iter().map(|f| cut[f].1.clone()).collect();
        let many = if edges.len() > 1 { format!("{} chamfers", edges.len()) } else { "Chamfer".into() };
        out.push(Found { what: format!("{many}, {} wide", figure(*d)), faces: refs(&group), caps: caps(&group), singly: vec![], make: Make::Chamfer { edges, distance: *d } });
    }
    Ok(out)
}

/// Whether two holes widen alike.
fn alike(a: &HoleKind, b: &HoleKind) -> bool {
    let of = |t: &str| t.split(' ').next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(f64::NAN);
    match (a, b) {
        (HoleKind::Simple, HoleKind::Simple) => true,
        (HoleKind::Counterbore { diameter: a, depth: b }, HoleKind::Counterbore { diameter: c, depth: d }) | (HoleKind::Countersink { diameter: a, angle: b }, HoleKind::Countersink { diameter: c, angle: d }) => near(of(a), of(c)) && near(of(b), of(d)),
        _ => false,
    }
}

/// The edge between two such faces that is nearest to where a blend was.
fn edge_ref(engine: &mut Engine, id: BodyId, look: &Look, b: &Between) -> Option<EdgeRef> {
    let k = engine.kernel();
    let (e, i) = look.edges.iter().filter(|(_, _, f)| {
        let (x, y) = (&look.faces[f[0]].1, &look.faces[f[1]].1);
        (same_surface(x, &b.sides[0]) && same_surface(y, &b.sides[1])) || (same_surface(y, &b.sides[0]) && same_surface(x, &b.sides[1]))
    }).map(|(e, i, _)| (k.edge_distance(*e, b.by).unwrap_or(f64::MAX), *e, i)).min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| (x.1, x.2))?;
    let name = engine.edge_names(id).remove(&e)?;
    Some(EdgeRef { body: id, name, hint: Some(Hint { point: i.mid, dir: (i.end - i.start).normalize_or_zero(), of: 0 }) })
}

/// What makes it again on a design it has been taken off.
fn made(engine: &mut Engine, doc: &Document, id: BodyId, make: &Make) -> Result<FeatureKind, String> {
    let s = engine.recompute(doc);
    let h = sound(&s, id)?.0;
    let look = Look::new(engine, h)?;
    Ok(match make {
        Make::Hole { into, at, kind, diameter, depth, tip } => {
            let names = engine.face_names(id);
            let (x, i) = look.faces.iter().filter(|(_, i)| same_surface(i, into)).min_by(|a, b| a.1.point.distance(at[0]).total_cmp(&b.1.point.distance(at[0]))).ok_or("the face of a hole is gone")?;
            let face = FaceRef { body: id, name: names.get(x).cloned().ok_or("a face has no name")?, hint: Some(Hint { point: i.point, dir: i.normal, of: 0 }) };
            FeatureKind::Hole {
                sketch: construct_model::FeatureId(0),
                place: Some(HolePlace { face, at: HoleAt::Over(at.iter().map(|p| AlignOn::Place { place: p.to_array().map(|v| format!("{v} mm")) }).collect()) }),
                points: vec![],
                kind: kind.clone(),
                diameter: format!("{diameter} mm"),
                depth: depth.map_or(HoleDepth::ThroughAll, |d| HoleDepth::Distance(format!("{d} mm"))),
                tip_angle: if *tip > 0.0 { format!("{tip} deg") } else { String::new() },
                targets: vec![id],
                thread: String::new(),
            }
        }
        Make::Chamfer { edges, distance } => {
            let edges = edges.iter().map(|b| edge_ref(engine, id, &look, b).ok_or("the edge of a chamfer is not there")).collect::<Result<Vec<_>, _>>()?;
            FeatureKind::Chamfer { edges, distance: format!("{distance} mm"), kind: ChamferType::default(), second: String::new(), flip: false }
        }
        Make::Round { edges, radius } => {
            let edges = edges.iter().map(|b| edge_ref(engine, id, &look, b).ok_or("the edge of a rounding is not there")).collect::<Result<Vec<_>, _>>()?;
            FeatureKind::Fillet { edges, radius: format!("{radius} mm"), radius_end: String::new(), how: Default::default() }
        }
    })
}

/// The body of a scene without errors, and what it weighs.
fn sound(s: &Scene, id: BodyId) -> Result<(BodyH, MassProps), String> {
    if let Some(e) = s.status.values().flat_map(|s| &s.errors).next() {
        return Err(e.clone());
    }
    match s.body(id).map(|b| (&b.kind, &b.problems)) {
        Some((SceneBodyKind::Solid { h, mass: Some(m) }, p)) if p.is_empty() => Ok((*h, m.clone())),
        Some((SceneBodyKind::Solid { .. }, _)) => Err("the body would not be sound".into()),
        Some(_) => Err("features are found in solids only".into()),
        None => Err("the body is gone".into()),
    }
}

fn with(doc: &Document, kind: FeatureKind) -> Result<(Document, Command), String> {
    let mut d = doc.clone();
    let c = Command::AddFeature { name: None, kind, index: None };
    c.apply(&mut d).map_err(|e| e.to_string())?;
    Ok((d, c))
}

/// Takes them off the body one after the other, in an order in which they come off: rounded edges
/// that end on a chamfer after that. Each has to give the same body when it is made again there.
/// Which came off with which faces, and why others did not.
#[allow(clippy::type_complexity)]
fn peel(engine: &mut Engine, doc: &Document, id: BodyId, found: &[Found], stop: &AtomicBool) -> Result<(Vec<(usize, Vec<FaceRef>)>, BTreeMap<usize, String>), String> {
    let mut cur = doc.clone();
    let s = engine.recompute(&cur);
    let (_, mut was) = sound(&s, id)?;
    let count = s.bodies.len();
    let (mut order, mut not) = (vec![], BTreeMap::new());
    let mut left: Vec<usize> = (0..found.len()).collect();
    loop {
        let before = left.len();
        let mut next = vec![];
        for i in left {
            if stop.load(Ordering::Relaxed) {
                return Err("stopped".into());
            }
            let f = &found[i];
            let mut sets = vec![f.faces.clone()];
            if !f.caps.is_empty() {
                sets.push(f.faces.iter().chain(&f.caps).cloned().collect());
            }
            let try_one = |engine: &mut Engine, faces: &[FaceRef]| -> Result<(Document, MassProps), String> {
                let (off, _) = with(&cur, FeatureKind::DeleteFace { faces: faces.to_vec() })?;
                let (_, less) = sound(&engine.recompute(&off), id)?;
                let (on, _) = with(&off, made(engine, &off, id, &f.make)?)?;
                let s = engine.recompute(&on);
                let (_, now) = sound(&s, id)?;
                if s.bodies.len() != count || !same(&was, &now) {
                    return Err("the body would come out otherwise".into());
                }
                Ok((off, less))
            };
            let mut why = String::new();
            let done = sets.into_iter().find_map(|faces| match try_one(engine, &faces) {
                Ok(d) => Some((faces, d)),
                Err(e) => {
                    why = e;
                    None
                }
            });
            match done {
                Some((faces, (off, less))) => {
                    (cur, was) = (off, less);
                    not.remove(&i);
                    order.push((i, faces));
                }
                None => {
                    not.insert(i, why);
                    next.push(i);
                }
            }
        }
        if next.is_empty() || next.len() == before {
            return Ok((order, not));
        }
        left = next;
    }
}

/// The steps that take these off and make them again, the last off first; as one step that takes
/// them all off, where that works.
fn whole(engine: &mut Engine, doc: &Document, id: BodyId, found: &[Found], order: &[(usize, Vec<FaceRef>)], at_once: bool) -> Result<Vec<Command>, String> {
    let s = engine.recompute(doc);
    let (_, was) = sound(&s, id)?;
    let (mut cur, mut cmds) = (doc.clone(), vec![]);
    let mut put = |cur: &mut Document, kind: FeatureKind| -> Result<(), String> {
        let (d, c) = with(cur, kind)?;
        *cur = d;
        cmds.push(c);
        Ok(())
    };
    if at_once {
        put(&mut cur, FeatureKind::DeleteFace { faces: order.iter().flat_map(|o| o.1.clone()).collect() })?;
    } else {
        for o in order {
            put(&mut cur, FeatureKind::DeleteFace { faces: o.1.clone() })?;
        }
    }
    for (i, _) in order.iter().rev() {
        let kind = made(engine, &cur, id, &found[*i].make)?;
        put(&mut cur, kind)?;
    }
    let now = engine.recompute(&cur);
    if now.bodies.len() != s.bodies.len() || !same(&was, &sound(&now, id)?.1) {
        return Err("the body would come out otherwise".into());
    }
    Ok(cmds)
}

/// Whether two bodies weigh the same, about the same axes.
fn same(a: &MassProps, b: &MassProps) -> bool {
    let long = (a.bbox_max - a.bbox_min).length().max(1e-9);
    let eps = 1e-6;
    let turns = a.inertia.iter().flatten().zip(b.inertia.iter().flatten()).all(|(x, y)| (x - y).abs() <= 10.0 * eps * a.volume.abs() * long * long);
    (a.volume - b.volume).abs() <= eps * a.volume.abs() && (a.area - b.area).abs() <= eps * a.area && a.centroid.distance(b.centroid) <= eps * long && a.bbox_min.distance(b.bbox_min) <= 1e-5 * long && a.bbox_max.distance(b.bbox_max) <= 1e-5 * long && turns
}

/// Works without meshes, which nothing here looks at.
fn plainly<R>(engine: &mut Engine, work: impl FnOnce(&mut Engine) -> R) -> R {
    let was = std::mem::replace(&mut engine.tessellate, false);
    let r = work(engine);
    engine.tessellate = was;
    r
}

/// The features of a body that can be taken off it and made again. Beside them what looked like one
/// and could not be, with why.
pub fn find(engine: &mut Engine, doc: &Document, id: BodyId, stop: &AtomicBool) -> Result<(Vec<Found>, Vec<(String, String)>), String> {
    plainly(engine, |engine| {
        let s = engine.recompute(doc);
        let h = body_of(&s, id)?;
        let mut all = guesses(engine, h, id)?;
        let (mut order, mut not) = peel(engine, doc, id, &all, stop)?;
        // holes that do not go together may go one by one
        if not.keys().any(|i| !all[*i].singly.is_empty()) {
            all = all.into_iter().enumerate().flat_map(|(i, mut f)| if not.contains_key(&i) && !f.singly.is_empty() { std::mem::take(&mut f.singly) } else { vec![f] }).collect();
            (order, not) = peel(engine, doc, id, &all, stop)?;
        }
        let good: BTreeSet<usize> = order.iter().map(|o| o.0).collect();
        let not = not.into_iter().map(|(i, why)| (all[i].what.clone(), why)).collect();
        Ok((all.into_iter().enumerate().filter(|f| good.contains(&f.0)).map(|f| f.1).collect(), not))
    })
}

/// The steps that make features of what was found, and what had to be left out: a rounded edge
/// that ends on a chamfer, say, where the chamfer was not chosen.
pub fn commands(engine: &mut Engine, doc: &Document, id: BodyId, found: &[Found], stop: &AtomicBool) -> Result<(Vec<Command>, Vec<String>), String> {
    plainly(engine, |engine| {
        let (order, not) = peel(engine, doc, id, found, stop)?;
        let left = not.keys().map(|i| found[*i].what.clone()).collect();
        if order.is_empty() {
            return Ok((vec![], left));
        }
        let cmds = whole(engine, doc, id, found, &order, true).or_else(|_| whole(engine, doc, id, found, &order, false))?;
        Ok((cmds, left))
    })
}
