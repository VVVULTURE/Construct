//! Split Face: every piece is where it should be, and the body is what it was.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DVec2, DVec3};

fn line(a: [f64; 2], b: [f64; 2], tag: u32) -> PSeg {
    PSeg::Line { a: DVec2::from(a), b: DVec2::from(b), tag }
}

fn slab(x: f64, y: f64) -> PRegion {
    PRegion { outer: vec![line([-x, -y], [x, -y], 1), line([x, -y], [x, y], 2), line([x, y], [-x, y], 3), line([-x, y], [-x, -y], 4)], holes: vec![] }
}

/// Each face's normal and area, and the area it is drawn with.
fn faces(k: &mut OgeomSession, b: BodyH) -> Vec<(DVec3, f64, f64)> {
    let m = k.tessellate(b, Quality { chord: 0.002, angle: 0.05 }).unwrap();
    let v = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    let mut drawn = vec![0.0; m.faces.len()];
    for (t, f) in m.indices.chunks(3).zip(&m.tri_face) {
        drawn[*f as usize] += (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0])).length() / 2.0;
    }
    m.faces.iter().zip(drawn).map(|(f, d)| { let i = k.face_info(*f).unwrap(); (i.normal, i.area, d) }).collect()
}

/// A hollow body whose skins are free-form, cut by a plane: the box round the control points of the hollow is larger than
/// that round the body, the hollow was taken for the outside, and the whole body looked inwards.
#[test]
fn a_hollow_body_still_looks_outwards() {
    let mut noted = 0;
    for (x, y, long, twist, wall) in [(3.2, 3.2, 10.8, -109.9, 1.3), (3.0, 2.5, 27.158, 80.5, 1.7), (3.0, 3.0, 12.0, 0.0, 1.0)] {
        let mut k = OgeomSession::new();
        let up = (Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z }, vec![line([0.0, 0.0], [0.0, long], 1)]);
        let b = k.sweep(&Frame3::WORLD, &[slab(x, y)], &up, &SweepHow { twist: f64::to_radians(twist), ..Default::default() }).unwrap().body;
        let b = k.shell(b, &[], wall).unwrap().body;
        let was = k.mass(b).unwrap().volume;
        let all = k.faces(b).unwrap();
        let o = k.split_faces_by(b, &all, &FaceCut::Plane(Frame3 { origin: DVec3::new(-0.51, 0.0, 0.0), x: DVec3::Y, y: DVec3::Z })).unwrap().body;
        noted += k.mended().len();
        assert_eq!(k.check(o).unwrap(), Vec::<String>::new());
        let m = k.tessellate(o, Quality { chord: 0.002, angle: 0.05 }).unwrap();
        let v = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
        let drawn = m.indices.chunks(3).map(|t| v(t[0]).dot(v(t[1]).cross(v(t[2])))).sum::<f64>() / 6.0;
        assert!((drawn - was).abs() < 2e-3 * was, "{drawn} for {was}");
    }
    // (the last one, straight, was right before)
    assert_eq!(noted, 2);
}

/// A circle that crosses both ends of a turned bar on both sides, and two of its walls. The walls are cut first, and at the
/// ends it then runs through the corners they got: one end was left whole and the other had two pieces that lay over each
/// other, in the place of three.
#[test]
fn a_curve_across_several_faces_cuts_each_of_them() {
    let circle = PSeg::Circle { c: DVec2::new(-0.4, -0.5), r: 2.1, tag: 1 };
    let up = (Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z }, vec![line([0.0, 0.0], [0.0, 9.4], 1)]);
    let mut ends = vec![];
    for walls_too in [false, true] {
        let mut k = OgeomSession::new();
        let b = k.sweep(&Frame3::WORLD, &[slab(1.4, 4.0)], &up, &SweepHow { twist: f64::to_radians(-23.9), ..Default::default() }).unwrap().body;
        let flat = |k: &OgeomSession, f: &FaceH| k.face_info(*f).unwrap().normal.z.abs() > 0.999;
        let (tops, walls): (Vec<FaceH>, Vec<FaceH>) = k.faces(b).unwrap().into_iter().partition(|f| flat(&k, f));
        let picked = if walls_too { [walls, tops].concat() } else { tops };
        let o = k.split_faces(b, &picked, &Frame3::WORLD, &[vec![circle.clone()]], Some(DVec3::Z)).unwrap().body;
        assert_eq!(k.mended().len(), usize::from(walls_too));
        assert!(k.check(o).unwrap().is_empty());
        let mut areas: [Vec<f64>; 2] = Default::default();
        for (n, area, drawn) in faces(&mut k, o) {
            assert!((area - drawn).abs() < 5e-4 * area.max(10.0), "{area} drawn {drawn}");
            if n.z.abs() > 0.999 {
                areas[usize::from(n.z > 0.0)].push(area);
            }
        }
        for a in &mut areas {
            a.sort_by(f64::total_cmp);
            assert!(a.len() == 3 && (a.iter().sum::<f64>() - 22.4).abs() < 1e-6, "{a:?}");
        }
        ends.push(areas);
    }
    // the same pieces, whatever was cut before
    assert!(ends[0].iter().flatten().zip(ends[1].iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-4), "{ends:?}");
}

