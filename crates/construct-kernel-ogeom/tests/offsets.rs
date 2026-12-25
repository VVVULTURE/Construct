//! Offsets of two blocks that cross, against what an offset is: no point of it is nearer to the old
//! skin than the distance, and what is missing is nearer, or lies by an edge, where corners are sharp.
//! (Not against the two blocks made larger or smaller: a wall of one that is hidden in the other is
//! none, and does not move.)
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use std::f64::consts::PI;
use glam::{DMat4, DVec3};

fn blocks(k: &mut OgeomSession, turn: f64) -> BodyH {
    let mut block = |x: f64, y: f64, z: f64| k.primitive(&Primitive::Box { dx: x, dy: y, dz: z }, &Frame3::WORLD).unwrap().body;
    let (a, b) = (block(20.0, 12.0, 10.0), block(14.0, 8.0, 9.0));
    let b = k.transform(b, &(DMat4::from_translation(DVec3::new(8.0, 5.0, -3.0)) * DMat4::from_rotation_z(turn.to_radians()))).unwrap().body;
    k.boolean(a, b, BoolOp::Union).unwrap().body
}

/// The skin of a body with flat faces, which its triangles are exactly.
struct Skin(Vec<[DVec3; 3]>);

impl Skin {
    fn of(k: &mut OgeomSession, b: BodyH) -> Option<Skin> {
        let m = k.tessellate(b, Quality { chord: 0.1, angle: 0.5 }).ok()?;
        let p = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
        Some(Skin(m.indices.chunks_exact(3).map(|t| [p(t[0]), p(t[1]), p(t[2])]).collect()))
    }
    /// By how often the skin goes round the point.
    fn holds(&self, p: DVec3) -> bool {
        let turns: f64 = self
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|q| q - p);
                let (x, y, z) = (a.length(), b.length(), c.length());
                2.0 * a.dot(b.cross(c)).atan2(x * y * z + a.dot(b) * z + b.dot(c) * x + c.dot(a) * y)
            })
            .sum();
        turns.abs() > 2.0 * std::f64::consts::PI
    }
    fn volume(&self) -> f64 {
        self.0.iter().map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum()
    }
    /// How far the skin is, and how far its edges are.
    fn far(&self, p: DVec3, edges: &[(DVec3, DVec3)]) -> (f64, f64) {
        let to_line = |a: DVec3, b: DVec3| { let l = b - a; (p - (a + l * ((p - a).dot(l) / l.length_squared()).clamp(0.0, 1.0))).length() };
        let mut best = f64::MAX;
        for [a, b, c] in &self.0 {
            let n = (*b - *a).cross(*c - *a).normalize_or_zero();
            let q = p - n * (p - *a).dot(n);
            let on = [(a, b), (b, c), (c, a)].iter().all(|(a, b)| (**b - **a).cross(q - **a).dot(n) >= -1e-9);
            best = best.min(if on { (p - q).length() } else { to_line(*a, *b).min(to_line(*b, *c)).min(to_line(*c, *a)) });
        }
        (best, edges.iter().map(|(a, b)| to_line(*a, *b)).fold(f64::MAX, f64::min))
    }
}

#[test]
fn an_offset_is_as_far_from_the_skin_as_it_says() {
    let (mut wrong, mut refused, mut good) = (vec![], vec![], 0);
    for turn in [0.0, 5.0, 10.0, 15.0, 20.0, 25.0, 30.0, 40.0, 50.0, 65.0, 80.0] {
        let mut k = OgeomSession::new();
        let b = blocks(&mut k, turn);
        let old = Skin::of(&mut k, b).unwrap();
        let edges: Vec<(DVec3, DVec3)> = k.edges(b).unwrap().into_iter().map(|e| k.edge_info(e).unwrap()).map(|i| (i.start, i.end)).collect();
        for d in [-0.05, -0.3, -0.7, -1.0, -1.5, -2.0, -2.5, 0.05, 0.3, 1.0, 2.0, 3.0] {
            let o = match k.offset_body(b, d, false) {
                Ok(o) => o.body,
                Err(e) => {
                    refused.push(format!("{turn} {d}: {e}"));
                    continue;
                }
            };
            let said = k.check(o).unwrap();
            let Some(new) = Skin::of(&mut k, o) else {
                wrong.push(format!("{turn} {d}: cannot be drawn, check {:?}", said.first()));
                continue;
            };
            let mut s = 0u64;
            let mut dice = || { s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); (s >> 11) as f64 / (1u64 << 53) as f64 };
            let (mut near, mut gone, mut all) = (0, 0, 0);
            for _ in 0..12_000 {
                let p = DVec3::new(-4.0 + 32.0 * dice(), -4.0 + 27.0 * dice(), -7.0 + 21.0 * dice());
                let (far, edge) = old.far(p, &edges);
                let (was, is) = (old.holds(p), new.holds(p));
                all += usize::from(is);
                let (inside, kept) = if d < 0.0 { (was, is) } else { (!was, !is) };
                // moved inward what is left is looked at, outward what is still free
                if kept && (!inside || far < d.abs() - 1e-4) {
                    near += 1;
                }
                // (walls that meet at 50 degrees, the least here, have an edge that reaches out 2.4 times, and a corner more)
                if inside && !kept && far > d.abs() + 1e-4 && edge > d.abs() * 3.5 {
                    gone += 1;
                }
            }
            if near + gone > 0 || !said.is_empty() {
                wrong.push(format!("{turn} {d}: volume {:.3}, of {all} points {near} are too near and {gone} missing, check {:?}", k.mass(o).unwrap().volume, said.first().map(|t| t.chars().take(60).collect::<String>())));
            } else {
                good += 1;
            }
        }
    }
    println!("{good} right, {} refused, {} wrong", refused.len(), wrong.len());
    refused.iter().for_each(|r| println!("refused {r}"));
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

