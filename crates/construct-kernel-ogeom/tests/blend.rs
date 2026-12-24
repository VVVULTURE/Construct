//! Skins from one run of edges to another, against what they must be.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::{DVec2, DVec3};
use std::f64::consts::{PI, TAU};

const SIDE: Frame3 = Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Z };

fn edges(k: &OgeomSession, b: BodyH, is: impl Fn(&EdgeInfo) -> bool) -> Vec<FillSide> {
    k.edges(b).unwrap().into_iter().filter(|e| is(&k.edge_info(*e).unwrap())).map(|edge| FillSide { body: b, edge, how: Meeting::Touch, other: false }).collect()
}

fn side(edges: Vec<FillSide>, meet: Meeting) -> BlendSide {
    BlendSide { edges, meet, weight: 1.0 }
}

fn area(k: &OgeomSession, b: BodyH) -> f64 {
    k.faces(b).unwrap().iter().map(|f| k.face_info(*f).unwrap().area).sum()
}

/// What a line turned about z sweeps over.
fn swept(at: impl Fn(f64) -> DVec2) -> f64 {
    (0..20000).map(|i| { let (a, b) = (at(f64::from(i) / 2e4), at(f64::from(i + 1) / 2e4)); PI * (a.x + b.x) * a.distance(b) }).sum()
}

fn hermite(a: DVec2, u: DVec2, b: DVec2, v: DVec2) -> impl Fn(f64) -> DVec2 {
    move |t| { let s = 1.0 - t; a * (s * s * s) + (a + u / 3.0) * (3.0 * s * s * t) + (b - v / 3.0) * (3.0 * s * t * t) + b * (t * t * t) }
}

/// The normals of its mesh at places that `is` takes.
fn normals(k: &mut OgeomSession, b: BodyH, is: impl Fn(DVec3) -> bool) -> Vec<(DVec3, DVec3)> {
    let m = k.tessellate(b, Quality { chord: 0.01, angle: 0.05 }).unwrap();
    let v = |p: &[f32; 3]| DVec3::from(p.map(f64::from));
    m.positions.iter().zip(&m.normals).map(|(p, n)| (v(p), v(n))).filter(|(p, _)| is(*p)).collect()
}

#[test]
fn between_two_tubes_it_is_a_surface_of_revolution() {
    let mut k = OgeomSession::new();
    let tube = |k: &mut OgeomSession, r: f64, lo: f64, hi: f64| k.sheet_revolve(&SIDE, &[PSeg::Line { a: DVec2::new(r, lo), b: DVec2::new(r, hi), tag: 1 }], DVec3::ZERO, DVec3::Z, TAU).unwrap().body;
    let (a, b) = (tube(&mut k, 5.0, 0.0, 10.0), tube(&mut k, 9.0, 20.0, 30.0));
    // its seam begun elsewhere
    let turned = glam::DMat4::from_rotation_z(1.0);
    let b = k.transform(b, &turned).unwrap().body;
    let (low, high) = (edges(&k, a, |e| (e.mid.z - 10.0).abs() < 1e-9), edges(&k, b, |e| (e.mid.z - 20.0).abs() < 1e-9));
    assert_eq!((low.len(), high.len()), (1, 1));
    let (p, q) = (DVec2::new(5.0, 10.0), DVec2::new(9.0, 20.0));
    let long = p.distance(q);
    for (weight, meet) in [([1.0, 1.0], Meeting::Tangent), ([0.5, 2.0], Meeting::Tangent), ([1.0, 1.0], Meeting::Touch)] {
        let out = k.blend(&BlendSide { edges: low.clone(), meet, weight: weight[0] }, &BlendSide { edges: high.clone(), meet, weight: weight[1] }).unwrap();
        assert!(out.warnings.is_empty() && k.check(out.body).unwrap().is_empty(), "{:?} {:?}", out.warnings, k.check(out.body).unwrap());
        let up = DVec2::Y * long;
        let want = if meet == Meeting::Touch { swept(|t| p.lerp(q, t)) } else { swept(hermite(p, up * weight[0], q, up * weight[1])) };
        let got = area(&k, out.body);
        assert!((got / want - 1.0).abs() < 1e-5, "{meet:?} {weight:?}: {got} {want}");
        if meet == Meeting::Tangent {
            let rims = normals(&mut k, out.body, |p| (p.z - 10.0).abs() < 1e-4 || (p.z - 20.0).abs() < 1e-4);
            assert!(rims.len() > 60 && rims.iter().all(|(_, n)| n.z.abs() < 1e-3));
            // it looks the way the tube does
            let own = normals(&mut k, a, |_| true);
            let way = own[0].0.truncate().dot(own[0].1.truncate()).signum();
            assert!(rims.iter().all(|(p, n)| p.truncate().dot(n.truncate()) * way > 4.9));
        }
    }
    // sewn to both tubes it is one skin with its two far rims open
    let out = k.blend(&side(low, Meeting::Tangent), &side(high, Meeting::Tangent)).unwrap();
    let (sewn, closed) = k.stitch(&[a, out.body, b], 1e-4).unwrap();
    assert!(!closed && sewn.warnings.iter().any(|w| w.starts_with("2 open")), "{:?}", sewn.warnings);
    assert!(k.check(sewn.body).unwrap().is_empty());
}

