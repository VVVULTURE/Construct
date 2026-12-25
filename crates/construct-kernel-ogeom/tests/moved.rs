//! A body that is moved is the same body somewhere else.
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DMat4, DVec3};
use std::time::Instant;

fn at(origin: DVec3, z: DVec3) -> Frame3 {
    let x = if z.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
    let x = (x - z * x.dot(z)).normalize();
    Frame3 { origin, x, y: z.cross(x) }
}

fn loosest(s: &OgeomSession, body: BodyH) -> f64 {
    s.edges(body).unwrap().into_iter().map(|e| s.edge_tolerance(e)).fold(0.0, f64::max)
}

/// A box of 30 mm with another solid joined to it or cut from it, at twelve places and ways round.
fn bodies(mut of: impl FnMut(&str, &mut OgeomSession, BodyH)) {
    let others = [
        ("torus", Primitive::Torus { major: 20.0, minor: 5.0 }),
        ("small torus", Primitive::Torus { major: 8.0, minor: 3.0 }),
        ("sphere", Primitive::Sphere { r: 9.0 }),
        ("cylinder", Primitive::Cylinder { r: 6.0, h: 25.0 }),
        ("cone", Primitive::Cone { r1: 9.0, r2: 2.0, h: 25.0 }),
    ];
    for (name, other) in &others {
        for op in [BoolOp::Union, BoolOp::Subtract] {
            for i in 0..12 {
                let part = |a: f64| (i as f64 * a).fract();
                let mut s = OgeomSession::new();
                let a = s.primitive(&Primitive::Box { dx: 30.0, dy: 30.0, dz: 30.0 }, &at(DVec3::ZERO, DVec3::Z)).unwrap().body;
                let z = [DVec3::Z, DVec3::NEG_Y, DVec3::X, DVec3::new(0.3, 0.5, 0.8).normalize()][i % 4];
                let b = s.primitive(other, &at(DVec3::new(4.0 + 22.0 * part(0.618), 4.0 + 22.0 * part(0.414), 30.0 * part(0.732)), z)).unwrap().body;
                let one = s.boolean(a, b, op).unwrap().body;
                of(&format!("{name} {op:?} {i}"), &mut s, one);
            }
        }
    }
}

/// How much is left after a slab standing with the body is cut out of it.
fn cut(s: &mut OgeomSession, body: BodyH, m: &DMat4) -> Result<f64, String> {
    let slab = s.primitive(&Primitive::Box { dx: 13.0, dy: 80.0, dz: 17.0 }, &at(DVec3::new(8.0, -20.0, 9.0), DVec3::Z)).unwrap().body;
    let slab = s.transform(slab, m).unwrap().body;
    let left = s.boolean(body, slab, BoolOp::Subtract).map_err(|e| e.to_string())?.body;
    Ok(s.mass(left).unwrap().volume)
}

#[test]
fn a_moved_body_is_as_good_as_it_was() {
    let far = DMat4::from_translation(DVec3::new(100.0, 0.0, 0.0));
    let turned = DMat4::from_translation(DVec3::new(-40.0, 25.0, 7.0)) * DMat4::from_axis_angle(DVec3::new(1.0, 2.0, 0.5).normalize(), 0.7);
    bodies(|name, s, one| {
        let (was, volume) = (loosest(s, one), s.mass(one).unwrap().volume);
        let left = cut(s, one, &DMat4::IDENTITY).unwrap();
        for (how, m) in [("put where it is", DMat4::IDENTITY), ("moved", far), ("turned", turned)] {
            let two = s.transform(one, &m).unwrap().body;
            let now = loosest(s, two);
            assert!(now <= was * 1.001, "{name} {how}: an edge is off by {now:e}, before by {was:e}");
            assert!((s.mass(two).unwrap().volume - volume).abs() < 1e-3, "{name} {how}");
            let t = Instant::now();
            assert_eq!(s.check(two).unwrap(), Vec::<String>::new(), "{name} {how}");
            assert!(t.elapsed().as_secs() < 5, "{name} {how}: {:?} to check it", t.elapsed());
            let l = cut(s, two, &m);
            assert!(l.as_ref().is_ok_and(|l| (l - left).abs() < 1e-3 * left), "{name} {how}: cut it is {l:?}, and {left} before");
        }
    });
}

