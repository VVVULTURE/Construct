//! Shell, Offset Body, Draft, Mirror, rounds and Delete Face one after another on random bodies. Each
//! is judged by the skin of the body before it: how far points are from that, and which side of it
//! they are on. (Not by volumes put together from the parts of a body: a wall that is hidden in
//! another part is none, and does not move.)

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DMat4, DVec2, DVec3};
use std::collections::HashSet;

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

/// Seconds; anything longer is told.
const SLOW: f64 = 5.0;
/// How far a drawn skin may be from the true one, and a little.
const SLACK: f64 = 0.03;
/// By how much of itself a face may be drawn smaller than it is.
const SHARE: f64 = 0.006;

/// The skin of a body as triangles, with the face each is of, and its edges.
struct Skin {
    all: Vec<([DVec3; 3], DVec3, u32)>,
    faces: Vec<FaceH>,
    edges: Vec<(DVec3, DVec3)>,
    volume: f64,
}

fn to_line(p: DVec3, a: DVec3, b: DVec3) -> f64 {
    let l = b - a;
    (p - (a + l * ((p - a).dot(l) / l.length_squared().max(1e-300)).clamp(0.0, 1.0))).length()
}

impl Skin {
    fn of(k: &mut OgeomSession, b: BodyH) -> Result<Skin, String> {
        Skin::drawn(k, b, Quality { chord: 0.01, angle: 0.15 })
    }
    fn drawn(k: &mut OgeomSession, b: BodyH, fine: Quality) -> Result<Skin, String> {
        let m = k.tessellate(b, fine).map_err(|e| format!("cannot be drawn: {e}"))?;
        let v = |p: [f32; 3]| DVec3::from(p.map(f64::from));
        let p = |i: u32| v(m.positions[i as usize]);
        let all: Vec<_> = m.indices.chunks_exact(3).zip(&m.tri_face).map(|(t, f)| { let t = [p(t[0]), p(t[1]), p(t[2])]; (t, (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero(), *f) }).filter(|t| t.1 != DVec3::ZERO).collect();
        let edges = m.edges.iter().flat_map(|e| e.1.windows(2).map(|w| (v(w[0]), v(w[1]))).collect::<Vec<_>>()).collect();
        let volume = all.iter().map(|(t, _, _)| t[0].dot(t[1].cross(t[2])) / 6.0).sum();
        Ok(Skin { all, faces: m.faces.clone(), edges, volume })
    }
    /// The faces whose exact area is not that of their drawing, by more than `share` of it.
    fn sizes(&self, k: &OgeomSession, share: f64) -> Vec<String> {
        let mut drawn = vec![0.0; self.faces.len()];
        for (t, _, f) in &self.all {
            drawn[*f as usize] += (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0;
        }
        self.faces
            .iter()
            .zip(drawn)
            .filter_map(|(f, d)| k.face_info(*f).ok().map(|i| (i, d)))
            .filter(|(i, d)| (i.area - d).abs() > share * i.area + 0.02)
            .map(|(i, d)| format!("a {:?} at {:.2} has an area of {:.4}, drawn {d:.4}", i.kind, i.point, i.area))
            .collect()
    }
    /// By how often the skin goes round the point.
    fn holds(&self, p: DVec3) -> bool {
        let turns: f64 = self
            .all
            .iter()
            .map(|(t, _, _)| {
                let [a, b, c] = t.map(|q| q - p);
                let (x, y, z) = (a.length(), b.length(), c.length());
                2.0 * a.dot(b.cross(c)).atan2(x * y * z + a.dot(b) * z + b.dot(c) * x + c.dot(a) * y)
            })
            .sum();
        turns > 2.0 * std::f64::consts::PI
    }
    /// How far the nearest of the faces is that are asked for.
    fn far(&self, p: DVec3, of: impl Fn(FaceH) -> bool) -> f64 {
        let asked: Vec<bool> = self.faces.iter().map(|f| of(*f)).collect();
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
    fn edge(&self, p: DVec3) -> f64 {
        self.edges.iter().map(|(a, b)| to_line(p, *a, *b)).fold(f64::MAX, f64::min)
    }
    /// Places on both sides of the skin, as far as `reach`.
    fn places(&self, d: &mut Dice, n: usize, reach: f64) -> Vec<DVec3> {
        (0..n)
            .map(|_| {
                let ([a, b, c], up, _) = &self.all[d.of(self.all.len())];
                let (mut u, mut v) = (d.part(), d.part());
                if u + v > 1.0 {
                    (u, v) = (1.0 - u, 1.0 - v);
                }
                *a + (*b - *a) * u + (*c - *a) * v + *up * ((d.part() * 2.0 - 1.0) * reach)
            })
            .collect()
    }
}

fn plate(k: &mut OgeomSession, d: &mut Dice) -> KResult<BodyH> {
    let at = |x: f64, y: f64, z: f64| Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD };
    let (l, w, h) = (d.size(20.0, 40.0), d.size(16.0, 30.0), d.size(6.0, 14.0));
    let mut b = k.primitive(&Primitive::Box { dx: l, dy: w, dz: h }, &Frame3::WORLD)?.body;
    for _ in 0..d.of(4) {
        let what = match d.of(5) {
            0 | 1 => Primitive::Cylinder { r: d.size(1.5, 5.0), h: d.size(6.0, 16.0) },
            2 => Primitive::Cone { r1: d.size(3.0, 6.0), r2: d.size(1.0, 3.0), h: d.size(5.0, 12.0) },
            3 => Primitive::Sphere { r: d.size(3.0, 7.0) },
            _ => Primitive::Box { dx: d.size(4.0, 16.0), dy: d.size(4.0, 16.0), dz: d.size(5.0, 14.0) },
        };
        let there = at(d.size(2.0, l - 2.0), d.size(2.0, w - 2.0), d.size(-3.0, h));
        let tool = k.primitive(&what, &there)?.body;
        let turn = DMat4::from_translation(there.origin) * DMat4::from_rotation_z([0.0, 0.0, 0.4, 0.8][d.of(4)]) * DMat4::from_translation(-there.origin);
        let tool = k.transform(tool, &turn)?.body;
        b = k.boolean(b, tool, [BoolOp::Union, BoolOp::Subtract][d.of(2)])?.body;
    }
    Ok(b)
}

/// One step: what it was, the body it made, and what is wrong with that; none where it was refused.
struct Step(String, BodyH, Vec<String>);

fn step(k: &mut OgeomSession, d: &mut Dice, b: BodyH, old: &Skin) -> Result<Step, String> {
    let faces = k.faces(b).unwrap();
    let infos: Vec<(FaceH, FaceInfo)> = faces.iter().filter_map(|f| Some((*f, k.face_info(*f).ok()?))).collect();
    let mut no: Vec<String> = vec![];
    let mut bad = |what: &str, n: usize, at: Option<DVec3>| if let Some(p) = at { no.push(format!("{n} points {what}, one at {p:.3}")) };
    let refused = |what: &str, e: KernelError| format!("{what} refused: {e}");
    let round: Vec<&FaceInfo> = infos.iter().map(|i| &i.1).filter(|i| i.kind == SurfaceKind::Cylinder && i.axis.is_some()).collect();
    match d.of(if round.is_empty() { 6 } else { 7 }) {
        0 => {
            let (t, rounded) = (d.size(0.2, 2.5) * [1.0, -1.0][d.of(2)], d.of(2) == 0);
            let told = format!("offset {t} rounded {rounded}");
            let o = k.offset_body(b, t, rounded).map_err(|e| refused(if rounded { "offset rounded" } else { "offset" }, e))?.body;
            let new = Skin::of(k, o).map_err(|e| format!("WRONG {told}: {e}"))?;
            let (mut near, mut more) = ((0, None), (0, None));
            for p in old.places(d, 1500, 2.5 * t.abs()) {
                let (was, is, far) = (old.holds(p), new.holds(p), old.far(p, |_| true));
                // inward it is the body that is looked at, outward the room round it
                let (inside, kept) = if t < 0.0 { (was, is) } else { (!was, !is) };
                if far < SLACK || new.far(p, |_| true) < SLACK {
                    continue;
                }
                if kept && (!inside || far < t.abs() - SLACK) {
                    near = (near.0 + 1, Some(p));
                }
                if inside && !kept && far > t.abs() + SLACK && old.edge(p) > 3.5 * t.abs() {
                    more = (more.0 + 1, Some(p));
                }
            }
            bad("nearer than the offset", near.0, near.1);
            bad("further than the offset", more.0, more.1);
            Ok(Step(told, o, no))
        }
        1 => {
            let t = d.size(0.3, 2.5) * [1.0, 1.0, -1.0][d.of(3)];
            let flat: Vec<FaceH> = infos.iter().filter(|i| i.1.kind == SurfaceKind::Plane).map(|i| i.0).collect();
            let open: Vec<FaceH> = if d.of(3) == 0 || flat.is_empty() { vec![] } else { vec![flat[d.of(flat.len())]] };
            let told = format!("shell {t} open {}", open.len());
            let made = k.shell(b, &open, t).map_err(|e| refused("shell", e))?;
            // (a bump the hollow does not reach into stays solid, and that is said)
            let (o, solid) = (made.body, made.warnings.iter().any(|w| w.contains("does not reach into a small bump")));
            let new = Skin::of(k, o).map_err(|e| format!("WRONG {told}: {e}"))?;
            let (mut thin, mut full, mut out) = ((0, None), (0, None), (0, None));
            // a wall ends where its outside meets the plane of the opening: far up over it, where the wall beside
            // the opening is nearly in its plane
            let flush = infos.iter().any(|i| !open.contains(&i.0) && i.1.kind == SurfaceKind::Plane && open.iter().any(|o| k.face_info(*o).is_ok_and(|o| o.normal.dot(i.1.normal) > 0.9)));
            for p in old.places(d, 1500, 2.5 * t.abs()) {
                let (was, is, far) = (old.holds(p), new.holds(p), old.far(p, |f| !open.contains(&f)));
                let mouth = if open.is_empty() { f64::MAX } else { old.far(p, |f| open.contains(&f)) };
                if new.far(p, |_| true) < SLACK || old.far(p, |_| true) < SLACK {
                    continue;
                }
                if was != (t > 0.0) {
                    // inside the old body for walls outward, outside it for walls inward
                    if is {
                        out = (out.0 + 1, Some(p));
                    }
                } else if !is && far < t.abs() - SLACK && mouth > 3.5 * t.abs() {
                    thin = (thin.0 + 1, Some(p));
                } else if is && far > t.abs() + SLACK && old.edge(p) > 3.5 * t.abs() && !(flush && mouth < t.abs()) {
                    full = (full.0 + 1, Some(p));
                }
            }
            bad("of the wall missing", thin.0, thin.1);
            bad("of the hollow filled", if solid { 0 } else { full.0 }, full.1);
            bad("on the wrong side of the old skin", out.0, out.1);
            Ok(Step(told, o, no))
        }
        2 => {
            let n = DVec3::new(d.part() - 0.5, d.part() - 0.5, d.part() - 0.5).normalize_or(DVec3::X);
            let n = [DVec3::X, DVec3::Y, DVec3::Z, n][d.of(4)];
            let c = DVec3::new(d.size(-5.0, 30.0), d.size(-5.0, 30.0), d.size(-5.0, 10.0));
            let m = DMat4::from_translation(c) * DMat4::from_mat3(glam::DMat3::from_cols(DVec3::X - 2.0 * n.x * n, DVec3::Y - 2.0 * n.y * n, DVec3::Z - 2.0 * n.z * n)) * DMat4::from_translation(-c);
            let copy = k.transform(b, &m).map_err(|e| refused("mirror", e))?.body;
            let (v, w) = (k.mass(b).unwrap().volume, k.mass(copy).map_err(|e| format!("WRONG mirror: no volume: {e}"))?.volume);
            if (v - w).abs() > 1e-7 * v {
                let about = k.mass(copy).unwrap().about;
                no.push(format!("the copy has {w} for {v}{}", if about { ", and is said to be about that" } else { "" }));
            }
            if d.of(2) == 0 {
                return Ok(Step("mirror".into(), copy, no));
            }
            let o = k.boolean(b, copy, BoolOp::Union).map_err(|e| refused("mirror and join", e))?.body;
            let new = Skin::of(k, o).map_err(|e| format!("WRONG mirror and join: {e}"))?;
            let mut other = (0, None);
            for p in old.places(d, 700, 3.0).into_iter().flat_map(|p| [p, m.transform_point3(p)]) {
                let q = m.transform_point3(p);
                if old.far(p, |_| true) > SLACK && old.far(q, |_| true) > SLACK && new.far(p, |_| true) > SLACK && new.holds(p) != (old.holds(p) || old.holds(q)) {
                    other = (other.0 + 1, Some(p));
                }
            }
            let mut bad = |what: &str, n: usize, at: Option<DVec3>| if let Some(p) = at { no.push(format!("{n} points {what}, one at {p:.3}")) };
            bad("not as in the two", other.0, other.1);
            Ok(Step("mirror and join".into(), o, no))
        }
        3 => {
            let sides: Vec<&(FaceH, FaceInfo)> = infos.iter().filter(|i| i.1.kind == SurfaceKind::Plane && i.1.normal.z.abs() < 1e-9).collect();
            if sides.is_empty() {
                return Err("draft refused: no upright faces".into());
            }
            let some: Vec<&(FaceH, FaceInfo)> = if d.of(2) == 0 { sides.clone() } else { vec![sides[d.of(sides.len())]] };
            let angle = d.size(1.0, 8.0) * [1.0, -1.0][d.of(2)];
            let z = d.size(0.0, 8.0);
            let told = format!("draft of {} by {angle} at {z}", some.len());
            let o = k.draft(b, &some.iter().map(|s| s.0).collect::<Vec<_>>(), &Frame3 { origin: DVec3::Z * z, ..Frame3::WORLD }, DVec3::Z, angle.to_radians()).map_err(|e| refused("draft", e))?;
            for (f, from) in &o.lineage.faces {
                let Some((_, was)) = some.iter().find(|s| from.contains(&Parent::Face(s.0))) else { continue };
                let is = k.face_info(*f).unwrap();
                // through the line where the old face meets the neutral plane, and tilted by the angle
                let line = DVec3::new(was.point.x, was.point.y, z);
                if (is.point - line).dot(is.normal).abs() > 1e-6 || (is.normal.z.abs() - angle.to_radians().sin().abs()).abs() > 1e-9 || is.normal.truncate().perp_dot(was.normal.truncate()).abs() > 1e-9 {
                    no.push(format!("a face with the normal {:.4} at {:.3} was {:.4} at {:.3}", is.normal, is.point, was.normal, was.point));
                }
            }
            Ok(Step(told, o.body, no))
        }
        4 => {
            let edges = k.edges(b).unwrap();
            let e = edges[d.of(edges.len())];
            let r = d.size(0.3, 2.0);
            let o = k.fillet(b, &[e], r).map_err(|e| refused("round", e))?;
            // and away with it again: what is left is what was there
            let new: Vec<FaceH> = o.lineage.faces.iter().filter(|(_, p)| p.contains(&Parent::Edge(e))).map(|(f, _)| *f).collect();
            // (not where the round took a face beside it with it: that one does not come back)
            let beside: Vec<FaceH> = k.edge_face_map(b).unwrap().into_iter().filter(|(i, _)| *i == e).flat_map(|(_, f)| f).collect();
            let both = beside.iter().all(|f| o.lineage.faces.iter().any(|(_, p)| p.contains(&Parent::Face(*f))));
            if d.of(2) == 0 && both && !new.is_empty() && let Ok(back) = k.remove_faces(o.body, &new) {
                let (v, w) = (k.mass(b).unwrap().volume, k.mass(back.body).map_err(|e| format!("WRONG round taken off: no volume: {e}"))?.volume);
                if (v - w).abs() > 1e-6 * v {
                    no.push(format!("without the round again it has {w} for {v}"));
                }
                return Ok(Step(format!("round of {r} taken off again"), back.body, no));
            }
            Ok(Step(format!("round of {r}"), o.body, no))
        }
        5 => {
            let f = &infos[d.of(infos.len())];
            let o = k.remove_faces(b, &[f.0]).map_err(|e| refused("delete", e))?.body;
            Ok(Step(format!("delete of a {:?} at {:.2}", f.1.kind, f.1.point), o, no))
        }
        _ => {
            // a profile laid round a post or in a hole, as Emboss puts one that lies wholly on the face
            let i = round[d.of(round.len())];
            let (c, a, r) = i.axis.unwrap();
            let out = i.point - c;
            let out = (out - a * out.dot(a)).normalize();
            let post = i.normal.dot(out) > 0.0;
            let t = d.size(0.2, 1.5).min(r / 3.0) * [1.0, -1.0][d.of(2)];
            let (w, h) = (d.size(1.0, 5.0).min(1.5 * r), d.size(0.5, 4.0));
            let line = |a: (f64, f64), b: (f64, f64), tag| PSeg::Line { a: DVec2::new(a.0, a.1), b: DVec2::new(b.0, b.1), tag };
            let (outer, area) = match d.of(3) {
                0 => (vec![PSeg::Circle { c: DVec2::ZERO, r: h / 2.0, tag: 1 }], std::f64::consts::PI * h * h / 4.0),
                1 => (vec![line((-w, 0.0), (w, 0.0), 1), line((w, 0.0), (0.3 * w, h), 2), line((0.3 * w, h), (-w, 0.0), 3)], w * h),
                _ => (vec![line((-w / 2.0, 0.0), (w / 2.0, 0.0), 1), line((w / 2.0, 0.0), (w / 2.0, h), 2), line((w / 2.0, h), (-w / 2.0, h), 3), line((-w / 2.0, h), (-w / 2.0, 0.0), 4)], w * h),
            };
            let told = format!("wrap of {area:.3} by {t} {} of {r}", if post { "round a post" } else { "in a hole" });
            let way = if post { -out } else { out };
            let plane = Frame3 { origin: i.point - way * r / 2.0, x: a.cross(out), y: a };
            let over = post == (t > 0.0);
            let pad = k.wrap(infos.iter().find(|f| std::ptr::eq(&f.1, i)).unwrap().0, &plane, &PRegion { outer, holes: vec![] }, way, if over { [0.0, t.abs()] } else { [t.abs(), 0.0] }).map_err(|e| refused("wrap", e))?.body;
            let far = if over { r + t.abs() } else { r - t.abs() };
            let should = area * (far * far - r * r).abs() / (2.0 * r);
            let [was, all] = [b, pad].map(|b| k.mass(b).unwrap());
            if (all.volume - should).abs() > 1e-4 * should.max(1.0) {
                no.push(format!("the piece holds {} for {should}", all.volume));
            }
            let o = k.boolean(b, pad, if t > 0.0 { BoolOp::Union } else { BoolOp::Subtract }).map_err(|e| refused("wrap", e))?.body;
            let now = k.mass(o).map_err(|e| format!("WRONG {told}: no volume: {e}"))?;
            if ((now.volume - was.volume) * t.signum() - all.volume).abs() > 1e-5 * (was.volume + all.volume) || (now.area - was.area - all.area + 2.0 * area).abs() > 1e-5 * (was.area + all.area) {
                return Err("wrap refused: not wholly on the face".into());
            }
            Ok(Step(told, o, no))
        }
    }
}

/// What was done, what was refused, and what came out wrong with whether the check says so.
fn chain(seed: u64) -> (Vec<String>, Vec<String>, Vec<(bool, String)>) {
    let mut d = Dice(seed);
    let mut k = OgeomSession::new();
    let (mut did, mut not, mut wrong) = (vec![], vec![], vec![]);
    let Ok(mut b) = plate(&mut k, &mut d) else { return (did, not, wrong) };
    let Ok(mut skin) = Skin::of(&mut k, b) else { return (did, not, vec![(false, "the first body cannot be drawn".into())]) };
    if !k.check(b).unwrap().is_empty() {
        return (did, not, vec![(true, "the first body is not sound".into())]);
    }
    let mut tried = HashSet::new();
    for _ in 0..7 {
        // (what of it takes long, on bodies as small as these)
        let since = std::time::Instant::now();
        let slow = |what: &str, since: std::time::Instant, told: &str| {
            if since.elapsed().as_secs_f64() > SLOW {
                println!("CHAIN {seed} SLOW: {what} {:.0} s: {told}", since.elapsed().as_secs_f64());
            }
        };
        let made = step(&mut k, &mut d, b, &skin);
        slow("the step", since, match &made { Ok(s) => &s.0, Err(e) => e });
        let Step(told, o, mut no) = match made {
            Ok(s) => s,
            Err(e) if e.starts_with("WRONG") => {
                wrong.push((false, e));
                break;
            }
            Err(e) => {
                if tried.insert(e.clone()) {
                    not.push(e);
                }
                continue;
            }
        };
        let since = std::time::Instant::now();
        let said = k.check(o).unwrap();
        slow("the check after", since, &told);
        // (the app asks the check after these, before it weighs or draws them, and refuses)
        if !said.is_empty() && ["offset", "shell", "draft", "delete"].iter().any(|w| told.starts_with(w)) {
            println!("CHAIN {seed} SUSPECT: {told}: {:?}", said[0]);
            not.push(format!("{told} refused: not sound"));
            continue;
        }
        let since = std::time::Instant::now();
        let mass = k.mass(o);
        slow("the volume after", since, &told);
        let since = std::time::Instant::now();
        let mut next = None;
        match (Skin::of(&mut k, o), &mass) {
            (Ok(s), Ok(m)) => {
                if (s.volume - m.volume).abs() > 0.012 * m.area + 0.05 {
                    no.push(format!("volume {:.3}, by its mesh {:.3}", m.volume, s.volume));
                }
                if !s.sizes(&k, SHARE).is_empty() {
                    // (the drawing or the size? a drawing ten times as fine tells)
                    match Skin::drawn(&mut k, o, Quality { chord: 0.001, angle: 0.04 }) {
                        Ok(fine) => no.extend(fine.sizes(&k, SHARE / 4.0)),
                        Err(e) => no.push(e),
                    }
                }
                next = Some(s);
            }
            (Err(e), _) => no.push(e),
            (_, Err(e)) => no.push(format!("no volume: {e}")),
        }
        slow("the drawing after", since, &told);
        if let Some(s) = next {
            skin = s;
        }
        if !no.is_empty() || !said.is_empty() {
            if no.is_empty() {
                println!("CHAIN {seed} SUSPECT: {told}: {:?}", said[0]);
            }
            wrong.push((!said.is_empty(), format!("{told}: {no:?}, check {:?}, after {did:?}", said.first().map(|t| t.chars().take(110).collect::<String>()))));
            break;
        }
        if k.mass(o).is_ok_and(|m| m.about) {
            let which: Vec<String> = k.faces(o).unwrap().into_iter().filter_map(|f| k.face_info(f).ok()).filter(|i| i.about).map(|i| format!("{:?} at {:.2}", i.kind, i.point)).collect();
            println!("CHAIN {seed} about: {told} after {did:?}: {which:?}");
        }
        did.push(told);
        b = o;
        if did.len() == 4 {
            break;
        }
    }
    (did, not, wrong)
}

/// What kind of step a line tells of.
fn kind(told: &str) -> &'static str {
    let told = told.strip_prefix("WRONG ").unwrap_or(told);
    if told.starts_with("offset") {
        return if told.contains("rounded true") || told.starts_with("offset rounded") { "offset, rounded" } else { "offset, sharp" };
    }
    ["mirror and join", "mirror", "wrap", "shell", "draft", "round", "delete"].into_iter().find(|k| told.starts_with(k)).unwrap_or("other")
}

#[test]
fn one_step_after_another_holds() {
    let number = |n: &str| std::env::var(n).ok().and_then(|t| t.parse::<u64>().ok());
    let (first, many) = (number("CONSTRUCT_SEED").unwrap_or(1), number("CONSTRUCT_MANY").unwrap_or(24));
    let next = std::sync::atomic::AtomicU64::new(first);
    let all = std::sync::Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| loop {
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if seed >= first + many {
                    break;
                }
                let t = std::time::Instant::now();
                let r = std::panic::catch_unwind(|| chain(seed)).unwrap_or((vec![], vec![], vec![(false, "PANIC".into())]));
                let took = t.elapsed().as_secs_f64();
                if took > 20.0 {
                    println!("CHAIN {seed} took {took:.0} s: {:?}", r.0);
                }
                r.1.iter().for_each(|n| println!("CHAIN {seed} not: {n}"));
                r.2.iter().for_each(|(said, w)| println!("CHAIN {seed} {}: {w}", if *said { "told" } else { "SILENT" }));
                all.lock().unwrap().push((seed, r));
            });
        }
    });
    let all = all.into_inner().unwrap();
    let wrong: Vec<String> = all.iter().flat_map(|a| a.1.2.iter().map(move |w| format!("{}: {}", a.0, w.1))).collect();
    println!("CHAINS {} with {} steps, {} refused, {} wrong and told by the check, {} silent", all.len(), all.iter().map(|a| a.1.0.len()).sum::<usize>(), all.iter().map(|a| a.1.1.len()).sum::<usize>(), all.iter().flat_map(|a| &a.1.2).filter(|w| w.0).count(), all.iter().flat_map(|a| &a.1.2).filter(|w| !w.0).count());
    let mut table = std::collections::BTreeMap::<&str, [usize; 4]>::new();
    for (_, (did, not, wrong)) in &all {
        did.iter().for_each(|t| table.entry(kind(t)).or_default()[0] += 1);
        not.iter().for_each(|t| table.entry(kind(t)).or_default()[1] += 1);
        wrong.iter().for_each(|(said, t)| table.entry(kind(t)).or_default()[if *said { 2 } else { 3 }] += 1);
    }
    for (k, [did, not, told, silent]) in table {
        println!("KIND {k:16} tried {:5} right {did:5} refused {not:5} wrong and told {told:3} silent {silent:3}", did + not + told + silent);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
