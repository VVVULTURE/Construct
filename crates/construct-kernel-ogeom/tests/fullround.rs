//! Full rounds: a face gives way to a ball's round between both sides of it, against volumes
//! worked out by hand.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DVec2, DVec3};
use std::f64::consts::PI;
#[test]
fn a_ball_takes_the_place_of_a_face() {
    let mut k = OgeomSession::new();
    let v = |x: f64, y: f64| DVec2::new(x, y);
    let poly = |p: &[DVec2]| PRegion { outer: (0..p.len()).map(|i| PSeg::Line { a: p[i], b: p[(i + 1) % p.len()], tag: i as u32 + 1 }).collect(), holes: vec![] };
    let round = |k: &mut OgeomSession, name: &str, b: BodyH, middle: &dyn Fn(&FaceInfo) -> bool, other: bool, want: f64| {
        let f: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| middle(&k.face_info(*f).unwrap())).collect();
        assert!(!f.is_empty(), "{name}");
        let o = k.full_rounds(b, &f, other).unwrap_or_else(|e| panic!("{name}: {e}"));
        let v = k.mass(o.body).unwrap().volume;
        assert!((v - want).abs() < 1e-6 * want, "{name}: {v} for {want}");
        assert!(k.check(o.body).unwrap().is_empty(), "{name}");
        // one round, or two halves of a rim's, and nothing else that is new, and every face knows where it is from
        let new: Vec<_> = o.lineage.faces.iter().filter(|(_, p)| p.iter().all(|p| matches!(p, Parent::Edge(_)))).collect();
        assert!(o.lineage.faces.iter().all(|(_, p)| !p.is_empty()) && (new.len() == f.len() || name == "tube" && new.len() == 2), "{name}: {:?}", o.lineage);
        o.body
    };
    let up = |z: f64| move |f: &FaceInfo| f.kind == SurfaceKind::Plane && (f.centroid.z - z).abs() < 1e-6;
    let b = k.primitive(&Primitive::Box { dx: 40.0, dy: 10.0, dz: 20.0 }, &Frame3::WORLD).unwrap().body;
    round(&mut k, "rib", b, &up(20.0), false, 8000.0 - 40.0 * (50.0 - 12.5 * PI));
    // over the other two sides, where the ball is larger than the rib is high
    let f: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| up(20.0)(&k.face_info(*f).unwrap())).collect();
    let two = k.full_rounds(b, &f, true).unwrap().body;
    assert!((k.mass(two).unwrap().volume - (8000.0 - 10.0 * (800.0 - 200.0 * PI))).abs() < 1e-3);
    // a wedge-shaped rib: 10 at the foot, 6 at the top, 20 high
    let y = Frame3 { origin: DVec3::ZERO, x: DVec3::Y, y: DVec3::Z };
    let w = k.extrude(&y, &[poly(&[v(-5.0, 0.0), v(5.0, 0.0), v(3.0, 20.0), v(-3.0, 20.0)])], 0.0, 40.0).unwrap().body;
    // normals of the sides rise by atan(2/20); between them and the top a turn of 90° - that
    let turn = PI / 2.0 - (0.1f64).atan();
    let r = 6.0 / (2.0 * (turn / 2.0).tan());
    round(&mut k, "wedge", w, &up(20.0), false, 40.0 * (160.0 - 2.0 * r * r * ((turn / 2.0).tan() - turn / 2.0)));
    // a tube's rim
    let o = k.primitive(&Primitive::Cylinder { r: 10.0, h: 20.0 }, &Frame3::WORLD).unwrap().body;
    let i = k.primitive(&Primitive::Cylinder { r: 6.0, h: 20.0 }, &Frame3::WORLD).unwrap().body;
    let t = k.boolean(o, i, BoolOp::Subtract).unwrap().body;
    round(&mut k, "tube", t, &up(20.0), false, 20.0 * 64.0 * PI - 2.0 * PI * 8.0 * (8.0 - 2.0 * PI));
    // a groove's floor
    let g = k.primitive(&Primitive::Box { dx: 40.0, dy: 30.0, dz: 20.0 }, &Frame3::WORLD).unwrap().body;
    let c = k.primitive(&Primitive::Box { dx: 40.0, dy: 8.0, dz: 12.0 }, &Frame3 { origin: DVec3::new(0.0, 11.0, 8.0), x: DVec3::X, y: DVec3::Y }).unwrap().body;
    let g = k.boolean(g, c, BoolOp::Subtract).unwrap().body;
    round(&mut k, "groove", g, &up(8.0), false, 24000.0 - 40.0 * 96.0 + 40.0 * (32.0 - 8.0 * PI));
    // the end of a rounded bar: lines and arcs
    let slot = vec![PSeg::Line { a: v(-10.0, -5.0), b: v(10.0, -5.0), tag: 1 }, PSeg::Arc { c: v(10.0, 0.0), r: 5.0, a0: -PI / 2.0, a1: PI / 2.0, tag: 2 }, PSeg::Line { a: v(10.0, 5.0), b: v(-10.0, 5.0), tag: 3 }, PSeg::Arc { c: v(-10.0, 0.0), r: 5.0, a0: PI / 2.0, a1: 1.5 * PI, tag: 4 }];
    let s = k.extrude(&Frame3::WORLD, &[PRegion { outer: slot, holes: vec![] }], 0.0, 6.0).unwrap().body;
    // its wall all round is the middle: 6 high
    let c = 3.0 * (0.5 - PI / 4.0 * (1.0 - 4.0 / (3.0 * PI))) / (1.0 - PI / 4.0);
    round(&mut k, "slot's wall", s, &|f| f.normal.z.abs() < 0.5, false, 6.0 * (200.0 + 25.0 * PI) - 2.0 * 9.0 * (1.0 - PI / 4.0) * (40.0 + 2.0 * PI * (5.0 - c)));
    // where there is no such ball: a round lid has one side only, and sides that come closer have
    // no one ball
    let lid = k.primitive(&Primitive::Cylinder { r: 5.0, h: 5.0 }, &Frame3::WORLD).unwrap().body;
    let f: Vec<FaceH> = k.faces(lid).unwrap().into_iter().filter(|f| up(5.0)(&k.face_info(*f).unwrap())).collect();
    assert!(k.full_rounds(lid, &f, false).unwrap_err().to_string().contains("two opposite sides"));
    let narrow = k.extrude(&Frame3::WORLD, &[poly(&[v(0.0, 0.0), v(40.0, 0.0), v(40.0, 4.0), v(0.0, 10.0)])], 0.0, 20.0).unwrap().body;
    let f: Vec<FaceH> = k.faces(narrow).unwrap().into_iter().filter(|f| up(20.0)(&k.face_info(*f).unwrap())).collect();
    assert!(k.full_rounds(narrow, &f, false).unwrap_err().to_string().contains("no ball touches"));
    // its ends are square to the sides' middle and 40 apart: half a disc, 7 wide on average
    let ends = k.full_rounds(narrow, &f, true).unwrap().body;
    assert!((k.mass(ends).unwrap().volume - 7.0 * 200.0 * PI).abs() < 1e-3);
}
