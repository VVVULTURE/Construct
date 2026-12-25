//! Faces moved where rounds lie beside them, against volumes worked out by hand.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::DVec3;
use std::f64::consts::PI;

fn at(x: f64, y: f64, z: f64) -> Frame3 {
    Frame3 { origin: DVec3::new(x, y, z), x: DVec3::X, y: DVec3::Y }
}

/// A plate of 40 by 30 by 10.
fn plate(k: &mut OgeomSession) -> BodyH {
    k.primitive(&Primitive::Box { dx: 40.0, dy: 30.0, dz: 10.0 }, &at(0.0, 0.0, 0.0)).unwrap().body
}

fn rod(k: &mut OgeomSession, r: f64, h: f64, on: Frame3) -> BodyH {
    k.primitive(&Primitive::Cylinder { r, h }, &on).unwrap().body
}

fn round(k: &mut OgeomSession, b: BodyH, r: f64, is: impl Fn(&EdgeInfo) -> bool) -> BodyH {
    let e: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| is(&k.edge_info(*e).unwrap())).collect();
    k.fillet(b, &e, r).unwrap().body
}

fn upright(e: &EdgeInfo) -> bool {
    (e.start.z - e.end.z).abs() > 5.0
}

/// Moves the faces that `is` takes and looks the result over: its volume, that of its mesh, how
/// many faces it has, that nothing is wrong with it and that each face says what it was.
fn moved(k: &mut OgeomSession, b: BodyH, by: f64, volume: f64, faces: usize, is: impl Fn(&FaceInfo) -> bool) -> OpOut {
    let own = k.faces(b).unwrap();
    let pick: Vec<FaceH> = own.iter().copied().filter(|f| is(&k.face_info(*f).unwrap())).collect();
    assert!(!pick.is_empty());
    let o = k.offset_faces(b, &pick, by).unwrap();
    let is = k.mass(o.body).unwrap().volume;
    assert!((is - volume).abs() < 1e-6 * volume, "{is} for {volume}");
    let m = k.tessellate(o.body, Quality { chord: 0.005, angle: 0.03 }).unwrap();
    let v = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    let meshed = m.indices.chunks(3).map(|t| v(t[0]).dot(v(t[1]).cross(v(t[2])))).sum::<f64>() / 6.0;
    assert!((meshed / volume - 1.0).abs() < 1e-3, "{meshed} for {volume}");
    assert_eq!(k.check(o.body).unwrap(), Vec::<String>::new());
    assert_eq!(k.faces(o.body).unwrap().len(), faces, "{:?}", o.lineage);
    for (f, p) in &o.lineage.faces {
        assert!(p.iter().any(|p| matches!(p, Parent::Face(x) if own.contains(x))), "{f}: {p:?} {:?}", k.face_info(*f));
    }
    o
}

fn flat(i: &FaceInfo, way: DVec3) -> bool {
    i.kind == SurfaceKind::Plane && i.normal.dot(way) > 0.99
}

/// A box with all edges and corners rounded.
fn soft(x: f64, y: f64, z: f64, r: f64) -> f64 {
    let (x, y, z) = (x - 2.0 * r, y - 2.0 * r, z - 2.0 * r);
    x * y * z + 2.0 * r * (x * y + y * z + z * x) + PI * r * r * (x + y + z) + 4.0 / 3.0 * PI * r.powi(3)
}

/// What a round of radius `r` at the foot (or the rim) of a rod of radius `at` adds (or takes):
/// the corner's square less a quarter circle, by the way its middle goes round.
fn ring(at: f64, r: f64, foot: bool) -> f64 {
    let a = r * r * (1.0 - PI / 4.0);
    let c = (r.powi(3) / 2.0 - PI / 4.0 * r * r * (r - 4.0 * r / (3.0 * PI))) / a;
    2.0 * PI * if foot { at + c } else { at - c } * a
}

