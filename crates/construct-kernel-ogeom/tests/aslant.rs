//! Rings divided where they turn away from a direction that is neither along their axis nor square to it.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::DVec3;

fn towards(deg: f64, round: f64) -> DVec3 {
    let (a, r) = (deg.to_radians(), round.to_radians());
    DVec3::new(a.sin() * r.cos(), a.sin() * r.sin(), a.cos())
}

/// Divides and gives the areas before and behind; every piece looks one way all over (but for a mesh point beside the line), and the body is what it was.
fn divided(k: &mut OgeomSession, b: BodyH, dir: DVec3, why: &str) -> [f64; 2] {
    let was = k.mass(b).unwrap();
    let o = k.split_silhouette(b, dir).unwrap_or_else(|e| panic!("{why}: {e}"));
    let now = k.mass(o.body).unwrap();
    assert!((now.volume - was.volume).abs() < 1e-6 * was.volume && (now.area - was.area).abs() < 1e-6 * was.area, "{why}: {now:?} was {was:?}");
    assert_eq!(k.check(o.body).unwrap(), Vec::<String>::new(), "{why}");
    let m = k.tessellate(o.body, Quality::default()).unwrap();
    let mut sides = [0.0; 2];
    for (f, h) in m.faces.iter().enumerate() {
        let info = k.face_info(*h).unwrap();
        if info.kind != SurfaceKind::Torus {
            continue;
        }
        let looks: Vec<f64> = m.indices.chunks(3).zip(&m.tri_face).filter(|t| *t.1 as usize == f).flat_map(|t| t.0).map(|i| DVec3::from(m.normals[*i as usize].map(f64::from)).dot(dir)).collect();
        let (lo, hi) = looks.iter().fold((1.0f64, -1.0f64), |(lo, hi), n| (lo.min(*n), hi.max(*n)));
        assert!(lo > -0.02 || hi < 0.02, "{why}: a piece looks both ways, {lo} to {hi}");
        sides[(hi < 0.02) as usize] += info.area;
    }
    sides
}

/// A whole ring looks as much one way as the other.
#[test]
fn a_ring_seen_aslant() {
    for (deg, round) in [(5.0, 0.0), (30.0, 70.0), (45.0, 200.0), (75.0, 135.0), (88.0, 10.0), (130.0, 45.0)] {
        for (major, minor) in [(16.0, 6.0), (10.0, 1.0), (10.0, 9.0)] {
            let mut k = OgeomSession::new();
            let b = k.primitive(&Primitive::Torus { major, minor }, &Frame3::WORLD).unwrap().body;
            let half = 2.0 * std::f64::consts::PI.powi(2) * major * minor;
            let is = divided(&mut k, b, towards(deg, round), &format!("{major} {minor} at {deg}"));

            assert!((is[0] - half).abs() < 1e-5 * half && (is[1] - half).abs() < 1e-5 * half, "{major} {minor} at {deg}: {is:?} for {half}");
        }
    }
}

/// Cut, bored and turned rings.
#[test]
fn a_ring_that_was_cut() {
    for (n, (deg, round)) in [(20.0, 15.0), (50.0, 100.0), (70.0, 250.0)].into_iter().enumerate() {
        for tool in 0..3 {
            let mut k = OgeomSession::new();
            let z = towards(25.0 * n as f64, 40.0);
            let x = z.any_orthonormal_vector();
            let b = k.primitive(&Primitive::Torus { major: 16.0, minor: 6.0 }, &Frame3 { origin: DVec3::new(3.0, 4.0, 5.0), x, y: z.cross(x) }).unwrap().body;
            let t = match tool {
                0 => k.primitive(&Primitive::Box { dx: 40.0, dy: 40.0, dz: 80.0 }, &Frame3::WORLD.translated(DVec3::new(3.0, 4.0, -30.0))),
                1 => k.primitive(&Primitive::Box { dx: 80.0, dy: 80.0, dz: 40.0 }, &Frame3::WORLD.translated(DVec3::new(-40.0, -40.0, 7.0))),
                _ => k.primitive(&Primitive::Cylinder { r: 4.0, h: 80.0 }, &Frame3::WORLD.translated(DVec3::new(18.0, 6.0, -40.0))),
            }.unwrap().body;
            let b = k.boolean(b, t, BoolOp::Subtract).unwrap().body;
            let is = divided(&mut k, b, towards(deg, round), &format!("tool {tool} way {n}"));
            assert!(is[0] > 1.0 && is[1] > 1.0, "tool {tool} way {n}: {is:?}");
        }
    }
}