/// What is made of a mirrored body is the mirror image of what is made of the body: circles run the
/// other way round there, and arcs of them came out as the rest of the circle.
#[test]
fn a_mirrored_body_is_offset_hollowed_and_thickened_as_it_was() {
    let at = |x: f64, y: f64, z: f64| Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD };
    let wrong = std::sync::Mutex::new(vec![]);
    let turns = [DVec3::new(-1.0, 1.0, 1.0), DVec3::new(1.0, -1.0, 1.0), DVec3::new(1.0, 1.0, -1.0)];
    let one = |i: usize, (what, there, op): (Primitive, Frame3, BoolOp)| {
        let mut k = OgeomSession::new();
        let block = k.primitive(&Primitive::Box { dx: 24.0, dy: 20.0, dz: 6.2 }, &Frame3::WORLD).unwrap().body;
        let tool = k.primitive(&what, &there).unwrap().body;
        let whole = k.boolean(block, tool, op).unwrap().body;
        // also with its circles in arcs, as a cut through their middle and a join leave them
        let cut = k.primitive(&Primitive::Box { dx: 12.0, dy: 30.0, dz: 40.0 }, &at(0.0, -5.0, -10.0)).unwrap().body;
        let (a, b) = (k.boolean(whole, cut, BoolOp::Intersect).unwrap().body, k.boolean(whole, cut, BoolOp::Subtract).unwrap().body);
        let halves = k.boolean(a, b, BoolOp::Union).unwrap().body;
        for (name, body) in [("whole", whole), ("in arcs", halves)] {
            for turn in if std::env::var_os("CONSTRUCT_MANY").is_some() { &turns[..] } else { &turns[i % 3..=i % 3] } {
                let image = k.transform(body, &DMat4::from_scale(*turn)).unwrap().body;
                let faces = k.faces(body).unwrap();
                let far = k.faces(image).unwrap();
                let open = faces.iter().position(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane)).unwrap();
                let round = faces.iter().position(|f| k.face_info(*f).is_ok_and(|i| i.kind != SurfaceKind::Plane)).unwrap();
                let mut both = |how: &str, make: &dyn Fn(&mut OgeomSession, BodyH, &[FaceH]) -> KResult<BodyH>| {
                    let made = [(body, &faces), (image, &far)].map(|(b, f)| make(&mut k, b, f).map(|o| (k.mass(o).map(|m| m.volume).unwrap_or(f64::NAN), Skin::of(&mut k, o).map(|s| s.volume()).unwrap_or(f64::NAN), k.check(o).unwrap().len())));
                    let same = match &made {
                        [Ok(a), Ok(b)] => (a.0 - b.0).abs() < 1e-6 * a.0 && (a.1 - b.1).abs() < 1e-2 * a.1 && b.2 == a.2,
                        [Err(_), Err(_)] => true,
                        // (the blend engine takes the whole rim of a ball there, and a part of it here)
                        [Ok(_), Err(_)] => how.contains("rounded") && matches!(what, Primitive::Sphere { .. }),
                        _ => false,
                    };
                    if !same {
                        wrong.lock().unwrap().push(format!("{what:?} {op:?} {name} mirrored by {turn}, {how}: {:?} and {:?}", made[0], made[1]));
                    }
                };
                for d in [-0.4, 0.4] {
                    both(&format!("offset {d}"), &|k, b, _| Ok(k.offset_body(b, d, false)?.body));
                    both(&format!("offset {d} rounded"), &|k, b, _| Ok(k.offset_body(b, d, true)?.body));
                    both(&format!("hollowed {d}"), &|k, b, _| Ok(k.shell(b, &[], d)?.body));
                    both(&format!("hollowed {d} open"), &|k, b, f| Ok(k.shell(b, &[f[open]], d)?.body));
                    both(&format!("thickened {d}"), &|k, _, f| Ok(k.thicken(&[f[round]], d, false)?.body));
                }
            }
        }
    };
    let all = [
        (Primitive::Sphere { r: 3.4 }, at(12.0, 8.4, -0.2), BoolOp::Subtract),
        (Primitive::Sphere { r: 4.0 }, at(12.0, 8.4, 5.0), BoolOp::Union),
        (Primitive::Cylinder { r: 3.0, h: 10.0 }, at(12.0, 8.4, -2.0), BoolOp::Subtract),
        (Primitive::Cylinder { r: 3.0, h: 10.0 }, at(1.0, 8.4, -2.0), BoolOp::Union),
        (Primitive::Cone { r1: 4.0, r2: 2.0, h: 7.0 }, at(12.0, 8.4, 3.0), BoolOp::Union),
        (Primitive::Torus { major: 5.0, minor: 1.5 }, at(12.0, 9.0, 6.2), BoolOp::Subtract),
    ];
    std::thread::scope(|s| {
        for (i, a) in all.into_iter().enumerate() {
            let one = &one;
            s.spawn(move || one(i, a));
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
}

/// The wall of a conical hole moved inwards: exact as long as something is left of its narrow end, and
/// refused from there on. It went through its tip and opened again beyond it, with nothing said.
#[test]
fn a_cone_is_not_moved_past_its_tip() {
    let (r1, r2, h, z) = (3.6, 1.1, 9.7, 1.4);
    let lean = f64::atan((r1 - r2) / h);
    let mut k = OgeomSession::new();
    let block = k.primitive(&Primitive::Box { dx: 36.0, dy: 30.0, dz: 10.2 }, &Frame3::WORLD).unwrap().body;
    let cone = k.primitive(&Primitive::Cone { r1, r2, h }, &Frame3 { origin: DVec3::new(18.0, 15.0, z), ..Frame3::WORLD }).unwrap().body;
    let b = k.boolean(block, cone, BoolOp::Subtract).unwrap().body;
    // the hole's radius at a height once its wall is moved by d
    let wall = |d: f64, at: f64| r1 - (at - z) * lean.tan() - d / lean.cos();
    let mut made = 0;
    for d in [0.5, 0.9, 1.0, 1.1, 1.5, 2.3, 3.0, 4.0] {
        let (low, top) = (z + d, 10.2 + d);
        let (a, c) = (wall(d, low), wall(d, top));
        let o = k.offset_body(b, d, false);
        let shell = k.shell(b, &[], -d);
        if c > 0.0 {
            let right = (36.0 + 2.0 * d) * (30.0 + 2.0 * d) * (10.2 + 2.0 * d) - PI * (top - low) * (a * a + a * c + c * c) / 3.0;
            let (o, shell) = (o.unwrap().body, shell.unwrap().body);
            let was = k.mass(b).unwrap().volume;
            assert!((k.mass(o).unwrap().volume - right).abs() < 1e-6 * right, "{d}");
            assert!((k.mass(shell).unwrap().volume - (right - was)).abs() < 1e-6 * right, "{d}");
            assert!(k.check(o).unwrap().is_empty() && k.check(shell).unwrap().is_empty());
            made += 1;
        } else {
            assert!(o.is_err() && shell.is_err(), "{d}");
        }
    }
    assert!(made >= 2 && made < 8);
}

/// A ball that sticks out of a block's side and top. Moved in, its rim on the side comes to lie above the
/// hollow's ceiling, where the wall is no more: a chip of material was left there or cut twice, and nothing
/// said. The hollow is the smaller box and the smaller ball joined.
#[test]
fn a_hole_does_not_leave_its_wall() {
    let size = DVec3::new(27.4, 26.9, 6.1);
    let t = 2.0;
    let (mut made, mut no) = (0, vec![]);
    for (c, r) in [(DVec3::new(5.1, 22.1, 4.9), 5.2), (DVec3::new(5.1, 13.0, 4.9), 5.2), (DVec3::new(13.0, 22.1, 4.9), 5.2), (DVec3::new(13.0, 13.1, 4.9), 5.2), (DVec3::new(4.1, 13.0, 4.9), 5.2)] {
        for open in [None, Some(DVec3::X), Some(DVec3::NEG_Y)] {
            let mut k = OgeomSession::new();
            let mut both = |lo: DVec3, hi: DVec3, r: f64| {
                let d = hi - lo;
                let a = k.primitive(&Primitive::Box { dx: d.x, dy: d.y, dz: d.z }, &Frame3 { origin: lo, ..Frame3::WORLD }).unwrap().body;
                let b = k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: c, ..Frame3::WORLD }).unwrap().body;
                k.boolean(a, b, BoolOp::Union).unwrap().body
            };
            let (mut lo, mut hi) = (DVec3::splat(t), size - t);
            match open {
                Some(DVec3::X) => hi.x = size.x,
                Some(_) => lo.y = 0.0,
                None => {}
            }
            let hollow = both(lo, hi, r - t);
            let b = both(DVec3::ZERO, size, r);
            let faces: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| open.is_some_and(|n| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.dot(n) > 0.9))).collect();
            assert_eq!(faces.len(), open.iter().count());
            let right = k.mass(b).unwrap().volume - k.mass(hollow).unwrap().volume;
            match k.shell(b, &faces, t) {
                Ok(o) => {
                    let v = k.mass(o.body).unwrap().volume;
                    assert!((v - right).abs() < 1e-3, "{c} {open:?}: {v} for {right}");
                    assert!(k.check(o.body).unwrap().is_empty() && k.solids(o.body).unwrap().len() == 1);
                    made += 1;
                }
                Err(e) => no.push(format!("{c} {open:?}: {e}")),
            }
        }
    }
    println!("made {made}, not {no:#?}");
    assert!(made >= 9);
}

