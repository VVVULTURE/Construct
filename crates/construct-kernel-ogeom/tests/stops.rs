//! What a stop asked for from another thread does to turning a mesh into a solid.

use construct_geom::KernelSession;
use construct_kernel_ogeom::{OgeomSession, Stop};
use glam::DVec3;
use std::time::{Duration, Instant};

/// A ball of `n` rings of `2 n` corners.
fn ball(n: usize) -> (Vec<DVec3>, Vec<[usize; 3]>) {
    let round = 2 * n;
    let mut at = vec![DVec3::Z * 50.0, DVec3::NEG_Z * 50.0];
    for i in 1..n {
        let (s, c) = (i as f64 / n as f64 * std::f64::consts::PI).sin_cos();
        for k in 0..round {
            let (y, x) = (k as f64 / round as f64 * std::f64::consts::TAU).sin_cos();
            at.push(DVec3::new(x * s, y * s, c) * 50.0);
        }
    }
    let of = |i: usize, k: usize| 2 + (i - 1) * round + k % round;
    let mut t = vec![];
    for k in 0..round {
        t.push([0, of(1, k), of(1, k + 1)]);
        t.push([1, of(n - 1, k + 1), of(n - 1, k)]);
        for i in 1..n - 1 {
            t.push([of(i, k), of(i + 1, k), of(i + 1, k + 1)]);
            t.push([of(i, k), of(i + 1, k + 1), of(i, k + 1)]);
        }
    }
    (at, t)
}

/// How long it goes on after it was asked to stop, once `after`; none if it was done before.
fn late(at: &[DVec3], t: &[[usize; 3]], merge: bool, after: Duration) -> Option<Duration> {
    let stop = Stop::default();
    std::thread::scope(|s| {
        let work = s.spawn(|| stop.over(|| (OgeomSession::new().mesh_to_brep(at, t, merge).is_ok(), Instant::now())));
        std::thread::sleep(after);
        let asked = Instant::now();
        stop.stop();
        let (made, end) = work.join().unwrap();
        (!made).then(|| end.saturating_duration_since(asked))
    })
}

#[test]
fn a_mesh_on_its_way_to_a_solid_can_be_stopped() {
    let (at, t) = ball(60);
    // asked before it begins: refused, and the session goes on working afterwards
    let stop = Stop::default();
    stop.stop();
    let mut k = OgeomSession::new();
    assert!(stop.over(|| k.mesh_to_brep(&at, &t, false)).is_err());
    let (at, t) = ball(6);
    let out = k.mesh_to_brep(&at, &t, false).unwrap();
    assert_eq!(k.faces(out.body).unwrap().len(), t.len());
}

/// Where the time goes, and how late a stop comes: for `--ignored --nocapture`.
#[test]
#[ignore]
fn how_late_a_stop_is() {
    let (at, t) = ball(270);
    for merge in [false, true] {
        let from = Instant::now();
        OgeomSession::new().mesh_to_brep(&at, &t, merge).unwrap();
        let whole = from.elapsed();
        println!("{} triangles, merged {merge}: {:.2} s", t.len(), whole.as_secs_f64());
        for part in 1..10 {
            let after = whole * part / 10;
            println!("  asked at {:.2} s: {:?}", after.as_secs_f64(), late(&at, &t, merge, after).map(|d| d.as_secs_f64()));
        }
    }
}

/// Where the time goes when a face takes many holes: for `--ignored --nocapture`.
#[test]
#[ignore]
fn how_long_many_holes_take() {
    use construct_geom::*;
    for n in [8usize, 12, 16] {
        let mut k = OgeomSession::new();
        let flat = Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Y };
        let side = 5.0 * n as f64;
        let plate = k.primitive(&Primitive::Box { dx: side, dy: side, dz: 4.0 }, &flat).unwrap().body;
        let regions: Vec<PRegion> = (0..n * n).map(|i| PRegion { outer: vec![PSeg::Circle { c: glam::DVec2::new((i % n) as f64 * 5.0 + 2.5, (i / n) as f64 * 5.0 + 2.5), r: 1.5, tag: i as u32 }], holes: vec![] }).collect();
        let t = Instant::now();
        let pins = k.extrude(&flat, &regions, -1.0, 5.0).unwrap().body;
        let made = t.elapsed();
        let t = Instant::now();
        let out = k.boolean(plate, pins, BoolOp::Subtract).unwrap().body;
        let cut = t.elapsed();
        let t = Instant::now();
        k.mass(out).unwrap();
        let mass = t.elapsed();
        let t = Instant::now();
        k.check(out).unwrap();
        let check = t.elapsed();
        let t = Instant::now();
        k.tessellate(out, Default::default()).unwrap();
        println!("{}: extrude {made:.2?}, boolean {cut:.2?}, mass {mass:.2?}, check {check:.2?}, mesh {:.2?}", n * n, t.elapsed());
    }
}