/// Between two zones of balls: bent with them, the line across begins with their curvature.
#[test]
fn it_bends_as_its_faces_do() {
    let mut k = OgeomSession::new();
    let zone = |k: &mut OgeomSession, r: f64, z: f64, from: f64, to: f64| k.sheet_revolve(&SIDE, &[PSeg::Arc { c: DVec2::new(0.0, z), r, a0: from, a1: to, tag: 1 }], DVec3::ZERO, DVec3::Z, TAU).unwrap().body;
    let (a, b) = (zone(&mut k, 10.0, 0.0, 0.0, PI / 6.0), zone(&mut k, 16.0, 40.0, -PI / 6.0, 0.0));
    let (za, zb) = (5.0, 32.0);
    let (low, high) = (edges(&k, a, |e| (e.mid.z - za).abs() < 1e-6), edges(&k, b, |e| (e.mid.z - zb).abs() < 1e-6));
    let mut bends = vec![];
    for meet in [Meeting::Tangent, Meeting::Curvature] {
        let out = k.blend(&side(low.clone(), meet), &side(high.clone(), meet)).unwrap();
        assert!(out.warnings.is_empty() && k.check(out.body).unwrap().is_empty(), "{:?}", out.warnings);
        // along the line across, close to each rim; round the axis it is the ball's anyway
        let face = k.faces(out.body).unwrap()[0];
        for (z, r) in [(za, 10.0), (zb, 16.0)] {
            let near: Vec<f64> = k.face_curvature(face, 200).unwrap().into_iter().filter(|(q, ..)| (q.z - z).abs() < 0.12).map(|(_, a, b)| (a.abs() - 1.0 / r).abs().max((b.abs() - 1.0 / r).abs())).collect();
            assert!(near.len() > 8, "{}", near.len());
            bends.push(near.iter().copied().fold(0.0, f64::max));
        }
    }
    assert!(bends[0] > 0.02 && bends[1] > 0.01 && bends[2] < 0.005 && bends[3] < 0.005, "{bends:?}");
}

/// From the walls of a square post into a round one, corner by corner, closed to a solid.
#[test]
fn from_a_square_into_a_round() {
    let mut k = OgeomSession::new();
    let post = k.primitive(&Primitive::Box { dx: 20.0, dy: 20.0, dz: 10.0 }, &Frame3::WORLD).unwrap().body;
    let round = k.primitive(&Primitive::Cylinder { r: 6.0, h: 10.0 }, &Frame3::WORLD.translated(DVec3::new(10.0, 10.0, 30.0))).unwrap().body;
    let mut top = edges(&k, post, |e| (e.mid.z - 10.0).abs() < 1e-9 && (e.start.z - 10.0).abs() < 1e-9 && (e.end.z - 10.0).abs() < 1e-9);
    let mut rim = edges(&k, round, |e| (e.mid.z - 30.0).abs() < 1e-9);
    assert_eq!((top.len(), rim.len()), (4, 1));
    // on from the walls, not from the flat faces
    top.iter_mut().for_each(|e| e.other = true);
    let flat = k.face_info(k.edge_faces(round, rim[0].edge).unwrap()[0]).unwrap().normal.z.abs() > 0.9;
    rim[0].other = flat;
    let out = k.blend(&side(top, Meeting::Tangent), &side(rim, Meeting::Tangent)).unwrap();
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    // four corners, and the place where the round rim has its own vertex
    assert_eq!(k.faces(out.body).unwrap().len(), 5);
    let ends = normals(&mut k, out.body, |p| (p.z - 10.0).abs() < 1e-4 || (p.z - 30.0).abs() < 1e-4);
    assert!(ends.len() > 40 && ends.iter().all(|(p, n)| n.z.abs() < 2e-3 || panic!("{p} {n}")));
    let square = PRegion { outer: (0..4).map(|i| { let c = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]].map(DVec2::from); PSeg::Line { a: c[i], b: c[(i + 1) % 4], tag: i as u32 } }).collect(), holes: vec![] };
    let disc = PRegion { outer: vec![PSeg::Circle { c: DVec2::splat(10.0), r: 6.0, tag: 1 }], holes: vec![] };
    let caps = [k.patch(&Frame3::WORLD.translated(DVec3::Z * 10.0), &[square]).unwrap().body, k.patch(&Frame3::WORLD.translated(DVec3::Z * 30.0), &[disc]).unwrap().body];
    let (solid, closed) = k.stitch(&[out.body, caps[0], caps[1]], 1e-4).unwrap();
    let v = k.mass(solid.body).unwrap().volume;
    assert!(closed && k.check(solid.body).unwrap().is_empty() && v > 36.0 * PI * 20.0 && v < 8000.0, "{closed} {v}");
}

