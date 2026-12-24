//! Turning, 3D finishing and plate cutting: their G-code read back and held against the part.
use construct_mesh::TriMesh;
use construct_slice::cam::*;
use construct_slice::cam3d::{Cutter, Finish3d, finish, finish_gcode};
use construct_slice::nest::*;
use construct_slice::turn::{self, TurnSettings};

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

/// The words of a line that moves something: G0 or G1, and where to.
struct Reader { rapid: bool, at: [f64; 3] }

impl Reader {
    fn new() -> Reader { Reader { rapid: true, at: [f64::NAN; 3] } }
    fn next(&mut self, line: &str) -> Option<([f64; 3], [f64; 3], bool)> {
        let line = line.split(['(', ';']).next().unwrap();
        let (from, mut moves) = (self.at, false);
        for w in line.split_whitespace() {
            let v = || w[1..].parse::<f64>().unwrap();
            match w.as_bytes()[0] {
                b'G' if v() < 2.0 => self.rapid = v() == 0.0,
                k @ b'X'..=b'Z' => (self.at[(k - b'X') as usize], moves) = (v(), true),
                _ => {}
            }
        }
        moves.then_some((from, self.at, self.rapid))
    }
}

/// A body turned about z from (z, radius) steps.
fn turned(steps: &[(f64, f64)]) -> TriMesh {
    let n = 96;
    let mut m = TriMesh { positions: vec![], indices: vec![] };
    for (z, r) in steps {
        for k in 0..n {
            let a = std::f64::consts::TAU * k as f64 / n as f64;
            m.positions.push([(r * a.cos()) as f32, (r * a.sin()) as f32, *z as f32]);
        }
    }
    for j in 0..steps.len() as u32 - 1 {
        for k in 0..n as u32 {
            let q = |j: u32, k: u32| j * n as u32 + k % n as u32;
            m.indices.extend([q(j, k), q(j, k + 1), q(j + 1, k + 1), q(j, k), q(j + 1, k + 1), q(j + 1, k)]);
        }
    }
    m
}

/// Follows a lathe program: rapids into material, the deepest cut into the part, and the most
/// taken off the radius at once.
fn lathe(what: &str, mesh: &TriMesh, s: &TurnSettings, part: impl Fn(f64) -> f64) -> (f64, f64, f64, f64) {
    let p = turn::plan(mesh, s).unwrap();
    let code = turn::gcode(&p);
    let (dz, z0) = (0.01, p.zs[0]);
    let n = ((p.z_end - z0) / dz) as usize;
    let mut stock = vec![p.stock_radius; n];
    let (mut crash, mut most) = (0.0f64, (0.0f64, 0.0, String::new()));
    let (mut faced, mut top) = (0.0f64, p.z_end);
    let mut r = Reader::new();
    for line in code.lines() {
        let Some((a, b, rapid)) = r.next(line) else { continue };
        if a[0].is_nan() || a[2].is_nan() { continue }
        let (ra, rb) = (a[0] / 2.0, b[0] / 2.0);
        // facing: the edge takes all there is ahead of it
        if !rapid && rb == 0.0 && a[2] == b[2] {
            faced = faced.max(top - b[2]);
            top = b[2];
            stock.iter_mut().enumerate().filter(|(k, _)| z0 + (*k as f64 + 0.5) * dz > b[2]).for_each(|(_, s)| *s = 0.0);
        }
        if rapid && a[2] == b[2] {
            // straight out or in: into material only if it stands on both sides of this place
            let k = (((b[2] - z0) / dz).round() as usize).min(n - 1);
            if b[2] < p.z_end && k > 0 { crash = crash.max(stock[k - 1].min(stock[k]) - ra.min(rb)) }
            continue;
        }
        for (k, st) in stock.iter_mut().enumerate() {
            let z = z0 + (k as f64 + 0.5) * dz;
            if z < a[2].min(b[2]) - dz || z > a[2].max(b[2]) + dz { continue }
            let t = if (b[2] - a[2]).abs() < 1e-9 { if ra < rb { 0.0 } else { 1.0 } } else { ((z - a[2]) / (b[2] - a[2])).clamp(0.0, 1.0) };
            let rad = ra + (rb - ra) * t;
            let deep = *st - rad;
            if deep > 0.0 {
                if rapid { crash = crash.max(deep) }
                // facing goes across the end, on purpose
                if !rapid && deep > most.0 && z < p.zs[p.zs.len() - 1] - 0.02 && (b[2] - a[2]).abs() > 1e-9 { most = (deep, z, line.to_string()) }
                *st = rad;
            }
        }
    }
    let (mut gouge, mut rest) = (0.0f64, 0.0f64);
    for (k, st) in stock.iter().enumerate() {
        let z = z0 + (k as f64 + 0.5) * dz;
        if z > p.zs[p.zs.len() - 1] { continue }
        // within 0.03 mm, looked at closely: a step may have a sharp foot
        let near: Vec<f64> = (-30..=30).map(|k| part(z + k as f64 * 0.001)).collect();
        gouge = gouge.max(near.iter().copied().fold(f64::INFINITY, f64::min) - st);
        rest = rest.max(st - near.iter().copied().fold(0.0, f64::max));
    }
    println!("{what}: rapid into material {crash:.3}; gouge {gouge:.3}; left {rest:.3}; most at once {:.3} mm on the radius at z {:.2} ({}), asked for {}", most.0, most.1, most.2, s.depth_of_cut);
    (crash, gouge, rest, most.0.max(faced))
}