#[test]
fn rounds_go_with_the_faces_beside_them() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let cut = |r: f64, l: f64| (1.0 - PI / 4.0) * r * r * l;
    let one = round(&mut k, b, 2.0, |e| e.mid.z > 9.0 && e.mid.y < 1.0);
    moved(&mut k, one, 3.0, 15600.0 - cut(2.0, 40.0), 7, |i| flat(i, DVec3::Z));
    moved(&mut k, one, -3.0, 8400.0 - cut(2.0, 40.0), 7, |i| flat(i, DVec3::Z));
    // the round itself, both ways, and no further than there is of it
    moved(&mut k, one, -1.0, 12000.0 - cut(3.0, 40.0), 7, |i| i.kind == SurfaceKind::Cylinder);
    moved(&mut k, one, 1.0, 12000.0 - cut(1.0, 40.0), 7, |i| i.kind == SurfaceKind::Cylinder);
    let f = k.faces(one).unwrap().into_iter().find(|f| k.face_info(*f).unwrap().kind == SurfaceKind::Cylinder).unwrap();
    assert!(k.offset_faces(one, &[f], 2.0).unwrap_err().to_string().contains("nothing would be left"));
    let four = round(&mut k, b, 3.0, upright);
    moved(&mut k, four, 2.0, 12600.0 - 4.0 * cut(3.0, 10.0), 10, |i| flat(i, DVec3::X));
    // every edge and corner
    let all = round(&mut k, b, 2.0, |_| true);
    moved(&mut k, all, 3.0, soft(43.0, 30.0, 10.0, 2.0), 26, |i| flat(i, DVec3::X));
    moved(&mut k, all, 3.0, soft(43.0, 30.0, 13.0, 2.0), 26, |i| flat(i, DVec3::X) || flat(i, DVec3::Z));
    // one round picked, and all that go on from it change with it
    let f = k.faces(all).unwrap().into_iter().find(|f| k.face_info(*f).unwrap().kind == SurfaceKind::Cylinder).unwrap();
    let o = k.offset_faces(all, &[f], -1.0).unwrap();
    assert!((k.mass(o.body).unwrap().volume - soft(40.0, 30.0, 10.0, 3.0)).abs() < 1e-3);
}

/// Upright edges rounded first, the rim over them after.
#[test]
fn rounds_that_lie_on_rounds_stay_in_their_order() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let b = round(&mut k, b, 4.0, upright);
    let b = round(&mut k, b, 2.0, |e| e.mid.z > 9.99);
    // slices of the rounded outline, drawn in as the rim's round does
    let tray = |x: f64, y: f64, z: f64, big: f64, r: f64| {
        let a = |q: f64| (x - 2.0 * q) * (y - 2.0 * q) - (4.0 - PI) * (big - q).powi(2);
        let n = 20000;
        let rim: f64 = (0..n).map(|i| { let u = (f64::from(i) + 0.5) / f64::from(n) * r; a(r - (r * r - (r - u).powi(2)).sqrt()) }).sum::<f64>() * r / f64::from(n);
        a(0.0) * (z - r) + rim
    };
    moved(&mut k, b, 3.0, tray(43.0, 30.0, 10.0, 4.0, 2.0), 18, |i| flat(i, DVec3::X));
    moved(&mut k, b, 3.0, tray(40.0, 30.0, 13.0, 4.0, 2.0), 18, |i| flat(i, DVec3::Z));
    moved(&mut k, b, 1.0, tray(40.0, 30.0, 10.0, 4.0, 1.0), 18, |i| i.kind == SurfaceKind::Cylinder && i.point.z > 8.1);
    moved(&mut k, b, -2.0, tray(40.0, 30.0, 10.0, 6.0, 2.0), 18, |i| i.kind == SurfaceKind::Cylinder && i.point.z < 7.9);
}

/// A boss with a round at its foot or its rim. The first of these came out with the ring-shaped
/// face the long way round the tube, and 1,323 mm³ too small.
#[test]
fn ring_shaped_rounds_stay_the_ring_they_are() {
    let mut k = OgeomSession::new();
    let a = plate(&mut k);
    let c = rod(&mut k, 5.0, 8.0, at(20.0, 15.0, 10.0));
    let b = k.boolean(a, c, BoolOp::Union).unwrap().body;
    let on = |z: f64| move |e: &EdgeInfo| e.circle.is_some_and(|c| (c.0.z - z).abs() < 1e-6);
    let boss = |r: f64, h: f64| 12000.0 + PI * r * r * h;
    let foot = round(&mut k, b, 2.0, on(10.0));
    let wall = |i: &FaceInfo| i.kind == SurfaceKind::Cylinder;
    moved(&mut k, foot, 2.0, boss(5.0, 10.0) + ring(5.0, 2.0, true), 9, |i| flat(i, DVec3::Z) && i.point.z > 17.0);
    moved(&mut k, foot, 2.0, 12600.0 + PI * 200.0 + ring(5.0, 2.0, true), 9, |i| flat(i, DVec3::X));
    moved(&mut k, foot, 1.0, boss(6.0, 8.0) + ring(6.0, 2.0, true), 9, wall);
    moved(&mut k, foot, 1.0, boss(5.0, 8.0) + ring(5.0, 3.0, true), 9, |i| i.kind == SurfaceKind::Torus);
    let rim = round(&mut k, b, 2.0, on(18.0));
    moved(&mut k, rim, 2.0, boss(7.0, 8.0) - ring(7.0, 2.0, false), 9, wall);
    moved(&mut k, rim, 2.0, boss(5.0, 10.0) - ring(5.0, 2.0, false), 9, |i| flat(i, DVec3::Z) && i.point.z > 17.0);
    moved(&mut k, rim, 1.0, boss(5.0, 8.0) - ring(5.0, 1.0, false), 9, |i| i.kind == SurfaceKind::Torus);
    // the round taken off, the wall moves and the top stays one face
    let t = k.faces(rim).unwrap().into_iter().find(|f| k.face_info(*f).unwrap().kind == SurfaceKind::Torus).unwrap();
    let bare = k.remove_faces(rim, &[t]).unwrap().body;
    moved(&mut k, bare, 2.0, boss(7.0, 8.0), 8, wall);
}