/// On a turned wall a line upright through a circle meets the wall twice, up to where the wall itself stands upright: there
/// the circle carried onto it turns back. It was given up there ("a curve to split along ends inside the face"). Each piece
/// lies inside the circle or outside of it, seen from above, and together they are the skin that was there.
#[test]
fn a_curve_that_turns_back_on_a_face_is_followed_round() {
    let mut out_of = 0;
    for (x, y, long, twist, at, r) in [(3.1, 2.8, 14.8, -256.3, [0.4, 0.3], 2.2), (3.3, 2.7, 15.0, -170.4, [0.0, 0.0], 3.1), (3.1, 2.3, 19.2, 122.1, [-0.7, 0.4], 2.6), (3.9, 2.6, 17.0, 211.3, [1.0, -0.5], 2.9)] {
        let mut k = OgeomSession::new();
        let up = (Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z }, vec![line([0.0, 0.0], [0.0, long], 1)]);
        let b = k.sweep(&Frame3::WORLD, &[slab(x, y)], &up, &SweepHow { twist: f64::to_radians(twist), ..Default::default() }).unwrap().body;
        let was = k.mass(b).unwrap();
        let all = k.faces(b).unwrap();
        let below = Frame3 { origin: DVec3::new(0.0, 0.0, -5.0), ..Frame3::WORLD };
        let circle = vec![PSeg::Circle { c: DVec2::from(at), r, tag: 9 }];
        let o = k.split_faces(b, &all, &below, &[circle], Some(DVec3::Z)).unwrap().body;
        assert_eq!(k.check(o).unwrap(), Vec::<String>::new());
        let is = k.mass(o).unwrap();
        assert!((is.volume - was.volume).abs() < 1e-6 * was.volume && (is.area - was.area).abs() < 1e-6 * was.area, "{} {} for {} {}", is.volume, is.area, was.volume, was.area);
        let m = k.tessellate(o, Quality { chord: 0.001, angle: 0.03 }).unwrap();
        let v = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
        let mut sides = vec![(0.0, 0.0); m.faces.len()];
        for (t, f) in m.indices.chunks(3).zip(&m.tri_face) {
            let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
            let (area, off) = ((b - a).cross(c - a).length() / 2.0, ((a + b + c) / 3.0).truncate().distance(DVec2::from(at)) - r);
            let side = &mut sides[*f as usize];
            if off < -0.01 { side.0 += area } else if off > 0.01 { side.1 += area }
        }
        for (i, (within, without)) in sides.iter().enumerate() {
            assert!(within.min(*without) < 1e-3, "{twist}: piece {i} has {within} inside the circle and {without} outside");
        }
        out_of += m.faces.len() - all.len();
    }
    assert!(out_of > 20, "{out_of}");
}

