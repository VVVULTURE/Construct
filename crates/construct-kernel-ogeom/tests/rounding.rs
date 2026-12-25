//! Rounds of every kind against volumes worked out by hand.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DMat4, DVec2, DVec3};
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

/// Both rims of a wall rounded or bevelled by half its width: nothing is left between.
#[test]
fn what_just_meets_leaves_no_ring() {
    let mut k = OgeomSession::new();
    let mut rod = |r: f64| k.primitive(&Primitive::Cylinder { r, h: 20.0 }, &Frame3::WORLD).unwrap().body;
    let (o, i) = (rod(10.0), rod(6.0));
    let t = k.boolean(o, i, BoolOp::Subtract).unwrap().body;
    let rims = edges(&k, t, |e| e.start.z > 19.9 && e.end.z > 19.9);
    let tube = 1280.0 * PI;
    let round = k.fillet(t, &rims, 2.0).unwrap();
    let bevel = k.chamfer(t, &rims, 2.0).unwrap();
    let steep = k.chamfer_asym(t, &rims, 2.0, ChamferSecond::Angle(FRAC_PI_2 / 2.0), false).unwrap();
    // (the middle of what is off is on both sides equally far from the middle of the wall)
    for (o, off) in [(round, 8.0 - 2.0 * PI), (bevel, 4.0), (steep, 4.0)] {
        near(k.mass(o.body).unwrap().volume, tube - 16.0 * PI * off);
        assert_eq!(k.faces(o.body).unwrap().len(), 5);
        assert!(k.check(o.body).unwrap().is_empty());
        assert!(o.lineage.faces.iter().all(|(_, p)| !p.is_empty()));
    }
}

/// The distances of an unequal chamfer keep to their sides all along.
#[test]
fn an_unequal_chamfer_does_not_change_sides() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let e = edges(&k, b, |e| e.mid.z > 9.9);
    let mut got = vec![];
    for flip in [false, true] {
        let o = k.chamfer_asym(b, &e, 1.0, ChamferSecond::Distance(3.0), flip).unwrap().body;
        assert!(k.check(o).unwrap().is_empty());
        got.push(k.mass(o).unwrap().volume);
    }
    // the top `a` smaller all round, which goes down by `d`
    let want = |a: f64, d: f64| 12000.0 - d * 1200.0 + d / 6.0 * (1200.0 + 4.0 * (40.0 - a) * (30.0 - a) + (40.0 - 2.0 * a) * (30.0 - 2.0 * a));
    let (x, y) = (want(1.0, 3.0), want(3.0, 1.0));
    let is = |v: f64, w: f64| (v - w).abs() < 1e-6 * w;
    assert!(is(got[0], x) && is(got[1], y) || is(got[0], y) && is(got[1], x), "{got:?} for {x} and {y}");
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

/// A box with all of its edges rounded, or only the upright ones and those below.
fn soft(x: f64, y: f64, z: f64, r: f64) -> f64 {
    let [x, y, z] = [x, y, z].map(|v| v - 2.0 * r);
    x * y * z + 2.0 * r * (x * y + y * z + x * z) + PI * r * r * (x + y + z) + 4.0 / 3.0 * PI * r * r * r
}

