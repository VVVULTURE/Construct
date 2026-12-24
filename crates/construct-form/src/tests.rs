use super::*;
use std::collections::BTreeSet;
use std::f64::consts::TAU;

fn cube() -> Cage {
    let mut c = Cage::block(DVec3::splat(2.0), [1; 3]);
    c.points.iter_mut().for_each(|p| p.z -= 1.0);
    c
}

/// Points less edges and faces: 2 for a ball, 0 for a ring.
fn euler(c: &Cage) -> i64 {
    c.points.len() as i64 - c.links().edges.len() as i64 + c.faces.len() as i64
}

/// How far the slopes of patches beside each other differ in the way they look, in degrees,
/// away from sharp edges.
fn kink(p: &Patches) -> f64 {
    let mut worst = 0.0f64;
    let mut seen: HashMap<usize, Vec<Vec<DVec3>>> = HashMap::default();
    for f in &p.faces {
        let m = f.spans as f64;
        for (s, (k, along)) in f.sides.iter().enumerate() {
            let look = (1..64)
                .map(|t| {
                    let t = m * if *along { f64::from(t) / 64.0 } else { 1.0 - f64::from(t) / 64.0 };
                    let (_, u, v) = match s { 0 => f.at(t, 0.0), 1 => f.at(m, t), 2 => f.at(m - t, m), _ => f.at(0.0, m - t) };
                    u.cross(v).normalize()
                })
                .collect();
            seen.entry(*k).or_default().push(look);
        }
    }
    for (k, l) in &seen {
        if let [a, b] = &l[..]
            && !p.sharp[*k]
        {
            worst = a.iter().zip(b).map(|(a, b)| a.cross(*b).length().atan2(a.dot(*b)).to_degrees()).fold(worst, f64::max);
        }
    }
    worst
}

/// By hand: a corner of the cube goes to (n²·p + 4·Σe + Σf) / (n(n+5)) = (9 + 4 − 1)/24, and the
/// middle of a face lies where the limit of the next cage has it.
#[test]
fn the_cube_goes_where_it_should() {
    let c = cube();
    let fine = c.finer();
    let (q, n) = fine.limit();
    let corner = c.points.iter().position(|p| *p == DVec3::ONE).unwrap();
    assert!((q[corner] - DVec3::splat(0.5)).length() < 1e-14, "{}", q[corner]);
    assert!((n[corner] - DVec3::ONE.normalize()).length() < 1e-14);
    let top = fine.points.iter().position(|p| *p == DVec3::Z).unwrap();
    // cut once: middle 1, edges 0.75 up and out, corners 5/9; then (16 + 4·4·0.75 + 4·5/9) / 36
    assert!((q[top].z - (16.0 + 12.0 + 20.0 / 9.0) / 36.0).abs() < 1e-14, "{}", q[top].z);
    // the same place however often it is cut before
    let (again, _) = fine.finer().finer().limit();
    q.iter().zip(&again).for_each(|(a, b)| assert!((*a - *b).length() < 1e-13));
}

#[test]
fn sharp_edges_keep_the_cube() {
    let mut c = cube();
    let all: BTreeSet<Edge> = c.links().edges.into_keys().collect();
    c.set_crease(&all, SHARP).unwrap();
    assert!((c.mesh(3).volume() - 8.0).abs() < 1e-12);
    let p = patches(&c).unwrap();
    assert!((p.volume() - 8.0).abs() < 1e-9 && p.off(&c) < 1e-12, "{} {}", p.volume(), p.off(&c));
    // partly sharp lies between, more with more
    let mut was = cube().mesh(5).volume();
    for s in [0.5, 1.0, 1.5, 2.0, 3.0, 4.0] {
        c.set_crease(&all, s).unwrap();
        let v = c.mesh(5).volume();
        assert!(v > was && v < 8.0, "{s}: {v} after {was}");
        was = v;
    }
    assert!(c.set_crease(&all, 5.0).is_err());
}

