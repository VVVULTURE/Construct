//! The G-code as the machine takes it, read back and held against the part.
use construct_mesh::TriMesh;
use construct_slice::cam::*;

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

struct Milled {
    /// Rapid moves into material: where, how deep.
    crashes: Vec<([f64; 3], f64)>,
    /// Deepest cut into the part, and where.
    gouge: (f64, [f64; 2]),
    /// Most left over what a cutter of this size could take away at best, and where.
    rest: (f64, [f64; 2]),
}

const C: f64 = 0.25;

/// Follows the program with a flat cutter of radius `r` through the stock; `top` is the part's height.
fn mill(code: &str, tp: &Toolpath, r: f64, top: impl Fn(f64, f64) -> Option<f64>) -> Milled {
    let (lo, hi) = (tp.stock_min, tp.stock_max);
    let (nx, ny) = (((hi.x - lo.x) / C).ceil() as usize, ((hi.y - lo.y) / C).ceil() as usize);
    let mut stock = vec![hi.z; nx * ny];
    let centre = |i: usize, j: usize| [lo.x + (i as f64 + 0.5) * C, lo.y + (j as f64 + 0.5) * C];
    let mut m = Milled { crashes: vec![], gouge: (0.0, [0.0; 2]), rest: (0.0, [0.0; 2]) };
    let mut at = [lo.x, lo.y, hi.z + 100.0];
    let mut rapid = true;
    let mut go = |from: [f64; 3], to: [f64; 3], rapid: bool, crashes: &mut Vec<([f64; 3], f64)>| {
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let l2 = dx * dx + dy * dy;
        let cells = |a: f64, b: f64, o: f64, n: usize| ((((a.min(b) - r - o) / C).floor().max(0.0)) as usize).min(n)..((((a.max(b) + r - o) / C).ceil().max(0.0)) as usize).min(n);
        let mut deep = 0.0f64;
        for j in cells(from[1], to[1], lo.y, ny) {
            for i in cells(from[0], to[0], lo.x, nx) {
                let c = centre(i, j);
                let t = if l2 > 0.0 { (((c[0] - from[0]) * dx + (c[1] - from[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let (ex, ey) = (from[0] + dx * t - c[0], from[1] + dy * t - c[1]);
                // the rim of the cutter is left out for rapids: a cell is not a point
                let rr = if rapid { r - 2.0 * C } else { r };
                if ex * ex + ey * ey <= rr * rr {
                    let z = if l2 > 0.0 { from[2] + (to[2] - from[2]) * t } else { from[2].min(to[2]) };
                    let s = &mut stock[j * nx + i];
                    if rapid {
                        deep = deep.max(*s - z);
                    }
                    *s = s.min(z);
                }
            }
        }
        if deep > 0.01 {
            crashes.push((to, deep));
        }
    };
    for line in code.lines() {
        let line = line.split(['(', ';']).next().unwrap();
        let mut to = at;
        let (mut moves, mut peck) = (false, false);
        for w in line.split_whitespace() {
            let v = || w[1..].parse::<f64>().unwrap();
            match w.as_bytes()[0] {
                b'G' if v() == 0.0 => rapid = true,
                b'G' if v() == 1.0 => rapid = false,
                b'G' if v() == 83.0 => peck = true,
                b'X' => (to[0], moves) = (v(), true),
                b'Y' => (to[1], moves) = (v(), true),
                b'Z' => (to[2], moves) = (v(), true),
                _ => {}
            }
        }
        if peck {
            go([to[0], to[1], at[2]], to, false, &mut m.crashes);
        } else if moves {
            go(at, to, rapid, &mut m.crashes);
            at = to;
        }
    }
    // what a cutter could leave at best: the lowest it can stand over each place, in gaps that
    // it fits with a little to spare
    let round = |r: f64| -> Vec<(isize, isize)> {
        let n = (r / C).ceil() as isize;
        (-n..=n).flat_map(|a| (-n..=n).map(move |b| (a, b))).filter(|(a, b)| ((a * a + b * b) as f64).sqrt() * C <= r).collect()
    };
    let (disc, wide) = (round(r), round(r + 1.5 * C));
    let part: Vec<f64> = (0..nx * ny).map(|k| { let c = centre(k % nx, k / nx); top(c[0], c[1]).unwrap_or(lo.z) }).collect();
    let over = |v: &[f64], i: isize, j: isize, disc: &[(isize, isize)], or: f64, pick: fn(f64, f64) -> f64, start: f64| {
        disc.iter().map(|(a, b)| (i + a, j + b)).map(|(a, b)| if a < 0 || b < 0 || a >= nx as isize || b >= ny as isize { or } else { v[b as usize * nx + a as usize] }).fold(start, pick)
    };
    let all = |f: &dyn Fn(isize, isize) -> f64| -> Vec<f64> { (0..nx * ny).map(|k| f((k % nx) as isize, (k / nx) as isize)).collect() };
    let stand = all(&|i, j| over(&part, i, j, &wide, lo.z, f64::max, lo.z));
    let best = all(&|i, j| over(&stand, i, j, &disc, lo.z, f64::min, f64::INFINITY));
    // two cells about each place: walls are as good as the planner's own accuracy
    let near: Vec<(isize, isize)> = (-3..=3).flat_map(|a| (-3..=3).map(move |b| (a, b))).collect();
    for j in 0..ny {
        for i in 0..nx {
            let (s, c, i, j) = (stock[j * nx + i], centre(i, j), i as isize, j as isize);
            let gouge = over(&part, i, j, &near, lo.z, f64::min, f64::INFINITY) - s;
            if gouge > m.gouge.0 { m.gouge = (gouge, c) }
            let rest = s - over(&best, i, j, &near, lo.z, f64::max, lo.z);
            if rest > m.rest.0 { m.rest = (rest, c) }
        }
    }
    m
}

/// The part's height over a place, from its mesh.
fn height(m: &TriMesh) -> impl Fn(f64, f64) -> Option<f64> + '_ {
    move |x, y| {
        let v = |i: u32| m.positions[i as usize].map(f64::from);
        m.indices.chunks_exact(3).filter_map(|t| {
            let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
            let den = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if den.abs() < 1e-9 { return None }
            let w1 = ((x - a[0]) * (c[1] - a[1]) - (y - a[1]) * (c[0] - a[0])) / den;
            let w2 = ((b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])) / den;
            (w1 >= -1e-9 && w2 >= -1e-9 && w1 + w2 <= 1.0 + 1e-9).then(|| a[2] + (b[2] - a[2]) * w1 + (c[2] - a[2]) * w2)
        }).max_by(f64::total_cmp)
    }
}

/// Plans, follows the program with the reader here and with the crate's own, and gives what is left.
fn done(what: &str, mesh: &TriMesh, s: &MillSettings) -> Milled {
    let tp = plan(mesh, s).unwrap();
    let (g, _) = mill_gcode(&tp);
    let mut m = mill(&g, &tp, s.tool.diameter / 2.0, height(mesh));
    let sim = check(mesh, &tp, &g).unwrap();
    println!("{what}: {} rapids into material; gouge {:.3} at {:.1?}; left over the best {:.2} at {:.1?}; its own check: {:?}", m.crashes.len(), m.gouge.0, m.gouge.1, m.rest.0, m.rest.1, sim.fault());
    assert!(m.crashes.is_empty() && sim.crashes.is_empty(), "{what}: {:?} {:?}", m.crashes.first(), sim.crashes.first());
    assert!(m.gouge.0 < 1e-3 && sim.gouged_cells == 0, "{what}: {:?} {:?}", m.gouge, sim.fault());
    // on slopes a step may be left; the two readers' grids differ, and with them the narrowest
    // gaps they count
    assert!(sim.max_uncut < s.stepdown + 0.01 && m.rest.0 < s.stepdown + 0.01, "{what}: {} {:?}", sim.max_uncut, m.rest);
    m.rest.0 = m.rest.0.max(if sim.max_uncut < 0.01 { 0.0 } else { sim.max_uncut });
    m
}

/// A block of 40 x 30 x 10 with a pocket of 24 x 14 down to `floor`.
fn pocket(floor: f64) -> (TriMesh, impl Fn(f64, f64) -> Option<f64>) {
    let mesh = blocks(&[0.0, 8.0, 32.0, 40.0], &[0.0, 8.0, 22.0, 30.0], &[0.0, floor, 10.0], |i, j, k| k == 0 || i != 1 || j != 1);
    (mesh, move |x: f64, y: f64| (x > 0.0 && x < 40.0 && y > 0.0 && y < 30.0).then(|| if x > 8.0 && x < 32.0 && y > 8.0 && y < 22.0 { floor } else { 10.0 }))
}

#[test]
fn pockets_and_walls_are_cut_clean() {
    let base = MillSettings::default();
    for (what, floor, stepover) in [("pocket", 6.0, 0.4), ("floor between levels", 5.0, 0.4), ("stepover 0.6", 6.0, 0.6), ("stepover 0.9", 6.0, 0.9), ("stepover 1", 6.0, 1.0)] {
        assert!(done(what, &pocket(floor).0, &MillSettings { stepover, ..base.clone() }).rest.0 < 0.01);
    }
    // walls of 1 mm between pockets, which a tool that stays down must not go through
    let xs: Vec<f64> = (0..=8).map(|k| (k / 2) as f64 * 8.0 + (k % 2) as f64).collect();
    let mesh = blocks(&xs, &[0.0, 1.0, 20.0, 21.0], &[0.0, 6.0, 10.0], |i, j, k| k == 0 || i % 2 == 0 || j != 1);
    for stepover in [0.4, 0.8, 1.0] {
        assert!(done(&format!("walls, stepover {stepover}"), &mesh, &MillSettings { stepover, ..base.clone() }).rest.0 < 0.01);
    }
}

/// What lies between two levels is seen: a flange thinner than a step, level or sloping.
#[test]
fn what_is_thinner_than_a_step_stays() {
    let s = MillSettings::default();
    let flange = |z0: f64, z1: f64| blocks(&[0.0, 10.0, 20.0, 30.0], &[0.0, 10.0, 20.0, 30.0], &[0.0, z0, z1, 10.0], |i, j, k| k == 1 || (i == 1 && j == 1));
    for (a, b) in [(4.6, 5.4), (4.01, 4.02), (4.0, 6.0), (5.9, 6.1), (8.5, 9.5)] {
        assert!(done(&format!("flange {a} to {b}"), &flange(a, b), &s).rest.0 < 0.01);
    }
    let mut m = flange(4.6, 5.4);
    m.positions.iter_mut().filter(|p| p[2] > 1.0 && p[2] < 9.0).for_each(|p| p[2] += (p[0] - 15.0) * 0.1);
    done("sloping flange", &m, &s);
}

/// Blocks at random: a grid of towers of any height, some with a hollow under a roof.
#[test]
fn parts_at_random_are_cut_without_harm() {
    let mut x = 7u64;
    let mut dice = |n: u64| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) % n
    };
    let count = if std::env::var_os("CONSTRUCT_MANY").is_some() { 400 } else { 12 };
    let mut rest = vec![];
    for n in 0..count {
        let mut line = |k: usize, least: u64, by: f64| { let mut at = 0.0; let mut v = vec![0.0]; for _ in 0..k { at += (least + dice(30)) as f64 * by; v.push(at); } v };
        let (xs, ys) = (line(4, 5, 0.4), line(4, 5, 0.4));
        let zs = line(5, 1, 0.12);
        let full: Vec<bool> = (0..80).map(|_| dice(3) > 0).collect();
        // the lowest is whole, so that it is one part
        let mut mesh = blocks(&xs, &ys, &zs, |i, j, k| k == 0 || full[i * 20 + j * 5 + k]);
        if n % 3 == 0 {
            // aslant, all but the bottom
            mesh.positions.iter_mut().filter(|p| p[2] > 0.0).for_each(|p| p[2] += p[0] * 0.05 + p[1] * 0.03);
        }
        let s = MillSettings { stepdown: [0.7, 2.0, 5.0][dice(3) as usize], stepover: [0.3, 0.5, 0.8, 1.0][dice(4) as usize], tool: Tool { diameter: [3.0, 6.0][dice(2) as usize], flutes: 2, flute_length: 60.0 }, ..MillSettings::default() };
        let left = done(&format!("part {n}"), &mesh, &s).rest;
        // a slope is left in steps, the rest is cut down to the part, as both readers see it
        assert!(left.0 < if n % 3 == 0 { s.stepdown + 0.01 } else { 0.01 }, "part {n}: {left:?} {s:?}");
        rest.push(left.0);
    }
    rest.sort_by(f64::total_cmp);
    println!("left over the best: middle {:.2}, most {:.2}", rest[rest.len() / 2], rest[rest.len() - 1]);
}

/// What each controller gets is as sound as what it was made from, holes and all, and a program
/// that was spoiled is found out by its line.
#[test]
fn a_program_is_checked_as_it_is_written() {
    use construct_slice::tools::{Post, post_process};
    let (mesh, _) = pocket(5.0);
    let mut tp = plan(&mesh, &MillSettings::default()).unwrap();
    // a hole through the floor of the pocket, as if one had been found
    tp.holes.push((glam::DVec2::new(20.0, 15.0), 6.0, 5.0));
    tp.passes.push(Pass { kind: MoveKind::Drill, z: 5.0, pts: vec![glam::DVec2::new(20.0, 15.0)], closed: false, from: None, open: false, helix: None });
    let (g, _) = mill_gcode(&tp);
    for post in Post::ALL {
        let code = post_process(&g, post, 3);
        assert_eq!(check(&mesh, &tp, &code).unwrap().fault(), None, "{}", post.label());
    }
    let lines: Vec<&str> = g.lines().collect();
    let spoil = |n: usize, by: &str| check(&mesh, &tp, &lines.iter().enumerate().map(|(k, l)| if k == n { by } else { l }).collect::<Vec<_>>().join("\n")).map(|s| s.fault());
    // the first plunge in the pocket as a rapid, and a pass over the outside that goes 3 mm too deep
    let x = |l: &str| l.split(['X', ' ']).nth(2).and_then(|v| v.parse::<f64>().ok());
    let plunge = (2..lines.len()).find(|n| lines[*n].starts_with("G1 Z8.000") && x(lines[n - 2]).is_some_and(|x| x > 12.0 && x < 28.0)).unwrap();
    let why = spoil(plunge, "G0 Z8.0").unwrap().unwrap();
    assert!(why.starts_with(&format!("line {} (G0 Z8.0) is a rapid move 2.00 mm deep", plunge + 1)), "{why}");
    let last = lines.iter().rposition(|l| l.starts_with("G1 X")).unwrap();
    let why = spoil(last, "G1 X3 Y3 Z2").unwrap().unwrap();
    assert!(why.starts_with(&format!("line {} (G1 X3 Y3 Z2) cuts ", last + 1)), "{why}");
    assert!(spoil(last, "G2 X3 Y3 I1").is_err_and(|e| e.contains("G2")), "an arc is not followed, so it is not waved through");
    assert!(spoil(last, "G1 X3 Yq").is_err());
}

#[test]
#[ignore]
fn how_long_the_check_takes() {
    for k in [1.0, 3.0, 6.0] {
        let mut m = pocket(6.0).0;
        m.positions.iter_mut().for_each(|p| (p[0], p[1]) = (p[0] * k, p[1] * k));
        let t = std::time::Instant::now();
        let tp = plan(&m, &MillSettings::default()).unwrap();
        let (a, t) = (t.elapsed().as_millis(), std::time::Instant::now());
        let (g, _) = mill_gcode(&tp);
        let (b, t) = (t.elapsed().as_millis(), std::time::Instant::now());
        check(&m, &tp, &g).unwrap();
        println!("{} x {} mm, {} lines: plan {a} ms, G-code {b}, check {}", 40.0 * k, 30.0 * k, g.lines().count(), t.elapsed().as_millis());
    }
}

/// What is left uncut within reach is a figure: a pass left out shows, an inner corner does not.
#[test]
fn what_could_have_been_cut_is_counted() {
    let mesh = pocket(6.0).0;
    let mut tp = plan(&mesh, &MillSettings::default()).unwrap();
    let whole = check(&mesh, &tp, &mill_gcode(&tp).0).unwrap();
    assert!(whole.max_uncut == 0.0 && whole.uncut_volume == 0.0 && whole.max_rest > 3.9, "{} {} {}", whole.max_uncut, whole.uncut_volume, whole.max_rest);
    // nothing done inside the pocket on its lowest level, 2 mm deep
    let inside = |p: &Pass| p.pts.iter().all(|q| q.x > 8.0 && q.x < 32.0 && q.y > 8.0 && q.y < 22.0);
    tp.passes.retain(|p| !(inside(p) && (p.z - 6.0).abs() < 1e-6));
    let less = check(&mesh, &tp, &mill_gcode(&tp).0).unwrap();
    assert!((less.max_uncut - 2.0).abs() < 1e-6 && less.uncut_volume > 500.0 && less.uncut_volume < 24.0 * 14.0 * 2.0, "{} {}", less.max_uncut, less.uncut_volume);
}

/// Many small steps cost a strip each, not a whole level each.
#[test]
fn many_small_steps_do_not_run_away() {
    let n = 60;
    let line = |k: usize, by: f64| (0..=k).map(|i| i as f64 * by).collect::<Vec<f64>>();
    let stairs = blocks(&line(n, 1.0), &[0.0, 30.0], &line(n, 0.15), |i, _, k| k <= n - 1 - i);
    let plain = blocks(&[0.0, 60.0], &[0.0, 30.0], &[0.0, 9.0], |_, _, _| true);
    let s = MillSettings::default();
    let length = |m: &TriMesh| mill_gcode(&plan(m, &s).unwrap()).1.cutting_length;
    let m = done("60 steps of 0.15", &stairs, &s);
    println!("cutting {:.0} mm against {:.0} for a block of that size", length(&stairs), length(&plain));
    assert!(m.rest.0 < 0.01, "{:?}", m.rest);
}

/// A program says its heights to a thousandth of a millimetre. That it cuts a floor by less than
/// that is no reason not to write it.
#[test]
fn floors_between_two_thousandths_are_milled() {
    for floor in [5.0, 5.0004, 5.0005, 5.0006, 4.99951, 5.00049] {
        // a step: high on the left, low on the right
        let m = steps(&[(0.0, 10.0, 10.0), (10.0, 30.0, floor)], 20.0);
        let s = MillSettings { stock_top: 1.0, ..Default::default() };
        let tp = plan(&m, &s).unwrap();
        let sim = check(&m, &tp, &mill_gcode(&tp).0).unwrap();
        assert_eq!(sim.fault(), None, "a floor at {floor}");
        // two thousandths too deep is
        let z = tp.passes.iter().map(|p| p.z).min_by(|a, b| (a - floor).abs().total_cmp(&(b - floor).abs())).unwrap();
        let deep = mill_gcode(&tp).0.replace(&format!("Z{z:.3}"), &format!("Z{:.3}", z - 0.002));
        assert!(check(&m, &tp, &deep).unwrap().fault().is_some_and(|f| f.contains("into the part")), "a floor at {floor}");
    }
}

/// Blocks side by side along x, each from one place to another and so high, all `wide` in y.
fn steps(all: &[(f64, f64, f64)], wide: f64) -> TriMesh {
    let mut m = TriMesh { positions: vec![], indices: vec![] };
    for (x0, x1, h) in all {
        let base = m.positions.len() as u32;
        for z in [0.0, *h] {
            for (x, y) in [(*x0, 0.0), (*x1, 0.0), (*x1, wide), (*x0, wide)] {
                m.positions.push([x as f32, y as f32, z as f32]);
            }
        }
        for q in [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [1, 2, 6, 5], [2, 3, 7, 6], [3, 0, 4, 7]] {
            m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]].map(|i| base + i));
        }
    }
    m
}