/// Walls as thick as the rounds or thicker have a sharp corner inside of them.
#[test]
fn walls_can_be_thicker_than_the_rounds() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let low = edges(&k, b, |e| e.mid.z < 9.9);
    let tray = k.fillet(b, &low, 2.0).unwrap().body;
    let all = edges(&k, b, |_| true);
    let round = k.fillet(b, &all, 2.0).unwrap().body;
    let half = soft(40.0, 30.0, 20.0, 2.0) / 2.0;
    let lid: Vec<FaceH> = k.faces(tray).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().centroid.z > 9.9).collect();
    let sound = |k: &mut OgeomSession, o: OpOut, v: f64, n: usize| {
        near(k.mass(o.body).unwrap().volume, v);
        assert!(k.check(o.body).unwrap().is_empty());
        assert_eq!(k.faces(o.body).unwrap().len(), n);
    };
    // inside there are the floor and four walls more, and a rim in place of the lid
    let n = k.faces(tray).unwrap().len();
    for t in [2.0, 2.5, 3.0] {
        let o = k.shell(tray, &lid, t).unwrap();
        sound(&mut k, o, half - (40.0 - 2.0 * t) * (30.0 - 2.0 * t) * (10.0 - t), n + 5);
    }
    let n = k.faces(round).unwrap().len();
    let o = k.shell(round, &[], 3.0).unwrap();
    sound(&mut k, o, soft(40.0, 30.0, 10.0, 2.0) - 34.0 * 24.0 * 4.0, n + 6);
    for d in [2.0, 3.0] {
        let o = k.offset_body(round, -d, false).unwrap();
        sound(&mut k, o, (40.0 - 2.0 * d) * (30.0 - 2.0 * d) * (10.0 - 2.0 * d), 6);
    }
    // the other way: rounds in inner corners, and walls round the outside
    let t = k.primitive(&Primitive::Box { dx: 20.0, dy: 30.0, dz: 5.0 }, &Frame3 { origin: DVec3::new(0.0, 0.0, 10.0), x: DVec3::X, y: DVec3::Y }).unwrap().body;
    let step = k.boolean(b, t, BoolOp::Union).unwrap().body;
    let e = edges(&k, step, |e| (e.mid.x - 20.0).abs() < 1e-6 && (e.mid.z - 10.0).abs() < 1e-6 && (e.start.y - e.end.y).abs() > 20.0);
    assert_eq!(e.len(), 1);
    let step = k.fillet(step, &e, 2.0).unwrap().body;
    let own = 15000.0 + 30.0 * corner(2.0, FRAC_PI_2);
    near(k.mass(step).unwrap().volume, own);
    let outside = 46.0 * 36.0 * 16.0 + 26.0 * 36.0 * 5.0;
    let o = k.offset_body(step, 3.0, false).unwrap();
    near(k.mass(o.body).unwrap().volume, outside);
    let o = k.shell(step, &[], -3.0).unwrap();
    near(k.mass(o.body).unwrap().volume, outside - own);
}

/// Rounds of one radius meet in a ball, which touches the face below in a point only: the ring of
/// them round that face comes off all the same, and so do all of them at once.
#[test]
fn rounds_that_meet_in_a_ball_come_off() {
    let mut k = OgeomSession::new();
    let b = plate(&mut k);
    let upright = 12000.0 - 10.0 * 4.0 * (4.0 - PI);
    let half = soft(40.0, 30.0, 20.0, 2.0) / 2.0;
    for (whole, ring) in [(false, upright), (true, half)] {
        let e = edges(&k, b, |e| whole || e.mid.z < 9.9);
        let r = k.fillet(b, &e, 2.0).unwrap().body;
        let round = |k: &OgeomSession, below: bool| -> Vec<FaceH> { k.faces(r).unwrap().into_iter().filter(|f| { let i = k.face_info(*f).unwrap(); i.kind != SurfaceKind::Plane && (!below || i.centroid.z < 2.0) }).collect() };
        for (gone, v) in [(round(&k, true), ring), (round(&k, false), 12000.0)] {
            let o = k.remove_faces(r, &gone).unwrap().body;
            near(k.mass(o).unwrap().volume, v);
            assert!(k.check(o).unwrap().is_empty());
        }
    }
}