/// Follows a finishing program with the cutter's own shape over the part.
fn over(what: &str, mesh: &TriMesh, s: &Finish3d) -> (f64, String) {
    let p = finish(mesh, s).unwrap();
    let (code, _) = finish_gcode(&p);
    let h = height(mesh);
    let r = s.diameter / 2.0;
    let mut offs = vec![[0.0, 0.0]];
    for a in 0..24 { for k in [0.3, 0.6, 0.9, 0.98] { let t = a as f64 / 24.0 * std::f64::consts::TAU; offs.push([r * k * t.cos(), r * k * t.sin()]) } }
    let mut worst = (0.0, String::new());
    let mut rd = Reader::new();
    for (n, line) in code.lines().enumerate() {
        let Some((a, b, rapid)) = rd.next(line) else { continue };
        if a.iter().any(|v| v.is_nan()) { continue }
        let len = (0..3).map(|k| (b[k] - a[k]).powi(2)).sum::<f64>().sqrt();
        let steps = (len / 0.05).ceil().clamp(1.0, 4000.0) as usize;
        for k in 0..=steps {
            let t = k as f64 / steps as f64;
            let q: Vec<f64> = (0..3).map(|i| a[i] + (b[i] - a[i]) * t).collect();
            for o in &offs {
                if let Some(top) = h(q[0] + o[0], q[1] + o[1]) {
                    let low = q[2] + if s.cutter == Cutter::Ball { r - (r * r - o[0] * o[0] - o[1] * o[1]).sqrt() } else { 0.0 };
                    if top - low > worst.0 { worst = (top - low, format!("line {} {line}{}", n + 1, if rapid { " RAPID" } else { "" })) }
                }
            }
        }
    }
    println!("{what}: cuts {:.3} mm into the part ({})", worst.0, worst.1);
    worst
}

fn dice(seed: u64) -> impl FnMut(u64) -> u64 {
    let mut x = seed;
    move |n| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) % n
    }
}

/// The radius of (z, radius) steps at a height: the larger one where it jumps.
fn along(s: Vec<(f64, f64)>) -> impl Fn(f64) -> f64 {
    move |z| s.windows(2).filter(|w| z >= w[0].0 && z <= w[1].0 && w[1].0 > w[0].0).map(|w| w[0].1 + (w[1].1 - w[0].1) * (z - w[0].0) / (w[1].0 - w[0].0)).fold(0.0, f64::max)
}