/// Four faces at every point: the patches are the surface, and smooth across.
#[test]
fn a_ring_is_exact() {
    let c = Cage::torus(20.0, 5.0, 8, 6);
    assert_eq!((euler(&c), c.is_closed()), (0, true));
    for p in c.surface_points() {
        assert!(((p.truncate().length() - 20.0).hypot(p.z) - 5.0).abs() < 1e-9);
    }
    let p = patches(&c).unwrap();
    assert!(p.off(&c) < 1e-12 && kink(&p) < 1e-5, "{} {}", p.off(&c), kink(&p));
    // near the true ring's 2π²Rr², and facing out
    let v = p.volume();
    assert!((v / (2.0 * std::f64::consts::PI.powi(2) * 20.0 * 25.0) - 1.0).abs() < 0.01, "{v}");
    assert!((c.mesh(5).volume() / v - 1.0).abs() < 1e-3);
}

/// Three, five and more faces at a point: how near the patches come, as numbers.
#[test]
fn odd_points_come_near() {
    let mut star = Cage::block(DVec3::splat(20.0), [3; 3]);
    let out: BTreeSet<u32> = (0..star.faces.len() as u32).filter(|f| { let m = star.faces[*f as usize].iter().map(|p| star.points[*p as usize]).sum::<DVec3>() / 4.0 - DVec3::Z * 10.0; m.abs().max_element() > 9.9 && m.abs().min_element() < 0.1 && m.length() < 10.1 }).collect();
    assert_eq!(out.len(), 6);
    for f in out {
        star.extrude(&BTreeSet::from([f]), DVec3::ZERO, 15.0).unwrap();
    }
    assert_eq!(euler(&star), 2);
    let mut disc = Cage::cylinder(10.0, 5.0, 8, 1, true);
    disc.creases.clear();
    for (name, c, size) in [("cube", cube(), 1.0), ("ball", Cage::ball(10.0, 2), 10.0), ("star", star, 25.0), ("disc", disc, 10.0), ("bar", Cage::cylinder(10.0, 30.0, 8, 2, true), 15.0)] {
        let p = patches(&c).unwrap();
        let (off, k) = (p.off(&c) / size, kink(&p));
        assert!(off < 1e-3 && k < 2.0, "{name}: {off} {k}");
        println!("{name}: {} patches, off by {off:.2e} of its size, kinks to {k:.3}°", p.faces.len());
        assert!((p.volume() / c.mesh(5).volume() - 1.0).abs() < 2e-3, "{name}: {} {}", p.volume(), c.mesh(5).volume());
        // patches at one curve have it alike
        for f in &p.faces {
            let m = f.spans as f64;
            for (s, (k, along)) in f.sides.iter().enumerate() {
                let w = f.spans + 3;
                for t in 0..w {
                    let own = match s { 0 => f.net[t * w], 1 => f.net[(w - 1) * w + t], 2 => f.net[(w - 1 - t) * w + w - 1], _ => f.net[w - 1 - t] };
                    let line = &p.curves[*k].1;
                    assert!(own.distance(line[if *along { t } else { w - 1 - t }]) < 1e-9 * size, "{name} side {s}");
                }
            }
            assert!(f.at(m, m).0.distance(p.points[f.corners[2] as usize]) < 1e-9 * size);
        }
    }
}

#[test]
fn shapes_to_begin_with() {
    for (c, chi) in [
        (Cage::block(DVec3::new(10.0, 20.0, 30.0), [2, 3, 4]), 2),
        (Cage::plane([10.0, 20.0], [2, 3]), 1),
        (Cage::cylinder(5.0, 10.0, 8, 3, true), 2),
        (Cage::cylinder(5.0, 10.0, 8, 3, false), 0),
        (Cage::ball(5.0, 3), 2),
        (Cage::torus(20.0, 5.0, 8, 6), 0),
        (Cage::pipe(&[DVec3::ZERO, DVec3::X * 10.0, DVec3::new(10.0, 10.0, 0.0), DVec3::new(10.0, 10.0, 10.0)], 2.0, 6).unwrap(), 2),
        (Cage::pipe(&[DVec3::ZERO, DVec3::X * 20.0, DVec3::new(20.0, 20.0, 3.0), DVec3::Y * 20.0, DVec3::ZERO], 2.0, 6).unwrap(), 0),
    ] {
        c.check().unwrap();
        assert_eq!(euler(&c), chi);
        if c.is_closed() {
            assert!(c.mesh(2).volume() > 0.0);
        }
    }
    for p in Cage::ball(5.0, 3).surface_points() {
        assert!((p.length() - 5.0).abs() < 1e-9);
    }
    // the bar: flat ends at 0 and 10, through its radius at every corner
    let bar = Cage::cylinder(5.0, 10.0, 8, 3, true);
    assert!(bar.surface_points().iter().all(|p| (p.truncate().length() - 5.0).abs() < 1e-9 && (-1e-9..10.0 + 1e-9).contains(&p.z)));
    assert!(Cage::pipe(&[DVec3::ZERO], 1.0, 6).is_err() && Cage::pipe(&[DVec3::ZERO, DVec3::X, DVec3::ZERO], 1.0, 6).is_err());
}