/// A disc rounded on one rim and then on the other by half its height: no wall is left between them,
/// and what there is can be drawn.
#[test]
fn a_disc_rounded_all_round_in_two_steps_can_be_seen() {
    use std::f64::consts::PI;
    for (r, h) in [(5.0, 4.0), (10.0, 6.0), (5.0, 2.0)] {
        for first in [0.0, h] {
            let mut k = OgeomSession::new();
            let q = h / 2.0;
            let mut b = k.primitive(&Primitive::Cylinder { r, h }, &Frame3::WORLD).unwrap().body;
            for z in [first, h - first] {
                let rim: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| i.circle.is_some() && (i.mid.z - z).abs() < 1e-9)).collect();
                b = k.fillet(b, &rim, q).unwrap().body;
            }
            // what a round leaves out of a square corner, and how far the middle of that is from it
            let (out, mid) = ((1.0 - PI / 4.0) * q * q, q * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI));
            let right = PI * r * r * h - 4.0 * PI * (r - mid) * out;
            let is = k.mass(b).unwrap().volume;
            assert!((is - right).abs() < 1e-6 && k.check(b).unwrap().is_empty(), "{is} for {right}");
            assert_eq!(k.faces(b).unwrap().len(), 3);
            let m = k.tessellate(b, Quality { chord: 0.01, angle: 0.1 }).unwrap();
            let at = |i: u32| glam::DVec3::from(m.positions[i as usize].map(f64::from));
            let drawn: f64 = m.indices.chunks_exact(3).map(|t| at(t[0]).dot(at(t[1]).cross(at(t[2]))) / 6.0).sum();
            assert!((drawn - right).abs() < 0.01 * right, "{drawn} for {right}");
        }
    }
}

/// Both rims of a disc in one step, where the kernel does one after the other: the same body, and its
/// faces come from the edges and faces of the disc whichever was clicked first.
#[test]
fn both_rims_of_a_disc_at_once() {
    // (which radii the engine refuses where both rounds just meet goes by rounding)
    for (r, h) in [(5.0, 4.0), (9.0, 4.0), (10.0, 4.0), (14.0, 4.0), (10.0, 3.0), (7.3, 2.6), (3.1, 3.1)] {
        let mut k = OgeomSession::new();
        let disc = k.primitive(&Primitive::Cylinder { r, h }, &Frame3::WORLD).unwrap().body;
        let rims = edges(&k, disc, |e| e.circle.is_some());
        assert_eq!(rims.len(), 2);
        let other: Vec<EdgeH> = rims.iter().rev().copied().collect();
        let flat: Vec<FaceH> = k.faces(disc).unwrap().into_iter().filter(|f| k.face_info(*f).unwrap().kind == SurfaceKind::Plane).collect();
        for q in [h * 0.375, h / 2.0] {
            // what is off, and how far its middle is from the corner: of a round and of a bevel
            for (off, mid, round) in [((1.0 - PI / 4.0) * q * q, q * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI), true), (q * q / 2.0, q / 3.0, false)] {
                let right = PI * r * r * h - 4.0 * PI * (r - mid) * off;
                let mut ways = vec![];
                for e in [&rims, &other] {
                    if round {
                        ways.push(k.fillet(disc, e, q).unwrap());
                        ways.push(k.round_edges(disc, &[RoundSet { edges: e.clone(), how: EdgeRound::Ball(q), flip: false }], false).unwrap());
                        // each rim a set of its own
                        let sets: Vec<RoundSet> = e.iter().map(|e| RoundSet { edges: vec![*e], how: EdgeRound::Ball(q), flip: false }).collect();
                        ways.push(k.round_edges(disc, &sets, false).unwrap());
                    } else {
                        ways.push(k.chamfer(disc, e, q).unwrap());
                    }
                }
                for o in ways {
                    near(k.mass(o.body).unwrap().volume, right);
                    assert!(k.check(o.body).unwrap().is_empty());
                    assert!(!k.tessellate(o.body, Quality { chord: 0.05, angle: 0.3 }).unwrap().indices.is_empty());
                    assert_eq!(o.lineage.faces.len(), k.faces(o.body).unwrap().len());
                    let from = |p: Parent| o.lineage.faces.iter().filter(|(_, q)| q.contains(&p)).count();
                    assert!(rims.iter().all(|e| from(Parent::Edge(*e)) == 1), "{:?}", o.lineage);
                    assert!(flat.iter().all(|f| from(Parent::Face(*f)) == 1), "{:?}", o.lineage);
                }
            }
        }
    }
}

