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