#[test]
fn changes_keep_a_sound_cage() {
    let near = |c: &Cage, p: DVec3| c.points.iter().position(|q| q.distance(p) < 1e-9).unwrap_or_else(|| panic!("{p} in {:?}", c.points)) as u32;
    let mut c = Cage::block(DVec3::splat(10.0), [1; 3]);
    let top = c.faces.iter().position(|f| f.iter().all(|p| c.points[*p as usize].z == 10.0)).unwrap() as u32;
    // out by 5: the block is 15 high, with four more sides
    c.extrude(&BTreeSet::from([top]), DVec3::ZERO, 5.0).unwrap();
    assert_eq!((c.points.len(), c.faces.len(), euler(&c)), (12, 10, 2));
    let corner = near(&c, DVec3::new(5.0, 5.0, 15.0));
    assert!(c.faces[top as usize].contains(&corner));
    // cut round at 2 of the lowest 10
    let foot = near(&c, DVec3::new(5.0, 5.0, 0.0));
    let up = edge(foot, near(&c, DVec3::new(5.0, 5.0, 10.0)));
    let line = c.clone().insert_edge(up, 0.2).unwrap();
    assert_eq!(line.len(), 4);
    c.insert_edge(up, if up[0] == foot { 0.2 } else { 0.8 }).unwrap();
    assert_eq!((c.points.len(), c.faces.len(), euler(&c)), (16, 14, 2));
    near(&c, DVec3::new(-5.0, 5.0, 2.0));
    // the edges of that line go right round
    let ring = c.line_through(edge(near(&c, DVec3::new(5.0, 5.0, 2.0)), near(&c, DVec3::new(-5.0, 5.0, 2.0))));
    assert_eq!(ring.len(), 4);
    // taken out again it is as before
    c.delete_edges(&ring.iter().copied().collect()).unwrap();
    assert_eq!((c.points.len(), c.faces.len(), euler(&c)), (12, 10, 2));
    // one face cut in four: those beside have a point more
    let top = c.faces.iter().position(|f| f.iter().all(|p| c.points[*p as usize].z == 15.0)).unwrap() as u32;
    c.subdivide(&BTreeSet::from([top])).unwrap();
    assert_eq!((c.points.len(), c.faces.len(), euler(&c), c.faces.iter().filter(|f| f.len() == 5).count()), (17, 13, 2, 4));
    patches(&c).unwrap();
    // its middle point out again
    let middle = near(&c, DVec3::new(0.0, 0.0, 15.0));
    c.delete_points(&BTreeSet::from([middle])).unwrap();
    assert_eq!((c.faces.len(), euler(&c), c.faces.iter().any(|f| f.len() == 8)), (10, 2, true));
    // open and closed again
    let top = c.faces.iter().position(|f| f.len() == 8).unwrap() as u32;
    let at = edge(c.faces[top as usize][0], c.faces[top as usize][1]);
    c.delete_faces(&BTreeSet::from([top])).unwrap();
    assert!(!c.is_closed() && c.rim(at).unwrap().len() == 8);
    c.fill(at).unwrap();
    assert!(c.is_closed() && c.fill(at).is_err());
    // two points into one, in the middle
    let (a, b) = (near(&c, DVec3::new(5.0, 5.0, 0.0)), near(&c, DVec3::new(-5.0, 5.0, 0.0)));
    c.weld(&BTreeSet::from([a, b])).unwrap();
    near(&c, DVec3::new(0.0, 5.0, 0.0));
    assert_eq!(euler(&c), 2);
    // what would not be a form is refused, and leaves it as it was
    let was = c.clone();
    let (a, b) = (near(&c, DVec3::new(5.0, -5.0, 0.0)), near(&c, DVec3::new(-5.0, 5.0, 15.0)));
    assert!(c.weld(&BTreeSet::from([a, b])).is_err() && c == was);
}

