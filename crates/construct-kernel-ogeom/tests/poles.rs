//! Where a face comes to a pole, the nearest point is found beside it as anywhere else.
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DMat4, DVec2, DVec3};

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

/// A round far from a dent takes away what it does, however the body is turned: the dent's edge along
/// its pole was lost where the seam ends a rounding error beside it, and the volume with it.
#[test]
fn a_ball_keeps_its_pole_when_an_edge_elsewhere_is_rounded() {
    for (r, mirrored) in [(5.8, false), (5.8, true), (2.0, true)] {
        let mut k = OgeomSession::new();
        let block = k.primitive(&Primitive::Box { dx: 4.0 * r, dy: 4.0 * r, dz: 2.0 * r }, &Frame3::WORLD).unwrap().body;
        let ball = k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: DVec3::new(2.0, 2.0, 2.3) * r, ..Frame3::WORLD }).unwrap().body;
        let dented = k.boolean(block, ball, BoolOp::Subtract).unwrap().body;
        for i in 0..40 {
            let f = f64::from(i);
            let m = DMat4::from_axis_angle(DVec3::new(1.0 + f, 2.0, 3.0 - 0.3 * f).normalize(), 0.3 + 0.17 * f) * DMat4::from_scale(DVec3::new(if mirrored { -1.0 } else { 1.0 }, 1.0, 1.0));
            let b = k.transform(dented, &m).unwrap().body;
            let far = m.transform_point3(DVec3::new(4.0, 4.0, 1.0) * r);
            let e = k.edges(b).unwrap().into_iter().find(|e| k.edge_info(*e).is_ok_and(|i| i.mid.distance(far) < 1e-6 * r)).unwrap();
            let q = 0.2 * r;
            let o = k.fillet(b, &[e], q).unwrap().body;
            let took = k.mass(b).unwrap().volume - k.mass(o).unwrap().volume;
            let right = (1.0 - std::f64::consts::FRAC_PI_4) * q * q * 2.0 * r;
            assert!((took - right).abs() < 1e-6 * r * r * r, "{r} {mirrored} {i}: {took} for {right}");
        }
    }
}

/// A primitive at a place, turned about the upright there.
fn turned(k: &mut OgeomSession, what: Primitive, at: DVec3, turn: f64) -> BodyH {
    let b = k.primitive(&what, &Frame3 { origin: at, ..Frame3::WORLD }).unwrap().body;
    k.transform(b, &(DMat4::from_translation(at) * DMat4::from_rotation_z(turn) * DMat4::from_translation(-at))).unwrap().body
}

/// The area of the faces on balls of this radius.
fn balls(k: &mut OgeomSession, b: BodyH, r: f64) -> f64 {
    k.faces(b).unwrap().into_iter().filter_map(|f| k.face_info(f).ok()).filter(|i| i.kind == SurfaceKind::Sphere && i.axis.is_none_or(|c| (c.2 - r).abs() < 1e-9)).map(|i| i.area).sum()
}

/// The volume a fine mesh encloses.
fn drawn(k: &mut OgeomSession, b: BodyH) -> f64 {
    let m = k.tessellate(b, Quality { chord: 0.01, angle: 0.1 }).unwrap();
    let p = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    m.indices.chunks(3).map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum()
}

/// The edge whose middle is nearest.
fn nearest(k: &OgeomSession, b: BodyH, p: DVec3) -> EdgeH {
    let off = |e: &EdgeH| k.edge_info(*e).map_or(f64::MAX, |i| (i.mid - p).length());
    k.edges(b).unwrap().into_iter().min_by(|x, y| off(x).total_cmp(&off(y))).unwrap()
}