/// No pass takes more than was asked for, whatever shoulder it stands behind, and a tool that
/// goes straight in leaves nothing.
#[test]
fn shafts_are_turned_a_little_at_a_time() {
    let mut dice = dice(3);
    let count = if std::env::var_os("CONSTRUCT_MANY").is_some() { 300 } else { 25 };
    let mut all = vec![vec![(0.0, 8.0), (20.0, 8.0), (20.0, 20.0), (25.0, 20.0), (25.0, 12.0), (50.0, 12.0)]];
    for _ in 0..count {
        let (mut z, mut r, mut v) = (0.0, 4.0 + dice(150) as f64 * 0.1, vec![]);
        v.push((z, r));
        for _ in 0..3 + dice(5) {
            z += 2.0 + dice(80) as f64 * 0.1;
            // straight, or a cone; then a step
            if dice(3) == 0 { r = 4.0 + dice(150) as f64 * 0.1 }
            v.push((z, r));
            r = 4.0 + dice(150) as f64 * 0.1;
            v.push((z, r));
        }
        v.pop();
        all.push(v);
    }
    for (k, steps) in all.into_iter().enumerate() {
        for angle in [30.0, 90.0] {
            let s = TurnSettings { max_plunge_angle: angle, depth_of_cut: [1.0, 2.5][k % 2], face_stock: [1.0, 5.0][k / 2 % 2], face: k % 5 > 0, ..Default::default() };
            let (crash, gouge, rest, most) = lathe(&format!("shaft {k}, {angle}"), &turned(&steps), &s, along(steps.clone()));
            assert!(crash < 0.01 && gouge < 0.01 && most < s.depth_of_cut + 0.01, "{steps:?}");
            assert!(angle < 90.0 || rest < 0.01, "{steps:?}");
        }
    }
}

/// The cutter's own shape never goes into the part: along lines, up steps and between lines.
#[test]
fn finishing_stays_out_of_the_part() {
    let step = blocks(&[0.0, 10.0, 11.0, 20.0], &[0.0, 7.3, 14.1, 20.0], &[0.0, 5.0, 10.0], |i, j, k| k == 0 || i == 1 || j == 1);
    let rib = blocks(&[0.0, 30.0], &[0.0, 2.4, 2.6, 10.0], &[0.0, 5.0, 10.0], |_, j, k| k == 0 || j == 1);
    let mut parts = vec![step, rib];
    let mut dice = dice(5);
    let count = if std::env::var_os("CONSTRUCT_MANY").is_some() { 60 } else { 3 };
    for n in 0..count {
        let mut line = |k: usize, by: f64| (0..=k).scan(0.0, |at, i| { if i > 0 { *at += (1 + dice(30)) as f64 * by } Some(*at) }).collect::<Vec<f64>>();
        let (xs, ys, zs) = (line(4, 0.3), line(4, 0.3), line(4, 0.15));
        let tall: Vec<u64> = (0..16).map(|_| dice(5)).collect();
        let mut m = blocks(&xs, &ys, &zs, |i, j, k| k as u64 <= tall[i * 4 + j]);
        if n % 2 == 0 {
            m.positions.iter_mut().filter(|p| p[2] > 0.0).for_each(|p| p[2] += p[0] * 0.2 + p[1] * 0.1);
        }
        parts.push(m);
    }
    for (k, m) in parts.iter().enumerate() {
        for cutter in [Cutter::Ball, Cutter::Flat] {
            for (stepover, along_y) in [(0.5, true), (2.5, false), (5.0, k % 2 == 0)] {
                let s = Finish3d { cutter, stepover, along_y, ..Default::default() };
                let (deep, line) = over(&format!("part {k} {cutter:?} {stepover}"), m, &s);
                assert!(deep < s.tolerance + 0.005, "part {k} {cutter:?} stepover {stepover} along y {along_y}: {deep} by {line}");
            }
        }
    }
}