/// Planes in every direction through a ring: the line lies where the plane does, all of it, and nearly always leaves two
/// faces, wherever its own seams run. Up to 0.1.0.260 two of three such cuts were wrong, and nothing was said.
#[test]
fn a_ring_cut_by_planes() {
    let mut n = 8_123_177u64;
    let mut d = |lo: f64, hi: f64| {
        n ^= n << 13;
        n ^= n >> 7;
        n ^= n << 17;
        lo + (hi - lo) * ((n >> 11) as f64 / (1u64 << 53) as f64)
    };
    let mut in_two = 0;
    for case in 0..60 {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Torus { major: 16.0, minor: 6.0 }, &Frame3::WORLD).unwrap().body;
        let z = match case % 4 {
            0 => DVec3::Z,
            1 => DVec3::new(d(-1.0, 1.0), d(-1.0, 1.0), 0.0),
            2 => DVec3::new(d(-0.2, 0.2), d(-0.2, 0.2), 1.0),
            _ => DVec3::new(d(-1.0, 1.0), d(-1.0, 1.0), d(-1.0, 1.0)),
        }
        .normalize();
        let (o, x) = (z * d(-5.0, 5.0), z.any_orthonormal_vector());
        let was = k.mass(b).unwrap();
        let all = k.faces(b).unwrap();
        let r = k.split_faces_by(b, &all, &FaceCut::Plane(Frame3 { origin: o, x, y: z.cross(x) })).unwrap_or_else(|e| panic!("{case}: {e}")).body;
        assert_eq!(k.check(r).unwrap(), Vec::<String>::new(), "{case}");
        let now = k.mass(r).unwrap();
        assert!((now.area - was.area).abs() < 1e-6 * was.area && (now.volume - was.volume).abs() < 1e-6 * was.volume, "{case}");
        let m = k.tessellate(r, Quality::default()).unwrap();
        let mut sides = [0; 2];
        for f in 0..m.faces.len() {
            let off: Vec<f64> = m.indices.chunks(3).zip(&m.tri_face).filter(|t| *t.1 as usize == f).flat_map(|t| t.0).map(|i| (DVec3::from(m.positions[*i as usize].map(f64::from)) - o).dot(z)).collect();
            let (lo, hi) = off.iter().fold((0.0f64, 0.0f64), |(a, b), x| (a.min(*x), b.max(*x)));
            // (a point of the mesh may stand beside the line by the height of a chord)
            assert!(lo > -0.2 || hi < 0.2, "{case}: a face from {lo} to {hi}, plane {z} at {o}");
            sides[(hi < 0.2) as usize] += 1;
        }
        in_two += (sides == [1, 1]) as usize;
        // (now and then a side keeps a line where a seam of the ring runs)
        assert!(sides[0] >= 1 && sides[1] >= 1 && sides[0] + sides[1] <= 4, "{case}: {sides:?}, plane {z} at {o}");
    }
    assert!(in_two >= 56, "{in_two}");
}

/// Planes in every direction through pointed and blunt cones: none is refused, each piece lies on one side of the plane, and
/// nothing is lost. Up to 0.1.0.260 most of those that cross a rim were refused, for a millionth of a millimetre.
#[test]
fn a_cone_cut_by_planes() {
    let mut n = 8_123_177u64;
    let mut d = |lo: f64, hi: f64| {
        n ^= n << 13;
        n ^= n >> 7;
        n ^= n << 17;
        lo + (hi - lo) * ((n >> 11) as f64 / (1u64 << 53) as f64)
    };
    for case in 0..60 {
        let mut k = OgeomSession::new();
        let (r1, r2) = if case % 3 == 0 { (10.0, 0.0) } else { (12.0, 5.0) };
        let b = k.primitive(&Primitive::Cone { r1, r2, h: 20.0 }, &Frame3::WORLD).unwrap().body;
        let z = DVec3::new(d(-1.0, 1.0), d(-1.0, 1.0), d(-1.0, 1.0)).normalize();
        let (o, x) = (DVec3::new(0.0, 0.0, 8.0) + z * d(-5.0, 5.0), z.any_orthonormal_vector());
        let was = k.mass(b).unwrap();
        let all = k.faces(b).unwrap();
        let r = k.split_faces_by(b, &all, &FaceCut::Plane(Frame3 { origin: o, x, y: z.cross(x) })).unwrap_or_else(|e| panic!("{case}: {e}")).body;
        assert_eq!(k.check(r).unwrap(), Vec::<String>::new(), "{case}");
        let now = k.mass(r).unwrap();
        assert!((now.area - was.area).abs() < 1e-6 * was.area && (now.volume - was.volume).abs() < 1e-6 * was.volume, "{case}");
        let m = k.tessellate(r, Quality::default()).unwrap();
        assert!(m.faces.len() > all.len(), "{case}");
        for f in 0..m.faces.len() {
            let off: Vec<f64> = m.indices.chunks(3).zip(&m.tri_face).filter(|t| *t.1 as usize == f).flat_map(|t| t.0).map(|i| (DVec3::from(m.positions[*i as usize].map(f64::from)) - o).dot(z)).collect();
            let (lo, hi) = off.iter().fold((0.0f64, 0.0f64), |(a, b), x| (a.min(*x), b.max(*x)));
            assert!(lo > -0.2 || hi < 0.2, "{case}: a face from {lo} to {hi}, plane {z} at {o}");
        }
    }
}