#[test]
fn a_face_goes_on_through_what_is_in_its_way() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let t = rod(&mut k, 4.0, 6.0, at(20.0, 15.0, 4.0));
    let blind = k.boolean(b, t, BoolOp::Subtract).unwrap().body;
    moved(&mut k, blind, -4.0, 12000.0 - PI * 160.0, 7, |i| flat(i, DVec3::Z) && i.point.z < 5.0);
    moved(&mut k, blind, -9.0, 12000.0 - PI * 160.0, 7, |i| flat(i, DVec3::Z) && i.point.z < 5.0);
    // wider than the way to the side: what is over the edge of a circle of 6 at 5 from it is no loss
    let t = rod(&mut k, 4.0, 10.0, at(5.0, 15.0, 0.0));
    let near = k.boolean(b, t, BoolOp::Subtract).unwrap().body;
    let over = 36.0 * (5.0f64 / 6.0).acos() - 5.0 * 11f64.sqrt();
    moved(&mut k, near, -2.0, 12000.0 - 10.0 * (PI * 36.0 - over), 8, |i| i.kind == SurfaceKind::Cylinder);
    // a lean face beside it goes on another way than the push: refused as before
    let c = k.primitive(&Primitive::Cone { r1: 4.0, r2: 2.0, h: 6.0 }, &at(20.0, 15.0, 4.0)).unwrap().body;
    let lean = k.boolean(b, c, BoolOp::Subtract).unwrap().body;
    let f = k.faces(lean).unwrap().into_iter().find(|f| { let i = k.face_info(*f).unwrap(); flat(&i, DVec3::Z) && i.point.z < 5.0 }).unwrap();
    assert!(k.offset_faces(lean, &[f], -5.0).is_err());
}

/// A slot's ends are half circles: taken off there, a round once gave the edge back as the other
/// half of the circle.
#[test]
fn slots_take_their_rounds_along() {
    use std::f64::consts::FRAC_PI_2;
    let mut k = OgeomSession::new();
    let v = |x: f64, y: f64| glam::DVec2::new(x, y);
    let outer = vec![
        PSeg::Line { a: v(-10.0, -5.0), b: v(10.0, -5.0), tag: 1 },
        PSeg::Arc { c: v(10.0, 0.0), r: 5.0, a0: -FRAC_PI_2, a1: FRAC_PI_2, tag: 2 },
        PSeg::Line { a: v(10.0, 5.0), b: v(-10.0, 5.0), tag: 3 },
        PSeg::Arc { c: v(-10.0, 0.0), r: 5.0, a0: FRAC_PI_2, a1: 3.0 * FRAC_PI_2, tag: 4 },
    ];
    let slot = k.extrude(&Frame3::WORLD, &[PRegion { outer, holes: vec![] }], 0.0, 6.0).unwrap().body;
    let area = 200.0 + 25.0 * PI;
    let rim = (1.0 - PI / 4.0) * 4.0 * 40.0;
    let on = |z: f64| move |e: &EdgeInfo| (e.start.z - z).abs() < 1e-6 && (e.end.z - z).abs() < 1e-6;
    let soft = round(&mut k, slot, 2.0, on(6.0));
    let gone: Vec<FaceH> = k.faces(soft).unwrap().into_iter().filter(|f| { let i = k.face_info(*f).unwrap(); i.kind == SurfaceKind::Torus || i.axis.is_some_and(|a| a.2 < 3.0) }).collect();
    let bare = k.remove_faces(soft, &gone).unwrap().body;
    assert!((k.mass(bare).unwrap().volume - 6.0 * area).abs() < 1e-6 && k.check(bare).unwrap().is_empty());
    moved(&mut k, soft, 3.0, 9.0 * area - rim - ring(5.0, 2.0, false), 10, |i| flat(i, DVec3::Z));
    // let into a block, with the round at its floor
    let block = k.primitive(&Primitive::Box { dx: 40.0, dy: 20.0, dz: 9.0 }, &at(-20.0, -10.0, -3.0)).unwrap().body;
    let pocket = k.boolean(block, slot, BoolOp::Subtract).unwrap().body;
    let pocket = round(&mut k, pocket, 2.0, on(0.0));
    let left = |deep: f64| 40.0 * 20.0 * 9.0 - deep * area + rim + ring(5.0, 2.0, false);
    assert!((k.mass(pocket).unwrap().volume - left(6.0)).abs() < 1e-3);
    moved(&mut k, pocket, -2.0, left(8.0), 15, |i| flat(i, DVec3::Z) && i.point.z < 1.0);
    moved(&mut k, pocket, 2.0, left(4.0), 15, |i| flat(i, DVec3::Z) && i.point.z < 1.0);
}

