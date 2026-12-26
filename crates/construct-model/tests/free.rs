//! Lofts along rails, turned sweeps and solids sewn from patches, with Split Face, Replace Face, Draft, Shell and Fillet
//! after them, as whole designs. The first body is held against what its sections, rails and path say it is, every
//! later one against the skin of the body before.

use construct_model::command::Command;
use construct_model::engine::{Engine, Scene, SceneBody, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use glam::DVec3;
use std::f64::consts::PI;

struct Dice(u64);
impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn of(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn part(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Between them, by tenths.
    fn size(&mut self, a: f64, b: f64) -> f64 {
        ((a + (b - a) * self.part()) * 10.0).round() / 10.0
    }
}

/// How far a drawn skin may be from the true one, and a little.
const SLACK: f64 = 0.04;
/// Seconds; anything longer is told.
const SLOW: f64 = 5.0;

struct Skin {
    all: Vec<([DVec3; 3], DVec3, u32)>,
    names: Vec<String>,
    edges: Vec<(String, Vec<DVec3>)>,
    drawn: f64,
    drawn_area: f64,
    volume: f64,
    area: f64,
    about: bool,
}

fn to_line(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let l = b - a;
    (p - (a + l * ((p - a).dot(l) / l.length_squared().max(1e-300)).clamp(0.0, 1.0))).length()
}

impl Skin {
    fn of(b: &SceneBody) -> Result<Skin, String> {
        let SceneBodyKind::Solid { mass: Some(mass), .. } = &b.kind else { return Err("it is no solid, or has no volume".into()) };
        let m = &b.mesh;
        let v = |p: [f32; 3]| DVec3::from(p.map(f64::from));
        let p = |i: u32| v(m.positions[i as usize]);
        let all: Vec<_> = m.indices.chunks_exact(3).zip(&m.tri_face).map(|(t, f)| { let t = [p(t[0]), p(t[1]), p(t[2])]; (t, (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero(), *f) }).filter(|t| t.1 != DVec3::ZERO).collect();
        if all.is_empty() {
            return Err("it cannot be drawn".into());
        }
        let edges = m.edges.iter().zip(&b.edge_names).map(|(e, n)| (n.clone(), e.1.iter().map(|q| v(*q)).collect())).collect();
        let drawn = all.iter().map(|(t, _, _)| t[0].dot(t[1].cross(t[2])) / 6.0).sum();
        let drawn_area = all.iter().map(|(t, _, _)| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0).sum();
        Ok(Skin { all, names: b.face_names.clone(), edges, drawn, drawn_area, volume: mass.volume, area: mass.area, about: mass.about })
    }
    /// By how often the skin goes round the point.
    fn holds(&self, p: DVec3) -> bool {
        let turns: f64 = self.all.iter().map(|(t, _, _)| {
            let [a, b, c] = t.map(|q| q - p);
            let (x, y, z) = (a.length(), b.length(), c.length());
            2.0 * a.dot(b.cross(c)).atan2(x * y * z + a.dot(b) * z + b.dot(c) * x + c.dot(a) * y)
        }).sum();
        turns > 2.0 * PI
    }
    /// How far the nearest of the faces is that are asked for.
    fn far(&self, p: DVec3, of: impl Fn(&str) -> bool) -> f64 {
        let asked: Vec<bool> = self.names.iter().map(|n| of(n)).collect();
        let mut best = f64::MAX;
        for ([a, b, c], n, f) in &self.all {
            let up = (p - *a).dot(*n);
            if up.abs() >= best || !asked[*f as usize] {
                continue;
            }
            let q = p - *n * up;
            let on = [(a, b), (b, c), (c, a)].iter().all(|(a, b)| (**b - **a).cross(q - **a).dot(*n) >= 0.0);
            best = best.min(if on { up.abs() } else { to_line(p, *a, *b).min(to_line(p, *b, *c)).min(to_line(p, *c, *a)) });
        }
        best
    }
    /// Whether what lies nearest is a round. (One beside a changed face goes along with it, and the room it lies in changes.)
    fn at_round(&self, p: DVec3) -> bool {
        self.far(p, |f| f.contains("blend")) < self.far(p, |f| !f.contains("blend")) + 1e-9
    }
    fn edge(&self, p: DVec3, of: impl Fn(&str) -> bool) -> f64 {
        self.edges.iter().filter(|e| of(&e.0)).flat_map(|e| e.1.windows(2)).map(|w| to_line(p, w[0], w[1])).fold(f64::MAX, f64::min)
    }
    fn places(&self, d: &mut Dice, n: usize, reach: f64) -> Vec<DVec3> {
        (0..n).map(|_| {
            let ([a, b, c], up, _) = &self.all[d.of(self.all.len())];
            let (mut u, mut v) = (d.part(), d.part());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            *a + (*b - *a) * u + (*c - *a) * v + *up * ((d.part() * 2.0 - 1.0) * reach)
        }).collect()
    }
    /// The face's one normal, a point of it and its greatest extent, where it is flat.
    fn flat(&self, name: &str) -> Option<(DVec3, DVec3)> {
        let f = self.names.iter().position(|n| n == name)? as u32;
        let mut t = self.all.iter().filter(|t| t.2 == f);
        let first = t.next()?;
        t.all(|t| t.1.dot(first.1) > 0.99999 && (t.0[0] - first.0[0]).dot(first.1).abs() < 1e-3).then_some((first.1, first.0[0]))
    }
    /// What a drawing of itself tells.
    fn itself(&self) -> Vec<String> {
        let mut no = vec![];
        // (a chord of a tenth over the whole skin at the most)
        if (self.volume - self.drawn).abs() > 0.02 * self.area + 0.05 {
            no.push(format!("volume {:.3}, by its drawing {:.3}", self.volume, self.drawn));
        }
        if (self.area - self.drawn_area).abs() > 0.02 * self.area + 0.05 {
            no.push(format!("area {:.3}, by its drawing {:.3}", self.area, self.drawn_area));
        }
        no
    }
}

struct Shop {
    eng: Engine,
    doc: Document,
    /// What takes long is told.
    slow: Vec<String>,
}

impl Shop {
    fn new() -> Shop {
        let mut eng = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        eng.quality.chord = 0.01;
        Shop { eng, doc: Document::new("free"), slow: vec![] }
    }
    fn add(&mut self, kind: FeatureKind) -> FeatureId {
        Command::AddFeature { name: None, kind, index: None }.apply(&mut self.doc).unwrap().feature.unwrap()
    }
    fn on(&mut self, plane: PlaneRef, sketch: Sketch2d) -> FeatureId {
        self.add(FeatureKind::Sketch { plane, sketch, projected: vec![] })
    }
    fn up(&mut self, z: f64) -> PlaneRef {
        PlaneRef::Construction(self.add(FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: z.to_string() }))
    }
    fn scene(&mut self) -> Scene {
        self.eng.recompute(&self.doc)
    }
    /// The body after the last step, or what the step said.
    fn after(&mut self, body: BodyId, told: &str) -> Result<(Skin, Vec<String>), String> {
        let since = std::time::Instant::now();
        let s = self.scene();
        let took = since.elapsed().as_secs_f64();
        if took > SLOW {
            self.slow.push(format!("{took:.0} s: {told}"));
        }
        let errors: Vec<String> = s.status.values().flat_map(|f| f.errors.clone()).collect();
        if !errors.is_empty() {
            return Err(format!("refused: {}", errors.join("; ")));
        }
        let b = s.body(body).ok_or("WRONG no body, and nothing said")?;
        let skin = Skin::of(b).map_err(|e| format!("WRONG {e}"))?;
        Ok((skin, b.problems.clone()))
    }
}

fn polygon(p: &[[f64; 2]]) -> Sketch2d {
    let mut s = Sketch2d::default();
    s.add_polygon(p);
    s
}

fn square(x: f64, y: f64, turn: f64) -> Sketch2d {
    polygon(&[[-x, -y], [x, -y], [x, y], [-x, y]].map(|[x, y]| [x * turn.cos() - y * turn.sin(), x * turn.sin() + y * turn.cos()]))
}

fn round(r: f64) -> Sketch2d {
    let mut s = Sketch2d::default();
    s.add_circle([0.0, 0.0], r);
    s
}

/// The first body: what it is, and what is wrong with it.
fn first(p: &mut Shop, d: &mut Dice) -> Result<(String, BodyId, Skin, Vec<String>), String> {
    let mut no: Vec<String> = vec![];
    let kind = d.of(4);
    match kind {
        0 => {
            // discs, and one to four rails up their sides
            let n = 2 + d.of(2);
            let h = d.size(8.0, 24.0);
            let radii: Vec<f64> = (0..n).map(|_| d.size(3.0, 9.0)).collect();
            let sections: Vec<LoftSection> = (0..n).map(|i| { let at = p.up(h * i as f64 / (n - 1) as f64); LoftSection::of(p.on(at, round(radii[i])), None) }).collect();
            let many = 1 + d.of(4);
            let sides: Vec<(OriginPlane, f64)> = [(OriginPlane::XZ, 1.0), (OriginPlane::XZ, -1.0), (OriginPlane::YZ, 1.0), (OriginPlane::YZ, -1.0)][..many].to_vec();
            let bulge: Vec<f64> = (0..n - 1).map(|i| 0.5 * (radii[i] + radii[i + 1]) + d.size(-1.5, 2.5)).collect();
            let mut through = vec![];
            for i in 0..n {
                through.push([radii[i], h * i as f64 / (n - 1) as f64]);
                if i + 1 < n {
                    through.push([bulge[i], h * (i as f64 + 0.5) / (n - 1) as f64]);
                }
            }
            let rails = sides.iter().map(|(plane, side)| {
                let mut s = Sketch2d::default();
                s.add_spline(&through.iter().map(|q| [q[0] * side, q[1]]).collect::<Vec<_>>(), false);
                PathRef { sketch: p.on(PlaneRef::Origin(*plane), s), curves: vec![], edges: vec![] }
            }).collect();
            let f = p.add(FeatureKind::Loft { sections, ruled: false, way: LoftWay { rails, ..Default::default() }, op: BodyOp::NewBody, targets: vec![] });
            let told = format!("loft of discs {radii:?} over {h} with {many} rails out to {bulge:?}");
            let (skin, said) = p.after(BodyId(f, 0), &told).map_err(|e| format!("{told}: {e}"))?;
            no.extend(said.into_iter().map(|s| format!("CHECK {s}")));
            for (plane, side) in &sides {
                for q in &through {
                    let at = if *plane == OriginPlane::XZ { DVec3::new(q[0] * side, 0.0, q[1]) } else { DVec3::new(0.0, q[0] * side, q[1]) };
                    let off = skin.far(at, |_| true);
                    if off > SLACK {
                        no.push(format!("the rail's point {at:.3} is {off:.3} off the skin"));
                    }
                }
            }
            // (with one rail the discs in between may be moved, not those that are given)
            for (r, i) in radii.iter().zip(0..) {
                for a in 0..12 {
                    let a = PI / 6.0 * f64::from(a) + 0.1;
                    let at = DVec3::new(r * a.cos(), r * a.sin(), h * i as f64 / (n - 1) as f64);
                    let off = skin.far(at, |_| true);
                    if off > SLACK {
                        no.push(format!("the section's point {at:.3} is {off:.3} off the skin"));
                    }
                }
            }
            no.truncate(4);
            Ok((told, BodyId(f, 0), skin, no))
        }
        1 | 2 => {
            // a section turned and grown along a line, an arc, or both: its middle on the path, so that what it holds is
            // its area times the way
            let (x, y) = (d.size(1.0, 4.0), d.size(1.0, 4.0));
            let (twist, scale) = (d.size(-300.0, 300.0) * f64::from(u8::from(d.of(4) > 0)), if d.of(2) == 0 { 1.0 } else { d.size(0.4, 1.8) });
            let wide = x.hypot(y) * scale.max(1.0);
            let (profile, area) = if d.of(3) == 0 { (round(x), PI * x * x) } else { (square(x, y, 0.0), 4.0 * x * y) };
            let sketch = p.on(PlaneRef::Origin(OriginPlane::XY), profile);
            let mut s = Sketch2d::default();
            let (line, r, turn) = (d.size(5.0, 25.0), wide + d.size(2.0, 15.0), d.size(0.3, 2.4));
            let way = match d.of(3) {
                0 => { s.add_line_xy([0.0, 0.0], [0.0, line]); line }
                1 => { s.add_arc([r, 0.0], r, PI - turn, PI); r * turn }
                _ => { s.add_line_xy([0.0, 0.0], [0.0, line]); s.add_arc([r, line], r, PI - turn, PI); line + r * turn }
            };
            let path = PathRef { sketch: p.on(PlaneRef::Origin(OriginPlane::XZ), s), curves: vec![], edges: vec![] };
            let how = SweepWay { twist: if twist == 0.0 { String::new() } else { format!("{twist} deg") }, scale: if scale == 1.0 { String::new() } else { scale.to_string() }, ..Default::default() };
            let f = p.add(FeatureKind::Sweep { sketch, profiles: vec![], path, way: how, op: BodyOp::NewBody, targets: vec![] });
            let told = format!("sweep of {area:.3} (x {x} y {y}) along {way:.3} (line {line} r {r:.2} turn {turn}), twist {twist}, scale {scale}");
            let (skin, said) = p.after(BodyId(f, 0), &told).map_err(|e| format!("{told}: {e}"))?;
            no.extend(said.into_iter().map(|s| format!("CHECK {s}")));
            let should = area * way * (1.0 + scale + scale * scale) / 3.0;
            if (skin.volume / should - 1.0).abs() > 1e-3 {
                no.push(format!("it holds {} for {should}", skin.volume));
            }
            Ok((told, BodyId(f, 0), skin, no))
        }
        _ => {
            // a prism sewn from its walls and two patches
            let h = d.size(5.0, 18.0);
            let (x, y) = (d.size(5.0, 12.0), d.size(5.0, 12.0));
            let cut = d.size(1.0, 4.0);
            let round_one = d.of(3) == 0;
            let (profile, area) = if round_one { (round(x), PI * x * x) } else { (polygon(&[[-x, -y], [x, -y], [x, y - cut], [x - cut, y], [-x, y]]), 4.0 * x * y - cut * cut / 2.0) };
            let low = p.on(PlaneRef::Origin(OriginPlane::XY), profile.clone());
            let walls = p.add(FeatureKind::SurfaceExtrude { sketch: low, curves: vec![], distance: h.to_string(), symmetric: false });
            let at = p.up(h);
            let high = p.on(at, profile);
            let caps = [low, high].map(|sketch| p.add(FeatureKind::Patch { sketch, profiles: vec![] }));
            let f = p.add(FeatureKind::Stitch { bodies: vec![BodyId(walls, 0), BodyId(caps[0], 0), BodyId(caps[1], 0)], tolerance: "0.001".into() });
            let told = format!("prism of {area:.3} by {h}, sewn (x {x} y {y} cut {cut} round {round_one})");
            let _ = f;
            let (skin, said) = p.after(BodyId(walls, 0), &told).map_err(|e| format!("{told}: {e}"))?;
            no.extend(said.into_iter().map(|s| format!("CHECK {s}")));
            if (skin.volume / (area * h) - 1.0).abs() > 1e-6 {
                no.push(format!("it holds {} for {}", skin.volume, area * h));
            }
            Ok((told, BodyId(walls, 0), skin, no))
        }
    }
}

struct Told(Vec<String>);
impl Told {
    fn add(&mut self, what: &str, at: &[DVec3]) {
        if let Some(p) = at.first() {
            self.0.push(format!("{} points {what}, one at {p:.3}", at.len()));
        }
    }
}

/// One more step on the body: what it was, the body after it and what is wrong with that.
fn step(p: &mut Shop, d: &mut Dice, body: BodyId, old: &Skin) -> Result<(String, Skin, Vec<String>), String> {
    let face = |name: &str| FaceRef { body, name: name.into(), hint: None };
    let flats: Vec<(String, DVec3, DVec3)> = old.names.iter().filter_map(|n| old.flat(n).map(|(a, b)| (n.clone(), a, b))).collect();
    let mut no = Told(vec![]);
    let of = |told: &str, r: Result<(Skin, Vec<String>), String>| r.map_err(|e| format!("{told}: {e}"));
    let (told, skin, said) = match d.of(6) {
        0 | 1 => {
            // Split Face: nothing moves
            let some: Vec<String> = if d.of(2) == 0 { old.names.clone() } else { vec![old.names[d.of(old.names.len())].clone()] };
            let at = old.all[d.of(old.all.len())].0[0];
            let (lo, hi) = old.all.iter().flat_map(|t| t.0).fold((DVec3::MAX, DVec3::MIN), |m, q| (m.0.min(q), m.1.max(q)));
            let share = 0.2 + 0.6 * d.part();
            let axis = d.of(3);
            let cut = lo + (hi - lo) * share;
            let (kind, told) = if d.of(2) == 0 {
                let base = PlaneRef::Origin([OriginPlane::YZ, OriginPlane::XZ, OriginPlane::XY][axis]);
                // (the XZ plane looks along -y)
                let off = [cut.x, -cut.y, cut.z][axis];
                let plane = PlaneRef::Construction(p.add(FeatureKind::ConstructionPlane { base, offset: format!("{off:.2}") }));
                (FeatureKind::SplitFace { faces: some.iter().map(|n| face(n)).collect(), sketch: None, curves: vec![], way: CurveWay::Normal, by: Some(FaceCutter::Plane(plane)) }, format!("split of {} faces by a plane across {} at {off:.2}", some.len(), ["x", "y", "z"][axis]))
            } else {
                let mut s = Sketch2d::default();
                s.add_circle([(cut.x * 10.0).round() / 10.0, (cut.y * 10.0).round() / 10.0], d.size(0.5, 4.0));
                let sketch = p.on(PlaneRef::Origin(OriginPlane::XY), s);
                (FeatureKind::SplitFace { faces: some.iter().map(|n| face(n)).collect(), sketch: Some(sketch), curves: vec![], way: CurveWay::Normal, by: None }, format!("split of {} faces by a circle from below", some.len()))
            };
            let _ = at;
            p.add(kind);
            let (skin, said) = of(&told, p.after(body, &told))?;
            if (skin.volume - old.volume).abs() > 1e-5 * old.volume || (skin.area - old.area).abs() > 1e-5 * old.area {
                no.0.push(format!("volume {} area {} after, {} and {} before", skin.volume, skin.area, old.volume, old.area));
            }
            if skin.names.len() <= old.names.len() {
                no.0.push(format!("still {} faces", skin.names.len()));
            }
            (told, skin, said)
        }
        2 => {
            // Replace Face, by a leaning plane near the face
            if flats.is_empty() {
                return Err("replace: refused: no flat face".into());
            }
            let (name, n, at) = flats[d.of(flats.len())].clone();
            let (base, axis) = if n.z.abs() > 0.7 { (OriginPlane::XY, OriginAxis::X) } else if n.x.abs() > 0.7 { (OriginPlane::YZ, OriginAxis::Z) } else { (OriginPlane::XZ, OriginAxis::Z) };
            let _ = axis;
            let along = [DVec3::Z, DVec3::X, -DVec3::Y][match base { OriginPlane::XY => 0, OriginPlane::YZ => 1, OriginPlane::XZ => 2 }];
            let by = d.size(-2.0, 3.0);
            let off = at.dot(along) + by * n.dot(along).signum();
            let plane = PlaneRef::Construction(p.add(FeatureKind::ConstructionPlane { base: PlaneRef::Origin(base), offset: format!("{off:.2}") }));
            let told = format!("replace of {name} ({n:.3}) by a plane {by} over it");
            p.add(FeatureKind::ReplaceFace { face: face(&name), with: SplitTool::Plane(plane), also: vec![] });
            let (skin, said) = of(&told, p.after(body, &told))?;
            // over the new plane there is nothing where the face was; what was inside and is under it is still there
            let level = |q: DVec3| (q.dot(along) - (off * 100.0).round() / 100.0) * n.dot(along).signum();
            let (mut over, mut gone, mut added) = (vec![], vec![], vec![]);
            for q in old.places(d, 1200, 4.0) {
                if old.far(q, |_| true) < SLACK || skin.far(q, |_| true) < SLACK {
                    continue;
                }
                let (was, is) = (old.holds(q), skin.holds(q));
                let down = q - n * (q - at).dot(n);
                let on_face = old.far(down, |f| f == name) < 1e-3;
                // (another wall may stand further out, and stays)
                let between = (q - at).dot(n) < -SLACK;
                if is && on_face && level(q) > SLACK && (between || !was && (q - at).dot(n) > SLACK) {
                    over.push(q);
                }
                if was && !is && level(q) < -SLACK {
                    gone.push(q);
                }
                // (added only between the old face and the new plane)
                if !was && is && !((q - at).dot(n) > -SLACK && level(q) < SLACK) && !old.at_round(q) {
                    added.push(q);
                }
            }
            no.add("over the new face", &over);
            no.add("under the new face lost", &gone);
            no.add("where nothing was to come", &added);
            (told, skin, said)
        }
        3 => {
            let r = d.size(0.3, 2.0);
            let e = old.edges[d.of(old.edges.len())].clone();
            let told = format!("fillet of {r} at {}", e.0);
            p.add(FeatureKind::Fillet { edges: vec![EdgeRef { body, name: e.0.clone(), hint: None }], radius: r.to_string(), radius_end: String::new(), how: Default::default() });
            let (skin, said) = of(&told, p.after(body, &told))?;
            // (a round runs on over edges without a crease: held against all edges the body has)
            let mut other = vec![];
            for q in old.places(d, 1200, 2.0) {
                if old.far(q, |_| true) > SLACK && skin.far(q, |_| true) > SLACK && old.holds(q) != skin.holds(q) && old.edge(q, |_| true) > 4.0 * r {
                    other.push(q);
                }
            }
            no.add("changed far from every edge", &other);
            if (skin.volume - old.volume).abs() > 4.0 * r * r * old.edges.iter().map(|e| e.1.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>()).sum::<f64>() {
                no.0.push(format!("volume {} after {}", skin.volume, old.volume));
            }
            (told, skin, said)
        }
        4 => {
            let t = d.size(0.3, 2.0);
            let open: Vec<String> = if d.of(3) == 0 || flats.is_empty() { vec![] } else { vec![flats[d.of(flats.len())].0.clone()] };
            let told = format!("shell of {t} open at {open:?}");
            p.add(FeatureKind::Shell { body, open_faces: open.iter().map(|n| face(n)).collect(), thickness: t.to_string() });
            let (skin, said) = of(&told, p.after(body, &told))?;
            let (mut thin, mut full, mut out) = (vec![], vec![], vec![]);
            let mouths: Vec<DVec3> = flats.iter().filter(|f| open.contains(&f.0)).map(|f| f.1).collect();
            let flush = flats.iter().any(|f| !open.contains(&f.0) && mouths.iter().any(|m| m.dot(f.1) > 0.9));
            for q in old.places(d, 1200, 2.5 * t) {
                let (was, is, far) = (old.holds(q), skin.holds(q), old.far(q, |f| !open.iter().any(|o| o == f)));
                let mouth = if open.is_empty() { f64::MAX } else { old.far(q, |f| open.iter().any(|o| o == f)) };
                if skin.far(q, |_| true) < SLACK || old.far(q, |_| true) < SLACK {
                    continue;
                }
                if !was {
                    if is { out.push(q); }
                } else if !is && far < t - SLACK && mouth > 3.5 * t {
                    thin.push(q);
                } else if is && far > t + SLACK && old.edge(q, |_| true) > 3.5 * t && !(flush && mouth < t) {
                    full.push(q);
                }
            }
            no.add("of the wall missing", &thin);
            no.add("of the hollow filled", &full);
            no.add("outside the old skin", &out);
            (told, skin, said)
        }
        _ => {
            let sides: Vec<&(String, DVec3, DVec3)> = flats.iter().filter(|f| f.1.z.abs() < 1e-6).collect();
            if sides.is_empty() {
                return Err("draft: refused: no upright faces".into());
            }
            let some: Vec<&(String, DVec3, DVec3)> = if d.of(2) == 0 { sides.clone() } else { vec![sides[d.of(sides.len())]] };
            let angle = d.size(1.0, 8.0) * [1.0, -1.0][d.of(2)];
            let told = format!("draft of {} by {angle}", some.len());
            p.add(FeatureKind::Draft { faces: some.iter().map(|s| face(&s.0)).collect(), plane: PlaneRef::Origin(OriginPlane::XY), angle: format!("{} deg", angle.abs()), flip: angle < 0.0 });
            let (skin, said) = of(&told, p.after(body, &told))?;
            let reach = |q: DVec3| q.z.abs() * angle.abs().to_radians().tan() + SLACK;
            let mut other = vec![];
            for q in old.places(d, 1200, 2.0) {
                if old.far(q, |_| true) > SLACK && skin.far(q, |_| true) > SLACK && old.holds(q) != skin.holds(q) && !old.at_round(q) && !skin.at_round(q) && some.iter().all(|s| (q - s.2).dot(s.1).abs() > 1.05 * reach(q)) {
                    other.push(q);
                }
            }
            no.add("changed out of the draft's reach", &other);
            (told, skin, said)
        }
    };
    let mut no = no.0;
    no.extend(said.into_iter().map(|s| format!("CHECK {s}")));
    Ok((told, skin, no))
}

/// What was done, what was refused, what is wrong, what took long.
type Run = (Vec<String>, Vec<String>, Vec<String>, Vec<String>);

fn chain(seed: u64) -> Run {
    let (mut p, mut d) = (Shop::new(), Dice(seed));
    let (mut did, mut not, mut wrong) = (vec![], vec![], vec![]);
    let (told, body, mut skin, mut no) = match first(&mut p, &mut d) {
        Ok(f) => f,
        Err(e) => {
            if e.contains("WRONG") { wrong.push(e) } else { not.push(e) }
            return (did, not, wrong, p.slow);
        }
    };
    no.extend(skin.itself());
    let about = |s: &Skin| if s.about { " (about)" } else { "" };
    if !no.is_empty() {
        wrong.push(format!("{told}{}: {no:?}", about(&skin)));
        return (did, not, wrong, p.slow);
    }
    did.push(format!("{told}{}", about(&skin)));
    for _ in 0..5 {
        let had = p.doc.clone();
        match step(&mut p, &mut d, body, &skin) {
            Err(e) => {
                if e.contains("WRONG") {
                    wrong.push(format!("{e}, after {did:?}"));
                    break;
                }
                p.doc = had;
                if !not.contains(&e) {
                    not.push(e);
                }
            }
            Ok((told, next, mut no)) => {
                no.extend(next.itself());
                if !no.is_empty() {
                    wrong.push(format!("{told}{}: {no:?}, after {did:?}", about(&next)));
                    if let Ok(dir) = std::env::var("CONSTRUCT_KEEP") {
                        std::fs::write(format!("{dir}/{seed}.json"), p.doc.to_json()).unwrap();
                    }
                    break;
                }
                did.push(format!("{told}{}", about(&next)));
                skin = next;
            }
        }
    }
    (did, not, wrong, p.slow)
}

/// Each of these found a fault that nobody was told of, or one the check called unsound: a wall left whole or cut beside the
/// curve, a body turned inside out, a sweep with walls missing, a round eaten by Replace Face, a cut over a seam. Others
/// with CONSTRUCT_SEED, CONSTRUCT_MANY and CONSTRUCT_THREADS; CONSTRUCT_KEEP names a folder for designs that are wrong.
const FOUND: [u64; 13] = [3, 25, 30, 59, 89, 96, 128, 199, 208, 425, 609, 709, 918];

#[test]
fn free_bodies_hold_what_is_done_to_them() {
    let number = |n: &str| std::env::var(n).ok().and_then(|t| t.parse::<u64>().ok());
    let seeds: Vec<u64> = number("CONSTRUCT_SEED").map_or(FOUND.to_vec(), |first| (first..first + number("CONSTRUCT_MANY").unwrap_or(16)).collect());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let all = std::sync::Mutex::new((0, 0, vec![]));
    std::thread::scope(|s| {
        for _ in 0..number("CONSTRUCT_THREADS").unwrap_or(4) {
            s.spawn(|| loop {
                let Some(&seed) = seeds.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) else { break };
                let (did, not, wrong, slow) = std::panic::catch_unwind(|| chain(seed)).unwrap_or((vec![], vec![], vec!["PANIC".into()], vec![]));
                println!("FREE {seed} did {did:?}");
                not.iter().for_each(|n| println!("FREE {seed} not: {n}"));
                slow.iter().for_each(|n| println!("FREE {seed} SLOW: {n}"));
                wrong.iter().for_each(|n| println!("FREE {seed} WRONG: {n}"));
                let mut a = all.lock().unwrap();
                a.0 += did.len();
                a.1 += not.len();
                a.2.extend(wrong.into_iter().map(|w| (seed, w)));
            });
        }
    });
    let (did, not, wrong) = all.into_inner().unwrap();
    println!("FREE {} with {did} steps, {not} refused, {} wrong", seeds.len(), wrong.len());
    assert!(wrong.is_empty(), "{wrong:#?}");
}
