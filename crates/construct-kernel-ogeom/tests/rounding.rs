//! Rounds of every kind against volumes worked out by hand.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DVec2, DVec3};
use std::f64::consts::{FRAC_PI_2, PI};

fn plate(k: &mut OgeomSession) -> BodyH {
    k.primitive(&Primitive::Box { dx: 40.0, dy: 30.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body
}

fn edges(k: &OgeomSession, b: BodyH, is: impl Fn(&EdgeInfo) -> bool) -> Vec<EdgeH> {
    k.edges(b).unwrap().into_iter().filter(|e| is(&k.edge_info(*e).unwrap())).collect()
}

fn made(k: &mut OgeomSession, b: BodyH, sets: &[(Vec<EdgeH>, EdgeRound)], rolling: bool) -> f64 {
    let sets: Vec<RoundSet> = sets.iter().map(|(e, h)| RoundSet { edges: e.clone(), how: *h, flip: false }).collect();
    let o = k.round_edges(b, &sets, rolling).unwrap().body;
    assert!(k.check(o).unwrap().is_empty(), "{:?}", k.check(o));
    let m = k.tessellate(o, Quality { chord: 0.005, angle: 0.03 }).unwrap();
    let v = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
    let meshed = m.indices.chunks(3).map(|t| v(t[0]).dot(v(t[1]).cross(v(t[2])))).sum::<f64>() / 6.0;
    let v = k.mass(o).unwrap().volume;
    assert!((meshed / v - 1.0).abs() < 1e-3, "{meshed} {v}");
    v
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6 * b, "{a} for {b}");
}

/// What a ball of radius `r` leaves out between two faces whose normals are `turn` apart.
fn corner(r: f64, turn: f64) -> f64 {
    r * r * ((turn / 2.0).tan() - turn / 2.0)
}

#[test]
fn sets_of_edges_have_sizes_of_their_own() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let along = |y: f64| move |e: &EdgeInfo| e.mid.z > 9.9 && (e.mid.y - y).abs() < 0.1;
    let (one, two) = (edges(&k, b, along(0.0)), edges(&k, b, along(30.0)));
    let v = made(&mut k, b, &[(one.clone(), EdgeRound::Ball(2.0)), (two.clone(), EdgeRound::Ball(5.0))], false);
    near(v, 12000.0 - 40.0 * (corner(2.0, FRAC_PI_2) + corner(5.0, FRAC_PI_2)));
    // where three of different radius meet: between what the least and the largest would leave
    let up = edges(&k, b, |e| (e.start.z - e.end.z).abs() > 5.0);
    let of = |k: &mut OgeomSession, a: f64, c: f64, d: f64| made(k, b, &[(one.clone(), EdgeRound::Ball(a)), (edges(k, b, |e| e.mid.z > 9.9 && !along(0.0)(e)), EdgeRound::Ball(c)), (up.clone(), EdgeRound::Ball(d))], false);
    let (small, mixed, large) = (of(&mut k, 1.0, 1.0, 1.0), of(&mut k, 1.0, 2.0, 3.0), of(&mut k, 3.0, 3.0, 3.0));
    assert!(large < mixed && mixed < small, "{large} {mixed} {small}");
}

#[test]
fn a_chord_length_makes_the_radius() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let e = edges(&k, b, |e| e.mid.z > 9.9 && e.mid.y < 0.1);
    let v = made(&mut k, b, &[(e.clone(), EdgeRound::Chord(8f64.sqrt()))], false);
    near(v, 12000.0 - 40.0 * corner(2.0, FRAC_PI_2));
    // the two blunt edges of a chamfer, a quarter turn between them both together
    let c = k.chamfer(b, &e, 6.0).unwrap().body;
    let e = edges(&k, c, |e| (e.start.x - e.end.x).abs() > 30.0 && e.mid.y < 6.1 && e.mid.z > 3.9);
    assert_eq!(e.len(), 2);
    let r = 1.0 / (2.0 * (PI / 8.0).sin());
    let v = made(&mut k, c, &[(e, EdgeRound::Chord(1.0))], false);
    near(v, 12000.0 - 40.0 * 18.0 - 80.0 * corner(r, PI / 4.0));
}