/// A round beside a drafted face once stayed where it was and hung over the leaning side.
#[test]
fn rounds_go_with_drafted_faces() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let a = 5f64.to_radians();
    let lean = |k: &mut OgeomSession, b: BodyH, is: &dyn Fn(&FaceInfo) -> bool, volume: f64, faces: usize| {
        let pick: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| is(&k.face_info(*f).unwrap())).collect();
        let o = k.draft(b, &pick, &Frame3::WORLD, DVec3::Z, a).unwrap();
        let v = k.mass(o.body).unwrap().volume;
        assert!((v - volume).abs() < 1e-6 * volume, "{v} for {volume}");
        assert!(o.warnings.is_empty() && k.check(o.body).unwrap().is_empty() && k.faces(o.body).unwrap().len() == faces);
        assert!(o.lineage.faces.iter().all(|(_, p)| p.iter().any(|p| matches!(p, Parent::Face(_)))));
    };
    let upright_flat = |i: &FaceInfo| i.kind == SurfaceKind::Plane && i.normal.z.abs() < 0.1;
    // a rim of radius 2: how far in the side is at a height, up its lean and over the round
    let rim = round(&mut k, b, 2.0, |e| e.mid.z > 9.99);
    let cx = (2.0 + 8.0 * a.sin()) / a.cos();
    let at = |z: f64| if z < 8.0 + 2.0 * a.sin() { z * a.tan() } else { cx - (4.0 - (z - 8.0).powi(2)).max(0.0).sqrt() };
    let n = 400_000;
    let slices: f64 = (0..n).map(|i| { let s = at((f64::from(i) + 0.5) / f64::from(n) * 10.0); (40.0 - 2.0 * s) * (30.0 - 2.0 * s) }).sum::<f64>() * 10.0 / f64::from(n);
    lean(&mut k, rim, &upright_flat, slices, 10);
    // one side between two rounded upright edges, of 4: they lean with it, as deep as they were
    let four = round(&mut k, b, 4.0, upright);
    let corner = 16.0 * (1.0 - PI / 4.0);
    let one = 12000.0 - a.tan() * 50.0 * 30.0 - 2.0 * corner * 10.0 - 2.0 * corner * 10.0 / a.cos();
    lean(&mut k, four, &|i| flat(i, DVec3::X), one, 10);
    // the rounds drafted too: they become cones, as before
    lean(&mut k, four, &|i| i.normal.z.abs() < 0.1, 11288.290_1, 10);
}