#[test]
fn bridges_walls_and_images() {
    // a tunnel through a block of 3 by 3 by 1
    let mut c = Cage::block(DVec3::new(30.0, 30.0, 10.0), [3, 3, 1]);
    let mid = |c: &Cage, z: f64| (0..c.faces.len()).find(|k| (c.faces[*k].iter().map(|p| c.points[*p as usize]).sum::<DVec3>() / 4.0).distance(DVec3::Z * z) < 1e-9).unwrap() as u32;
    let (low, high) = (mid(&c, 0.0), mid(&c, 10.0));
    c.bridge(low, high, 2).unwrap();
    assert_eq!((euler(&c), c.is_closed()), (0, true));
    // by hand: 9000 less 1000, all edges sharp
    let mut hard = c.clone();
    hard.set_crease(&c.links().edges.into_keys().collect(), SHARP).unwrap();
    assert!((hard.mesh(1).volume() - 8000.0).abs() < 1e-6, "{}", hard.mesh(1).volume());
    // a sheet to a wall of 2
    for by in [2.0, -2.0] {
        let mut s = Cage::plane([10.0, 20.0], [2, 2]);
        s.thicken(by).unwrap();
        assert!(s.is_closed() && s.thicken(1.0).is_err());
        let all = s.links().edges.into_keys().collect();
        s.set_crease(&all, SHARP).unwrap();
        assert!((s.mesh(1).volume() - 400.0).abs() < 1e-9, "{}", s.mesh(1).volume());
    }
    // half a block and its image are one of 20
    let mut b = Cage::block(DVec3::splat(10.0), [2; 3]);
    b.mirror(DVec3::ZERO, DVec3::Z, 1e-6).unwrap();
    assert_eq!((euler(&b), b.is_closed()), (2, true));
    let all = b.links().edges.into_keys().collect();
    b.set_crease(&all, SHARP).unwrap();
    assert!((b.mesh(1).volume() - 2000.0).abs() < 1e-6);
    // apart from the plane there are two
    let mut b = Cage::block(DVec3::splat(10.0), [1; 3]);
    b.mirror(DVec3::NEG_Z * 5.0, DVec3::Z, 1e-6).unwrap();
    assert_eq!((euler(&b), b.points.len()), (4, 16));
}

#[test]
fn flattened_and_evened() {
    let mut c = Cage::plane([30.0, 30.0], [3, 3]);
    let slope = DVec3::new(0.3, -0.2, 1.0).normalize();
    for (k, p) in c.points.iter_mut().enumerate() {
        p.z = (-0.3 * p.x + 0.2 * p.y) + if k % 2 == 0 { 0.05 } else { -0.05 };
    }
    let all: BTreeSet<u32> = (0..16).collect();
    let mut f = c.clone();
    f.flatten(&all, None).unwrap();
    let m = f.points.iter().sum::<DVec3>() / 16.0;
    let n = (f.points[3] - m).cross(f.points[0] - m).normalize();
    assert!(f.points.iter().all(|p| (*p - m).dot(n).abs() < 1e-12) && n.dot(slope).abs() > 0.999);
    f.flatten(&BTreeSet::from([0]), Some((DVec3::Z * 7.0, DVec3::Z))).unwrap();
    assert!((f.points[0].z - 7.0).abs() < 1e-12);
    // a bump goes down to the middle of its neighbours
    let mut c = Cage::plane([30.0, 30.0], [2, 2]);
    c.points[4].z = 8.0;
    c.smooth(&BTreeSet::from([4]), 0.5).unwrap();
    assert!((c.points[4].z - 4.0).abs() < 1e-12);
}