/// A ball through a plate keeps both poles on the outside, and its outline comes in two parts. One was stored turns from
/// the other after a round elsewhere, and the ball was laid twice: 1335 mm2 of a ball that has 564.
#[test]
fn a_ball_through_a_plate_is_laid_once() {
    let mut k = OgeomSession::new();
    let mut b = k.primitive(&Primitive::Box { dx: 33.9, dy: 29.8, dz: 6.5 }, &Frame3::WORLD).unwrap().body;
    for (what, at, turn) in [
        (Primitive::Sphere { r: 6.7 }, DVec3::new(3.9, 18.1, 3.3), 0.0),
        (Primitive::Box { dx: 12.0, dy: 5.7, dz: 10.6 }, DVec3::new(11.2, 17.6, -1.7), 0.8),
        (Primitive::Cylinder { r: 1.9, h: 14.4 }, DVec3::new(12.1, 15.2, 6.0), 0.4),
    ] {
        let c = turned(&mut k, what, at, turn);
        b = k.boolean(b, c, BoolOp::Union).unwrap().body;
    }
    let e = nearest(&k, b, DVec3::new(0.0, 23.547579, 3.237698));
    b = k.fillet(b, &[e], 1.1).unwrap().body;
    let was = balls(&mut k, b, 6.7);
    let e = nearest(&k, b, DVec3::new(24.88115, 29.8, 6.5));
    let o = k.fillet(b, &[e], 0.7).unwrap().body;
    let now = balls(&mut k, o, 6.7);
    assert!(was > 100.0 && (now - was).abs() < 1e-6 * was, "{now} for {was}");
    let (v, m) = (k.mass(o).unwrap(), drawn(&mut k, o));
    assert!(!v.about && (v.volume - m).abs() < 3.0, "{} drawn {m}", v.volume);
}

/// A dent of a mirrored body whose seam runs up to the pole: a round elsewhere kept the seam on one side of the dent only,
/// and the edge at the pole went. The dent lost 12 mm2 of 138, and the body was 23 mm3 too large.
#[test]
fn a_dent_keeps_its_edge_at_the_pole() {
    let mut k = OgeomSession::new();
    let mut b = k.primitive(&Primitive::Box { dx: 35.7, dy: 29.3, dz: 13.5 }, &Frame3::WORLD).unwrap().body;
    for (what, at, turn, op) in [
        (Primitive::Box { dx: 14.4, dy: 13.4, dz: 12.8 }, DVec3::new(21.6, 17.9, 5.9), 0.0, BoolOp::Subtract),
        (Primitive::Sphere { r: 4.7 }, DVec3::new(10.5, 22.4, 1.2), 0.4, BoolOp::Subtract),
        (Primitive::Sphere { r: 5.0 }, DVec3::new(17.1, 22.6, 4.4), 0.8, BoolOp::Union),
    ] {
        let c = turned(&mut k, what, at, turn);
        b = k.boolean(b, c, op).unwrap().body;
    }
    let (n, c) = (DVec3::new(-0.0262957071220608, 0.50217391410859, 0.864366759990115), DVec3::new(19.6, 23.5, 6.9));
    let flip = DMat4::from_mat3(glam::DMat3::from_cols(DVec3::X - 2.0 * n.x * n, DVec3::Y - 2.0 * n.y * n, DVec3::Z - 2.0 * n.z * n));
    b = k.transform(b, &(DMat4::from_translation(c) * flip * DMat4::from_translation(-c))).unwrap().body;
    let was = balls(&mut k, b, 4.7);
    for (mid, r) in [(DVec3::new(35.657122, 18.718853, 11.10945), 1.9), (DVec3::new(0.093401, 12.866301, 10.429808), 1.8)] {
        let e = nearest(&k, b, mid);
        b = k.fillet(b, &[e], r).unwrap().body;
        let now = balls(&mut k, b, 4.7);
        assert!(was > 100.0 && (now - was).abs() < 1e-6 * was, "{r}: {now} for {was}");
        let (v, m) = (k.mass(b).unwrap(), drawn(&mut k, b));
        assert!(!v.about && (v.volume - m).abs() < 3.0, "{r}: {} drawn {m}", v.volume);
    }
}