/// Faces moved as one piece: what stands on them or round them follows, rounds as well.
#[test]
fn faces_move_as_one_piece() {
    use glam::DMat4;
    let mut k = OgeomSession::new();
    let go = |k: &mut OgeomSession, b: BodyH, m: DMat4, volume: f64, is: &dyn Fn(&FaceInfo) -> bool| {
        let n = k.faces(b).unwrap().len();
        let pick: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| is(&k.face_info(*f).unwrap())).collect();
        let was: Vec<DVec3> = pick.iter().map(|f| k.face_info(*f).unwrap().centroid).collect();
        let o = k.move_faces(b, &pick, &m).unwrap();
        let v = k.mass(o.body).unwrap().volume;
        assert!((v - volume).abs() < 1e-6 * volume, "{v} for {volume}");
        assert!(o.warnings.is_empty() && k.check(o.body).unwrap().is_empty(), "{:?}", o.warnings);
        assert_eq!(k.faces(o.body).unwrap().len(), n);
        for (f, c) in pick.iter().zip(was) {
            let now: Vec<FaceH> = o.lineage.faces.iter().filter(|x| x.1.contains(&Parent::Face(*f))).map(|x| x.0).collect();
            assert_eq!(now.len(), 1);
            let i = k.face_info(now[0]).unwrap();
            // (a flat face keeps its middle only where its outline goes along whole)
            if i.kind != SurfaceKind::Plane {
                // (a wall that gets longer has its middle higher up)
                let off = i.centroid - m.transform_point3(c);
                let up = if m.w_axis.z > 0.0 && m.w_axis.x == 8.0 { off.truncate().length() } else { off.length() };
                assert!(up < 1e-6, "{} {}", i.centroid, m.transform_point3(c));
            }
        }
        o.body
    };
    let by = |x: f64, y: f64, z: f64| DMat4::from_translation(DVec3::new(x, y, z));
    let b = plate(&mut k);
    let round_one = |i: &FaceInfo| i.kind == SurfaceKind::Cylinder;
    // a hole
    let t = rod(&mut k, 4.0, 10.0, at(20.0, 15.0, 0.0));
    let holed = k.boolean(b, t, BoolOp::Subtract).unwrap().body;
    go(&mut k, holed, by(11.0, -6.0, 0.0), 12000.0 - 160.0 * PI, &round_one);
    // (over the side it would be another shape)
    let f: Vec<FaceH> = k.faces(holed).unwrap().into_iter().filter(|f| round_one(&k.face_info(*f).unwrap())).collect();
    assert!(k.move_faces(holed, &f, &by(18.0, 0.0, 0.0)).is_err());
    // a boss and the round at its foot, whether that is picked or not
    let c = rod(&mut k, 5.0, 8.0, at(20.0, 15.0, 10.0));
    let boss = k.boolean(b, c, BoolOp::Union).unwrap().body;
    let soft_boss = round(&mut k, boss, 2.0, |e| e.circle.is_some_and(|c| (c.0.z - 10.0).abs() < 1e-6));
    let v = 12000.0 + 200.0 * PI + ring(5.0, 2.0, true);
    let up = |i: &FaceInfo| i.kind == SurfaceKind::Cylinder || flat(i, DVec3::Z) && i.point.z > 17.0;
    go(&mut k, soft_boss, by(8.0, 5.0, 0.0), v, &up);
    go(&mut k, soft_boss, by(8.0, 5.0, 0.0), v, &|i| up(i) || i.kind == SurfaceKind::Torus);
    go(&mut k, soft_boss, by(8.0, 5.0, 2.0), v + 50.0 * PI, &up);
    // a pocket of 20 by 10 with corners of 3 and a floor of 1, moved and turned a right angle
    let t = k.primitive(&Primitive::Box { dx: 20.0, dy: 10.0, dz: 6.0 }, &at(10.0, 10.0, 4.0)).unwrap().body;
    let pocket = k.boolean(b, t, BoolOp::Subtract).unwrap().body;
    let pocket = round(&mut k, pocket, 3.0, |e| (e.start.z - e.end.z).abs() > 5.5 && (e.start.z - e.end.z).abs() < 6.5);
    let pocket = round(&mut k, pocket, 1.0, |e| (e.start.z - 4.0).abs() < 1e-6 && (e.end.z - 4.0).abs() < 1e-6);
    let v = k.mass(pocket).unwrap().volume;
    let inside = |i: &FaceInfo| i.point.x > 9.9 && i.point.x < 30.1 && i.point.y > 9.9 && i.point.y < 20.1 && i.point.z > 3.9 && i.point.z < 9.99;
    go(&mut k, pocket, by(-4.0, 6.0, 0.0), v, &inside);
    let mid = DVec3::new(20.0, 15.0, 0.0);
    go(&mut k, pocket, DMat4::from_translation(mid) * DMat4::from_rotation_z(PI / 2.0) * DMat4::from_translation(-mid), v, &inside);
    // the top leaning about its middle: as much goes on one side as comes on the other
    let mid = DVec3::new(20.0, 15.0, 10.0);
    let tilt = DMat4::from_translation(mid) * DMat4::from_rotation_y(0.1) * DMat4::from_translation(-mid);
    go(&mut k, b, tilt, 12000.0, &|i| flat(i, DVec3::Z));
    let four = round(&mut k, b, 3.0, upright);
    go(&mut k, four, tilt, 12000.0 - 90.0 * (4.0 - PI), &|i| flat(i, DVec3::Z));
    // and with a rounded edge along the way it leans: over it the round is as long as the slope
    let one = round(&mut k, b, 2.0, |e| e.mid.z > 9.0 && e.mid.y < 1.0);
    go(&mut k, one, tilt, 12000.0 - 4.0 * (1.0 - PI / 4.0) * 40.0 / 0.1f64.cos(), &|i| flat(i, DVec3::Z));
}