/// Stock over the part comes off, however much there is.
#[test]
fn stock_over_the_part_is_milled_off() {
    let m = blocks(&[0.0, 20.0, 40.0], &[0.0, 30.0], &[0.0, 5.0, 12.0], |i, _, k| k == 0 || i == 1);
    for over in [0.0, 0.3, 1.0, 3.0, 8.0] {
        let s = MillSettings { stock_top: over, tool: Tool { diameter: 6.0, flutes: 2, flute_length: 40.0 }, ..Default::default() };
        let tp = plan(&m, &s).unwrap();
        let r = check(&m, &tp, &mill_gcode(&tp).0).unwrap();
        assert!(r.max_uncut < 0.01 && r.max_gouge < 1e-3 && r.fault().is_none(), "{over} over it: {} left, {} deep", r.max_uncut, r.max_gouge);
    }
}

/// A cutter wider than the stock beside the part: nothing is said to be left that it cannot reach.
#[test]
fn a_thin_margin_is_not_taken_for_material_left() {
    let m = blocks(&[0.0, 20.0, 40.0], &[0.0, 30.0], &[0.0, 5.0, 12.0], |i, _, k| k == 0 || i == 1);
    for margin in [0.0, 1.0, 2.0] {
        let s = MillSettings { stock_margin: margin, tool: Tool { diameter: 8.0, flutes: 2, flute_length: 40.0 }, ..Default::default() };
        let tp = plan(&m, &s).unwrap();
        let r = check(&m, &tp, &mill_gcode(&tp).0).unwrap();
        assert!(r.max_uncut < 0.01 && r.max_gouge < 1e-3, "margin {margin}: {} left, {} deep", r.max_uncut, r.max_gouge);
    }
}