/// A hole narrower than the walls that grow into it is filled, and what fills it is wall. A plate lost the
/// whole content of its hole, with nothing said. Exact against the formula, closed holes and open ones.
#[test]
fn walls_outward_fill_a_narrow_hole() {
    let (x, y, z) = (28.2, 28.7, 12.3);
    for r in [1.9, 2.5] {
        for t in [1.0, 1.85, 2.2, 3.0] {
            for square in [false, true] {
                for open in [false, true] {
                    let mut k = OgeomSession::new();
                    let block = k.primitive(&Primitive::Box { dx: x, dy: y, dz: z }, &Frame3::WORLD).unwrap().body;
                    let hole = if square { k.primitive(&Primitive::Box { dx: 2.0 * r, dy: 2.0 * r, dz: 20.0 }, &Frame3 { origin: DVec3::new(21.2 - r, 9.2 - r, -4.0), ..Frame3::WORLD }) } else { k.primitive(&Primitive::Cylinder { r, h: 20.0 }, &Frame3 { origin: DVec3::new(21.2, 9.2, -4.0), ..Frame3::WORLD }) };
                    let hole = hole.unwrap().body;
                    let b = k.boolean(block, hole, BoolOp::Subtract).unwrap().body;
                    let area = |r: f64| if r <= 0.0 { 0.0 } else if square { 4.0 * r * r } else { PI * r * r };
                    let top: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| open && k.face_info(*f).is_ok_and(|i| i.normal.z > 0.9)).collect();
                    assert_eq!(top.len(), usize::from(open));
                    let high = z + if open { t } else { 2.0 * t };
                    let right = ((x + 2.0 * t) * (y + 2.0 * t) - area(r - t)) * high - (x * y - area(r)) * z;
                    match k.shell(b, &top, -t) {
                        Ok(o) => {
                            let v = k.mass(o.body).unwrap().volume;
                            assert!((v - right).abs() < 1e-6 * right, "r {r} t {t} square {square} open {open}: {v} for {right}");
                            assert!(k.check(o.body).unwrap().is_empty());
                        }
                        Err(e) => {
                            println!("r {r} t {t} square {square} open {open}: {e}");
                            assert!(open);
                        }
                    }
                }
            }
        }
    }
}

/// The rounded offset of a body with a step lower than the offset: the round of the step's edge has no room
/// beside it, and cut into the wall behind. It is refused, or it is the two offsets joined.
#[test]
fn a_rounded_offset_beside_a_low_step_is_right_or_refused() {
    let (mut made, mut no) = (0, 0);
    for (prim, at) in [
        (Primitive::Cylinder { r: 5.4, h: 7.5 }, DVec3::new(16.6, 12.5, 2.7)),
        (Primitive::Cylinder { r: 5.4, h: 7.5 }, DVec3::new(19.0, 12.5, 2.7)),
        (Primitive::Cone { r1: 5.4, r2: 1.1, h: 7.5 }, DVec3::new(18.0, 12.5, 2.7)),
        (Primitive::Sphere { r: 5.4 }, DVec3::new(16.6, 12.5, 6.7)),
    ] {
        for d in [0.05, 0.5, 2.2] {
            for rounded in [false, true] {
                let mut k = OgeomSession::new();
                let block = k.primitive(&Primitive::Box { dx: 21.9, dy: 27.2, dz: 12.6 }, &Frame3::WORLD).unwrap().body;
                let c = k.primitive(&prim, &Frame3 { origin: at, ..Frame3::WORLD }).unwrap().body;
                let b = k.boolean(block, c, BoolOp::Union).unwrap().body;
                let (one, two) = (k.offset_body(block, d, rounded).unwrap().body, k.offset_body(c, d, rounded).unwrap().body);
                let right = k.boolean(one, two, BoolOp::Union).unwrap().body;
                let right = k.mass(right).unwrap().volume;
                match k.offset_body(b, d, rounded) {
                    Ok(o) => {
                        let v = k.mass(o.body).unwrap().volume;
                        assert!((v - right).abs() < 1e-3, "{prim:?} {d} {rounded}: {v} for {right}");
                        made += 1;
                    }
                    Err(e) => {
                        assert!(rounded, "{e}");
                        no += 1;
                    }
                }
            }
        }
    }
    println!("{made} made, {no} not");
    assert!(made >= 16 && no > 0);
}

/// A round post offset inwards, or a round pocket outwards, by exactly its height and with rounded corners: the wall
/// is used up, and its round ends on the flat. It was left with no height, and nothing could draw the body.
#[test]
fn a_rounded_offset_as_wide_as_a_step_is_high() {
    use std::f64::consts::PI;
    let at = |x: f64, y: f64, z: f64| Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD };
    for post in [true, false] {
        for h in [0.8, 1.0, 1.3] {
            for off in [-1e-9, 0.0, 1e-9] {
                let mut k = OgeomSession::new();
                let (s, r, t) = (DVec3::new(26.0, 21.0, 12.0), 3.2, h + off);
                let b = k.primitive(&Primitive::Box { dx: s.x, dy: s.y, dz: s.z }, &Frame3::WORLD).unwrap().body;
                let c = k.primitive(&Primitive::Cylinder { r, h }, &at(13.0, 10.0, if post { 12.0 } else { 12.0 - h })).unwrap().body;
                let b = k.boolean(b, c, if post { BoolOp::Union } else { BoolOp::Subtract }).unwrap().body;
                let o = k.offset_body(b, if post { -t } else { t }, true).unwrap_or_else(|e| panic!("{post} {h} {off:e}: {e}")).body;
                // what stands of the post, or is left of the pocket: its core, and what the round leaves beside it
                let core = PI * (r - h).powi(2) * h + 2.0 * PI * (h * h * (r - h / 2.0) - PI * h * h / 4.0 * (r - 4.0 * h / (3.0 * PI)));
                let right = if post {
                    (s - 2.0 * h).element_product() + core
                } else {
                    s.element_product() + 2.0 * h * (s.x * s.y + s.y * s.z + s.z * s.x) + PI * h * h * s.element_sum() + 4.0 / 3.0 * PI * h.powi(3) - core
                };
                let now = k.mass(o).unwrap().volume;
                assert!((now - right).abs() < 1e-4, "{post} {h} {off:e}: {now} for {right}");
                assert!(k.check(o).unwrap().is_empty());
                k.tessellate(o, Quality::default()).unwrap_or_else(|e| panic!("{post} {h} {off:e}: {e}"));
            }
        }
    }
}

/// A plate joined with its own image where they overlap has walls of several strips. A strip narrower than the shell is
/// thick folded over, and the hollow was added to the body. And where the open side is of several pieces, walls outward
/// stood higher than it.
#[test]
fn strips_narrower_than_the_shell() {
    let (mut made, mut not) = (0, vec![]);
    for pocket in ["none", "square", "round"] {
        for (axis, strip) in [(2, 0.5), (2, 1.0), (2, 3.0), (0, 0.5), (0, 6.0)] {
            for t in [0.8, 1.0, 1.5, -0.8] {
                for what in ["closed", "open", "offset"] {
                    let mut k = OgeomSession::new();
                    let mut size = DVec3::new(34.0, 18.0, 14.0);
                    let b = k.primitive(&Primitive::Box { dx: size.x, dy: size.y, dz: size.z }, &Frame3::WORLD).unwrap().body;
                    // (closed on every side, so that nothing splits its walls)
                    let (mid, half) = (DVec3::new(17.0, 9.0, 7.0), if pocket == "none" { 0.0 } else { 2.5 });
                    let mut b = match pocket {
                        "square" => { let c = k.primitive(&Primitive::Box { dx: 5.0, dy: 5.0, dz: 5.0 }, &Frame3 { origin: mid - half, ..Frame3::WORLD }).unwrap().body; k.boolean(b, c, BoolOp::Subtract).unwrap().body }
                        "round" => { let c = k.primitive(&Primitive::Sphere { r: half }, &Frame3 { origin: mid, ..Frame3::WORLD }).unwrap().body; k.boolean(b, c, BoolOp::Subtract).unwrap().body }
                        _ => b,
                    };
                    // the image without the pocket fills it: a second plate, moved, with a pocket at the same place
                    let mut by = DVec3::ZERO;
                    by[axis] = -strip;
                    let other = k.primitive(&Primitive::Box { dx: size.x, dy: size.y, dz: size.z }, &Frame3 { origin: by, ..Frame3::WORLD }).unwrap().body;
                    let other = if pocket == "none" { other } else {
                        let c = if pocket == "square" { k.primitive(&Primitive::Box { dx: 5.0, dy: 5.0, dz: 5.0 }, &Frame3 { origin: mid - half, ..Frame3::WORLD }) } else { k.primitive(&Primitive::Sphere { r: half }, &Frame3 { origin: mid, ..Frame3::WORLD }) }.unwrap().body;
                        k.boolean(other, c, BoolOp::Subtract).unwrap().body
                    };
                    b = k.boolean(b, other, BoolOp::Union).unwrap().body;
                    size[axis] += strip;
                    // moved out by d: the plate grows, the pocket shrinks
                    let hole = |d: f64| match pocket { "none" => 0.0, "square" => (5.0 - 2.0 * d).powi(3), _ => 4.0 / 3.0 * PI * (half - d).powi(3) };
                    let moved = |d: f64, open: bool| (size + 2.0 * d - DVec3::Z * if open { d } else { 0.0 }).element_product() - hole(d);
                    assert!((k.mass(b).unwrap().volume - moved(0.0, false)).abs() < 1e-6);
                    let top: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| { let i = k.face_info(*f).unwrap(); i.normal.z > 0.9 && i.point.z > 13.9 }).collect();
                    let (r, right) = match what {
                        "closed" => (k.shell(b, &[], t), (moved(0.0, false) - moved(-t, false)).abs()),
                        "open" => (k.shell(b, &top, t), (moved(0.0, false) - moved(-t, true)).abs()),
                        _ => (k.offset_body(b, -t, false), moved(-t, false)),
                    };
                    let told = format!("{pocket} {axis} {strip} {t} {what}");
                    match r {
                        Ok(o) => {
                            let now = k.mass(o.body).unwrap().volume;
                            assert!((now - right).abs() < 1e-4, "{told}: {now} for {right}");
                            assert!(k.check(o.body).unwrap().is_empty(), "{told}");
                            made += 1;
                        }
                        Err(e) => not.push(format!("{told}: {e}")),
                    }
                }
            }
        }
    }
    assert!(not.is_empty(), "{made} made, not: {not:#?}");
}

