//! Where a face comes to a pole, the nearest point is found beside it as anywhere else.
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DVec2, DVec3};

/// The corners of a plate whose rims are rounded by the radius of its uprights are parts of a ball,
/// made as surfaces of revolution with a pole on top.
#[test]
fn a_rounded_corner_has_a_normal_up_to_its_pole() {
    let v = DVec2::new;
    for (outline, r) in [([v(0.0, 0.0), v(40.0, 0.0), v(40.0, 30.0), v(0.0, 30.0)], 2.4), ([v(0.0, 0.0), v(40.0, 0.0), v(32.0, 30.0), v(8.0, 30.0)], 2.1)] {
        let mut k = OgeomSession::new();
        let h = 12.0;
        let outer = (0..4).map(|i| PSeg::Line { a: outline[i], b: outline[(i + 1) % 4], tag: i as u32 + 1 }).collect();
        let plate = k.extrude(&Frame3::WORLD, &[PRegion { outer, holes: vec![] }], 0.0, h).unwrap().body;
        let edges = |k: &OgeomSession, b: BodyH, up: bool| -> Vec<EdgeH> { k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| ((i.start.z - i.end.z).abs() > 1.0) == up)).collect() };
        let up = edges(&k, plate, true);
        let b = k.fillet(plate, &up, r).unwrap().body;
        let rims = edges(&k, b, false);
        let b = k.fillet(b, &rims, r).unwrap().body;
        let faces: Vec<(FaceH, DVec3)> = k.faces(b).unwrap().into_iter().map(|f| (f, k.face_info(f).unwrap().point)).collect();
        for i in 0..4 {
            // outward from the two sides that meet there, and the middle of the ball
            let out = |a: DVec2, b: DVec2| -(b - a).perp().normalize();
            let (one, two) = (out(outline[(i + 3) % 4], outline[i]), out(outline[i], outline[(i + 1) % 4]));
            let c = outline[i] - (one + two) * r / (1.0 + one.dot(two));
            for (z, s) in [(r, -1.0), (h - r, 1.0)] {
                let c = c.extend(z);
                let within = |p: DVec3| {
                    let d = (p - c).truncate();
                    ((p - c).length() - r).abs() < 1e-6 && (p.z - z) * s > 1e-3 && one.perp_dot(d) > 1e-3 && d.perp_dot(two) > 1e-3
                };
                let at: Vec<FaceH> = faces.iter().filter(|(_, p)| within(*p)).map(|(f, _)| *f).collect();
                assert_eq!(at.len(), 1, "corner {i}, {z}");
                for tilt in [1e-4, 1e-3, 0.01, 0.03, 0.06, 0.1, 0.3, 0.7, 1.2] {
                    for part in [0.05, 0.2, 0.5, 0.8, 0.95] {
                        let turn = part * one.angle_to(two);
                        let n = (DVec2::from_angle(turn).rotate(one) * f64::sin(tilt)).extend(s * f64::cos(tilt));
                        // on the face, a little above it and a little below
                        for off in [0.0, 0.01, -0.01] {
                            let got = k.normals_at(at[0], &[c + n * (r + off)]).unwrap()[0];
                            let far = got.angle_between(n).to_degrees();
                            assert!(far < 1e-3, "corner {i}: {tilt} from the pole, {part} round it, {off} off: {far} degrees, {got}");
                        }
                    }
                }
            }
        }
    }
}
