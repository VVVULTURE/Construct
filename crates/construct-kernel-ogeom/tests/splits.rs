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