/// These need other curves on their surfaces, which are worked out anew.
#[test]
fn a_mirrored_or_scaled_body_is_as_good_as_it_was() {
    let mirror = DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0));
    let twice = DMat4::from_scale(DVec3::splat(2.0));
    let stretch = DMat4::from_scale(DVec3::new(1.0, 1.3, 0.8));
    bodies(|name, s, one| {
        let (was, volume) = (loosest(s, one), s.mass(one).unwrap().volume);
        let left = cut(s, one, &DMat4::IDENTITY).unwrap();
        for (how, m, times) in [("mirrored", mirror, 1.0), ("scaled", twice, 8.0), ("stretched", stretch, 1.04)] {
            let two = s.transform(one, &m).unwrap().body;
            let now = loosest(s, two);
            assert!(now < 1e-3, "{name} {how}: an edge is off by {now:e}, before by {was:e}");
            let v = s.mass(two).unwrap().volume / times;
            assert!((v - volume).abs() < 1e-5 * volume, "{name} {how}: a volume of {v}, and {volume} before");
            // (stretched, every surface is a spline, and those the kernel cannot always cut)
            if how != "stretched" {
                let l = cut(s, two, &m).map(|l| l / times);
                assert!(l.as_ref().is_ok_and(|l| (l - left).abs() < 1e-3 * left), "{name} {how}: cut it is {l:?}, and {left} before");
            }
        }
    });
}

/// The outer equator of a torus is an edge its face runs along twice, there and back.
#[test]
fn a_rounded_body_with_a_torus_is_as_good_as_it_was() {
    let turned = DMat4::from_translation(DVec3::new(31.0, -17.0, 5.0)) * DMat4::from_rotation_z(0.4);
    let mirror = DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0));
    let mut tried = 0;
    for (side, centre) in [(20.0, DVec3::new(17.0, 0.0, 17.0)), (30.0, DVec3::new(28.2, 0.0, 0.5))] {
        for k in 0.. {
            let mut s = OgeomSession::new();
            let a = s.primitive(&Primitive::Box { dx: side, dy: side, dz: side }, &at(DVec3::ZERO, DVec3::Z)).unwrap().body;
            let b = s.primitive(&Primitive::Torus { major: 20.0, minor: 5.0 }, &Frame3 { origin: centre, x: DVec3::X, y: DVec3::Z }).unwrap().body;
            let one = s.boolean(a, b, BoolOp::Union).unwrap().body;
            let Some(edge) = s.edges(one).unwrap().get(k).copied() else { break };
            let Ok(round) = s.fillet(one, &[edge], 1.0) else { continue };
            let one = round.body;
            if !s.check(one).unwrap().is_empty() {
                continue;
            }
            tried += 1;
            let volume = s.mass(one).unwrap().volume;
            let left = cut(&mut s, one, &DMat4::IDENTITY).unwrap_or_else(|e| panic!("{side} edge {k} cannot be cut: {e}"));
            for (how, m) in [("turned", turned), ("mirrored", mirror)] {
                let two = s.transform(one, &m).unwrap().body;
                assert_eq!(s.check(two).unwrap(), Vec::<String>::new(), "{side} edge {k} {how}");
                assert!((s.mass(two).unwrap().volume - volume).abs() < 1e-3, "{side} edge {k} {how}");
                let l = cut(&mut s, two, &m);
                assert!(l.as_ref().is_ok_and(|l| (l - left).abs() < 1e-3), "{side} edge {k} {how}: cut it is {l:?}, and {left} before");
            }
        }
    }
    assert!(tried > 25, "only {tried} could be rounded");
}