/// Off a plate over its corner and down to two walls: tangent to all of them, up to the corner,
/// where the skin goes over the mitre of the plate and up the line where the walls meet.
#[test]
fn over_the_corner_of_a_plate() {
    let mut k = OgeomSession::new();
    let line = |a: [f64; 2], b: [f64; 2], tag| PSeg::Line { a: a.into(), b: b.into(), tag };
    let plate = k.patch(&Frame3::WORLD, &[PRegion { outer: vec![line([0.0, 0.0], [20.0, 0.0], 1), line([20.0, 0.0], [20.0, 20.0], 2), line([20.0, 20.0], [0.0, 20.0], 3), line([0.0, 20.0], [0.0, 0.0], 4)], holes: vec![] }]).unwrap().body;
    let walls = k.sheet_extrude(&Frame3::WORLD, &[line([30.0, 0.0], [30.0, 30.0], 1), line([30.0, 30.0], [0.0, 30.0], 2)], -30.0, -10.0).unwrap().body;
    let on = edges(&k, plate, |e| (e.mid.x - 20.0).abs() < 1e-9 || (e.mid.y - 20.0).abs() < 1e-9);
    let off = edges(&k, walls, |e| (e.start.z + 10.0).abs() < 1e-9 && (e.end.z + 10.0).abs() < 1e-9);
    assert_eq!((on.len(), off.len()), (2, 2));
    let out = k.blend(&side(on.clone(), Meeting::Tangent), &side(off.clone(), Meeting::Tangent)).unwrap();
    assert!(out.warnings.is_empty() && k.check(out.body).unwrap().is_empty(), "{:?} {:?}", out.warnings, k.check(out.body).unwrap());
    let ends = normals(&mut k, out.body, |p| p.z.abs() < 1e-5 && p.x.min(p.y) < 20.1 && p.x.max(p.y) < 20.0 + 1e-5 || (p.z + 10.0).abs() < 1e-5);
    assert!(ends.len() >= 6, "{}", ends.len());
    for (p, n) in ends {
        if p.z.abs() < 1e-5 { assert!(n.z.abs() > 1.0 - 1e-5, "{p} {n}") } else { assert!(n.z.abs() < 2e-3 && n.x.abs().max(n.y.abs()) > 1.0 - 1e-5, "{p} {n}") }
    }
    // alike on both sides of the diagonal
    let f = k.faces(out.body).unwrap();
    let a: Vec<f64> = f.iter().map(|f| k.face_info(*f).unwrap().area).collect();
    assert!(f.len() == 2 && (a[0] - a[1]).abs() < 1e-6 * a[0], "{a:?}");
    let (whole, _) = k.stitch(&[plate, out.body, walls], 1e-4).unwrap();
    assert!(k.check(whole.body).unwrap().is_empty() && k.faces(whole.body).unwrap().len() == 5);
    // level with each other it is flat, and a plane
    let far = k.patch(&Frame3::WORLD.translated(DVec3::X * 50.0), &[PRegion { outer: vec![line([0.0, 0.0], [20.0, 0.0], 1), line([20.0, 0.0], [20.0, 20.0], 2), line([20.0, 20.0], [0.0, 20.0], 3), line([0.0, 20.0], [0.0, 0.0], 4)], holes: vec![] }]).unwrap().body;
    let near = edges(&k, plate, |e| (e.mid.x - 20.0).abs() < 1e-9);
    let there = edges(&k, far, |e| (e.mid.x - 50.0).abs() < 1e-9);
    let flat = k.blend(&side(near.clone(), Meeting::Tangent), &side(there, Meeting::Curvature)).unwrap();
    let i = k.face_info(k.faces(flat.body).unwrap()[0]).unwrap();
    assert!(i.kind == SurfaceKind::Plane && (i.area - 600.0).abs() < 1e-9, "{i:?}");
    // what cannot be
    let bare = |e: &[FillSide]| side(e.to_vec(), Meeting::Tangent);
    let far_edges = edges(&k, plate, |e| e.mid.x.abs() < 1e-9);
    for (a, b, say) in [
        (bare(&[near[0], far_edges[0]]), bare(&off), "follow each other"),
        (bare(&on), bare(&edges(&k, plate, |_| true)), "go round"),
        (bare(&near), bare(&near), "touch each other"),
        (bare(&[]), bare(&off), "both sides"),
        (BlendSide { weight: 0.0, ..bare(&on) }, bare(&off), "weight"),
    ] {
        let e = k.blend(&a, &b).map(|_| ()).unwrap_err().to_string();
        assert!(e.contains(say), "{e}");
    }
}