/// The outline is half a kerf off the part to a hundredth, however large the plate.
#[test]
fn plates_of_any_size_are_cut_to_size() {
    for size in [50.0, 200.0, 600.0, 1500.0, 3000.0] {
        let (x, y) = ([size * 0.2, size * 0.2 + 20.0], [size * 0.1, size * 0.1 + 15.0]);
        let mut m = blocks(&[0.0, x[0], x[1], size], &[0.0, y[0], y[1], size * 0.66], &[0.0, 3.0], |i, j, _| i != 1 || j != 1);
        // aslant, so that no edge runs along the grid
        let (sin, cos) = 0.3f32.sin_cos();
        m.positions.iter_mut().for_each(|p| (p[0], p[1]) = (p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos));
        for kerf in [0.2, 2.0] {
            let (loops, _, _) = profile_cut(&m, &CutSettings { kerf, ..Default::default() }).unwrap();
            assert_eq!(loops.len(), 2);
            let to = |p: glam::DVec2| (p.x * cos as f64 + p.y * sin as f64, p.y * cos as f64 - p.x * sin as f64);
            for (k, l) in loops.iter().enumerate() {
                let (lo, hi) = if k == 0 { ([x[0], y[0]], [x[1], y[1]]) } else { ([0.0, 0.0], [size, size * 0.66]) };
                for (i, a) in l.iter().enumerate() {
                    let b = l[(i + 1) % l.len()];
                    for t in [0.0, 0.25, 0.5, 0.75] {
                        let (px, py) = to(a.lerp(b, t));
                        let (dx, dy) = ((lo[0] - px).max(px - hi[0]), (lo[1] - py).max(py - hi[1]));
                        let out = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0);
                        let off = if k == 0 { -out } else { out };
                        assert!((off - kerf / 2.0).abs() < 0.01, "plate {size} kerf {kerf} loop {k}: {off} off at {px:.2}, {py:.2}");
                    }
                }
            }
        }
    }
}

/// A cut wider than the gap between nested parts would go into them.
#[test]
fn a_kerf_that_does_not_fit_the_gap_is_refused() {
    let parts = vec![NestPart { name: "a".into(), mesh: blocks(&[0.0, 30.0], &[0.0, 20.0], &[0.0, 3.0], |_, _, _| true), qty: 6 }];
    for (spacing, kerf, fits) in [(3.0, 0.2, true), (2.0, 2.0, true), (1.0, 2.0, false), (0.0, 1.5, false)] {
        let n = nest(&parts, &NestSettings { sheet: [150.0, 100.0], spacing, ..Default::default() }).unwrap();
        let r = nest_gcode(&parts, &n, &CutSettings { kerf, ..Default::default() });
        assert_eq!(r.is_ok(), fits, "{spacing} {kerf}");
        let Ok((g, _)) = r else { continue };
        let boxes: Vec<_> = n.placements.iter().map(|p| { let q = [p.apply(glam::DVec2::ZERO), p.apply(glam::DVec2::new(30.0, 20.0))]; (q[0].min(q[1]), q[0].max(q[1])) }).collect();
        assert_eq!(boxes.len(), 6);
        let mut rd = Reader::new();
        for line in g.lines() {
            let Some((a, b, false)) = rd.next(line) else { continue };
            for k in 0..=100 {
                let q = glam::DVec2::new(a[0], a[1]).lerp(glam::DVec2::new(b[0], b[1]), k as f64 / 100.0);
                assert!(boxes.iter().all(|(lo, hi)| (*lo - q).max(q - *hi).max(glam::DVec2::ZERO).length() > kerf / 2.0 - 0.01), "{line}");
                assert!(q.min_element() > kerf / 2.0 - 0.01 && q.x < 150.0 - kerf / 2.0 + 0.01 && q.y < 100.0 - kerf / 2.0 + 0.01, "{line}");
            }
        }
    }
}