/// The box drawn round a cavity may be larger than the cavity, and reach out of the body. It was
/// then taken for a body of its own beside the full one, and added to the volume.
#[test]
fn a_hollow_stays_a_hollow_where_its_box_is_drawn_too_large() {
    let mut k = OgeomSession::new();
    let mut make = |p: Primitive, at: Frame3| k.primitive(&p, &at).unwrap().body;
    let block = make(Primitive::Box { dx: 30.0, dy: 30.0, dz: 30.0 }, Frame3::WORLD);
    let cone = make(Primitive::Cone { r1: 10.0, r2: 4.0, h: 20.0 }, Frame3 { origin: DVec3::new(9.9, 0.0, 27.1), x: DVec3::X, y: DVec3::Z });
    let round = make(Primitive::Cylinder { r: 10.0, h: 20.0 }, Frame3::WORLD);
    let both = k.boolean(block, cone, BoolOp::Union).unwrap().body;
    let part = k.boolean(both, round, BoolOp::Intersect).unwrap().body;
    // what lies within the round, the block and the cone, each `in_` smaller, by columns
    let volume = |in_: f64| {
        let (r, step) = (10.0 - in_, 0.01);
        let n = (r / step) as i64 + 1;
        let mut sum = 0.0;
        for (i, j) in (-n..n).flat_map(|i| (-n..n).map(move |j| (i, j))) {
            let (x, y) = ((i as f64 + 0.5) * step, (j as f64 + 0.5) * step);
            if x * x + y * y > r * r {
                continue;
            }
            let (lo, hi) = (in_, 20.0 - in_);
            let wide = 10.0 + 0.3 * y - in_ * 1.09_f64.sqrt();
            let deep = wide * wide - (x - 9.9) * (x - 9.9);
            if x > in_ && y > in_ {
                sum += hi - lo;
            } else if y <= in_ && deep > 0.0 {
                sum += (hi - (27.1 - deep.sqrt()).max(lo)).max(0.0);
            }
        }
        sum * step * step
    };
    let is = k.mass(part).unwrap().volume;
    assert!((is - volume(0.0)).abs() < 0.5, "{is} {}", volume(0.0));
    let want = volume(0.0) - volume(1.0);
    let hollow = k.shell(part, &[], 1.0).unwrap().body;
    let there = glam::DMat4::from_translation(DVec3::new(31.0, -17.0, 5.0)) * glam::DMat4::from_rotation_z(0.4);
    let copy = k.transform(hollow, &there).unwrap().body;
    for b in [hollow, copy] {
        let m = k.tessellate(b, Quality { chord: 0.005, angle: 0.05 }).unwrap();
        let p = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
        let mesh: f64 = m.indices.chunks_exact(3).map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
        let is = k.mass(b).unwrap().volume;
        assert!((is - want).abs() < 1.0 && (mesh - want).abs() < 2.0, "{is}, by its mesh {mesh}, not {want}");
        assert!(k.check(b).unwrap().is_empty(), "{:?}", k.check(b).unwrap());
    }
}

/// The tip of a cone is an edge without a length, and in the chart of a cone that was moved outwards
/// it runs the other way. The mirrored copy was drawn as something else.
#[test]
fn a_mirrored_shell_keeps_its_tips() {
    let mut k = OgeomSession::new();
    let mirror = DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0));
    for what in [Primitive::Cone { r1: 7.0, r2: 0.0, h: 18.0 }, Primitive::Cone { r1: 5.0, r2: 0.0, h: 6.0 }, Primitive::Sphere { r: 6.0 }] {
        for wall in [-1.0, -0.3] {
            let b = k.primitive(&what, &Frame3::WORLD).unwrap().body;
            let b = k.shell(b, &[], wall).unwrap().body;
            let is = k.mass(b).unwrap();
            for turned in 0..4 {
                let c = k.transform(b, &(DMat4::from_rotation_y(f64::from(turned) * 0.7) * mirror)).unwrap().body;
                let m = k.tessellate(c, Quality { chord: 0.01, angle: 0.1 }).unwrap();
                let p = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
                let mesh: f64 = m.indices.chunks_exact(3).map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
                assert!((mesh - is.volume).abs() < 0.005 * is.area, "{what:?} with {wall}: {mesh} by the mesh, not {}", is.volume);
                assert!((k.mass(c).unwrap().volume - is.volume).abs() < 1e-6 * is.volume && k.check(c).unwrap().is_empty());
            }
        }
    }
}