/// Delete Face on the end of a round boss or the bottom of a hole: the wall has nothing to close on.
/// With the wall as well, the boss or the hole goes.
#[test]
fn a_boss_does_not_lose_its_end() {
    let mut k = OgeomSession::new();
    let at = |z: f64| Frame3 { origin: DVec3::new(14.0, 11.0, z), ..Frame3::WORLD };
    for (op, z, end) in [(BoolOp::Union, 2.0, 12.0), (BoolOp::Subtract, 3.0, 3.0)] {
        for tapered in [false, true] {
            let block = k.primitive(&Primitive::Box { dx: 28.0, dy: 26.0, dz: 8.0 }, &Frame3::WORLD).unwrap().body;
            // (the wide end of a cone: at the narrow one it runs on to its tip)
            let what = match (tapered, op) {
                (false, _) => Primitive::Cylinder { r: 3.0, h: 10.0 },
                (true, BoolOp::Union) => Primitive::Cone { r1: 2.0, r2: 4.0, h: 10.0 },
                (true, _) => Primitive::Cone { r1: 4.0, r2: 2.0, h: 10.0 },
            };
            let tool = k.primitive(&what, &at(z)).unwrap().body;
            let b = k.boolean(block, tool, op).unwrap().body;
            let infos: Vec<(FaceH, FaceInfo)> = k.faces(b).unwrap().into_iter().map(|f| (f, k.face_info(f).unwrap())).collect();
            let cap = infos.iter().find(|i| i.1.kind == SurfaceKind::Plane && (i.1.point.z - end).abs() < 1e-9 && i.1.normal.z.abs() > 0.99).unwrap().0;
            let wall = infos.iter().find(|i| i.1.kind != SurfaceKind::Plane).unwrap().0;
            let o = k.remove_faces(b, &[cap]).map(|o| (k.mass(o.body).unwrap().volume, k.check(o.body).unwrap()));
            assert!(o.is_err(), "{op:?} {tapered}: {o:?}");
            let bare = k.remove_faces(b, &[cap, wall]).unwrap().body;
            assert!((k.mass(bare).unwrap().volume - 28.0 * 26.0 * 8.0).abs() < 1e-6);
        }
    }
}

/// Delete Face on the flat end of a ball, on a knob and in a dent: the ball closes, by the cap that was
/// missing. The end of a rounded post has nothing to close on.
#[test]
fn a_ball_without_its_flat_end_closes() {
    let mut k = OgeomSession::new();
    let r = 5.0;
    let cap = |h: f64| PI * h * h * (r - h / 3.0);
    let flat = |k: &OgeomSession, b: BodyH, n: DVec3, p: DVec3| k.faces(b).unwrap().into_iter().find(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.cross(n).length() < 1e-9 && (i.point - p).dot(n).abs() < 1e-9 && i.area < 90.0)).unwrap();
    let mirrored = glam::DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0));
    for tilt in [0.0f64, 0.3] {
        for lie in [DVec3::Z, -DVec3::Z, DVec3::X] {
            for high in [3.0, 1.0, -0.5] {
                // the ball's middle, and the end above it, tilted
                let c = DVec3::new(12.0, 10.0, 7.0);
                let n = DVec3::new(tilt.sin(), 0.0, tilt.cos());
                let end = c + n * high;
                let x = lie.any_orthonormal_vector();
                let ball = k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: c, x, y: lie.cross(x) }).unwrap().body;
                let y = DVec3::Y;
                let over = k.primitive(&Primitive::Box { dx: 40.0, dy: 40.0, dz: 20.0 }, &Frame3 { origin: end - y.cross(n) * 20.0 - y * 20.0, x: y.cross(n), y }).unwrap().body;
                let cut = k.boolean(ball, over, BoolOp::Subtract).unwrap().body;
                let low = k.primitive(&Primitive::Box { dx: 24.0, dy: 20.0, dz: 4.0 }, &Frame3::WORLD).unwrap().body;
                let knob = k.boolean(low, cut, BoolOp::Union).unwrap().body;
                // the same upside down as a dent: what is left of a block without it
                let block = k.primitive(&Primitive::Box { dx: 24.0, dy: 20.0, dz: 16.0 }, &Frame3 { origin: DVec3::new(0.0, 0.0, 4.0), ..Frame3::WORLD }).unwrap().body;
                let dent = k.boolean(block, cut, BoolOp::Subtract).unwrap().body;
                for (body, sign) in [(knob, 1.0), (dent, -1.0)] {
                    let image = k.transform(body, &mirrored).unwrap().body;
                    for (b, m) in [(body, glam::DMat4::IDENTITY), (image, mirrored)] {
                        let f = flat(&k, b, m.transform_vector3(n), m.transform_point3(end));
                        let o = k.remove_faces(b, &[f]).unwrap().body;
                        let grown = k.mass(o).unwrap().volume - k.mass(b).unwrap().volume;
                        assert!((grown - sign * cap(r - high)).abs() < 1e-5, "{tilt} {lie} {high} {sign}: {grown} for {}", cap(r - high));
                        assert!(k.check(o).unwrap().is_empty());
                        assert_eq!(k.faces(o).unwrap().len(), k.faces(b).unwrap().len() - 1);
                    }
                }
            }
        }
    }
    for q in [1.0, 2.5, 2.9] {
        let post = k.primitive(&Primitive::Cylinder { r: 3.0, h: 6.0 }, &Frame3::WORLD).unwrap().body;
        let rim = k.edges(post).unwrap().into_iter().find(|e| k.edge_info(*e).is_ok_and(|i| (i.start.z - 6.0).abs() < 1e-9 && i.circle.is_some())).unwrap();
        let b = k.fillet(post, &[rim], q).unwrap().body;
        let f = flat(&k, b, DVec3::Z, DVec3::Z * 6.0);
        assert!(k.remove_faces(b, &[f]).is_err());
    }
}