/// A body and its mirror image have one volume. A ball's face that goes over its pole was held to be one whose sides
/// nobody can tell, and where asking the solid did not help either the whole body was weighed by a coarse mesh.
#[test]
fn a_mirrored_body_weighs_the_same() {
    let mirror = DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0));
    let mut all = 0;
    for turn in [0.0, 0.4, 0.8] {
        for twice in [false, true] {
            for n in 0..5 {
                for a in [-4.8f64, 2.0, 4.8] {
                    let told = format!("turned {turn}, mirrored before {twice}, side {n} by {a}");
                    let mut k = OgeomSession::new();
                    let b = k.primitive(&Primitive::Box { dx: 24.6, dy: 23.3, dz: 13.3 }, &Frame3::WORLD).unwrap().body;
                    let at = DVec3::new(2.9, 8.5, 10.2);
                    let c = k.primitive(&Primitive::Sphere { r: 5.3 }, &Frame3 { origin: at, ..Frame3::WORLD }).unwrap().body;
                    let c = k.transform(c, &(DMat4::from_translation(at) * DMat4::from_rotation_z(turn) * DMat4::from_translation(-at))).unwrap().body;
                    let mut b = k.boolean(b, c, BoolOp::Union).unwrap().body;
                    if twice {
                        b = k.transform(b, &mirror).unwrap().body;
                    }
                    let side: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| { let i = k.face_info(*f).unwrap(); i.kind == SurfaceKind::Plane && i.normal.z.abs() < 0.1 }).collect();
                    if n > 0 {
                        // (the side the ball stands out of cannot lean)
                        let Ok(d) = k.draft(b, &[side[n - 1]], &Frame3 { origin: DVec3::new(0.0, 0.0, 3.4), ..Frame3::WORLD }, DVec3::Z, a.to_radians()) else { continue };
                        b = d.body;
                    }
                    let m = k.transform(b, &mirror).unwrap().body;
                    let (p, q) = (k.mass(b).unwrap(), k.mass(m).unwrap());
                    assert!((p.volume - q.volume).abs() < 1e-9 * q.volume && !p.about && !q.about, "{told}: {} and {}", p.volume, q.volume);
                    all += 1;
                }
            }
        }
    }
    assert_eq!(all, 72);
}

/// The mirror image of a part of a rod had the length of its surface read at nine places of its border. One that turns back
/// between two of them ran out of it, the exact sum failed, and the body was weighed by a mesh.
#[test]
fn a_mirrored_rod_reaches_as_far_as_its_border() {
    let mirror = DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0));
    for (op, r, s, turn, lean, spin, off) in [
        (BoolOp::Intersect, 5.4906, 4.4264, 1.0645, 0.6217, 5.6906, 2.6311),
        (BoolOp::Subtract, 2.4498, 2.0884, 4.3814, 0.5054, 5.5654, 1.3687),
        (BoolOp::Intersect, 5.3584, 2.7105, 5.3272, 0.6571, 5.7672, 6.3071),
        (BoolOp::Intersect, 5.7496, 2.5274, 2.0589, 0.5619, 3.6799, 5.7589),
    ] {
        let mut k = OgeomSession::new();
        let rod = |k: &mut OgeomSession, r: f64| k.primitive(&Primitive::Cylinder { r, h: 40.0 }, &Frame3 { origin: DVec3::new(0.0, 0.0, -20.0), ..Frame3::WORLD }).unwrap().body;
        let (one, two) = (rod(&mut k, r), rod(&mut k, s));
        let place = DMat4::from_rotation_z(turn) * DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2 - lean) * DMat4::from_rotation_z(spin) * DMat4::from_translation(DVec3::X * off);
        let two = k.transform(two, &place).unwrap().body;
        let body = k.boolean(one, two, op).unwrap().body;
        let image = k.transform(body, &mirror).unwrap().body;
        let (p, q) = (k.mass(body).unwrap(), k.mass(image).unwrap());
        assert!(!p.about && !q.about && (p.volume - q.volume).abs() < 1e-9 * p.volume, "{op:?} {r} {s}: {} {} and {} {}", p.volume, p.about, q.volume, q.about);
    }
}
