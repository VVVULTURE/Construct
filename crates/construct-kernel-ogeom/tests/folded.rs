//! Splitting a body by a surface that folds back on itself, so that no direction crosses it once only.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::DVec2;
use std::f64::consts::PI;

/// The surface of a profile in the XY plane, from below the floor to above the top.
fn wall(k: &mut OgeomSession, profile: Vec<PSeg>) -> Vec<FaceH> {
    let b = k.sheet_extrude(&Frame3::WORLD, &profile, -5.0, 35.0).unwrap().body;
    k.faces(b).unwrap()
}

fn line(a: [f64; 2], b: [f64; 2], tag: u32) -> PSeg {
    PSeg::Line { a: DVec2::from(a), b: DVec2::from(b), tag }
}

fn block(k: &mut OgeomSession) -> BodyH {
    k.primitive(&Primitive::Box { dx: 40.0, dy: 40.0, dz: 20.0 }, &Frame3::WORLD).unwrap().body
}

fn held(k: &mut OgeomSession, two: &[OpOut; 2], want: [f64; 2], why: &str) {
    let mut is = two.each_ref().map(|o| k.mass(o.body).unwrap().volume);
    is.sort_by(f64::total_cmp);
    assert!((is[0] - want[0]).abs() < 1e-3 && (is[1] - want[1]).abs() < 1e-3, "{why}: {is:?} for {want:?}");
    for o in two {
        assert_eq!(k.check(o.body).unwrap(), Vec::<String>::new(), "{why}");
        assert!(o.lineage.faces.iter().all(|f| !f.1.is_empty()), "{why}: a face that comes from nowhere");
    }
}

/// A dovetail: a slot wider inside than at its mouth.
#[test]
fn a_block_is_parted_along_a_dovetail() {
    let mut k = OgeomSession::new();
    let b = block(&mut k);
    let c = [[-5.0, 15.0], [15.0, 15.0], [10.0, 25.0], [30.0, 25.0], [25.0, 15.0], [45.0, 15.0]];
    let w = wall(&mut k, (0..5).map(|i| line(c[i], c[i + 1], i as u32 + 1)).collect());
    let two = k.split_by_faces(b, &w).unwrap();
    // below the line 40 x 15, and the tail: 10 at its foot, 20 above, 10 deep
    let less = (600.0 + 150.0) * 20.0;
    held(&mut k, &two, [less, 32000.0 - less], "dovetail");
}

/// The knob of a jigsaw piece: round, on a neck narrower than itself.
#[test]
fn a_block_is_parted_along_a_jigsaw_knob() {
    let mut k = OgeomSession::new();
    let b = block(&mut k);
    // a circle of 5 about (20, 23), its lower part cut away by the line y = 20
    let (r, up) = (5.0f64, 3.0f64);
    let half = (r * r - up * up).sqrt();
    let a = (-up).atan2(half);
    let (left, right) = ([20.0 - half, 20.0], [20.0 + half, 20.0]);
    let sweep = PI - 2.0 * a;
    let w = wall(&mut k, vec![line([-5.0, 20.0], left, 1), PSeg::Arc { c: DVec2::new(20.0, 23.0), r, a0: PI - a, a1: a, tag: 2 }, line(right, [45.0, 20.0], 3)]);
    let two = k.split_by_faces(b, &w).unwrap();
    let knob = r * r / 2.0 * (sweep - sweep.sin());
    let less = (800.0 - knob) * 20.0;
    held(&mut k, &two, [less, 32000.0 - less], "knob");
}

/// One that goes through the body more than once parts it into several pieces, those on one side together.
#[test]
fn a_surface_that_comes_back_leaves_pieces_on_both_sides() {
    let mut k = OgeomSession::new();
    let b = block(&mut k);
    // in from the left, out at the right, round outside, and back in above
    let c = [[-5.0, 10.0], [50.0, 10.0], [50.0, 30.0], [-5.0, 30.0]];
    let w = wall(&mut k, (0..3).map(|i| line(c[i], c[i + 1], i as u32 + 1)).collect());
    let two = k.split_by_faces(b, &w).unwrap();
    held(&mut k, &two, [16000.0, 16000.0], "twice");
}

/// Where it ends inside, there are no two sides.
#[test]
fn a_surface_that_ends_inside_is_refused() {
    let mut k = OgeomSession::new();
    let b = block(&mut k);
    let c = [[-5.0, 15.0], [15.0, 15.0], [10.0, 25.0], [30.0, 25.0], [25.0, 15.0]];
    let w = wall(&mut k, (0..4).map(|i| line(c[i], c[i + 1], i as u32 + 1)).collect());
    let e = k.split_by_faces(b, &w).unwrap_err().to_string();
    assert!(e.contains("stops inside"), "{e}");
}