/// A bump no larger than the shell is thick has no hollow of its own, and stays on the outside. It was lost.
#[test]
fn a_bump_smaller_than_the_shell_is_thick_stays() {
    let s = DVec3::new(39.0, 22.8, 11.7);
    let mut made = 0;
    for kind in ["ball", "rod", "corner"] {
        for (r, t) in [(1.0, 1.2), (1.0, 1.6), (1.5, 1.6), (1.0, 2.5), (1.5, 2.5)] {
            for open in [false, true] {
                for up in [0.0, 0.4, -0.4] {
                    let mut k = OgeomSession::new();
                    let b = k.primitive(&Primitive::Box { dx: s.x, dy: s.y, dz: s.z }, &Frame3::WORLD).unwrap().body;
                    let bump = match kind {
                        "ball" => k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: DVec3::new(15.0, 11.0, s.z + up), ..Frame3::WORLD }),
                        "rod" => k.primitive(&Primitive::Cylinder { r, h: 10.0 }, &Frame3 { origin: DVec3::new(10.0, 11.0, s.z + up), x: DVec3::Y, y: DVec3::Z }),
                        _ => k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: s, ..Frame3::WORLD }),
                    };
                    let b = k.boolean(b, bump.unwrap().body, BoolOp::Union).unwrap().body;
                    let down: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| open && k.face_info(*f).unwrap().normal.z < -0.9 && k.face_info(*f).unwrap().point.z < 0.1).collect();
                    let right = k.mass(b).unwrap().volume - (s - 2.0 * t + DVec3::Z * if open { t } else { 0.0 }).element_product();
                    let told = format!("{kind} {r} {t} {open} {up}");
                    match k.shell(b, &down, t) {
                        Ok(o) => {
                            let now = k.mass(o.body).unwrap().volume;
                            assert!((now - right).abs() < 1e-4, "{told}: {now} for {right}");
                            assert!(k.check(o.body).unwrap().is_empty(), "{told}");
                            made += 1;
                        }
                        Err(e) => println!("{told}: {e}"),
                    }
                }
            }
        }
    }
    // (all but the ball in a corner, which does not come away yet, and is refused)
    assert!(made >= 60, "{made} of 90 made");
}

/// A rod, or a plate with holes through it, joined with its own image where they overlap: its round walls are in pieces
/// along the axis, those of a mirrored image on a cylinder that points the other way. Shell and Offset Body were refused
/// for all of those, and for the others where the strip is narrower than they go.
#[test]
fn round_walls_joined_from_pieces_are_moved_as_one() {
    let mut not = vec![];
    for kind in ["rod", "one hole", "two holes"] {
        for strip in [0.5, 1.0, 1.5, 3.0] {
            for mirrored in [false, true] {
                let mut k = OgeomSession::new();
                let holes = match kind { "rod" => vec![], "one hole" => vec![17.0], _ => vec![9.0, 25.0] };
                let b = if kind == "rod" { Primitive::Cylinder { r: 9.0, h: 14.0 } } else { Primitive::Box { dx: 34.0, dy: 18.0, dz: 14.0 } };
                let mut b = k.primitive(&b, &Frame3::WORLD).unwrap().body;
                for x in &holes {
                    let c = k.primitive(&Primitive::Cylinder { r: 4.0, h: 20.0 }, &Frame3 { origin: DVec3::new(*x, 9.0, -3.0), ..Frame3::WORLD }).unwrap().body;
                    b = k.boolean(b, c, BoolOp::Subtract).unwrap().body;
                }
                let m = if mirrored { DMat4::from_translation(DVec3::Z * (14.0 - strip)) * DMat4::from_scale(DVec3::new(1.0, 1.0, -1.0)) } else { DMat4::from_translation(DVec3::Z * -strip) };
                let copy = k.transform(b, &m).unwrap().body;
                let b = k.boolean(b, copy, BoolOp::Union).unwrap().body;
                let high = 14.0 + strip;
                let area = |d: f64| if kind == "rod" { PI * (9.0 + d).powi(2) } else { (34.0 + 2.0 * d) * (18.0 + 2.0 * d) - holes.len() as f64 * PI * (4.0 - d).powi(2) };
                assert!((k.mass(b).unwrap().volume - area(0.0) * high).abs() < 1e-6);
                let top: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().normal.z > 0.9).collect();
                for t in [0.8, 1.0, 1.5, -0.8, -1.0] {
                    for what in ["closed", "open", "offset"] {
                        let (r, right) = match what {
                            "offset" => (k.offset_body(b, -t, false), area(-t) * (high - 2.0 * t)),
                            "open" => (k.shell(b, &top, t), (area(0.0) * high - area(-t) * (high - t)).abs()),
                            _ => (k.shell(b, &[], t), (area(0.0) * high - area(-t) * (high - 2.0 * t)).abs()),
                        };
                        let told = format!("{kind} {strip} {mirrored} {t} {what}");
                        match r {
                            Ok(o) => {
                                let now = k.mass(o.body).unwrap().volume;
                                assert!((now - right).abs() < 1e-4, "{told}: {now} for {right}");
                                assert!(k.check(o.body).unwrap().is_empty(), "{told}");
                                // every face still comes from one the body had
                                assert!(what != "offset" || o.lineage.faces.iter().all(|(_, p)| p.iter().any(|p| matches!(p, Parent::Face(_)))), "{told}");
                            }
                            Err(e) => not.push(format!("{told}: {e}")),
                        }
                    }
                }
            }
        }
    }
    assert!(not.is_empty(), "{not:#?}");
}