/// A wall leaned beside a cone that reaches into it: the edge between the cone and the next wall runs on to
/// the new corner. It ended where it was, up to a millimetre short, and the corner was called that blurred,
/// so the check saw nothing. Leaning the wall first and cutting the cone after is the same body.
#[test]
fn a_leaned_wall_takes_the_ends_of_curved_edges_along() {
    let (mut right, mut made) = (0.0f64, 0);
    for (x, y, r1, r2) in [(18.0, 17.0, 6.0, 2.0), (18.2, 17.0, 6.0, 2.0), (18.0, 17.0, 6.5, 2.2)] {
        for lean in [-0.1, -0.04, 0.04, 0.1] {
            for cone_first in [false, true] {
                let mut k = OgeomSession::new();
                let mut b = k.primitive(&Primitive::Box { dx: 20.0, dy: 20.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body;
                let cone = k.primitive(&Primitive::Cone { r1, r2, h: 14.0 }, &Frame3 { origin: DVec3::new(x, y, -2.0), ..Frame3::WORLD }).unwrap().body;
                if cone_first {
                    b = k.boolean(b, cone, BoolOp::Subtract).unwrap().body;
                }
                // (the cone may leave it in two)
                let wall: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.x > 0.999)).collect();
                b = match k.draft(b, &wall, &Frame3::WORLD, DVec3::Z, lean) {
                    Ok(o) => o.body,
                    // where the corner is found from too far away it says so
                    Err(e) => {
                        println!("{x} {lean} {cone_first}: {e}");
                        assert!(cone_first);
                        continue;
                    }
                };
                if !cone_first {
                    b = k.boolean(b, cone, BoolOp::Subtract).unwrap().body;
                }
                assert!(k.check(b).unwrap().is_empty(), "{x} {lean} {cone_first}");
                let v = k.mass(b).unwrap().volume;
                if cone_first {
                    println!("{x} {lean}: {v} for {right}");
                    assert!((v - right).abs() < 1e-6 * v, "{x} {lean}: {v} for {right}");
                    made += 1;
                } else {
                    right = v;
                }
            }
        }
    }
    assert!(made >= 4, "{made}");
}

/// A wall with an upright round groove in it, leaned: the groove's edges are arcs of ellipses then, not straight
/// lines beside the faces. Leaning the wall first and cutting the groove after is the same body.
#[test]
fn a_leaned_wall_meets_a_groove_along_its_true_edge() {
    let mut made = 0;
    for (x, y, r) in [(20.0, 10.0, 3.0), (18.0, 10.0, 4.0), (21.5, 10.0, 3.0), (19.0, 1.0, 4.0)] {
        for lean in [-0.12, -0.04, 0.04, 0.12] {
            let mut right = 0.0;
            for cut_first in [false, true] {
                let mut k = OgeomSession::new();
                let mut b = k.primitive(&Primitive::Box { dx: 20.0, dy: 20.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body;
                let groove = k.primitive(&Primitive::Cylinder { r, h: 14.0 }, &Frame3 { origin: DVec3::new(x, y, -2.0), ..Frame3::WORLD }).unwrap().body;
                if cut_first {
                    b = k.boolean(b, groove, BoolOp::Subtract).unwrap().body;
                }
                let wall: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.x > 0.999)).collect();
                b = match k.draft(b, &wall, &Frame3::WORLD, DVec3::Z, lean) {
                    Ok(o) => o.body,
                    Err(e) => {
                        println!("{x} {lean}: {e}");
                        assert!(cut_first);
                        continue;
                    }
                };
                if !cut_first {
                    b = k.boolean(b, groove, BoolOp::Subtract).unwrap().body;
                    right = k.mass(b).unwrap().volume;
                    continue;
                }
                let v = k.mass(b).unwrap().volume;
                println!("{x} {lean}: {v} for {right}");
                assert!((v - right).abs() < 1e-7 * v && k.check(b).unwrap().is_empty(), "{x} {lean}: {v} for {right}");
                made += 1;
            }
        }
    }
    assert!(made >= 12, "{made}");
}

