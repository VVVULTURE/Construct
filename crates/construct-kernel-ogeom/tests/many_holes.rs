//! A plate with many holes is rounded in a time that grows with the holes, not with their square.
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::DVec3;
use std::f64::consts::PI;
use std::time::Instant;

/// Every edge on top rounded by 0.5, the plate's own and the holes': how long it took, the volume and
/// what that should be.
fn plate(side: usize) -> (f64, f64, f64) {
    let mut k = OgeomSession::new();
    let (l, h, r, q) = (side as f64 * 10.0, 5.0, 3.0, 0.5);
    let mut b = k.primitive(&Primitive::Box { dx: l, dy: l, dz: h }, &Frame3::WORLD).unwrap().body;
    for i in 0..side * side {
        let at = Frame3 { origin: DVec3::new((i % side) as f64 * 10.0 + 5.0, (i / side) as f64 * 10.0 + 5.0, -1.0), ..Frame3::WORLD };
        let hole = k.primitive(&Primitive::Cylinder { r, h: h + 2.0 }, &at).unwrap().body;
        b = k.boolean(b, hole, BoolOp::Subtract).unwrap().body;
    }
    let top: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| i.start.z > h - 1e-6 && i.mid.z > h - 1e-6)).collect();
    let t = Instant::now();
    let o = k.fillet(b, &top, q).unwrap().body;
    let took = t.elapsed().as_secs_f64();
    assert!(k.check(o).unwrap().is_empty());
    // what a round leaves out of a square corner, and how far the middle of that is from the corner
    let (out, mid) = ((1.0 - PI / 4.0) * q * q, q * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
    let holes = (side * side) as f64 * (PI * r * r * h + 2.0 * PI * (r + mid) * out);
    let rim = 4.0 * l * out - 4.0 * q.powi(3) * (5.0 / 3.0 - PI / 2.0);
    (took, k.mass(o).unwrap().volume, l * l * h - holes - rim)
}

#[test]
fn many_holes_take_no_longer_each_than_a_few() {
    // five times the holes took 5.5 times as long, and 18 times when each was looked at for every other (tried again where
    // another test may have come between)
    let mut told = vec![];
    let quick = (0..3).any(|_| {
        let (few, many) = (plate(4), plate(9));
        for (_, is, should) in [few, many] {
            assert!((is - should).abs() < 1e-6 * should, "{is} for {should}");
        }
        told.push(format!("16 holes {:.2} s, 81 holes {:.2} s", few.0, many.0));
        many.0 < 11.0 * few.0
    });
    assert!(quick, "{told:?}");
}