/// The rims of a bore and of a cone can be rounded on a mirrored body as on the body itself: none of
/// them could, the circles there being left-handed.
#[test]
fn rims_are_rounded_on_a_mirrored_body() {
    let mut k = OgeomSession::new();
    let at = |z: f64| Frame3 { origin: DVec3::new(12.0, 8.4, z), ..Frame3::WORLD };
    for (what, there, op) in [(Primitive::Cylinder { r: 3.0, h: 10.0 }, at(-2.0), BoolOp::Subtract), (Primitive::Cone { r1: 4.0, r2: 2.0, h: 7.0 }, at(3.0), BoolOp::Union)] {
        let block = k.primitive(&Primitive::Box { dx: 24.0, dy: 20.0, dz: 6.2 }, &Frame3::WORLD).unwrap().body;
        let tool = k.primitive(&what, &there).unwrap().body;
        let b = k.boolean(block, tool, op).unwrap().body;
        for side in [DVec3::new(-1.0, 1.0, 1.0), DVec3::new(1.0, -1.0, 1.0), DVec3::new(1.0, 1.0, -1.0)] {
            let m = glam::DMat4::from_scale(side);
            let image = k.transform(b, &m).unwrap().body;
            for r in [0.3, 1.0] {
                for z in [0.0, 6.2, 10.0] {
                    let mut took = |body: BodyH, z: f64| {
                        let rim = edges(&k, body, |e| e.circle.is_some_and(|c| (c.0.z - z).abs() < 1e-6));
                        let first = *rim.first()?;
                        let o = k.fillet(body, &[first], r).unwrap().body;
                        assert!(k.check(o).unwrap().is_empty());
                        Some(k.mass(body).unwrap().volume - k.mass(o).unwrap().volume)
                    };
                    let (a, c) = (took(b, z), took(image, z * side.z));
                    assert!(match (a, c) { (Some(a), Some(c)) => (a - c).abs() < 1e-6, (None, None) => true, _ => false }, "{what:?} {side} {r} {z}: {a:?} {c:?}");
                }
            }
        }
    }
}

/// The rim of a ball in a block is in several arcs: a click on any of them takes the whole rim, for
/// rounds and for bevels, on the body and on its mirror image.
#[test]
fn one_arc_of_a_rim_stands_for_all_of_it() {
    let mut k = OgeomSession::new();
    let block = k.primitive(&Primitive::Box { dx: 24.0, dy: 20.0, dz: 6.2 }, &Frame3::WORLD).unwrap().body;
    for (z, r, op) in [(-0.2, 3.4, BoolOp::Subtract), (5.0, 4.0, BoolOp::Union)] {
        let ball = k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: DVec3::new(12.0, 8.4, z), ..Frame3::WORLD }).unwrap().body;
        let b = k.boolean(block, ball, op).unwrap().body;
        let image = k.transform(b, &glam::DMat4::from_scale(DVec3::new(-1.0, 1.0, 1.0))).unwrap().body;
        let plane = if z < 0.0 { 0.0 } else { 6.2 };
        let mut took: Vec<Vec<f64>> = vec![vec![]; 6];
        for body in [b, image] {
            let whole = k.mass(body).unwrap().volume;
            // (the ball's edge at its pole has no points)
            let on = |e: &EdgeInfo| e.circle.is_some_and(|c| (c.0.z - plane).abs() < 1e-6) && (e.start.z - plane).abs() < 1e-6 && (e.mid.z - plane).abs() < 1e-6;
            let rim: Vec<EdgeH> = k.edges(body).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|e| on(&e))).collect();
            assert!(rim.len() > 1);
            for picked in rim.iter().take(1).map(|e| vec![*e]).chain([rim.clone()]) {
                let made = [
                    k.fillet(body, &picked, 0.3).unwrap(),
                    k.chamfer(body, &picked, 0.3).unwrap(),
                    k.round_edges(body, &[RoundSet { edges: picked.clone(), how: EdgeRound::Ball(0.3), flip: false }], false).unwrap(),
                    k.round_edges(body, &[RoundSet { edges: picked.clone(), how: EdgeRound::Chord(0.3), flip: false }], false).unwrap(),
                    k.chamfer_asym(body, &picked, 0.3, ChamferSecond::Distance(0.5), false).unwrap(),
                    k.chamfer_asym(body, &picked, 0.3, ChamferSecond::Angle(0.6), true).unwrap(),
                ];
                for (n, o) in made.into_iter().enumerate() {
                    assert!(k.check(o.body).unwrap().is_empty());
                    took[n].push(whole - k.mass(o.body).unwrap().volume);
                }
            }
        }
        for t in &took {
            // (on the body the engine fits its round to the arcs, on the image it turns one round)
            assert!(t.iter().all(|v| (v - t[0]).abs() < 1e-3 * t[0].abs()), "{z}: {took:?}");
        }
    }
}