/// Mirrored in the origin planes and in one that lies askew, a body is the same to the last digit but
/// one: a rim made of two arcs has its seam elsewhere than a ring's chart closes, and came out as
/// another ring; a ball cut by planes was a thousandth too small.
#[test]
fn a_mirrored_body_is_the_body_mirrored() {
    let mut k = OgeomSession::new();
    let at = |x: f64, y: f64, z: f64| Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD };
    let plate = k.primitive(&Primitive::Box { dx: 40.0, dy: 30.0, dz: 12.0 }, &at(0.0, 0.0, 0.0)).unwrap().body;
    let mut bodies = vec![];
    for (what, there, op) in [
        (Primitive::Cylinder { r: 2.7, h: 8.0 }, at(13.4, 9.8, 12.0), BoolOp::Union),
        (Primitive::Cylinder { r: 4.0, h: 30.0 }, at(20.0, 15.0, -5.0), BoolOp::Subtract),
        (Primitive::Cone { r1: 6.0, r2: 3.0, h: 7.0 }, at(20.0, 15.0, 12.0), BoolOp::Union),
        (Primitive::Sphere { r: 6.0 }, at(20.0, 15.0, 13.0), BoolOp::Union),
        (Primitive::Torus { major: 7.0, minor: 2.0 }, at(20.0, 15.0, 12.0), BoolOp::Subtract),
        (Primitive::Sphere { r: 19.0 }, at(20.0, 15.0, 5.0), BoolOp::Intersect),
    ] {
        let tool = k.primitive(&what, &there).unwrap().body;
        let b = k.boolean(plate, tool, op).unwrap().body;
        bodies.push((format!("{what:?} {op:?}"), b));
        let rims: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| i.circle.is_some_and(|c| c.1.z.abs() > 0.9))).collect();
        for size in [0.5, 1.0] {
            if let Ok(o) = k.fillet(b, &rims, size) {
                bodies.push((format!("{what:?} {op:?}, rims rounded by {size}"), o.body));
            }
            if let Ok(o) = k.chamfer(b, &rims, size) {
                bodies.push((format!("{what:?} {op:?}, rims bevelled by {size}"), o.body));
            }
        }
    }
    // corners that are not square, rounded to a tip: patches of no kind that has an axis
    let four = [(0.0, 0.0), (40.0, 0.0), (32.0, 30.0), (8.0, 30.0)].map(|(x, y)| glam::DVec2::new(x, y));
    let outer = (0..4).map(|i| PSeg::Line { a: four[i], b: four[(i + 1) % 4], tag: i as u32 + 1 }).collect();
    let trapezium = k.extrude(&Frame3::WORLD, &[PRegion { outer, holes: vec![] }], 0.0, 12.0).unwrap().body;
    let upright = |k: &OgeomSession, e: EdgeH| k.edge_info(e).is_ok_and(|i| (i.start.z - i.end.z).abs() > 1.0);
    let up: Vec<EdgeH> = k.edges(trapezium).unwrap().into_iter().filter(|e| upright(&k, *e)).collect();
    let b = k.fillet(trapezium, &up, 2.1).unwrap().body;
    let rims: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| !upright(&k, *e)).collect();
    bodies.push(("a trapezium, uprights and rims rounded by 2.1".into(), k.fillet(b, &rims, 2.1).unwrap().body));
    println!("{} bodies", bodies.len());
    assert!(bodies.len() > 16);
    let askew = DMat4::from_axis_angle(DVec3::new(1.0, 2.0, 3.0).normalize(), 0.7);
    let mut wrong = vec![];
    for (name, b) in bodies {
        let is = k.mass(b).unwrap();
        for (n, turn) in [("x", DVec3::new(-1.0, 1.0, 1.0)), ("y", DVec3::new(1.0, -1.0, 1.0)), ("z", DVec3::new(1.0, 1.0, -1.0)), ("askew", DVec3::new(-1.0, 1.0, 1.0))] {
            let m = DMat4::from_scale(turn) * if n == "askew" { askew } else { DMat4::IDENTITY };
            let c = k.transform(b, &m).unwrap().body;
            let back = k.transform(c, &m.inverse()).unwrap().body;
            for (n, c) in [(n.to_string(), c), (format!("{n} and back"), back)] {
                let now = k.mass(c).unwrap();
                if (now.volume - is.volume).abs() > 1e-9 * is.volume || (now.area - is.area).abs() > 1e-9 * is.area || !k.check(c).unwrap().is_empty() {
                    wrong.push(format!("{name}, {n}: {} for {}, check {:?}", now.volume, is.volume, k.check(c).unwrap().first()));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong\n{}", wrong.len(), wrong.join("\n"));
}

/// A body in two pieces stays in two pieces whatever is done to it, and can be moved and mirrored
/// after that: one of them was turned inside out, and its volume taken off instead of added.
#[test]
fn a_body_in_two_pieces_can_be_moved_after_every_step() {
    let mut k = OgeomSession::new();
    let at = |x: f64, y: f64, z: f64| Frame3 { origin: DVec3::new(x, y, z), ..Frame3::WORLD };
    let bx = |k: &mut OgeomSession, d: [f64; 3], f: Frame3| k.primitive(&Primitive::Box { dx: d[0], dy: d[1], dz: d[2] }, &f).unwrap().body;
    let block = bx(&mut k, [20.0, 14.0, 8.0], Frame3::WORLD);
    let slot = bx(&mut k, [4.0, 30.0, 30.0], at(8.0, -5.0, -5.0));
    // with a cavity in the one piece as well, which stays a cavity
    let hollow = k.primitive(&Primitive::Sphere { r: 2.0 }, &at(16.0, 7.0, 4.0)).unwrap().body;
    let two = k.boolean(block, slot, BoolOp::Subtract).unwrap().body;
    let with = k.boolean(two, hollow, BoolOp::Subtract).unwrap().body;
    let ball = 32.0 * std::f64::consts::PI / 3.0;
    let lean = 0.1f64;
    for (b, off) in [(two, 0.0), (with, ball)] {
        let end = k.faces(b).unwrap().into_iter().find(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.x < -0.9 && i.point.x < 1.0)).unwrap();
        let made = [
            ("Draft", k.draft(b, &[end], &Frame3::WORLD, DVec3::Z, lean).unwrap().body, 1792.0 - 14.0 * 32.0 * lean.tan() - off),
            ("Press Pull", k.offset_faces(b, &[end], 1.0).unwrap().body, 1904.0 - off),
            ("Move Faces", k.move_faces(b, &[end], &DMat4::from_translation(DVec3::X)).unwrap().body, 1680.0 - off),
            ("Offset Body", k.offset_body(b, 0.5, false).unwrap().body, 2430.0 - off * 1.5f64.powi(3) / 8.0),
        ];
        for (what, b, right) in made {
            assert_eq!(k.solids(b).unwrap().len(), 2, "{what}");
            for m in [DMat4::IDENTITY, DMat4::from_translation(DVec3::Y), DMat4::from_axis_angle(DVec3::new(1.0, 2.0, 3.0).normalize(), 0.7), DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0))] {
                let c = k.transform(b, &m).unwrap().body;
                let v = k.mass(c).unwrap().volume;
                assert!((v - right).abs() < 1e-6 && k.check(c).unwrap().is_empty(), "{what}: {v} for {right}");
            }
        }
    }
}