#[test]
fn two_distances_make_an_ellipse_or_a_conic() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let e = edges(&k, b, |e| e.mid.z > 9.9 && e.mid.y < 0.1);
    let v = made(&mut k, b, &[(e.clone(), EdgeRound::Sides { near: 3.0, far: 5.0, rho: None })], false);
    near(v, 12000.0 - 40.0 * 15.0 * (1.0 - PI / 4.0));
    // half way is a parabola, which leaves a third of the triangle
    let v = made(&mut k, b, &[(e.clone(), EdgeRound::Sides { near: 3.0, far: 5.0, rho: Some(0.5) })], false);
    near(v, 12000.0 - 40.0 * 15.0 / 2.0 / 3.0);
    // round a slot the same distance stays on the same side: 3 on the top, 1.5 down the wall
    let v = |x: f64, y: f64| DVec2::new(x, y);
    let outer = vec![
        PSeg::Line { a: v(-10.0, -5.0), b: v(10.0, -5.0), tag: 1 },
        PSeg::Arc { c: v(10.0, 0.0), r: 5.0, a0: -FRAC_PI_2, a1: FRAC_PI_2, tag: 2 },
        PSeg::Line { a: v(10.0, 5.0), b: v(-10.0, 5.0), tag: 3 },
        PSeg::Arc { c: v(-10.0, 0.0), r: 5.0, a0: FRAC_PI_2, a1: 3.0 * FRAC_PI_2, tag: 4 },
    ];
    let slot = k.extrude(&Frame3::WORLD, &[PRegion { outer, holes: vec![] }], 0.0, 6.0).unwrap().body;
    let rim = edges(&k, slot, |e| e.start.z > 5.9 && e.end.z > 5.9);
    let area = 200.0 + 25.0 * PI;
    let less = |top: f64, wall: f64| {
        let a = top * wall * (1.0 - PI / 4.0);
        // the middle of it from the wall, by the way round an end
        let c = top * (0.5 - PI / 4.0 * (1.0 - 4.0 / (3.0 * PI))) / (1.0 - PI / 4.0);
        a * (40.0 + 2.0 * PI * (5.0 - c))
    };
    for flip in [false, true] {
        let o = k.round_edges(slot, &[RoundSet { edges: rim.clone(), how: EdgeRound::Sides { near: 3.0, far: 1.5, rho: None }, flip }], false).unwrap().body;
        let v = k.mass(o).unwrap().volume;
        let (a, b) = (6.0 * area - less(3.0, 1.5), 6.0 * area - less(1.5, 3.0));
        assert!((v - a).abs() < 1e-3 || (v - b).abs() < 1e-3, "{v} for {a} or {b}");
    }
}

/// Where rounds meet at a step's inside corner the ball can roll through: another shape, whole too.
#[test]
fn a_ball_rolls_through_a_corner() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let t = k.primitive(&Primitive::Box { dx: 20.0, dy: 15.0, dz: 10.0 }, &Frame3 { origin: DVec3::new(20.0, 15.0, 5.0), x: DVec3::X, y: DVec3::Y }).unwrap().body;
    let l = k.boolean(b, t, BoolOp::Subtract).unwrap().body;
    let c = DVec3::new(20.0, 15.0, 10.0);
    let e = edges(&k, l, |e| [e.start, e.end].iter().any(|p| p.distance(c) < 1e-6));
    assert_eq!(e.len(), 3);
    let (set, roll) = (made(&mut k, l, &[(e.clone(), EdgeRound::Ball(2.0))], false), made(&mut k, l, &[(e, EdgeRound::Ball(2.0))], true));
    assert!((set - roll).abs() < 5.0, "{set} {roll}");
    println!("{set} {roll}");
    let e = edges(&k, b, |_| true);
    let (set, roll) = (made(&mut k, b, &[(e.clone(), EdgeRound::Ball(2.0))], false), made(&mut k, b, &[(e, EdgeRound::Ball(2.0))], true));
    near(set, roll);
}