/// A turned ball sticking out of a block keeps its size when another edge is rounded. The round lost the edge
/// at the ball's pole; the face had no exact sum any more and was measured on a coarse mesh, 2 % too small.
#[test]
fn a_turned_ball_is_as_large_after_a_round_elsewhere() {
    let r = 5.2;
    for (x, y, caps) in [(15.0, 10.0, vec![1.6]), (15.0, 17.0, vec![1.6, 2.2]), (29.3, 10.0, vec![1.6, 1.2])] {
        for turn in [0.0, 0.8, 2.0, -1.1] {
            let mut k = OgeomSession::new();
            let c = DVec3::new(x, y, 3.6);
            let block = k.primitive(&Primitive::Box { dx: 33.3, dy: 20.0, dz: 13.2 }, &Frame3::WORLD).unwrap().body;
            let ball = k.primitive(&Primitive::Sphere { r }, &Frame3 { origin: c, ..Frame3::WORLD }).unwrap().body;
            let ball = k.transform(ball, &(DMat4::from_translation(c) * DMat4::from_rotation_z(turn) * DMat4::from_translation(-c))).unwrap().body;
            let b = k.boolean(block, ball, BoolOp::Union).unwrap().body;
            let ball_area = |k: &OgeomSession, b| k.faces(b).unwrap().into_iter().map(|f| k.face_info(f).unwrap()).filter(|i| i.kind == SurfaceKind::Sphere).map(|i| i.area).sum::<f64>();
            let (volume, area) = (k.mass(b).unwrap().volume, ball_area(&k, b));
            // two caps overlap, one is known by itself
            if let [h] = caps[..] {
                assert!((area - 2.0 * PI * r * h).abs() < 1e-6, "{area}");
                assert!((volume - 33.3 * 20.0 * 13.2 - PI * h * h * (r - h / 3.0)).abs() < 1e-6, "{volume}");
            } else {
                assert!(area < 2.0 * PI * r * caps.iter().sum::<f64>() + 1e-6);
            }
            let corner: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| i.kind == CurveKind::Line && i.mid.x > 33.0 && i.mid.y < 0.1 && i.length > 13.0)).collect();
            assert_eq!(corner.len(), 1);
            let o = k.fillet(b, &corner, 0.8).unwrap().body;
            assert!((ball_area(&k, o) - area).abs() < 1e-4, "{x} {turn}: {} for {area}", ball_area(&k, o));
            let gone = (1.0 - PI / 4.0) * 0.64 * 13.2;
            assert!((k.mass(o).unwrap().volume - volume + gone).abs() < 1e-3, "{x} {turn}: {} for {}", k.mass(o).unwrap().volume, volume - gone);
        }
    }
}

