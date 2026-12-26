//! Shell where only a part of a flat face is open: the wall beside the opening is as thick as the others, also where it leans.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DVec2, DVec3};
use std::f64::consts::PI;

/// A block 10 x 10 below and 5 high, `grown` times as wide above, its floor cut along y = 0.
fn block(k: &mut OgeomSession, grown: f64) -> BodyH {
    let up = (Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z }, vec![PSeg::Line { a: DVec2::ZERO, b: DVec2::new(0.0, 5.0), tag: 1 }]);
    let c = [DVec2::new(-5.0, -5.0), DVec2::new(5.0, -5.0), DVec2::new(5.0, 5.0), DVec2::new(-5.0, 5.0)];
    let outer = (0..4).map(|i| PSeg::Line { a: c[i], b: c[(i + 1) % 4], tag: i as u32 + 1 }).collect();
    let b = k.sweep(&Frame3::WORLD, &[PRegion { outer, holes: vec![] }], &up, &SweepHow { scales: vec![(1.0, grown)], ..Default::default() }).unwrap().body;
    halved(k, b)
}

fn halved(k: &mut OgeomSession, b: BodyH) -> BodyH {
    let f = floor(k, b);
    k.split_faces_by(b, &f, &FaceCut::Plane(Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z })).unwrap().body
}

fn floor(k: &OgeomSession, b: BodyH) -> Vec<FaceH> {
    k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().normal.z < -0.99).collect()
}

/// By Simpson's rule, exact for what is a square of the height.
fn over(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    (b - a) / 6.0 * (f(a) + 4.0 * f((a + b) / 2.0) + f(b))
}

#[test]
fn an_opening_follows_walls_that_lean() {
    // half as wide a hollow at each height as the block, less the wall as it is met there
    for grown in [2.0, 1.4, 0.7, 0.5] {
        let mut k = OgeomSession::new();
        let b = block(&mut k, grown);
        let lean = (grown - 1.0) * 5.0 / 5.0;
        let slant = (1.0 + lean * lean).sqrt();
        for t in [0.5, 1.0] {
            let half = |z: f64| 5.0 + lean * z;
            let (inside, outside) = (|z: f64| half(z) - t * slant, |z: f64| half(z) + t * slant);
            let f = floor(&k, b);
            // the wall goes on straight for its thickness: it is that much nearer to the outside there
            let beside = k.shell_beside_opening(b, &f[..1], t).unwrap().unwrap();
            assert!((beside - t * (1.0 - lean / slant)).abs() < 1e-9, "{grown} {t}: {beside}");
            assert_eq!(k.shell_beside_opening(b, &f, t).unwrap(), None);
            for (way, want) in [
                (t, over(0.0, 5.0, |z| 4.0 * half(z).powi(2)) - over(t, 5.0 - t, |z| 4.0 * inside(z).powi(2)) - over(0.0, t, |z| 2.0 * inside(z).powi(2))),
                (-t, over(-t, 5.0 + t, |z| 4.0 * outside(z).powi(2)) - over(0.0, 5.0, |z| 4.0 * half(z).powi(2)) - over(-t, 0.0, |z| 2.0 * half(z).powi(2))),
            ] {
                let o = k.shell_following(b, &f[..1], way).unwrap_or_else(|e| panic!("{grown} {way}: {e}")).body;
                let is = k.mass(o).unwrap().volume;
                assert!((is - want).abs() < 1e-6, "{grown} {way}: {is} for {want}");
                assert_eq!(k.check(o).unwrap(), Vec::<String>::new(), "{grown} {way}");
            }
        }
    }
}

#[test]
fn an_opening_follows_a_cone() {
    for (r1, r2) in [(5.0, 8.0), (8.0, 5.0)] {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Cone { r1, r2, h: 6.0 }, &Frame3::WORLD).unwrap().body;
        let b = halved(&mut k, b);
        let lean: f64 = (r2 - r1) / 6.0;
        let (t, slant) = (0.8, (1.0 + lean * lean).sqrt());
        let inside = |z: f64| r1 + lean * z - t * slant;
        let want = PI * (over(0.0, 6.0, |z| (r1 + lean * z).powi(2)) - over(t, 6.0 - t, |z| inside(z).powi(2)) - over(0.0, t, |z| inside(z).powi(2) / 2.0));
        let f = floor(&k, b);
        assert!((k.shell_beside_opening(b, &f[..1], t).unwrap().unwrap() - t * (1.0 - lean / slant)).abs() < 1e-9);
        let o = k.shell_following(b, &f[..1], t).unwrap().body;
        let is = k.mass(o).unwrap().volume;
        assert!((is - want).abs() < 1e-5 * want, "{is} for {want}");
        assert_eq!(k.check(o).unwrap(), Vec::<String>::new());
    }
}

/// Upright walls, and an opening that no wall is beside: nothing to follow.
#[test]
fn elsewhere_every_wall_is_as_thick_as_asked() {
    let mut k = OgeomSession::new();
    let b = block(&mut k, 1.0);
    let f = floor(&k, b);
    assert_eq!(k.shell_beside_opening(b, &f[..1], 1.0).unwrap(), None);
    let b = k.primitive(&Primitive::Cone { r1: 5.0, r2: 8.0, h: 6.0 }, &Frame3::WORLD).unwrap().body;
    let f = floor(&k, b);
    let b = k.split_faces(b, &f, &Frame3::WORLD, &[vec![PSeg::Circle { c: DVec2::ZERO, r: 2.0, tag: 9 }]], Some(DVec3::Z)).unwrap().body;
    let f = floor(&k, b);
    let middle = f.into_iter().min_by(|a, b| k.face_info(*a).unwrap().area.total_cmp(&k.face_info(*b).unwrap().area)).unwrap();
    assert_eq!(k.shell_beside_opening(b, &[middle], 0.8).unwrap(), None);
}

/// A turned bar, whose divided walls are moved as whole ones for it: its floor opened by halves loses as much as opened at once.
#[test]
fn an_opening_follows_turned_walls() {
    let mut k = OgeomSession::new();
    let up = (Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z }, vec![PSeg::Line { a: DVec2::ZERO, b: DVec2::new(0.0, 10.8), tag: 1 }]);
    let c = [DVec2::new(-1.8, -1.2), DVec2::new(1.8, -1.2), DVec2::new(1.8, 1.2), DVec2::new(-1.8, 1.2)];
    let outer = (0..4).map(|i| PSeg::Line { a: c[i], b: c[(i + 1) % 4], tag: i as u32 + 1 }).collect();
    let b = k.sweep(&Frame3::WORLD, &[PRegion { outer, holes: vec![] }], &up, &SweepHow { twist: 177.4f64.to_radians(), ..Default::default() }).unwrap().body;
    let all = k.faces(b).unwrap();
    let b = k.split_faces_by(b, &all, &FaceCut::Plane(Frame3 { origin: DVec3::new(0.0, -0.65, 0.0), x: DVec3::X, y: DVec3::Z })).unwrap().body;
    let f = floor(&k, b);
    let mut left = |open: &[FaceH]| {
        let o = if open.len() == 1 { k.shell_following(b, open, 0.3) } else { k.shell(b, open, 0.3) }.unwrap().body;
        assert_eq!(k.check(o).unwrap(), Vec::<String>::new());
        k.mass(o).unwrap().volume
    };
    let (none, both) = (left(&[]), left(&f));
    let by_halves = 2.0 * none - left(&f[..1]) - left(&f[1..]);
    assert!((by_halves - (none - both)).abs() < 1e-4, "{by_halves} for {}", none - both);
}
