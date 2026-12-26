//! Hollowing bodies whose walls were divided by Split Face, and walls that close round themselves: the pieces of one wall
//! are moved as the one wall they are, so the hollow is the one of the body that was not divided.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DVec2, DVec3};
use std::f64::consts::PI;

struct Bar {
    square: bool,
    big: f64,
    long: f64,
    twist: f64,
    scale: f64,
    /// Across at this height.
    level: Option<f64>,
    /// By a circle seen from above: its middle and radius.
    circle: Option<([f64; 2], f64)>,
}

impl Bar {
    fn made(&self, k: &mut OgeomSession) -> BodyH {
        let up = (Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z }, vec![PSeg::Line { a: DVec2::ZERO, b: DVec2::new(0.0, self.long), tag: 1 }]);
        let (x, y) = (self.big, self.big * 0.8);
        let c = [DVec2::new(-x, -y), DVec2::new(x, -y), DVec2::new(x, y), DVec2::new(-x, y)];
        let outer = if self.square { (0..4).map(|i| PSeg::Line { a: c[i], b: c[(i + 1) % 4], tag: i as u32 + 1 }).collect() } else { vec![PSeg::Circle { c: DVec2::ZERO, r: self.big, tag: 1 }] };
        k.sweep(&Frame3::WORLD, &[PRegion { outer, holes: vec![] }], &up, &SweepHow { twist: self.twist.to_radians(), scales: vec![(1.0, self.scale)], ..Default::default() }).unwrap().body
    }

    fn divided(&self, k: &mut OgeomSession, mut b: BodyH) -> BodyH {
        if let Some(z) = self.level {
            let walls = walls(k, b);
            b = k.split_faces_by(b, &walls, &FaceCut::Plane(Frame3 { origin: DVec3::new(0.0, 0.0, z), ..Frame3::WORLD })).unwrap().body;
        }
        if let Some((at, r)) = self.circle {
            let walls = walls(k, b);
            b = k.split_faces(b, &walls, &Frame3::WORLD, &[vec![PSeg::Circle { c: DVec2::from(at), r, tag: 9 }]], Some(DVec3::Z)).unwrap_or_else(|e| panic!("circle at {at:?}: {e}")).body;
        }
        b
    }
}

fn walls(k: &OgeomSession, b: BodyH) -> Vec<FaceH> {
    k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().normal.z.abs() < 0.99).collect()
}

fn top(k: &OgeomSession, b: BodyH) -> Vec<FaceH> {
    k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().normal.z > 0.99).collect()
}

/// A round bar turned about its own axis is still a round bar, on a wall that closes round itself.
#[test]
fn a_turned_round_bar_is_hollowed() {
    let mut k = OgeomSession::new();
    let b = Bar { square: false, big: 3.0, long: 12.0, twist: 40.0, scale: 1.0, level: None, circle: None }.made(&mut k);
    for (open, floors) in [(vec![], 2.0), (top(&k, b), 1.0)] {
        let o = k.shell(b, &open, 0.5).unwrap().body;
        let want = PI * (9.0 * 12.0 - 2.5 * 2.5 * (12.0 - 0.5 * floors));
        let is = k.mass(o).unwrap().volume;
        assert!((is - want).abs() < 1e-3 * want, "{is} for {want}");
        assert_eq!(k.check(o).unwrap(), Vec::<String>::new());
    }
}

#[test]
fn a_divided_wall_is_hollowed_as_the_whole_one() {
    let bar = |square, big, long, twist, scale, level, circle| Bar { square, big, long, twist, scale, level, circle };
    for (n, (bar, thick, open)) in [
        // a cone in two parts, cut over its seam, beside it and across from it
        (bar(false, 3.0, 12.0, 0.0, 1.3, Some(5.0), Some(([3.0, 0.5], 1.5))), 0.5, false),
        (bar(false, 3.0, 12.0, 0.0, 1.3, Some(5.0), Some(([-3.0, 0.5], 1.5))), 0.5, false),
        // a piece that lies over the seam, whose neighbours tell its place a turn over
        (bar(false, 3.1, 16.74, 0.0, 0.7, None, Some(([2.4, -1.44], 2.51))), 0.221, false),
        // turned round walls
        (bar(false, 3.0, 12.0, 40.0, 1.0, Some(5.0), None), 0.5, false),
        (bar(false, 3.0, 12.0, 40.0, 1.3, Some(5.0), Some(([3.0, 0.5], 1.5))), 0.5, false),
        // turned square ones, where a corner of the cut lies lower than the floor is thick
        (bar(true, 1.64, 11.83, -174.62, 0.59, None, Some(([-0.37, -0.11], 2.09))), 0.366, false),
        (bar(true, 2.05, 16.59, 130.86, 1.0, None, Some(([1.45, -0.39], 3.73))), 0.984, true),
        (bar(true, 1.67, 11.88, -75.96, 1.0, None, Some(([-0.54, -2.08], 0.75))), 0.551, false),
    ]
    .into_iter()
    .enumerate()
    {
        let mut k = OgeomSession::new();
        let b = bar.made(&mut k);
        let d = bar.divided(&mut k, b);
        assert!(k.faces(d).unwrap().len() > k.faces(b).unwrap().len(), "{n}");
        let mut hollow = |b| {
            let open = if open { top(&k, b) } else { vec![] };
            let o = k.shell(b, &open, thick).unwrap_or_else(|e| panic!("{n}: {e}")).body;
            assert_eq!(k.check(o).unwrap(), Vec::<String>::new(), "{n}");
            k.mass(o).unwrap().volume
        };
        let (whole, parts) = (hollow(b), hollow(d));
        assert!((whole - parts).abs() < 1e-3 * whole, "{n}: {parts} for {whole}");
    }
}
