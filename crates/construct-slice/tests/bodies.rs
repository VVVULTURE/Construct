//! Bodies that overlap, and small holes, on the machines that cut.
use construct_mesh::TriMesh;

/// A closed mesh of the cells between the given planes that `solid` says are full.
fn blocks(x: &[f64], y: &[f64], z: &[f64], solid: impl Fn(usize, usize, usize) -> bool) -> TriMesh {
    let n = [x.len() - 1, y.len() - 1, z.len() - 1];
    let full = |c: [isize; 3]| (0..3).all(|k| c[k] >= 0 && (c[k] as usize) < n[k]) && solid(c[0] as usize, c[1] as usize, c[2] as usize);
    let mut m = TriMesh { positions: vec![], indices: vec![] };
    for i in 0..n[0] as isize {
        for j in 0..n[1] as isize {
            for k in 0..n[2] as isize {
                if !full([i, j, k]) {
                    continue;
                }
                for axis in 0..3 {
                    for side in 0..2 {
                        let mut to = [i, j, k];
                        to[axis] += 2 * side - 1;
                        if full(to) {
                            continue;
                        }
                        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                        let at = |a: isize, b: isize| {
                            let mut c = [i, j, k];
                            c[axis] += side;
                            c[u] += a;
                            c[v] += b;
                            [x[c[0] as usize] as f32, y[c[1] as usize] as f32, z[c[2] as usize] as f32]
                        };
                        let first = m.positions.len() as u32;
                        m.positions.extend([at(0, 0), at(1, 0), at(1, 1), at(0, 1)]);
                        let t = if side == 1 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
                        m.indices.extend(t.map(|q| first + q));
                    }
                }
            }
        }
    }
    m
}

fn join(a: &TriMesh, b: &TriMesh, by: [f32; 3], inside_out: bool) -> TriMesh {
    let mut m = a.clone();
    let base = m.positions.len() as u32;
    m.positions.extend(b.positions.iter().map(|p| [p[0] + by[0], p[1] + by[1], p[2] + by[2]]));
    for t in b.indices.chunks_exact(3) { m.indices.extend(if inside_out { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] }.map(|i| i + base)); }
    m
}

/// Bodies that overlap are one solid, hollows stay hollow: the same as one body of that shape, on
/// every machine.
#[test]
fn overlapping_bodies_are_one() {
    use construct_slice::{cam, check};
    let mut x = 11u64;
    let mut dice = |n: u64| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) % n
    };
    let count = if std::env::var_os("CONSTRUCT_MANY").is_some() { 60 } else { 6 };
    for n in 0..count {
        // boxes on a grid of 2 mm, the second always across the first; and a hollow in the first
        let boxes: Vec<[[usize; 2]; 3]> = (0..2 + dice(3) as usize).map(|k| {
            let mut side = |most: u64| { let a = dice(most) as usize; [a, a + 2 + dice(4) as usize] };
            if k == 0 { [[1, 7], [1, 7], [0, 4]] } else { [side(8), side(8), [0, 1 + dice(4) as usize]] }
        }).collect();
        let hollow = [[2, 4], [2, 4], [1, 2]];
        let has = |b: &[[usize; 2]; 3], i: usize, j: usize, k: usize| i >= b[0][0] && i < b[0][1] && j >= b[1][0] && j < b[1][1] && k >= b[2][0] && k < b[2][1];
        let grid: Vec<f64> = (0..=14).map(|k| k as f64 * 2.0).collect();
        let up: Vec<f64> = (0..=5).map(|k| k as f64 * 2.0).collect();
        let first = blocks(&grid, &grid, &up, |i, j, k| has(&boxes[0], i, j, k) && !has(&hollow, i, j, k));
        let apart = boxes[1..].iter().fold(first, |m, b| join(&m, &blocks(&grid, &grid, &up, |i, j, k| has(b, i, j, k)), [0.0; 3], false));
        let one = blocks(&grid, &grid, &up, |i, j, k| (has(&boxes[0], i, j, k) && !has(&hollow, i, j, k)) || boxes[1..].iter().any(|b| has(b, i, j, k)));
        let c = cam::CutSettings::default();
        let ((la, ca, a), (lb, _, b)) = (cam::profile_cut(&apart, &c).unwrap(), cam::profile_cut(&one, &c).unwrap());
        assert!(la.len() == lb.len() && (a - b).abs() < 0.05, "{n}: cut {a} of {b} {boxes:?}");
        check::cut(&apart, &c, &ca).unwrap();
        assert!(cam::cut_left_out(&apart, &c, &la).is_empty() && cam::cut_left_out(&one, &c, &lb).is_empty(), "{n}: {boxes:?}");
        let ms = cam::MillSettings::default();
        let tp = cam::plan(&apart, &ms).unwrap();
        let sim = cam::check(&one, &tp, &cam::mill_gcode(&tp).0).unwrap();
        assert!(sim.fault().is_none() && sim.max_uncut < 0.01, "{n}: milled {:?} {} {boxes:?}", sim.fault(), sim.max_uncut);
    }
}

/// A hole narrower than the cut, or than the cells of a large plate, cannot be cut, and is named.
#[test]
fn a_hole_too_small_to_cut_is_named() {
    use construct_slice::cam::{CutSettings, cut_left_out, profile_cut};
    for (size, hole, kerf, gone) in [(60.0, 1.0, 0.2, false), (60.0, 1.0, 1.5, true), (60.0, 0.15, 0.2, true), (3000.0, 20.0, 0.2, false)] {
        let at = size * 0.3;
        let m = blocks(&[0.0, at, at + hole, size], &[0.0, at, at + hole, size], &[0.0, 3.0], |i, j, _| i != 1 || j != 1);
        let c = CutSettings { kerf, ..Default::default() };
        let loops = profile_cut(&m, &c).unwrap().0;
        let left = cut_left_out(&m, &c, &loops);
        assert_eq!(left.len(), gone as usize, "plate {size} hole {hole} kerf {kerf}: {left:?}");
        assert_eq!(loops.len(), 2 - gone as usize);
        if let Some((p, s)) = left.first() {
            assert!((p.x - at - hole / 2.0).abs() < 1e-3 && (p.y - at - hole / 2.0).abs() < 1e-3 && (s - hole).abs() < 1e-3, "{left:?}");
        }
    }
}

/// On a large plate the grid may or may not see a small hole: it is cut or named, never neither.
#[test]
fn a_hole_is_cut_or_named() {
    use construct_slice::cam::{CutSettings, cut_left_out, profile_cut};
    let (c, mut cut) = (CutSettings::default(), 0);
    for n in 0..12 {
        let at = 900.0 + n as f64 * 0.37;
        let m = blocks(&[0.0, at, at + 0.8, 3000.0], &[0.0, at, at + 0.8, 3000.0], &[0.0, 3.0], |i, j, _| i != 1 || j != 1);
        let loops = profile_cut(&m, &c).unwrap().0;
        assert_eq!(loops.len() - 1 + cut_left_out(&m, &c, &loops).len(), 1, "at {at}");
        cut += loops.len() - 1;
    }
    assert!(cut > 0 && cut < 12, "{cut}");
}