/// A ball-shaped dent open at two sides of a block, turned and mirrored every way: always as sound as before.
/// The check took the opening for one outside its face where the outline is stored turns away from it.
#[test]
fn a_dent_open_at_two_sides_stays_sound_wherever_it_goes() {
    for (turn, r) in [(0.0, 5.9), (0.4, 5.9), (0.8, 5.9), (2.0, 5.9), (3.5, 5.9), (0.4, 5.6)] {
        let mut k = OgeomSession::new();
        let c = DVec3::new(2.4, 17.0, 5.4);
        let block = k.primitive(&Primitive::Box { dx: 28.9, dy: 26.2, dz: 12.5 }, &Frame3::WORLD).unwrap().body;
        let ball = k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: c, ..Frame3::WORLD }).unwrap().body;
        let ball = k.transform(ball, &(DMat4::from_translation(c) * DMat4::from_rotation_z(turn) * DMat4::from_translation(-c))).unwrap().body;
        let b = k.boolean(block, ball, BoolOp::Subtract).unwrap().body;
        assert!(k.check(b).unwrap().is_empty(), "{turn}");
        let wall = k.faces(b).unwrap().into_iter().find(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.y < -0.9)).unwrap();
        let leaned = k.draft(b, &[wall], &Frame3::WORLD, DVec3::Z, 0.1).unwrap().body;
        for body in [b, leaned] {
            for n in [DVec3::X, DVec3::Y, DVec3::Z, DVec3::new(0.5, 0.8, -0.3).normalize()] {
                let flip = DMat4::from_mat3(glam::DMat3::from_cols(DVec3::X - 2.0 * n.x * n, DVec3::Y - 2.0 * n.y * n, DVec3::Z - 2.0 * n.z * n));
                let once = k.transform(body, &flip).unwrap().body;
                let twice = k.transform(once, &(DMat4::from_rotation_x(0.7) * flip)).unwrap().body;
                for m in [once, twice] {
                    assert!(k.check(m).unwrap().is_empty(), "{turn} {r} {n}: {:?}", k.check(m).unwrap());
                }
            }
        }
    }
}