/// Pegs thinner than walls inwards, and blind holes narrower than walls outwards, one or several at once: nothing of them is
/// in the other side of the wall. They were refused, the end of a peg or a hole staying behind.
#[test]
fn pegs_and_blind_holes_are_used_up_with_their_ends() {
    let s = DVec3::new(40.0, 24.0, 12.0);
    for hole in [false, true] {
        for many in 1..=3 {
            for (r, t) in [(1.0, 1.0), (1.0, 1.2), (1.5, 2.0), (0.6, 2.5)] {
                for deep in [0.7, 3.0, 6.0] {
                    let mut k = OgeomSession::new();
                    let mut b = k.primitive(&Primitive::Box { dx: s.x, dy: s.y, dz: s.z }, &Frame3::WORLD).unwrap().body;
                    for i in 0..many {
                        let at = Frame3 { origin: DVec3::new(8.0 + 11.0 * f64::from(i), 12.0, if hole { s.z - deep } else { s.z }), ..Frame3::WORLD };
                        let c = k.primitive(&Primitive::Cylinder { r, h: deep }, &at).unwrap().body;
                        b = k.boolean(b, c, if hole { BoolOp::Subtract } else { BoolOp::Union }).unwrap().body;
                    }
                    let was = k.mass(b).unwrap().volume;
                    let d = if hole { t } else { -t };
                    let other = (s + 2.0 * d).element_product();
                    let down: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.normal.z < -0.9)).collect();
                    let flush = (s + 2.0 * d - DVec3::Z * d).element_product();
                    for (what, o, right) in [("offset", k.offset_body(b, d, false), other), ("closed", k.shell(b, &[], -d), (was - other).abs()), ("open", k.shell(b, &down, -d), (was - flush).abs())] {
                        let told = format!("hole {hole} {many} r {r} t {t} deep {deep} {what}");
                        let o = o.unwrap_or_else(|e| panic!("{told}: {e}")).body;
                        let now = k.mass(o).unwrap().volume;
                        assert!((now - right).abs() < 1e-4 && k.check(o).unwrap().is_empty(), "{told}: {now} for {right}");
                    }
                }
            }
        }
    }
}

/// A bump a little larger than the shell is thick: what is left of it inside hangs on by a thin neck, which no face says.
/// The hollow goes without it, the wall is thicker there, and a warning says so. One that is large enough has its hollow.
#[test]
fn a_bump_a_little_larger_than_the_shell_is_filled() {
    let s = DVec3::new(39.0, 22.8, 11.7);
    for kind in ["ball", "rod"] {
        for (r, t, low) in [(1.5, 1.2, true), (1.0, 0.8, true), (3.0, 1.6, true), (3.0, 0.8, false)] {
            for open in [false, true] {
                for up in [0.0, 0.2] {
                    let mut k = OgeomSession::new();
                    let b = k.primitive(&Primitive::Box { dx: s.x, dy: s.y, dz: s.z }, &Frame3::WORLD).unwrap().body;
                    let bump = match kind {
                        "ball" => k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: DVec3::new(15.0, 11.0, s.z + up), ..Frame3::WORLD }),
                        _ => k.primitive(&Primitive::Cylinder { r, h: 10.0 }, &Frame3 { origin: DVec3::new(10.0, 11.0, s.z + up), x: DVec3::Y, y: DVec3::Z }),
                    };
                    let b = k.boolean(b, bump.unwrap().body, BoolOp::Union).unwrap().body;
                    let down: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| open && k.face_info(*f).is_ok_and(|i| i.normal.z < -0.9 && i.point.z < 0.1)).collect();
                    let right = k.mass(b).unwrap().volume - (s - 2.0 * t + DVec3::Z * if open { t } else { 0.0 }).element_product();
                    let told = format!("{kind} {r} {t} {open} {up}");
                    let o = k.shell(b, &down, t).unwrap_or_else(|e| panic!("{told}: {e}"));
                    let now = k.mass(o.body).unwrap().volume;
                    assert!(k.check(o.body).unwrap().is_empty(), "{told}");
                    assert_eq!(o.warnings.iter().any(|w| w.contains("small bump")), low, "{told}: {:?}", o.warnings);
                    // (its own hollow makes the wall lighter)
                    assert!(if low { (now - right).abs() < 1e-4 } else { now < right - 1.0 }, "{told}: {now} for {right}");
                }
            }
        }
    }
}

/// A side in two halves that lean 4 degrees against each other, one of them open, walls outward. The wall of the other ends
/// in the plane of the opening, 8.6 up at 0.6 thick: a lower opening is covered all over, and that is refused.
#[test]
fn an_opening_covered_by_a_wall_is_refused() {
    for (high, covered) in [(5.0, true), (7.0, true), (14.0, false)] {
        for square in [false, true] {
            let mut k = OgeomSession::new();
            let b = k.primitive(&Primitive::Box { dx: 38.0, dy: 24.0, dz: high }, &Frame3::WORLD).unwrap().body;
            let sides: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.normal.z.abs() < 0.1)).collect();
            let b = k.draft(b, &sides, &Frame3::WORLD, DVec3::Z, -2.0f64.to_radians()).unwrap().body;
            let copy = k.transform(b, &DMat4::from_scale(DVec3::new(1.0, 1.0, -1.0))).unwrap().body;
            let b = k.boolean(b, copy, BoolOp::Union).unwrap().body;
            // the upper half of the side at x, or the top, which its walls meet nearly square
            let open: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.point.z > 1.0 && if square { i.normal.z > 0.9 } else { i.normal.x > 0.9 })).collect();
            assert_eq!(open.len(), 1);
            match k.shell(b, &open, -0.6) {
                Ok(o) => assert!((square || !covered) && k.check(o.body).unwrap().is_empty(), "{high} {square}"),
                Err(e) => assert!(!square && covered && e.to_string().contains("covers an opening all over"), "{high} {square}: {e}"),
            }
        }
    }
}

/// Walls of nearly half the thickness leave a slit, and a slit is open. Of exactly half, or as thick as what is under the
/// opening, they leave nothing: that is refused, or there is no hollow there and the rest is right.
#[test]
fn walls_that_leave_a_slit_or_nothing() {
    let mut refused = 0;
    for (wide, gap) in [(0.8, 0.02), (0.8, 0.002), (0.8, 2e-5), (0.8, 0.0), (0.8, -2e-9), (0.8, -0.02), (3.0, 0.002), (3.0, 0.0)] {
        let t = (wide - gap) / 2.0;
        for open in [false, true] {
            for kind in ["plate", "pipe", "hollow"] {
                let mut k = OgeomSession::new();
                let (b, was, right) = match kind {
                    "plate" => (k.primitive(&Primitive::Box { dx: wide, dy: 15.0, dz: 20.0 }, &Frame3::WORLD).unwrap().body, wide * 300.0, gap * (15.0 - 2.0 * t) * (20.0 - if open { t } else { 2.0 * t })),
                    "pipe" => {
                        let b = k.primitive(&Primitive::Cylinder { r: 6.0, h: 20.0 }, &Frame3::WORLD).unwrap().body;
                        let c = k.primitive(&Primitive::Cylinder { r: 6.0 - wide, h: 22.0 }, &Frame3 { origin: -DVec3::Z, ..Frame3::WORLD }).unwrap().body;
                        let ring = |a: f64, b: f64| PI * (a * a - b * b);
                        (k.boolean(b, c, BoolOp::Subtract).unwrap().body, ring(6.0, 6.0 - wide) * 20.0, ring(6.0 - t, 6.0 - wide + t) * (20.0 - if open { t } else { 2.0 * t }))
                    }
                    // hollowed out before; its bottom goes half as deep as it is thick, where there is no slit any more
                    _ => {
                        let b = k.primitive(&Primitive::Box { dx: 18.0, dy: 15.0, dz: 20.0 }, &Frame3::WORLD).unwrap().body;
                        let inner = DVec3::new(18.0, 15.0, 20.0) - 2.0 * wide;
                        (k.shell(b, &[], wide).unwrap().body, 5400.0 - inner.element_product(), f64::NAN)
                    }
                };
                let face: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| open && k.face_info(*f).is_ok_and(|i| i.normal.z < -0.9 && i.point.z < 1e-6)).collect();
                let told = format!("{kind} {wide} {gap} {open}");
                assert!((k.mass(b).unwrap().volume - was).abs() < 1e-6, "{told}");
                match k.shell(b, &face, t) {
                    Ok(o) if kind == "hollow" => assert!(k.check(o.body).unwrap().is_empty() && (open || gap > 0.0), "{told}"),
                    Ok(o) => {
                        let (now, about) = { let m = k.mass(o.body).unwrap(); (m.volume, m.about) };
                        // (a ring of 0.002 is weighed on its mesh, and says so)
                        assert!(gap > 0.0 && ((now - was + right).abs() < 1e-5 || (about && gap < 0.003)) && k.check(o.body).unwrap().is_empty(), "{told}: {now} for {}", was - right);
                    }
                    Err(e) => {
                        assert!(gap < 1e-4, "{told}: {e}");
                        refused += 1;
                    }
                }
            }
        }
    }
    assert!(refused >= 16, "{refused}");
}