/// The new edge of a cut lies as near to its faces as it says. Its looseness was measured to the nearest point of the curve,
/// and it is held to the point at the same parameter: on a third of the balls the body was found to be unsound.
#[test]
fn a_cut_says_how_loose_it_is() {
    for (ball, at, r) in [(5.54, [-1.50, 1.59], 3.22), (4.97, [0.49, 0.55], 2.37), (5.18, [-1.42, -0.46], 2.5), (5.88, [-0.05, -1.08], 3.18), (4.23, [-0.30, 0.86], 1.57), (4.89, [1.38, -0.8], 3.11), (4.18, [-0.55, 0.56], 2.7), (5.95, [-0.41, -0.27], 1.23)] {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Sphere { r: ball }, &Frame3 { origin: DVec3::new(0.0, 0.0, 6.0), ..Frame3::WORLD }).unwrap().body;
        let all = k.faces(b).unwrap();
        let below = Frame3 { origin: DVec3::new(0.0, 0.0, -5.0), ..Frame3::WORLD };
        let o = k.split_faces(b, &all, &below, &[vec![PSeg::Circle { c: DVec2::from(at), r, tag: 9 }]], Some(DVec3::Z)).unwrap().body;
        assert_eq!(k.check(o).unwrap(), Vec::<String>::new(), "{ball}");
    }
}

/// All faces of turned, growing bars cut by a circle carried up through them, the walls first. Each piece of the flat ends
/// lies on one side of the circle, and the skin drawn is as large as it was. These had an end left whole, or a circle put
/// in whole where a part of it lies on the end: the crossing was seen at the one border edge and lay a hair past the end of
/// it, on the next. In the one before the last two the circle was fitted
/// onto a wall a millimetre off.
#[test]
fn a_circle_through_a_whole_bar_cuts_its_ends_too() {
    for (x, y, long, twist, scale, at, r, note) in [
        (2.68, 2.8, 13.87, 0.69, 0.9, [-0.36, -0.05], 2.9, "corner"), (3.68, 2.72, 12.59, 7.88, 1.0, [-1.0, 2.11], 2.99, "corner"), (3.99, 2.58, 19.55, -2.23, 1.65, [-1.28, -1.17], 1.67, "corner"),
        (1.34, 3.35, 19.86, -1.44, 1.11, [-0.02, 1.04], 2.22, "corner"), (1.86, 3.27, 15.17, -57.68, 0.83, [-1.85, 2.07], 3.97, "corner"), (2.29, 1.51, 15.15, -4.33, 1.27, [-0.59, 0.8], 1.04, "all the way"),
        (2.17, 3.20, 18.5, 11.0, 1.61, [-1.12, -1.18], 2.14, "corner"), (3.0, 2.0, 12.0, 20.0, 1.2, [0.0, 0.0], 1.0, ""),
    ] {
        let mut k = OgeomSession::new();
        let up = (Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z }, vec![line([0.0, 0.0], [0.0, long], 1)]);
        let b = k.sweep(&Frame3::WORLD, &[slab(x, y)], &up, &SweepHow { twist: f64::to_radians(twist), scales: vec![(1.0, scale)], ..Default::default() }).unwrap().body;
        let was = k.mass(b).unwrap().area;
        let mut all = k.faces(b).unwrap();
        all.sort_by_key(|f| k.face_info(*f).unwrap().normal.z.abs() > 0.999);
        let o = k.split_faces(b, &all, &Frame3::WORLD, &[vec![PSeg::Circle { c: DVec2::from(at), r, tag: 9 }]], Some(DVec3::Z)).unwrap().body;
        let said = k.mended();
        assert!(if note.is_empty() { said.is_empty() } else { said.len() == 1 && said[0].contains(note) }, "{x} {y}: {said:?}");
        assert_eq!(k.check(o).unwrap(), Vec::<String>::new());
        let m = k.tessellate(o, Quality { chord: 0.002, angle: 0.04 }).unwrap();
        let v = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
        let (mut drawn, mut sides) = (0.0, vec![(0.0f64, 0.0f64); m.faces.len()]);
        for (t, f) in m.indices.chunks(3).zip(&m.tri_face) {
            let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
            let (area, off) = ((b - a).cross(c - a).length() / 2.0, ((a + b + c) / 3.0).truncate().distance(DVec2::from(at)) - r);
            drawn += area;
            if a.z == b.z && b.z == c.z {
                let side = &mut sides[*f as usize];
                if off < -0.01 { side.0 += area } else if off > 0.01 { side.1 += area }
            }
        }
        assert!((drawn - was).abs() < 2e-3 * was, "{x} {y}: {drawn} for {was}");
        assert!(sides.iter().all(|s| s.0.min(s.1) < 1e-3), "{x} {y}: {sides:.3?}");
    }
}