#[test]
fn what_is_no_form_is_refused() {
    let mut c = cube();
    c.faces[0].reverse();
    assert!(c.check().unwrap_err().contains("same way"));
    let mut c = cube();
    c.points.push(DVec3::ZERO);
    assert!(c.check().is_err());
    let mut c = cube();
    c.creases.push(([0, 7], 1.0));
    c.creases.push(([1, 0], 1.0));
    assert!(c.check().is_err());
    // two blocks that touch in one point only
    let (a, mut b) = (cube(), cube());
    let k = a.points.iter().position(|p| *p == DVec3::ONE).unwrap() as u32;
    let j = b.points.iter().position(|p| *p == -DVec3::ONE).unwrap() as u32;
    b.points.iter_mut().for_each(|p| *p += DVec3::splat(2.0));
    let mut both = a.clone();
    both.points.extend(&b.points);
    both.faces.extend(b.faces.iter().map(|f| f.iter().map(|p| if *p == j { k } else { p + 8 }).collect()));
    both.points.swap_remove(8 + j as usize);
    both.faces.iter_mut().flatten().for_each(|p| if *p == 16 - 1 && j != 7 { *p = 8 + j });
    assert!(both.check().unwrap_err().contains("only there"));
}

/// Lines drawn out and turned: through their places, sharp where the line has corners.
#[test]
fn forms_from_lines() {
    let piece = |a: [f64; 2], b: [f64; 2]| vec![DVec3::new(a[0], 0.0, a[1]), DVec3::new(b[0], 0.0, b[1])];
    let square = [piece([5.0, 0.0], [15.0, 0.0]), piece([15.0, 0.0], [15.0, 10.0]), piece([15.0, 10.0], [5.0, 10.0]), piece([5.0, 10.0], [5.0, 0.0])];
    let line = Line::along(&square, 8).unwrap();
    assert_eq!((line.places.len(), line.round, line.corner.iter().filter(|c| **c).count()), (8, true, 4));
    // a square drawn out with its ends closed is a block, whichever way it is drawn
    for by in [DVec3::Y * 20.0, DVec3::NEG_Y * 20.0] {
        let c = Cage::drawn(&line, by, 2, true).unwrap();
        assert_eq!((euler(&c), c.is_closed()), (2, true));
        assert!((patches(&c).unwrap().volume() - 2000.0).abs() < 1e-6, "{}", patches(&c).unwrap().volume());
    }
    // open it is a tube of four walls
    assert_eq!(euler(&Cage::drawn(&line, DVec3::Y * 20.0, 2, false).unwrap()), 0);
    // turned about z it goes through its places: a square ring, near 2π·10·100 (the circle is
    // met at 12 places and followed by a cubic between)
    let c = Cage::turned(&line, DVec3::ZERO, DVec3::Z, TAU, 12, true).unwrap();
    let v = patches(&c).unwrap().volume();
    assert!((v / (TAU * 1000.0) - 1.0).abs() < 1e-3 && euler(&c) == 0, "{v}");
    let half = Cage::turned(&line, DVec3::ZERO, DVec3::Z, TAU / 2.0, 6, true).unwrap();
    assert_eq!((euler(&half), half.is_closed()), (2, true));
    // half a circle from pole to pole makes a ball, closed by the poles
    let arc: Vec<DVec3> = (0..=120).map(|i| { let a = (f64::from(i) * 1.5 - 90.0).to_radians(); DVec3::new(10.0 * a.cos(), 0.0, 10.0 * a.sin()) }).collect();
    let line = Line::along(&[arc], 8).unwrap();
    let c = Cage::turned(&line, DVec3::ZERO, DVec3::Z, TAU, 8, false).unwrap();
    assert_eq!((euler(&c), c.is_closed()), (2, true));
    for p in c.surface_points() {
        assert!((p.length() - 10.0).abs() < 1e-8, "{}", p.length());
    }
    let v = patches(&c).unwrap().volume() / (4000.0 / 3.0 * std::f64::consts::PI);
    assert!((v - 1.0).abs() < 0.01, "{v}");
    // what cannot be made says why
    assert!(Cage::turned(&line, DVec3::X * 5.0, DVec3::Z, TAU, 8, false).unwrap_err().contains("crosses"));
    assert!(Cage::drawn(&line, DVec3::ZERO, 1, false).is_err() && Line::along(&[vec![DVec3::X, DVec3::X]], 4).is_err());
}