/// Where a round face closes on itself there is no edge, and nothing to round. Among real edges, as in a selection of
/// all lines of a body, such a line is left out, and that is told: designs have them in their rounds.
#[test]
fn a_seam_is_not_rounded() {
    let mut k = OgeomSession::new();
    let b = k.primitive(&Primitive::Cylinder { r: 6.0, h: 20.0 }, &Frame3::WORLD).unwrap().body;
    let (seams, rims): (Vec<EdgeH>, Vec<EdgeH>) = k.edges(b).unwrap().into_iter().partition(|e| k.edge_faces(b, *e).unwrap().len() == 1);
    assert_eq!((seams.len(), rims.len()), (1, 2));
    let ball = |edges: &[EdgeH]| RoundSet { edges: edges.to_vec(), how: EdgeRound::Ball(1.0), flip: false };
    for made in [k.fillet(b, &seams, 1.0), k.chamfer(b, &seams, 1.0), k.round_edges(b, &[ball(&seams)], false), k.chamfer_asym(b, &seams, 1.0, ChamferSecond::Distance(2.0), false)] {
        assert!(made.is_err_and(|e| e.to_string().contains("there is no edge")));
    }
    let all = [rims[0], seams[0], rims[1]];
    let pairs = [
        (k.fillet(b, &rims, 1.0), k.fillet(b, &all, 1.0)),
        (k.chamfer(b, &rims, 1.0), k.chamfer(b, &all, 1.0)),
        (k.round_edges(b, &[ball(&rims)], false), k.round_edges(b, &[ball(&rims), ball(&seams)], false)),
        (k.chamfer_asym(b, &rims, 1.0, ChamferSecond::Distance(2.0), false), k.chamfer_asym(b, &all, 1.0, ChamferSecond::Distance(2.0), false)),
    ];
    for (plain, with) in pairs {
        let (plain, with) = (plain.unwrap(), with.unwrap());
        let told = |o: &OpOut| o.warnings.iter().any(|w| w.contains("it was left out"));
        assert_eq!((told(&plain), told(&with)), (false, true));
        let [p, w] = [plain.body, with.body].map(|b| k.mass(b).unwrap().volume);
        assert!((p - w).abs() < 1e-9 && p < std::f64::consts::PI * 720.0 - 1.0, "{p} {w}");
    }
}

/// The faces that are not drawn as large as they are.
fn drawn_wrong(k: &mut OgeomSession, b: BodyH) -> Vec<String> {
    let m = k.tessellate(b, Quality { chord: 0.001, angle: 0.04 }).unwrap();
    let at = |n: u32| DVec3::from(m.positions[n as usize].map(f64::from));
    let mut drawn = vec![0.0; m.faces.len()];
    for (t, f) in m.indices.chunks_exact(3).zip(&m.tri_face) {
        drawn[*f as usize] += (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0])).length() / 2.0;
    }
    let all = m.faces.iter().zip(drawn).map(|(f, d)| (k.face_info(*f).unwrap(), d));
    all.filter(|(i, d)| (i.area - d).abs() > 0.004 * i.area + 1e-3).map(|(i, d)| format!("{:?} at {:.2}: {:.4}, drawn {d:.4}", i.kind, i.point, i.area)).collect()
}

/// Between a boss and a hole with slanted walls a short curved edge is left on the side of the plate. An offset that is
/// longer than that edge turned it round, and the outline of the side ran back over itself.
#[test]
fn a_curved_edge_that_is_used_up_is_noticed() {
    let (mut made, mut refused) = (0, 0);
    for y in [14.6, 14.9, 15.2] {
        for d in [0.05, 0.1, 0.2, 0.3, 0.4, 0.6] {
            let mut k = OgeomSession::new();
            let at = |y: f64, z: f64| Frame3 { origin: DVec3::new(24.4, y, z), ..Frame3::WORLD };
            let b = k.primitive(&Primitive::Box { dx: 26.5, dy: 24.4, dz: 7.5 }, &Frame3::WORLD).unwrap().body;
            let c = k.primitive(&Primitive::Cylinder { r: 2.7, h: 13.9 }, &at(18.2, 1.2)).unwrap().body;
            let b = k.boolean(b, c, BoolOp::Union).unwrap().body;
            let c = k.primitive(&Primitive::Cone { r1: 5.8, r2: 3.0, h: 9.7 }, &at(y, 3.8)).unwrap().body;
            let b = k.boolean(b, c, BoolOp::Subtract).unwrap().body;
            match k.offset_body(b, d, false) {
                Ok(o) => {
                    assert_eq!(drawn_wrong(&mut k, o.body), Vec::<String>::new(), "{y} {d}");
                    made += 1;
                }
                Err(_) => refused += 1,
            }
        }
    }
    assert!(made > 0 && refused > 0, "{made} {refused}");
}

/// A rod near a corner of a plate, offset rounded: where its wall, moved out, crosses the round of an edge, flat pieces of
/// the top were left standing beyond the edge. Every place of the skin is as far from the body as asked, or it is refused.
#[test]
fn no_flat_pieces_are_left_beyond_a_rounded_edge() {
    let (mut made, mut refused) = (0, 0);
    let (size, r) = (DVec3::new(37.9, 25.3, 12.4), 1.9);
    for far in [1.3, 5.0] {
        for inset in [0.3, 1.0, 1.8, 2.2] {
            for d in [0.5, 1.9] {
                let mut k = OgeomSession::new();
                let b = k.primitive(&Primitive::Box { dx: size.x, dy: size.y, dz: size.z }, &Frame3::WORLD).unwrap().body;
                let foot = DVec3::new(inset + r, size.y - far - r, 1.1);
                let c = k.primitive(&Primitive::Cylinder { r, h: 13.6 }, &Frame3 { origin: foot, ..Frame3::WORLD }).unwrap().body;
                let b = k.boolean(b, c, BoolOp::Union).unwrap().body;
                let Ok(o) = k.offset_body(b, d, true) else {
                    refused += 1;
                    continue;
                };
                let m = k.tessellate(o.body, Quality { chord: 0.01, angle: 0.15 }).unwrap();
                for t in m.indices.chunks_exact(3) {
                    let p = t.iter().map(|i| DVec3::from(m.positions[*i as usize].map(f64::from))).sum::<DVec3>() / 3.0;
                    let v = p - foot;
                    let rod = (v.truncate().length() - r).max(0.0).hypot((v.z - 13.6).max(-v.z).max(0.0));
                    let off = p.distance(p.clamp(DVec3::ZERO, size)).min(rod);
                    assert!((off - d).abs() < 0.03, "{far} {inset} {d}: {off} at {p:.3}");
                }
                made += 1;
            }
        }
    }
    assert!(made > 3 && refused > 0, "{made} {refused}");
}