/// A plate joined with its own moved image has walls of several strips in one plane. Every step that moves faces, with
/// the strips narrower and wider than it goes, against the formula: it is right or it is refused.
#[test]
fn walls_of_several_strips_move_as_one() {
    let mut count = std::collections::BTreeMap::<&str, [usize; 2]>::new();
    for (axis, strip) in [(2usize, 0.5), (2, 1.0), (2, 3.0), (0, 0.5), (0, 6.0), (1, 1.0)] {
        let mut size = DVec3::new(34.0, 18.0, 14.0);
        let mut by = DVec3::ZERO;
        by[axis] = strip;
        let make = |k: &mut OgeomSession| {
            let b = k.primitive(&Primitive::Box { dx: 34.0, dy: 18.0, dz: 14.0 }, &Frame3::WORLD).unwrap().body;
            let c = k.transform(b, &glam::DMat4::from_translation(by)).unwrap().body;
            k.boolean(b, c, BoolOp::Union).unwrap().body
        };
        size += by;
        let whole = size.element_product();
        for t in [0.3, 0.8, 1.5, -0.3, -0.8, -1.5] {
            // (a thickened face is not asked for its soundness; the app checks the others the same way)
            let mut say = |k: &mut OgeomSession, what: &'static str, o: KResult<OpOut>, right: f64| {
                let c = count.entry(what).or_default();
                let sound = |k: &OgeomSession, b: BodyH| k.check(b).unwrap().is_empty();
                match o {
                    Ok(o) if sound(k, o.body) => {
                        let now = k.mass(o.body).unwrap().volume;
                        assert!((now - right).abs() < 1e-4, "{what} axis {axis} strip {strip} by {t}: {now} for {right}");
                        k.tessellate(o.body, Quality::default()).unwrap();
                        c[0] += 1;
                    }
                    _ => c[1] += 1,
                }
            };
            let mut k = OgeomSession::new();
            let b = make(&mut k);
            let o = k.offset_body(b, t, false);
            say(&mut k, "offset, sharp", o, (size + 2.0 * t).element_product());
            let o = k.offset_body(b, t, true);
            let round = whole + 2.0 * t * (size.x * size.y + size.y * size.z + size.z * size.x) + PI * t * t * size.element_sum() + 4.0 / 3.0 * PI * t.powi(3);
            say(&mut k, "offset, rounded", o, if t > 0.0 { round } else { (size + 2.0 * t).element_product() });
            for n in [DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::Z, DVec3::NEG_Z] {
                let a = n.abs().max_position();
                let side: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().normal.dot(n) > 0.99).collect();
                let pulled = whole * (1.0 + t / size[a]);
                let o = k.offset_faces(b, &side, t);
                say(&mut k, "press pull", o, pulled);
                let o = k.move_faces(b, &side, &glam::DMat4::from_translation(n * t));
                say(&mut k, "move faces", o, pulled);
                if t > 0.0 {
                    for both in [false, true] {
                        let o = k.thicken(&side, t, both);
                        say(&mut k, "thicken", o, whole / size[a] * t);
                    }
                }
                if a != 2 {
                    // leaned about the foot: a wedge comes off or on
                    let o = k.draft(b, &side, &Frame3::WORLD, DVec3::Z, (t / 10.0).atan());
                    say(&mut k, "draft", o, whole - size.z * size.z / 2.0 * (t / 10.0) * size[1 - a]);
                }
            }
        }
    }
    println!("{count:?}");
    // (made, refused: a strip that the move uses up)
    let made: Vec<(&str, usize)> = count.iter().map(|(k, c)| (*k, c[0])).collect();
    let least = [("draft", 102), ("move faces", 169), ("offset, rounded", 36), ("offset, sharp", 36), ("press pull", 180), ("thicken", 180)];
    assert!(made.iter().zip(least).all(|(m, l)| m.0 == l.0 && m.1 >= l.1), "{count:?}");
}