/// Whether a surface goes through itself, by triangles of that fineness: their planes and the
/// two stretches they cut from the line both have in common (Moeller, 1997).
fn crosses(k: &mut OgeomSession, b: BodyH, chord: f64) -> bool {
    let m = k.tessellate(b, Quality { chord, angle: 0.1 }).unwrap();
    let t: Vec<[DVec3; 3]> = m.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|i| DVec3::from(m.positions[t[i] as usize].map(f64::from)))).collect();
    let cut = |a: &[DVec3; 3], b: &[DVec3; 3], along: DVec3| -> Option<(f64, f64)> {
        let n = (b[1] - b[0]).cross(b[2] - b[0]).normalize_or_zero();
        let d = a.map(|p| (p - b[0]).dot(n));
        // (one that only comes up to the other does not count)
        if d.iter().all(|d| *d > -1e-4) || d.iter().all(|d| *d < 1e-4) {
            return None;
        }
        let at: Vec<f64> = (0..3).filter(|i| d[*i] * d[(i + 1) % 3] < 0.0).map(|i| { let j = (i + 1) % 3; (a[i] + (a[j] - a[i]) * (d[i] / (d[i] - d[j]))).dot(along) }).collect();
        (at.len() == 2).then(|| (at[0].min(at[1]), at[0].max(at[1])))
    };
    (0..t.len()).any(|i| {
        (i + 1..t.len()).any(|j| {
            let (a, b) = (&t[i], &t[j]);
            if (0..3).any(|x| a.iter().all(|p| b.iter().all(|q| p[x] < q[x])) || a.iter().all(|p| b.iter().all(|q| p[x] > q[x]))) {
                return false;
            }
            let along = (a[1] - a[0]).cross(a[2] - a[0]).cross((b[1] - b[0]).cross(b[2] - b[0])).normalize_or_zero();
            matches!((cut(a, b, along), cut(b, a, along)), (Some(x), Some(y)) if x.1.min(y.1) - x.0.max(y.0) > 1e-3)
        })
    })
}

/// It says so when it passes through itself, and only then.
#[test]
fn a_skin_that_crosses_itself_says_so() {
    let mut k = OgeomSession::new();
    let a = k.primitive(&Primitive::Box { dx: 30.0, dy: 30.0, dz: 30.0 }, &Frame3::WORLD).unwrap().body;
    let b = k.primitive(&Primitive::Box { dx: 12.0, dy: 9.0, dz: 10.0 }, &Frame3 { origin: DVec3::new(45.0, 5.0, 12.0), ..Frame3::WORLD }).unwrap().body;
    let (of_a, of_b) = (k.edges(a).unwrap(), k.edges(b).unwrap());
    let step = if std::env::var_os("CONSTRUCT_MANY").is_some() { 1 } else { 11 };
    let (mut said, mut wrong, mut n) = (0, vec![], 0);
    for c in (0..of_a.len() * of_b.len() * 4).step_by(step) {
        let (x, y, f) = (c / 4 / of_b.len(), c / 4 % of_b.len(), c % 4);
        let one = |body, edge, other| side(vec![FillSide { body, edge, how: Meeting::Tangent, other }], Meeting::Tangent);
        let out = k.blend(&one(a, of_a[x], f & 1 == 1), &one(b, of_b[y], f & 2 == 2)).unwrap();
        let says = out.warnings.iter().any(|w| w.contains("through itself"));
        let is = crosses(&mut k, out.body, 0.05);
        n += 1;
        said += usize::from(says);
        if says != is {
            wrong.push((x, y, f, says));
        }
    }
    println!("CROSS {said} of {n} say so, {} otherwise than by fine triangles: {wrong:?}", wrong.len());
    assert!(said > 2 && wrong.is_empty());
}