/// A round exactly as large as the wall under it is high, on some edges of a rim. Beside a rounded upright a
/// wall of no height was left, and the body could not be drawn. It is refused, or drawn and right.
#[test]
fn a_round_as_large_as_its_wall_is_high() {
    let mut said = std::collections::BTreeMap::<String, usize>::new();
    for size in [0.8, 0.79] {
        for uprights in 1..=4 {
            for picked in 0..5 {
                let mut k = OgeomSession::new();
                let block = k.primitive(&Primitive::Box { dx: 30.0, dy: 30.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body;
                let boss = k.primitive(&Primitive::Box { dx: 9.0, dy: 8.0, dz: 5.8 }, &Frame3 { origin: DVec3::new(8.0, 9.0, 5.0), ..Frame3::WORLD }).unwrap().body;
                let mut b = k.boolean(block, boss, BoolOp::Union).unwrap().body;
                let on: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| (i.length - 0.8).abs() < 1e-6 && i.mid.z > 10.0)).take(uprights).collect();
                b = k.fillet(b, &on, 1.8).unwrap().body;
                let rim: Vec<EdgeH> = k.edges(b).unwrap().into_iter().filter(|e| k.edge_info(*e).is_ok_and(|i| i.kind == CurveKind::Line && i.start.z.min(i.end.z) > 10.7)).collect();
                let rim = if picked == 4 { rim } else { vec![rim[picked]] };
                let made = k.fillet(b, &rim, size).and_then(|o| {
                    let m = k.tessellate(o.body, Quality { chord: 0.001, angle: 0.05 }).expect("what is made can be drawn");
                    let p = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
                    let mesh: f64 = m.indices.chunks_exact(3).map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0).sum();
                    let v = k.mass(o.body)?.volume;
                    assert!((v - mesh).abs() < 0.05 && k.check(o.body)?.is_empty(), "{size} {uprights} {picked}: {v} {mesh}");
                    Ok(())
                });
                assert!(made.is_ok() || size == 0.8, "{uprights} {picked}: {made:?}");
                *said.entry(format!("{size} {}", made.err().map_or("made".into(), |e| e.to_string()))).or_default() += 1;
            }
        }
    }
    println!("{said:#?}");
}