fn near(c: &Cage, p: DVec3) -> u32 {
    c.points.iter().position(|q| q.distance(p) < 1e-9).unwrap_or_else(|| panic!("{p} in {:?}", c.points)) as u32
}

/// A line of edges round a block 3 high in rows of 1, and one across an open sheet.
#[test]
fn lines_slide_and_are_beveled() {
    let c = Cage::block(DVec3::new(2.0, 2.0, 3.0), [1, 1, 3]);
    let heights = |c: &Cage| { let mut z: Vec<i64> = c.points.iter().map(|p| (p.z * 1e6).round() as i64).collect(); z.sort_unstable(); z.dedup(); z };
    let level = |c: &Cage, z: f64| -> BTreeSet<Edge> { c.links().edges.into_keys().filter(|e| e.iter().all(|p| (c.points[*p as usize].z - z).abs() < 1e-9)).collect() };
    let line = level(&c, 1.0);
    assert_eq!(line.len(), 4);
    let mut to = vec![];
    for by in [0.5, -0.5] {
        let mut s = c.clone();
        s.slide(&line, by).unwrap();
        assert_eq!(s.faces, c.faces);
        to.push(heights(&s));
    }
    to.sort();
    assert_eq!(to, [vec![0, 500_000, 2_000_000, 3_000_000], vec![0, 1_500_000, 2_000_000, 3_000_000]]);
    // a row of four faces from 0.75 to 1.25, sharp on both sides where the line was
    let mut b = c.clone();
    b.set_crease(&line, SHARP).unwrap();
    b.bevel(&line, 0.25).unwrap();
    assert_eq!((b.faces.len(), euler(&b), b.is_closed()), (c.faces.len() + 4, 2, true));
    assert_eq!(heights(&b), [0, 750_000, 1_250_000, 2_000_000, 3_000_000]);
    assert_eq!(b.creases.iter().map(|x| x.0).collect::<BTreeSet<_>>(), level(&b, 0.75).union(&level(&b, 1.25)).copied().collect());
    // two lines at once, beside each other
    let mut b = c.clone();
    b.bevel(&line.union(&level(&c, 2.0)).copied().collect(), 0.25).unwrap();
    assert_eq!((b.faces.len(), euler(&b)), (c.faces.len() + 8, 2));
    assert_eq!(heights(&b), [0, 750_000, 1_250_000, 1_750_000, 2_250_000, 3_000_000]);
    patches(&b).unwrap();

    // from rim to rim, and one that ends inside: its last face has three sides
    let sheet = Cage::plane([4.0, 4.0], [4, 4]);
    let up = |to: i32| -> BTreeSet<Edge> { (-2..to).map(|y| edge(near(&sheet, DVec3::new(0.0, y.into(), 0.0)), near(&sheet, DVec3::new(0.0, f64::from(y) + 1.0, 0.0)))).collect() };
    for (to, points, threes) in [(2, 5, 0), (1, 3, 1)] {
        let mut b = sheet.clone();
        b.bevel(&up(to), 0.25).unwrap();
        assert_eq!((b.points.len(), b.faces.len(), euler(&b)), (25 + points, 16 + up(to).len(), 1));
        assert_eq!(b.faces.iter().filter(|f| f.len() == 3).count(), threes);
        near(&b, DVec3::new(0.25, -2.0, 0.0));
        near(&b, DVec3::new(-0.25, 0.0, 0.0));
        // still flat, still facing up, still as large
        let area: f64 = (0..b.faces.len() as u32).map(|f| face_normal(&b, f)).map(|n| { assert!(n.z > 0.0); n.z / 2.0 }).sum();
        assert!((area - 16.0).abs() < 1e-9);
    }
    // what cannot be is refused and changes nothing
    let was = sheet.clone();
    let mut s = sheet.clone();
    let rim: BTreeSet<Edge> = sheet.links().edges.iter().filter(|(_, f)| f.len() == 1).map(|x| *x.0).collect();
    assert!(s.bevel(&rim, 0.2).is_err());
    let inside = edge(near(&s, DVec3::ZERO), near(&s, DVec3::X));
    assert!(s.bevel(&BTreeSet::from([inside]), 0.2).is_err());
    let cross: BTreeSet<Edge> = sheet.links().edges.into_keys().filter(|e| e.contains(&near(&sheet, DVec3::ZERO))).collect();
    assert!(s.slide(&cross, 0.2).is_err() && s.bevel(&cross, 0.2).is_err() && s.slide(&rim, 1.0).is_err());
    assert_eq!(s, was);
}

