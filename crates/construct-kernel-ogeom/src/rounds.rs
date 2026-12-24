//! Moving faces that rounded edges run along, and faces that run into the rest of a solid.
//!
//! Rounds beside a moving face are taken off, those that lie on others first, the face is moved,
//! and they are put back with the radii they had. The same without moving anything must give the
//! solid as it was; where it does not, nothing is done.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Faces go on smoothly from each other where their normals differ by less than this.
const SMOOTH: f64 = 2e-3;

/// What is done to the faces while the rounds are off.
pub(super) enum Act<'a> {
    Push(f64),
    Lean { neutral: &'a Frame3, pull: DVec3, angle: f64 },
    Carry(&'a DMat4),
}

/// A face that rounds an edge, or a corner between such.
struct Round {
    radius: f64,
    /// The faces it goes between; none for a corner.
    sides: BTreeSet<FaceH>,
    /// Those that go on from its ends.
    on: BTreeSet<FaceH>,
    /// Places on it: its middle, and the middles of its long edges.
    at: Vec<DVec3>,
    /// It takes material off instead of filling a corner.
    outer: bool,
}

/// A body worked on, and what each of its faces was at first.
struct Track {
    body: BodyH,
    faces: Vec<(FaceH, Vec<Parent>)>,
}

impl Track {
    /// What a face has become.
    fn now(&self, was: FaceH) -> Vec<FaceH> {
        self.faces.iter().filter(|(_, p)| p.iter().any(|p| matches!(p, Parent::Face(f) | Parent::FromFace(f) if *f == was))).map(|f| f.0).collect()
    }

    /// The next step's result; `made` says which round an edge of this body was for.
    fn step(&mut self, out: OpOut, made: &BTreeMap<EdgeH, FaceH>) {
        let was: HashMap<FaceH, &Vec<Parent>> = self.faces.iter().map(|(f, p)| (*f, p)).collect();
        let mut faces = Vec::new();
        for (f, parents) in &out.lineage.faces {
            let mut all: Vec<Parent> = vec![];
            for p in parents {
                match p {
                    Parent::Face(h) => all.extend(was.get(h).into_iter().flat_map(|p| p.iter().cloned())),
                    Parent::FromFace(h) => all.extend(was.get(h).into_iter().flat_map(|p| p.iter()).filter_map(|p| match p {
                        Parent::Face(x) | Parent::FromFace(x) => Some(Parent::FromFace(*x)),
                        _ => None,
                    })),
                    Parent::Edge(e) => all.extend(made.get(e).map(|f| Parent::Face(*f))),
                    _ => {}
                }
            }
            let mut one: Vec<Parent> = vec![];
            for p in all {
                if !one.contains(&p) {
                    one.push(p);
                }
            }
            faces.push((*f, one));
        }
        self.body = out.body;
        self.faces = faces;
    }
}

impl OgeomSession {
    /// The radius of a cylinder, a ball or a ring's tube, and the middle of its round nearest to
    /// a place on it.
    fn rounding(&self, face: FaceH, at: DVec3) -> KResult<Option<(f64, DVec3)>> {
        let f = self.shape(face)?;
        let Some(s) = self.model.node(f).and_then(|n| n.data().as_face()).and_then(|d| self.model.geometry().surface(d.surface)) else { return Ok(None) };
        let placed = f.transform(self.model.datums()).map_err(err)?;
        Ok(match ogeom::geom::Transformable::transformed(s, &placed, T).map_err(err)? {
            SurfaceGeometry::Cylinder(c) => {
                let c = c.cylinder();
                let (o, z) = (g(c.frame().origin()), gv(c.frame().z().vector()));
                Some((c.radius(), o + z * (at - o).dot(z)))
            }
            SurfaceGeometry::Sphere(b) => Some((b.sphere().radius(), g(b.sphere().centre()))),
            SurfaceGeometry::Torus(t) => {
                let t = t.torus();
                let (o, z) = (g(t.frame().origin()), gv(t.frame().z().vector()));
                let off = (at - o) - z * (at - o).dot(z);
                Some((t.minor_radius(), o + off.normalize_or_zero() * t.major_radius()))
            }
            _ => None,
        })
    }

    /// The rounded edges and corners of a body.
    fn rounds(&self, body: BodyH) -> KResult<BTreeMap<FaceH, Round>> {
        let mut round = BTreeMap::new();
        let mut of: BTreeMap<FaceH, Vec<(EdgeInfo, FaceH, bool)>> = BTreeMap::new();
        for (e, fs) in self.edge_face_map(body)? {
            let [a, b] = fs[..] else { continue };
            let i = self.edge_info(e)?;
            let n = [a, b].map(|f| self.normals_at(f, &[i.mid]).ok().and_then(|n| n.first().copied()).unwrap_or_default());
            let smooth = n[0].length() > 0.5 && n[1].length() > 0.5 && n[0].angle_between(n[1]) < SMOOTH;
            of.entry(a).or_default().push((i.clone(), b, smooth));
            of.entry(b).or_default().push((i, a, smooth));
        }
        for (f, edges) in &of {
            let i = self.face_info(*f)?;
            if !matches!(i.kind, SurfaceKind::Cylinder | SurfaceKind::Sphere | SurfaceKind::Torus) {
                continue;
            }
            let Some((on, dir, _)) = i.axis else { continue };
            let Some((radius, middle)) = self.rounding(*f, i.point)? else { continue };
            let dir = dir.normalize();
            let along = |x: &EdgeInfo| match i.kind {
                SurfaceKind::Cylinder => x.kind == CurveKind::Line && (x.end - x.start).normalize_or_zero().cross(dir).length() < 1e-6,
                SurfaceKind::Torus => x.circle.is_some_and(|c| c.1.normalize().cross(dir).length() < 1e-6 && (c.0 - on).cross(dir).length() < 1e-6 * (1.0 + c.2)),
                _ => false,
            };
            let long: Vec<_> = edges.iter().filter(|(x, ..)| along(x)).collect();
            let sides: BTreeSet<FaceH> = long.iter().map(|x| x.1).collect();
            let corner = i.kind == SurfaceKind::Sphere && edges.len() > 1 && edges.iter().all(|e| e.2);
            if !corner && (sides.len() < 2 || long.iter().any(|e| !e.2) || sides.contains(f)) {
                continue;
            }
            let on = edges.iter().filter(|(x, _, smooth)| *smooth && !along(x)).map(|x| x.1).collect();
            let at = std::iter::once(i.point).chain(long.iter().map(|x| x.0.mid)).collect();
            round.insert(*f, Round { radius, sides, on, at, outer: (i.point - middle).dot(i.normal) > 0.0 });
        }
        Ok(round)
    }

    /// Faces drafted as they are.
    pub(super) fn lean(&mut self, body: BodyH, faces: &[FaceH], neutral: &Frame3, pull: DVec3, angle: f64) -> KResult<OpOut> {
        let (s, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = faces.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        let plane = ogeom::math::Plane::new(frame(neutral)?);
        let built = ogeom::offset::apply_draft(&mut self.model, &s, &picked, plane, dir(pull)?, angle, T).map_err(err)?;
        self.finish(built, &fs, &es)
    }

    /// Faces moved as they are.
    pub(super) fn carry(&mut self, body: BodyH, faces: &[FaceH], m: &DMat4) -> KResult<OpOut> {
        let (s, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = faces.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        let c = |i: usize| v3(m.col(i).truncate());
        let t = ogeom::math::Transform::from_parts(ogeom::math::Matrix3::from_columns(c(0), c(1), c(2)), 1.0, c(3), 1e-9).map_err(err)?;
        let built = ogeom::offset::move_faces(&mut self.model, &s, &picked, &t, T).map_err(err)?;
        self.finish(built, &fs, &es)
    }

    /// The corners of the box round a body.
    fn corners(&self, body: BodyH) -> KResult<[DVec3; 8]> {
        let (lo, hi) = self.bounds(body)?;
        Ok(std::array::from_fn(|i| DVec3::new([lo.x, hi.x][i & 1], [lo.y, hi.y][i >> 1 & 1], [lo.z, hi.z][i >> 2])))
    }

    /// Whether rounded edges run along faces that are not such themselves.
    pub(super) fn rounds_beside(&self, body: BodyH, faces: &[FaceH]) -> KResult<bool> {
        Ok(self.rounds(body)?.iter().any(|(f, r)| !faces.contains(f) && r.sides.iter().any(|s| faces.contains(s))))
    }

    /// The faces moved or drafted where rounded edges run along them; or rounds that are moved
    /// themselves made larger and smaller by it. Nothing where no such round is there, or where
    /// they cannot be put back.
    pub(super) fn with_rounds(&mut self, body: BodyH, picked: &[FaceH], act: &Act) -> KResult<Option<OpOut>> {
        let rounds = self.rounds(body)?;
        // (a round that is drafted itself becomes a cone)
        let (pushed, by) = match act { Act::Push(by) => (true, *by), _ => (false, 0.0) };
        let mut own: BTreeSet<FaceH> = picked.iter().copied().filter(|f| pushed && rounds.contains_key(f)).collect();
        // what has to go: rounds that run along a moving face or change themselves, what goes on
        // from those, and what lies on them
        let mut off: BTreeSet<FaceH> = rounds.iter().filter(|(f, r)| own.contains(f) || !picked.contains(f) && r.sides.iter().any(|s| picked.contains(s) && !own.contains(s))).map(|(f, _)| *f).collect();
        if off.is_empty() {
            return Ok(None);
        }
        // how far from where it was an edge may be found again
        let reach = match act {
            Act::Push(by) => by.abs(),
            Act::Lean { neutral, pull, angle } => self.corners(body)?.into_iter().map(|p| (p - neutral.origin).dot(pull.normalize_or_zero()).abs()).fold(0.0, f64::max) * angle.tan().abs(),
            Act::Carry(m) => self.corners(body)?.into_iter().map(|p| m.transform_point3(p).distance(p)).fold(0.0, f64::max),
        };
        loop {
            let more: Vec<FaceH> = rounds.iter().filter(|(f, r)| !off.contains(f) && (r.sides.iter().any(|s| off.contains(s)) || r.on.iter().any(|n| off.contains(n) && !rounds[n].sides.contains(f)))).map(|(f, _)| *f).collect();
            if more.is_empty() {
                break;
            }
            off.extend(more);
        }
        if !pushed && picked.iter().any(|f| off.contains(f)) {
            return Ok(None);
        }
        // a round that is moved takes along those it goes on in
        loop {
            let more: Vec<FaceH> = own.iter().flat_map(|f| rounds[f].on.iter().filter(|n| rounds.get(n).is_some_and(|r| (r.radius - rounds[f].radius).abs() < 1e-6 && !r.sides.contains(f)))).copied().filter(|n| !own.contains(n)).collect();
            if more.is_empty() {
                break;
            }
            own.extend(more);
        }
        // in which order they were made: one that lies on another after it, runs all at once
        let mut order: BTreeMap<FaceH, usize> = off.iter().map(|f| (*f, 0)).collect();
        for turn in 0.. {
            let mut still = true;
            for f in &off {
                let r = &rounds[f];
                let least = r.sides.iter().filter_map(|s| order.get(s).map(|o| o + 1)).chain(r.on.iter().filter(|n| rounds.get(n).is_some_and(|o| !o.sides.contains(f))).filter_map(|n| order.get(n).copied())).max().unwrap_or(0);
                if least > order[f] {
                    order.insert(*f, least);
                    still = false;
                }
            }
            if still {
                break;
            }
            if turn > off.len() {
                return Ok(None);
            }
        }
        let flat: Vec<FaceH> = picked.iter().copied().filter(|f| !pushed || !rounds.contains_key(f)).collect();
        let radius = |f: FaceH, by: f64| {
            let r = &rounds[&f];
            if !own.contains(&f) { r.radius } else if r.outer { r.radius - by } else { r.radius + by }
        };
        if let Some(f) = own.iter().find(|f| radius(**f, by) < 1e-6) {
            return Err(KernelError::Invalid(format!("that is as much as the round's radius of {:.4} mm or more: nothing would be left of it", rounds[f].radius)));
        }
        let last = order.values().copied().max().unwrap_or(0);
        let stands = std::cell::Cell::new(false);
        let run = |this: &mut Self, act: Option<&Act>| -> KResult<Track> {
            let by = if act.is_some() { by } else { 0.0 };
            let reach = if act.is_some() { reach } else { 0.0 };
            let bad = |t: &str| KernelError::Invalid(t.into());
            let mut t = Track { body, faces: this.faces(body)?.into_iter().map(|f| (f, vec![Parent::Face(f)])).collect() };
            for n in (0..=last).rev() {
                let gone: Vec<FaceH> = order.iter().filter(|o| *o.1 == n).flat_map(|o| t.now(*o.0)).collect();
                let out = this.remove_faces(t.body, &gone)?;
                t.step(out, &BTreeMap::new());
            }
            if let Some(act) = act.filter(|_| !flat.is_empty()) {
                let now: Vec<FaceH> = flat.iter().flat_map(|f| t.now(*f)).collect();
                if now.is_empty() {
                    return Err(bad("the face is gone without its rounds"));
                }
                let out = match act {
                    Act::Push(by) => this.move_plainly(t.body, &now, *by)?,
                    Act::Lean { neutral, pull, angle } => this.lean(t.body, &now, neutral, *pull, *angle)?,
                    Act::Carry(m) => this.carry(t.body, &now, m)?,
                };
                t.step(out, &BTreeMap::new());
            }
            stands.set(true);
            for n in 0..=last {
                let map = this.edge_face_map(t.body)?;
                let mut made: BTreeMap<EdgeH, FaceH> = BTreeMap::new();
                for f in order.iter().filter(|o| *o.1 == n).map(|o| *o.0).filter(|f| !rounds[f].sides.is_empty()) {
                    let r = &rounds[&f];
                    let sides: Vec<Vec<FaceH>> = r.sides.iter().map(|s| t.now(*s)).collect();
                    let near = 5.0 * r.radius + reach;
                    let mut any = false;
                    for (i, a) in sides.iter().enumerate() {
                        for b in &sides[i + 1..] {
                            let mut best: Option<(f64, EdgeH)> = None;
                            for (e, fs) in &map {
                                let [x, y] = fs[..] else { continue };
                                if a.contains(&x) && b.contains(&y) || a.contains(&y) && b.contains(&x) {
                                    let mut d = f64::INFINITY;
                                    for q in &r.at {
                                        d = d.min(this.edge_distance(*e, *q)?);
                                    }
                                    if d < near && best.is_none_or(|b| d < b.0) {
                                        best = Some((d, *e));
                                    }
                                }
                            }
                            if let Some((_, e)) = best {
                                if made.get(&e).is_some_and(|o| (radius(*o, by) - radius(f, by)).abs() > 1e-9) {
                                    return Err(bad("two rounds of different radius would lie on one edge"));
                                }
                                made.entry(e).or_insert(f);
                                any = true;
                            }
                        }
                    }
                    if !any {
                        return Err(bad("an edge that was rounded is gone"));
                    }
                }
                let (s, fs, es) = this.body_faces_edges(t.body)?;
                let mut ask = ogeom::fillet::BlendRequest::new();
                for (e, f) in &made {
                    ask = ask.round(vec![this.shape(*e)?.clone()], radius(*f, by));
                }
                let built = ask.build(&mut this.model, &s, T).map_err(err)?;
                let out = this.finish(built, &fs, &es)?;
                t.step(out, &made);
            }
            Ok(t)
        };
        // (whatever goes wrong here, the rounds are not of the kind that can be put back)
        let key = (body, picked.to_vec(), pushed);
        let known = self.put_back.get(&key).copied();
        let same = if known.is_none() { run(self, None).ok() } else { None };
        let good = match (known, same) {
            (Some(k), _) => k,
            (_, None) => false,
            (_, Some(t)) => {
                let size = |b: BodyH| -> KResult<[f64; 2]> { self.mass(b).map(|m| [m.volume, m.area]) };
                let (was, is) = (size(body)?, size(t.body)?);
                (0..2).all(|i| (is[i] / was[i] - 1.0).abs() < 1e-6) && self.faces(body)?.len() == t.faces.len()
            }
        };
        self.put_back.insert(key, good);
        if !good {
            return Ok(None);
        }
        stands.set(false);
        let mut t = run(self, Some(act)).map_err(|e| if !stands.get() { e } else { KernelError::Invalid(format!("the rounded edges beside it cannot be made again there: {}", match e { KernelError::Invalid(s) => s, e => e.to_string() })) })?;
        // a corner is made with its edges and says nothing of where it came from
        for f in off.iter().filter(|f| rounds[f].sides.is_empty()) {
            let mut best: Option<(f64, usize)> = None;
            for (k, x) in t.faces.iter().enumerate().filter(|(_, x)| x.1.is_empty()) {
                let i = self.face_info(x.0)?;
                let d = i.point.distance(rounds[f].at[0]);
                if i.kind == SurfaceKind::Sphere && best.is_none_or(|b| d < b.0) {
                    best = Some((d, k));
                }
            }
            if let Some((_, k)) = best {
                t.faces[k].1.push(Parent::Face(*f));
            }
        }
        Ok(Some(OpOut { body: t.body, lineage: Lineage { faces: t.faces }, warnings: vec![] }))
    }

    /// The faces moved as they are, or where they run into the rest, by what they pass over.
    pub(super) fn move_plainly(&mut self, body: BodyH, faces: &[FaceH], by: f64) -> KResult<OpOut> {
        let (s, fs, es) = self.body_faces_edges(body)?;
        let picked: Vec<Shape> = faces.iter().map(|h| self.shape(*h).cloned()).collect::<KResult<_>>()?;
        match ogeom::offset::offset_faces(&mut self.model, &s, &picked, by, T) {
            Ok(built) => self.finish(built, &fs, &es),
            Err(e) => match self.move_over(body, faces, by) {
                Ok(Some(out)) => Ok(out),
                _ => Err(err(e)),
            },
        }
    }

    /// Joins or cuts what a flat face or a whole round one passes over, where all beside it stands
    /// square to it, so that it is the same as moving it.
    fn move_over(&mut self, body: BodyH, faces: &[FaceH], by: f64) -> KResult<Option<OpOut>> {
        let [face] = *faces else { return Ok(None) };
        let own = self.face_info(face)?;
        let mut beside: Vec<FaceH> = Vec::new();
        for (e, fs) in self.edge_face_map(body)? {
            let [a, b] = fs[..] else { continue };
            let other = if a == face { b } else if b == face { a } else { continue };
            let i = self.edge_info(e)?;
            let at = [i.start, i.mid, i.end];
            let (n, m) = (self.normals_at(face, &at)?, self.normals_at(other, &at)?);
            if n.iter().zip(&m).any(|(n, m)| n.dot(*m).abs() > 1e-6) {
                return Ok(None);
            }
            beside.push(other);
        }
        let over = match own.kind {
            SurfaceKind::Plane => {
                // swept there or back: round sides are joined to those they go on from only where
                // both were made the same way
                let f = self.shape(face)?.clone();
                let way = own.normal.normalize() * by;
                let there = ogeom::algo::make_prism(&mut self.model, &f, v3(way), T).map_err(err)?.shape;
                let far = ogeom::algo::transformed(&mut self.model, &f, ogeom::math::Transform::translation(v3(way))).map_err(err)?.shape;
                let back = ogeom::algo::make_prism(&mut self.model, &far, v3(-way), T).map_err(err)?.shape;
                let back = ogeom::algo::baked_where_placed(&mut self.model, &back, T).map_err(err)?.shape;
                let mut best: Option<OpOut> = None;
                for over in [there, back] {
                    let over = self.intern_body(&over)?;
                    let out = self.over(body, face, &beside, over, by)?;
                    if best.as_ref().is_none_or(|b| out.lineage.faces.len() < b.lineage.faces.len()) {
                        best = Some(out);
                    }
                }
                return Ok(best);
            }
            SurfaceKind::Cylinder => {
                let Some((on, dir, r)) = own.axis else { return Ok(None) };
                let dir = dir.normalize();
                let ends: Vec<f64> = self.face_edges(face)?.into_iter().map(|e| self.edge_info(e).map(|i| [i.start, i.end].map(|p| (p - on).dot(dir)))).collect::<KResult<Vec<_>>>()?.concat();
                let (lo, hi) = ends.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), t| (a.min(*t), b.max(*t)));
                // (all the way round, and nothing let into it)
                if !((own.area / (std::f64::consts::TAU * r * (hi - lo)) - 1.0).abs() < 1e-6) {
                    return Ok(None);
                }
                let outer = own.normal.dot(own.point - on) > 0.0;
                let to = if outer { r + by } else { r - by };
                if to < 1e-6 {
                    return Ok(None);
                }
                let x = dir.any_orthonormal_vector();
                let fr = Frame3 { origin: on + dir * lo, x, y: dir.cross(x) };
                let [big, small] = [r.max(to), r.min(to)].map(|r| Primitive::Cylinder { r, h: hi - lo });
                let (big, small) = (self.primitive(&big, &fr)?.body, self.primitive(&small, &fr)?.body);
                self.boolean(big, small, BoolOp::Subtract)?.body
            }
            _ => return Ok(None),
        };
        self.over(body, face, &beside, over, by).map(Some)
    }

    /// Joins to a body or cuts from it what one of its faces passes over.
    fn over(&mut self, body: BodyH, face: FaceH, beside: &[FaceH], over: BodyH, by: f64) -> KResult<OpOut> {
        // whose face goes on in each side of it; its far side is the face where it is now
        let mut from: HashMap<FaceH, FaceH> = HashMap::new();
        let round = |i: &FaceInfo| i.axis.map_or((DVec3::ZERO, DVec3::ZERO, 0.0), |a| (a.0, a.1.normalize(), a.2));
        for f in self.faces(over)? {
            let i = self.face_info(f)?;
            let mut whose = face;
            for o in beside {
                let j = self.face_info(*o)?;
                let same = i.kind == j.kind && match i.kind {
                    SurfaceKind::Plane => i.normal.cross(j.normal).length() < 1e-6 && (i.point - j.point).dot(j.normal).abs() < 1e-6,
                    SurfaceKind::Cylinder => {
                        let ((p, a, r), (q, b, s)) = (round(&i), round(&j));
                        (r - s).abs() < 1e-6 && a.cross(b).length() < 1e-6 && (p - q).cross(b).length() < 1e-6
                    }
                    _ => false,
                };
                if same {
                    whose = *o;
                }
            }
            from.insert(f, whose);
        }
        let mut out = self.boolean(body, over, if by > 0.0 { BoolOp::Union } else { BoolOp::Subtract })?;
        // one face where it goes on from one that was there; splits elsewhere stay
        let new: Vec<Shape> = out.lineage.faces.iter().filter(|(_, p)| p.iter().any(|p| matches!(p, Parent::Face(h) if from.contains_key(h)))).map(|(f, _)| self.shape(*f).cloned()).collect::<KResult<_>>()?;
        let (s, fs, _) = self.body_faces_edges(out.body)?;
        let (one, _) = ogeom::heal::unify_same_domain_around(&mut self.model, &s, &new, T).map_err(err)?;
        let first: HashMap<FaceH, Vec<Parent>> = out.lineage.faces.drain(..).collect();
        out = self.finish(one, &fs, &[])?;
        for (_, parents) in &mut out.lineage.faces {
            *parents = parents.iter().flat_map(|p| match p {
                Parent::Face(h) => first.get(h).cloned().unwrap_or_default(),
                _ => vec![],
            }).collect();
        }
        for (_, parents) in &mut out.lineage.faces {
            let mut p: Vec<Parent> = vec![];
            for x in parents.drain(..) {
                let x = match x {
                    Parent::Face(h) => Parent::Face(from.get(&h).copied().unwrap_or(h)),
                    x => x,
                };
                if !p.contains(&x) {
                    p.push(x);
                }
            }
            *parents = p;
        }
        Ok(out)
    }
}