/// The rim of a conical hole in a hollow block, in two pieces: the round goes round both, and each part came with an end
/// of its own where they meet, back to back inside the body.
#[test]
fn a_round_in_two_parts_has_no_skin_between_them() {
    for r in [0.3, 0.6] {
        let mut k = OgeomSession::new();
        let b = k.primitive(&Primitive::Box { dx: 20.7, dy: 18.7, dz: 7.9 }, &Frame3::WORLD).unwrap().body;
        let c = k.primitive(&Primitive::Cone { r1: 4.3, r2: 2.3, h: 11.6 }, &Frame3 { origin: DVec3::new(9.2, 12.3, 4.4), ..Frame3::WORLD }).unwrap().body;
        let b = k.boolean(b, c, BoolOp::Subtract).unwrap().body;
        let edge = |k: &OgeomSession, b: BodyH, p: DVec3| {
            let off = |e: &EdgeH| k.edge_info(*e).map_or(f64::MAX, |i| (i.mid - p).length());
            k.edges(b).unwrap().into_iter().min_by(|x, y| off(x).total_cmp(&off(y))).unwrap()
        };
        let e = edge(&k, b, DVec3::new(0.0, 9.35, 0.0));
        let b = k.fillet(b, &[e], 0.4).unwrap().body;
        let sides: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.z.abs() < 0.1)).collect();
        assert_eq!(sides.len(), 4);
        let b = k.draft(b, &sides, &Frame3 { origin: DVec3::Z * 0.9, ..Frame3::WORLD }, DVec3::Z, 2.2f64.to_radians()).unwrap().body;
        for open in 0..2 {
            let down: Vec<FaceH> = k.faces(b).unwrap().into_iter().filter(|f| open == 1 && k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.normal.z < -0.9)).collect();
            let Ok(s) = k.shell(b, &down, 0.4) else { panic!("{r} {open}") };
            let s = s.body;
            let e = edge(&k, s, DVec3::new(9.2, 15.996552, 7.9));
            let was = k.mass(s).unwrap().volume;
            let o = k.fillet(s, &[e], r).unwrap();
            let caps = o.lineage.faces.iter().filter(|(f, _)| k.face_info(*f).is_ok_and(|i| i.kind == SurfaceKind::Plane && i.area < 0.5)).count();
            // the sharp corner at the rim, less the part of the disc that rolls along it, once round (Pappus): the wall
            // leans outwards going down
            let lean = (2.0f64 / 11.6).atan();
            let (rim, angle) = (4.3 - 2.0 * 3.5 / 11.6, PI / 2.0 - lean);
            let to = (angle / 2.0).sin().recip() * r;
            let (centre, foot) = (rim + to * (angle / 2.0).cos(), r / (angle / 2.0).tan());
            // (rim, foot on the flat, centre) and (rim, centre, foot on the wall)
            let kite = r * foot / 2.0 * ((rim + rim + foot + centre) / 3.0 + (rim + centre + rim + foot * lean.sin()) / 3.0);
            let open = PI - angle;
            let sector = open * r * r / 2.0 * (centre - 4.0 * r * (open / 2.0).sin() / (3.0 * open) * (angle / 2.0).cos());
            let gone = 2.0 * PI * (kite - sector);
            let now = k.mass(o.body).unwrap().volume;
            assert!((was - now - gone).abs() < 1e-4, "{r}: {} gone for {gone}", was - now);
            assert!(caps == 0 && k.check(o.body).unwrap().is_empty());
        }
    }
}

/// Where two rods cross, the round touches both along its borders, off them by what it is fitted to. The boolean that
/// joins it to the body took the wavering for tens of crossings and followed each: one round took up to two minutes and
/// more. (Counted, not timed. The volumes are those a ball leaves that is rolled there by numbers alone, points thrown at
/// random, to within the scatter of those.)
#[test]
fn a_round_where_two_rods_cross_is_not_taken_for_crossings() {
    let mut k = OgeomSession::new();
    let rod = |k: &mut OgeomSession, r: f64| k.primitive(&Primitive::Cylinder { r, h: 40.0 }, &Frame3 { origin: DVec3::new(0.0, 0.0, -20.0), ..Frame3::WORLD }).unwrap().body;
    let (one, two) = (rod(&mut k, 6.0), rod(&mut k, 2.0));
    let two = k.transform(two, &DMat4::from_rotation_x(std::f64::consts::FRAC_PI_2)).unwrap().body;
    let body = k.boolean(one, two, BoolOp::Subtract).unwrap().body;
    let edges: Vec<EdgeH> = k.edges(body).unwrap().into_iter().filter(|e| k.edge_info(*e).unwrap().kind == CurveKind::Other).collect();
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let tell = told.clone();
    let watch = ogeom::core::progress::Watch::with_sink(move |stage| tell.lock().unwrap().push(stage.to_string()));
    let o = ogeom::core::progress::watched(&watch, || k.fillet(body, &edges, 0.3)).unwrap().body;
    let taken = k.mass(body).unwrap().volume - k.mass(o).unwrap().volume;
    assert!((taken - 0.818).abs() < 0.03, "{taken}");
    assert!(k.check(o).unwrap().is_empty());
    let count = |what: &str| told.lock().unwrap().iter().filter(|s| s.contains(what)).count();
    // (and a free-form face is made ready for the rays that ask what lies inside once, not again for every ray)
    assert_eq!((count("met another many times over"), count("readied for one ray alone")), (0, 0));
}