#[test]
fn points_are_put_on_edges_and_joined() {
    let c = Cage::block(DVec3::splat(4.0), [1; 3]);
    let at = |x: f64, y: f64| near(&c, DVec3::new(x, y, 4.0));
    // two opposite edges of the top, cut a quarter along: the cut is straight, the sides get a point
    let pair = [(at(-2.0, -2.0), at(2.0, -2.0)), (at(2.0, 2.0), at(-2.0, 2.0))];
    let mut d = c.clone();
    let made = d.insert_points(&pair, 0.25).unwrap();
    assert_eq!((d.faces.len(), euler(&d), d.faces.iter().filter(|f| f.len() == 5).count()), (7, 2, 2));
    let x: Vec<f64> = made.iter().map(|p| d.points[*p as usize].x).collect();
    assert!(x.len() == 2 && (x[0] + 1.0).abs() < 1e-12 && (x[0] - x[1]).abs() < 1e-12, "{x:?}");
    patches(&d).unwrap();
    // across a face, corner to corner
    let mut d = c.clone();
    d.connect(&BTreeSet::from([at(-2.0, -2.0), at(2.0, 2.0)])).unwrap();
    assert_eq!((d.faces.len(), euler(&d), d.faces.iter().filter(|f| f.len() == 3).count()), (7, 2, 2));
    assert!(c.clone().connect(&BTreeSet::from([at(-2.0, -2.0), at(2.0, -2.0)])).is_err());
}

#[test]
fn the_surface_goes_through_its_points() {
    for c in [cube(), Cage::ball(10.0, 2), Cage::plane([10.0, 6.0], [3, 2]), Cage::block(DVec3::new(9.0, 4.0, 2.0), [3, 2, 1])] {
        let mut d = c.clone();
        d.interpolate().unwrap();
        for (p, q) in c.points.iter().zip(d.surface_points()) {
            assert!(p.distance(q) < 1e-6, "{p} {q}");
        }
        assert_eq!((d.faces, d.creases), (c.faces, c.creases));
    }
}

/// A quarter of a ring, put round four times, is the ring.
#[test]
fn a_part_goes_round_an_axis() {
    let ring = Cage::torus(20.0, 5.0, 8, 6);
    let mut part = ring.clone();
    let middle = |c: &Cage, f: usize| c.faces[f].iter().map(|p| c.points[*p as usize]).sum::<DVec3>();
    let rest = (0..ring.faces.len()).filter(|f| { let m = middle(&ring, *f); !(m.x > 0.0 && m.y > 0.0) }).map(|f| f as u32).collect();
    part.delete_faces(&rest).unwrap();
    assert_eq!(part.faces.len(), 12);
    part.repeat_round(DVec3::ZERO, DVec3::Z, 4, 1e-4).unwrap();
    assert_eq!((part.faces.len(), part.points.len(), euler(&part), part.is_closed()), (48, 48, 0, true));
    let (a, b) = (patches(&part).unwrap().volume(), patches(&ring).unwrap().volume());
    assert!((a - b).abs() < 1e-6 * b && b > 1000.0, "{a} {b}");
    assert!(ring.clone().repeat_round(DVec3::ZERO, DVec3::Z, 1, 1e-4).is_err());
}