/// To know on which side of a wall the material is, the whole body was meshed for every point asked about, and a draft
/// on a small body with rounds took up to two minutes. It is asked without a mesh now. (Counted, not timed: other tests run
/// beside this one.)
#[test]
fn a_draft_on_a_rounded_body_meshes_it_for_no_point() {
    let mut k = OgeomSession::new();
    let mut b = k.primitive(&Primitive::Box { dx: 40.0, dy: 40.0, dz: 12.0 }, &Frame3::WORLD).unwrap().body;
    for n in 0..16 {
        let at = DVec3::new((n % 4) as f64 * 10.0 + 5.0, (n / 4) as f64 * 10.0 + 5.0, 12.0);
        let c = k.primitive(&Primitive::Sphere { r: 3.5 }, &Frame3 { origin: at, ..Frame3::WORLD }).unwrap().body;
        b = k.boolean(b, c, BoolOp::Union).unwrap().body;
    }
    let sides: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.z.abs() < 0.1)).collect();
    let meshed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = meshed.clone();
    let watch = ogeom::core::progress::Watch::with_sink(move |stage| drop(count.fetch_add(usize::from(stage.starts_with("draft: the whole solid meshed")), std::sync::atomic::Ordering::Relaxed)));
    let o = ogeom::core::progress::watched(&watch, || k.draft(b, &sides, &Frame3::WORLD, DVec3::Z, 0.05)).unwrap().body;
    // a frustum, and sixteen half balls on it
    let (a, z) = (1600.0, (40.0 - 24.0 * 0.05f64.tan()).powi(2));
    let right = 4.0 * (a + z + (a * z).sqrt()) + 16.0 * 2.0 / 3.0 * PI * 3.5f64.powi(3);
    let now = k.mass(o).unwrap().volume;
    assert!((now - right).abs() < 1e-6 * right, "{now} for {right}");
    assert_eq!(meshed.load(std::sync::atomic::Ordering::Relaxed), 0);
}

/// Points read by projection are off by a little, and no curve through them is nearer to the true one than that. A fit
/// that was to be nearer split a few spans hundreds of times over: Delete Face and Round took minutes. It stops, says that
/// it did not get there, and by how much it is off.
#[test]
fn a_fit_stops_where_the_noise_begins() {
    use ogeom::math::Point2;
    let tol = ogeom::core::Tolerances::millimetres();
    // off by up to 3e-8, another way at every place, and always the same there: just too much, here and there
    let noise = |t: f64| (t.to_bits().wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40) as f64 / (1u64 << 24) as f64 * 6e-8 - 3e-8;
    let true_at = |t: f64| Point2::new(5.0 * t.cos(), 3.0 * t.sin());
    let ts: Vec<f64> = (0..=16).map(|i| f64::from(i) / 8.0).collect();
    let fit = |off: f64, near: f64| {
        let mut read = 0;
        let made = ogeom::geom::fit::fit_curve_2d_sampled(|t| { read += 1; let p = true_at(t); Ok(Point2::new(p.x + off * noise(t), p.y + off * noise(t * 1.7))) }, &ts, false, 3, near, tol).unwrap();
        (read, made)
    };
    let (_, made) = fit(0.0, 6e-8);
    assert!(made.met && made.error <= 6e-8);
    let (read, made) = fit(1.0, 6e-8);
    assert!(!made.met && made.error > 6e-8 && made.error < 2e-7, "{}", made.error);
    // it was 202660
    assert!(read < 40000, "{read} places read");
}

/// A plate with a block that stands out over its edge, offset inward and rounded: where three edges meet, a corner stays
/// sharp and is farther off than the offset. That is no fault, and it was refused for it; nearer than the offset nothing is.
#[test]
fn a_corner_that_stays_sharp_is_no_fault() {
    let size = DVec3::new(30.0, 25.0, 6.0);
    for up in [0.0, 2.0] {
        for d in [0.2, 0.8] {
            let mut k = OgeomSession::new();
            let b = k.primitive(&Primitive::Box { dx: size.x, dy: size.y, dz: size.z }, &Frame3::WORLD).unwrap().body;
            let (lo, hi) = (DVec3::new(-3.0, 8.0, up), DVec3::new(5.0, 15.0, up + 9.0));
            let c = k.primitive(&Primitive::Box { dx: 8.0, dy: 7.0, dz: 9.0 }, &Frame3 { origin: lo, ..Frame3::WORLD }).unwrap().body;
            let b = k.boolean(b, c, BoolOp::Union).unwrap().body;
            let was = k.mass(b).unwrap();
            let o = k.offset_body(b, -d, true).unwrap_or_else(|e| panic!("{up} {d}: {e}")).body;
            assert!(k.check(o).unwrap().is_empty(), "{up} {d}");
            // what goes is the skin times the offset, but for the edges
            let now = k.mass(o).unwrap().volume;
            assert!((was.volume - now - was.area * d).abs() < 450.0 * d * d, "{up} {d}: {now}");
            let m = k.tessellate(o, Quality { chord: 0.01, angle: 0.15 }).unwrap();
            for t in m.indices.chunks_exact(3) {
                let p = t.iter().map(|i| DVec3::from(m.positions[*i as usize].map(f64::from))).sum::<DVec3>() / 3.0;
                // a ball of that size round it lies in the body
                for n in 0..200 {
                    let (z, a) = (1.0 - (f64::from(n) + 0.5) / 100.0, f64::from(n) * 2.399963);
                    let q = p + DVec3::new((1.0 - z * z).sqrt() * a.cos(), (1.0 - z * z).sqrt() * a.sin(), z) * (d - 0.02);
                    assert!(in_box(q, DVec3::ZERO, size) || in_box(q, lo, hi), "{up} {d}: {p} is nearer than the offset");
                }
            }
        }
    }
}

fn in_box(q: DVec3, lo: DVec3, hi: DVec3) -> bool {
    q.cmpge(lo).all() && q.cmple(hi).all()
}

/// Shells on bodies with rounded edges, with a small bump and without: one edge, two, the four upright ones, and those
/// with the ones round the top. The hollow is the body a wall smaller, its rounds as much smaller or sharp, and knows
/// nothing of the bump. All that is made has that volume; most of it is made.
#[test]
fn shells_of_rounded_bodies_have_their_walls() {
    let size = DVec3::new(30.0, 24.0, 12.0);
    // so many upright edges rounded, and those round the top too
    let holds = |s: DVec3, n: usize, top: bool, r: f64| {
        let area = |x: f64| (s.x - 2.0 * x) * (s.y - 2.0 * x) - n as f64 * (1.0 - PI / 4.0) * (r - x).powi(2);
        if !top {
            return area(0.0) * s.z;
        }
        // the rounded part at the top, in slices as thick as a turn of the round lets them be
        let steps = 4000;
        let slice = |i: usize| { let a = (i as f64 + 0.5) / steps as f64 * PI / 2.0; area(r - r * a.cos()) * r * a.cos() * PI / 2.0 / steps as f64 };
        area(0.0) * (s.z - r) + (0..steps).map(slice).sum::<f64>()
    };
    let (mut made, mut not) = (0, vec![]);
    for (n, top) in [(1, false), (2, false), (4, false), (4, true)] {
        for r in [0.5, 1.0, 1.9, 3.0] {
            for t in [0.4, 0.8, 1.0, 1.2, 1.9, 2.5] {
                for open in [false, true] {
                    for ball in [0.0, 1.0, 1.5, 2.2] {
                        let mut k = OgeomSession::new();
                        let b = k.primitive(&Primitive::Box { dx: size.x, dy: size.y, dz: size.z }, &Frame3::WORLD).unwrap().body;
                        let corner = [[0.0, 0.0], [30.0, 0.0], [30.0, 24.0], [0.0, 24.0]];
                        let edges: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| {
                            let i = k.edge_info(*e).unwrap();
                            if (i.mid.z - size.z / 2.0).abs() < 1e-6 { corner[..n].iter().any(|c| (i.mid.x - c[0]).hypot(i.mid.y - c[1]) < 1e-6) } else { top && i.mid.z > 11.0 }
                        }).collect();
                        assert_eq!(edges.len(), n + if top { 4 } else { 0 });
                        let mut b = k.fillet(b, &edges, r).unwrap().body;
                        assert!((k.mass(b).unwrap().volume - holds(size, n, top, r)).abs() < 1e-3);
                        if ball > 0.0 {
                            let c = k.primitive(&Primitive::Sphere { r: ball }, &Frame3 { origin: DVec3::new(15.0, 12.0, 12.0), ..Frame3::WORLD }).unwrap().body;
                            b = k.boolean(b, c, BoolOp::Union).unwrap().body;
                        }
                        let down: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| open && k.face_info(*f).unwrap().normal.z < -0.9).collect();
                        let told = format!("{n} {top} round {r} wall {t} open {open} ball {ball}");
                        let was = k.mass(b).unwrap().volume;
                        match k.shell(b, &down, t) {
                            Err(e) => not.push(format!("{told}: {e}")),
                            Ok(o) => {
                                let hollow = holds(size - DVec3::new(2.0, 2.0, if open { 1.0 } else { 2.0 }) * t, n, top, (r - t).max(0.0));
                                // a ball larger than two walls has a hollow of its own: the part of the smaller ball above the wall
                                let (small, up) = (ball - t, t);
                                let own = if small > up { PI * (small + up).powi(2) * (2.0 * small - up) / 3.0 } else { 0.0 };
                                let now = k.mass(o.body).unwrap().volume;
                                assert!((was - now - hollow - own).abs() < 2e-3, "{told}: {now} for {}", was - hollow - own);
                                assert!(k.check(o.body).unwrap().is_empty(), "{told}");
                                let filled = ball > t && small <= up;
                                assert_eq!(o.warnings.len(), usize::from(filled), "{told}: {:?}", o.warnings);
                                assert!(!filled || o.warnings[0].contains(&format!("the ball of {ball} mm radius at (")), "{:?}", o.warnings);
                                made += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    println!("{made} made, {} not: {:#?}", not.len(), not);
    assert!(made > 600, "{made} made, not: {not:#?}");
}

/// A cone that stands a little in a plate and out over its edge leaves a curved edge as short as it stands in. A wall
/// thicker than that turns the edge round, and the shell is right all the same: it was refused for it. The hollow is
/// nowhere nearer to the outside than the wall is thick, and the deeper the cone stands in, the less wall there is.
#[test]
fn a_turned_edge_alone_is_no_fault() {
    let size = DVec3::new(30.0, 17.9, 8.2);
    for t in [0.4, 0.9] {
        for y in [2.4, 3.5] {
            let mut before = f64::MAX;
            for deep in [0.1, 0.2, 0.5, 2.0] {
                let mut k = OgeomSession::new();
                let foot = DVec3::new(15.0, y, size.z - deep);
                let b = k.primitive(&Primitive::Box { dx: size.x, dy: size.y, dz: size.z }, &Frame3::WORLD).unwrap().body;
                let c = k.primitive(&Primitive::Cone { r1: 4.0, r2: 2.4, h: 11.4 }, &Frame3 { origin: foot, ..Frame3::WORLD }).unwrap().body;
                let b = k.boolean(b, c, BoolOp::Union).unwrap().body;
                let o = k.shell(b, &[], t).unwrap_or_else(|e| panic!("{t} {y} {deep}: {e}")).body;
                assert!(k.check(o).unwrap().is_empty(), "{t} {y} {deep}");
                let now = k.mass(o).unwrap().volume;
                assert!(now < before && now > before.min(1e9) * 0.97 - 1.0 || before == f64::MAX, "{t} {y} {deep}: {now} after {before}");
                before = now;
                let inside = |q: DVec3| {
                    let v = q - foot;
                    in_box(q, DVec3::ZERO, size) || (v.z >= 0.0 && v.z <= 11.4 && v.truncate().length() <= 4.0 - 1.6 * v.z / 11.4)
                };
                let m = k.tessellate(o, Quality { chord: 0.005, angle: 0.1 }).unwrap();
                let mut inner = 0;
                for tri in m.indices.chunks_exact(3) {
                    let p = tri.iter().map(|i| DVec3::from(m.positions[*i as usize].map(f64::from))).sum::<DVec3>() / 3.0;
                    let ball = |r: f64| (0..200).map(move |n| {
                        let (z, a) = (1.0 - (f64::from(n) + 0.5) / 100.0, f64::from(n) * 2.399963);
                        p + DVec3::new((1.0 - z * z).sqrt() * a.cos(), (1.0 - z * z).sqrt() * a.sin(), z) * r
                    });
                    // (the skin outside, which was there before)
                    if ball(0.05).any(|q| !inside(q)) {
                        continue;
                    }
                    inner += 1;
                    assert!(ball(t - 0.02).all(inside), "{t} {y} {deep}: {p} is nearer than the wall is thick");
                }
                assert!(inner > 20, "{inner}");
            }
        }
    }
}

/// A cut that takes nothing away, or a join that adds nothing, leaves the body as it was: the outline of a tool that only
/// touched stayed on its face, in a face of its own, and Draft refused the sides. Plates that go on into each other in one
/// plane keep a face each.
#[test]
fn a_tool_that_only_touches_leaves_no_mark() {
    let block = Primitive::Box { dx: 8.0, dy: 7.0, dz: 5.0 };
    let rod = Primitive::Cylinder { r: 4.0, h: 6.0 };
    let cone = Primitive::Cone { r1: 4.0, r2: 1.0, h: 6.0 };
    for (tool, x, y, z, op) in [
        (&rod, 14.0, 12.0, 12.0, BoolOp::Subtract),
        (&cone, 14.0, 12.0, 12.0, BoolOp::Subtract),
        (&block, 10.0, 9.0, 12.0, BoolOp::Subtract),
        (&block, -3.0, 9.0, 12.0, BoolOp::Subtract),
        (&block, -3.0, -2.0, 12.0, BoolOp::Subtract),
        (&block, -8.0, 9.0, 3.0, BoolOp::Subtract),
        (&block, -8.0, 9.0, 7.0, BoolOp::Subtract),
        (&block, 9.0, 9.0, -5.0, BoolOp::Subtract),
        (&block, 9.0, 9.0, 7.0, BoolOp::Union),
    ] {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Box { dx: 30.0, dy: 25.0, dz: 12.0 }, &Frame3::WORLD).unwrap().body;
        let mine = k.faces(b).unwrap();
        let c = k.primitive(tool, &Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD }).unwrap().body;
        let o = k.boolean(b, c, op).unwrap();
        // (left to itself it leaves one: old steps go by that)
        assert!(k.faces(o.body).unwrap().len() > 6 || k.edges(o.body).unwrap().len() > 12);
        let o = k.without_marks(o).unwrap();
        let told = format!("{tool:?} at {x} {y} {z}");
        assert_eq!((k.faces(o.body).unwrap().len(), k.edges(o.body).unwrap().len()), (6, 12), "{told}");
        assert!((k.mass(o.body).unwrap().volume - 9000.0).abs() < 1e-9 && k.check(o.body).unwrap().is_empty(), "{told}");
        // each comes from one face of the plate, and from nothing else
        let from: Vec<FaceH> = o.lineage.faces.iter().filter_map(|(_, p)| match p[..] { [Parent::Face(f)] => Some(f), _ => None }).collect();
        assert!(from.len() == 6 && mine.iter().all(|f| from.contains(f)), "{told}: {:?}", o.lineage.faces);
        let sides: Vec<FaceH> = k.faces(o.body).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().normal.z.abs() < 0.1).collect();
        assert!(k.draft(o.body, &sides, &Frame3::WORLD, DVec3::Z, 0.03).is_ok(), "{told}");
    }
    let mut k = OgeomSession::new();
    let b = k.primitive(&Primitive::Box { dx: 30.0, dy: 25.0, dz: 12.0 }, &Frame3::WORLD).unwrap().body;
    let c = k.primitive(&Primitive::Box { dx: 20.0, dy: 25.0, dz: 12.0 }, &Frame3 { origin: DVec3::new(20.0, 0.0, 0.0), ..Frame3::WORLD }).unwrap().body;
    let o = k.boolean(b, c, BoolOp::Union).unwrap();
    let o = k.without_marks(o).unwrap().body;
    assert_eq!(k.faces(o).unwrap().len(), 14);
}
