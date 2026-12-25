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
    construct_slice::check::turned(&p, &code).unwrap();
    let (dz, z0, nose) = (0.01, p.zs[0], s.nose_radius);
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
        if !rapid && rb <= 0.0 && a[2] == b[2] {
            assert!(rb <= -nose + 1e-6, "{what}: a pip is left: {line}");
            faced = faced.max(top - b[2]);
            top = b[2];
            stock.iter_mut().enumerate().filter(|(k, _)| z0 + (*k as f64 + 0.5) * dz > b[2]).for_each(|(_, s)| *s = 0.0);
        }
        // the nose along the way: its middle is a radius out and back from the corner the program
        // goes by
        let len = (rb - ra).hypot(b[2] - a[2]);
        let steps = (len / dz).ceil().max(1.0) as usize;
        let was = stock.clone();
        for q in 0..=steps {
            let t = q as f64 / steps as f64;
            let (cx, cz) = (ra + (rb - ra) * t + nose, a[2] + (b[2] - a[2]) * t + nose);
            if cx - nose > p.stock_radius || cz - nose > p.z_end { continue }
            for k in (((cz - nose - z0) / dz).floor().max(0.0) as usize)..n {
                let off = z0 + (k as f64 + 0.5) * dz - cz;
                if off > nose + dz * 0.51 { break }
                let rad = (cx - (nose * nose - off * off).max(0.0).sqrt()).max(0.0);
                stock[k] = stock[k].min(rad);
            }
        }
        // what counts stands in two cells side by side; one alone is a sliver of 0.01 mm
        for k in 1..n {
            let deep = (was[k - 1] - stock[k - 1]).min(was[k] - stock[k]);
            let z = z0 + k as f64 * dz;
            if rapid { crash = crash.max(deep) } else if deep > most.0 && z < p.zs[p.zs.len() - 1] - 0.02 && (b[2] - a[2]).abs() > 1e-9 { most = (deep, z, line.to_string()) }
        }
    }
    // the best a nose this round can do: rolled along the profile, which goes on at both ends
    let w = (nose / dz) as isize;
    let end = p.zs[p.zs.len() - 1];
    let true_r: Vec<f64> = (-4 * w..((end - z0) / dz) as isize + 4 * w).map(|k| part((z0 + (k as f64 + 0.5) * dz).clamp(z0 + 1e-4, end - 1e-4))).collect();
    let h: Vec<f64> = (-w..=w).map(|o| (nose * nose - (o as f64 * dz).powi(2)).max(0.0).sqrt()).collect();
    let roll = |v: &[f64], up: bool| -> Vec<f64> {
        (0..v.len()).map(|k| (-w..=w).filter_map(|o| Some((v.get(k.checked_add_signed(o)?)?, h[(o + w) as usize]))).map(|(r, h)| if up { r + h } else { h - r }).fold(f64::NEG_INFINITY, f64::max)).map(|v| if up { v } else { -v }).collect()
    };
    let best = roll(&roll(&true_r, true), false);
    let (mut gouge, mut rest) = (0.0f64, 0.0f64);
    for (k, st) in stock.iter().enumerate() {
        let z = z0 + (k as f64 + 0.5) * dz;
        if z > end { continue }
        // within 0.03 mm, looked at closely: a step may have a sharp foot
        let near = (-30..=30).map(|k| part(z + k as f64 * 0.001)).fold(f64::INFINITY, f64::min);
        gouge = gouge.max(near - st);
        let at = k + 4 * w as usize;
        rest = rest.max(st - best[at.saturating_sub(3)..(at + 4).min(best.len())].iter().copied().fold(0.0, f64::max));
    }
    println!("{what}: rapid into material {crash:.3}; gouge {gouge:.3}; left {rest:.3}; most at once {:.3} mm on the radius at z {:.2} ({}), asked for {}", most.0, most.1, most.2, s.depth_of_cut);
    (crash, gouge, rest, most.0.max(faced))
}

/// Follows a finishing program with the cutter's own shape over the part.
fn over(what: &str, mesh: &TriMesh, s: &Finish3d) -> (f64, String) {
    let p = finish(mesh, s).unwrap();
    let (code, _) = finish_gcode(&p);
    construct_slice::check::finished(mesh, &p, &code).unwrap();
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
        for (angle, nose_radius) in [(30.0, 0.4), (90.0, 0.4), (90.0, [0.0, 0.2, 0.8, 1.2][k % 4])] {
            let s = TurnSettings { nose_radius, max_plunge_angle: angle, depth_of_cut: [1.0, 2.5][k % 2], face_stock: [1.0, 5.0][k / 2 % 2], face: k % 5 > 0, ..Default::default() };
            let (crash, gouge, rest, most) = lathe(&format!("shaft {k}, {angle}, nose {nose_radius}"), &turned(&steps), &s, along(steps.clone()));
            assert!(crash < 0.01 && gouge < 0.01 && most < s.depth_of_cut + 0.01, "{steps:?}");
            // on steep places the cells of this reader are worth a little more
            assert!(angle < 90.0 || rest < 0.03, "{rest} {steps:?}");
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
            let c = CutSettings { kerf, ..Default::default() };
            let (loops, code, _) = profile_cut(&m, &c).unwrap();
            construct_slice::check::cut(&m, &c, &code).unwrap();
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

/// A sharp corner in the program where there is none on the tool leaves a cone too thick: by
/// geometry, nose x (tan(a) + 1 - 1/cos(a)) off the radius for a slope of a.
#[test]
fn a_cone_comes_out_true_with_a_round_nose() {
    let cone = turned(&[(0.0, 20.0), (20.0, 20.0), (40.0, 8.453), (60.0, 8.453)]);
    for nose_radius in [0.4, 0.8] {
        let s = TurnSettings { max_plunge_angle: 90.0, nose_radius, ..Default::default() };
        let p = turn::plan(&cone, &s).unwrap();
        let slope = (20.0f64 - 8.453) / 20.0;
        let off = nose_radius * (slope + 1.0 - (1.0 + slope * slope).sqrt());
        // the corner's way at z = 30 against the cone there
        let at = p.finish.windows(2).find(|w| w[0].x >= 30.0 && w[1].x < 30.0).map(|w| w[0].y + (w[1].y - w[0].y) * (30.0 - w[0].x) / (w[1].x - w[0].x)).unwrap();
        let on = 20.0 - slope * 10.0;
        assert!((on - at - off).abs() < 0.002, "nose {nose_radius}: {at} for {on}, {off} expected between them");
        assert!(turn::gcode(&p).contains("without G41/G42"));
    }
}

/// Each program passes its check as it is written, and is refused by its line once spoiled.
#[test]
fn a_spoiled_program_is_refused_by_its_line() {
    use construct_slice::check;
    fn spoil(code: &str, find: impl Fn(&str) -> bool, by: impl Fn(&str) -> String) -> (String, String) {
        let n = code.lines().position(|l| find(l)).unwrap();
        (code.lines().enumerate().map(|(k, l)| if k == n { by(l) } else { l.to_string() }).collect::<Vec<_>>().join("\n"), format!("line {} (", n + 1))
    }
    let refused = |r: Result<(), String>, line: &str, why: &str| {
        let e = r.expect_err(why);
        assert!(e.starts_with(line) && e.contains(why), "{e} / {line} {why}");
    };
    // turning: too deep, a rapid through the stock, a face too far; also with a sharp point
    for nose_radius in [0.4, 0.0] {
    let t = turn::plan(&turned(&[(0.0, 20.0), (15.0, 20.0), (15.0, 14.0), (50.0, 14.0)]), &TurnSettings { nose_radius, ..Default::default() }).unwrap();
    let code = turn::gcode(&t);
    check::turned(&t, &code).unwrap();
    let last = code.rfind("G1 X28").map(|i| code[..i].lines().count()).unwrap();
    let deep = code.lines().enumerate().map(|(k, l)| if k == last { l.replace("X28", "X27") } else { l.into() }).collect::<Vec<_>>().join("\n");
    refused(check::turned(&t, &deep), "line ", "into the part");
    let (c, l) = spoil(&code, |l| l.starts_with("G1 X") && l.contains(" Z15"), |l| l.replace("G1", "G0"));
    refused(check::turned(&t, &c), &l, "is a rapid move");
    let (c, l) = spoil(&code, |l| l.starts_with("G0 Z50.0"), |_| "G0 Z49.5".into());
    let next: usize = l[5..l.len() - 2].parse::<usize>().unwrap() + 1;
    refused(check::turned(&t, &c), &format!("line {next} ("), "faces 0.500 mm into the part");
    refused(check::turned(&t, "G0 X50 Z60\nG2 X20 Z40 R5"), "line 2 (", "is not known here");
    }
    // finishing: a line a tenth lower, and a hop at its height
    let step = blocks(&[0.0, 10.0, 20.0], &[0.0, 10.0, 20.0], &[0.0, 5.0, 10.0], |i, j, k| k == 0 || (i == 1 && j == 1));
    for cutter in [Cutter::Ball, Cutter::Flat] {
        let p = finish(&step, &Finish3d { cutter, stepover: 2.0, ..Default::default() }).unwrap();
        let code = finish_gcode(&p).0;
        check::finished(&step, &p, &code).unwrap();
        let (c, l) = spoil(&code, |l| l.contains(" Z10.0000"), |l| l.replace("Z10.0000", "Z9.8000"));
        // the way down to it may still be clear of the part, the way on from it is not
        let e = check::finished(&step, &p, &c).unwrap_err();
        let next = format!("line {} (", l[5..l.len() - 2].parse::<usize>().unwrap() + 1);
        assert!((e.starts_with(&l) || e.starts_with(&next)) && e.contains("cuts 0.") && e.contains("into the part"), "{e} / {l}");
        let (c, l) = spoil(&code, |l| l.contains(" Z10.0000"), |_| "G0 X15 Y15 Z6".into());
        refused(check::finished(&step, &p, &c), &l, "is a rapid move");
    }
    // cutting: a corner pulled in, and the beam left on between two cuts
    let plate = blocks(&[0.0, 10.0, 20.0, 60.0], &[0.0, 10.0, 20.0, 40.0], &[0.0, 3.0], |i, j, _| i != 1 || j != 1);
    let c = CutSettings::default();
    let code = profile_cut(&plate, &c).unwrap().1;
    check::cut(&plate, &c, &code).unwrap();
    let (bad, l) = spoil(&code, |l| l.starts_with("G1 X60.1"), |l| l.replace("X60.1", "X59.1"));
    refused(check::cut(&plate, &c, &bad), &l, "into a part");
    let bad = code.replacen("M5", "(left on)", 1);
    refused(check::cut(&plate, &c, &bad), "line ", "with the beam on");
    // nested: moved over by a millimetre, into the next part or off the sheet
    let parts = vec![NestPart { name: "p".into(), mesh: plate, qty: 4 }];
    let ns = NestSettings { sheet: [150.0, 100.0], ..Default::default() };
    let n = nest(&parts, &ns).unwrap();
    assert_eq!(n.placements.len(), 4);
    let code = nest_gcode(&parts, &n, &c).unwrap().0;
    check::nested(&parts, &n, &ns, &c, &code).unwrap();
    let mut moved = n.clone();
    moved.placements[1].offset.x += 4.0;
    let bad = nest_gcode(&parts, &moved, &c).unwrap().0;
    refused(check::nested(&parts, &n, &ns, &c, &bad), "line ", "into a part");
    let small = NestSettings { sheet: [100.0, 100.0], ..ns };
    refused(check::nested(&parts, &n, &small, &c, &code), "line ", "edge of the sheet");
}

/// Each of these was written once: a tool driven in while nothing turns, or rapid moves at the part's own height.
#[test]
fn turning_and_finishing_need_a_speed_and_a_feed() {
    let shaft = turned(&[(0.0, 20.0), (15.0, 20.0), (15.0, 14.0), (50.0, 14.0)]);
    let zero: [fn(&mut TurnSettings); 9] = [
        |s| s.spindle_rpm = 0.0, |s| s.spindle_rpm = -500.0, |s| s.spindle_rpm = f64::NAN, |s| s.rough_feed = 0.0, |s| s.finish_feed = -0.1, |s| s.finish_feed = f64::INFINITY,
        |s| s.stock_diameter = -5.0, |s| s.stock_diameter = f64::NAN, |s| s.face_stock = f64::NAN,
    ];
    for (k, f) in zero.iter().enumerate() {
        let mut s = TurnSettings::default();
        f(&mut s);
        assert!(turn::plan(&shaft, &s).is_err(), "turning {k}");
    }
    let code = turn::gcode(&turn::plan(&shaft, &TurnSettings::default()).unwrap());
    // the first move is away from the chuck, and in only after that
    let mut moves = code.lines().filter(|l| l.starts_with("G0 "));
    let (first, second) = (moves.next().unwrap(), moves.next().unwrap());
    assert!(first.contains('Z') && !first.contains('X') && second.contains('X') && !second.contains('Z'), "{first} / {second}");

    let step = blocks(&[0.0, 10.0, 20.0], &[0.0, 10.0, 20.0], &[0.0, 5.0, 10.0], |i, j, k| k == 0 || (i == 1 && j == 1));
    let zero: [fn(&mut Finish3d); 7] = [
        |s| s.spindle_rpm = 0.0, |s| s.spindle_rpm = f64::NAN, |s| s.feed = 0.0, |s| s.feed = -100.0, |s| s.plunge_feed = 0.0, |s| s.clearance = 0.0, |s| s.clearance = -20.0,
    ];
    for (k, f) in zero.iter().enumerate() {
        let mut s = Finish3d { stepover: 2.0, ..Default::default() };
        f(&mut s);
        assert!(finish(&step, &s).is_err(), "finishing {k}");
    }
}

/// What lies in the hole of a larger part is cut before that hole is: after it the piece lies loose, or stands up into
/// the way of the head. It was the other way round, as the larger are placed first.
#[test]
fn what_lies_in_a_hole_is_cut_before_the_hole() {
    let frame = blocks(&[0.0, 20.0, 80.0, 100.0], &[0.0, 20.0, 80.0, 100.0], &[0.0, 3.0], |i, j, _| i != 1 || j != 1);
    let small = blocks(&[0.0, 30.0], &[0.0, 20.0], &[0.0, 3.0], |_, _, _| true);
    let tiny = blocks(&[0.0, 10.0], &[0.0, 10.0], &[0.0, 3.0], |_, _, _| true);
    let part = |name: &str, mesh: &TriMesh, qty| NestPart { name: name.into(), mesh: mesh.clone(), qty };
    let parts = vec![part("frame", &frame, 2), part("small", &small, 4), part("tiny", &tiny, 3)];
    // the sheet has room for the frames only, so all others go into them
    let s = NestSettings { sheet: [220.0, 112.0], spacing: 4.0, cell: 0.5, ..Default::default() };
    let n = nest(&parts, &s).unwrap();
    assert!(n.unplaced.is_empty(), "{:?}", n.unplaced);
    let c = CutSettings { kerf: 0.2, ..Default::default() };
    let (g, len) = nest_gcode(&parts, &n, &c).unwrap();
    construct_slice::check::nested(&parts, &n, &s, &c, &g).unwrap();
    // all are cut, once each: round each at half the kerf from it, the corners rounded
    let round = 2.0 * std::f64::consts::PI * 0.1;
    let theory = 2.0 * (400.0 + round + 240.0) + 4.0 * (100.0 + round) + 3.0 * (40.0 + round);
    assert!((len - theory).abs() < 2.5, "{len} {theory}");
    let names: Vec<&str> = g.lines().filter(|l| l.contains(" #")).collect();
    assert_eq!(names.len(), 9);
    assert!(names[7..].iter().all(|n| n.starts_with("(frame")), "{names:?}");
}

/// The walls of what stands on an outline, and those of a hole in it.
fn upright(outlines: &[Vec<[f64; 2]>], z0: f64, z1: f64) -> TriMesh {
    let mut m = TriMesh { positions: vec![], indices: vec![] };
    for o in outlines {
        let (first, n) = (m.positions.len() as u32, o.len() as u32);
        for z in [z0, z1] {
            m.positions.extend(o.iter().map(|p| [p[0] as f32, p[1] as f32, z as f32]));
        }
        for k in 0..n {
            let (a, b) = (first + k, first + (k + 1) % n);
            m.indices.extend([a, b, b + n, a, b + n, a + n]);
        }
    }
    m
}

/// How far a part is from round, by theory. A lathe made a round one of whatever it was given, and said nothing.
#[test]
fn a_part_that_is_not_round_is_told_by_how_much() {
    let ring = |r: f64, at: [f64; 2], n: usize| -> Vec<[f64; 2]> { (0..n).map(|k| std::f64::consts::TAU * k as f64 / n as f64).map(|a| [at[0] + r * a.cos(), at[1] + r * a.sin()]).collect() };
    let off = |o: &[Vec<[f64; 2]>]| turn::off_round(&upright(o, 0.0, 30.0), 0.05, 0.0).unwrap().0;
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} {b}");
    // a round one is off by the flats of its mesh alone, bores and holes in it or not
    let flat = 20.0 * (1.0 - (std::f64::consts::PI / 96.0).cos());
    near(off(&[ring(20.0, [0.0; 2], 96)]), flat);
    near(off(&[ring(20.0, [0.0; 2], 96), ring(5.0, [0.0; 2], 48), ring(2.0, [12.0, 0.0], 24)]), flat);
    // beside the axis, by e: from r - e to r + e
    near(off(&[ring(20.0, [0.3, 0.0], 720)]), 0.6);
    // a square: half its diagonal less half its side
    near(off(&[vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]]]), 10.0 * 2f64.sqrt() - 10.0);
    // a flat 15 from the axis on a shaft of 20, and a groove 1 wide with its floor at 14
    let shaft = ring(20.0, [0.0; 2], 7200);
    let cut: Vec<[f64; 2]> = shaft.iter().map(|p| [p[0].min(15.0), p[1]]).collect();
    near(off(&[cut]), 5.0);
    let mut groove: Vec<[f64; 2]> = shaft.iter().filter(|p| !(p[0] > 0.0 && p[1].abs() < 0.5)).copied().collect();
    let x = (400.0f64 - 0.25).sqrt();
    groove.extend([[x, -0.5], [14.0, -0.5], [14.0, 0.5], [x, 0.5]]);
    near(off(&[groove]), 6.0);
    // only up to z 10 is it square: there it is told, and where
    let mut both = upright(&[ring(20.0, [0.0; 2], 96)], 10.0, 30.0);
    let foot = upright(&[vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]]], 0.0, 10.0);
    let first = both.positions.len() as u32;
    both.positions.extend(foot.positions);
    both.indices.extend(foot.indices.iter().map(|i| i + first));
    let (d, z) = turn::off_round(&both, 0.05, 0.1).unwrap();
    assert!((d - (10.0 * 2f64.sqrt() - 10.0)).abs() < 1e-3 && (0.0..10.0).contains(&z), "{d} {z}");
    // a square flange of 1 mm on a shaft of 5 is told in full, though it is only half of one from its sides
    let mut flange = upright(&[ring(5.0, [0.0; 2], 96)], 0.0, 30.0);
    let plate = upright(&[vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]]], 10.0, 11.0);
    let first = flange.positions.len() as u32;
    flange.positions.extend(plate.positions);
    flange.indices.extend(plate.indices.iter().map(|i| i + first));
    near(turn::off_round(&flange, 0.05, 0.1).unwrap().0, 10.0 * 2f64.sqrt() - 10.0);
    // the flats of the mesh alone are none
    assert!(turn::off_round(&upright(&[ring(20.0, [0.0; 2], 96)], 0.0, 30.0), 0.05, 0.05).is_none());
    // where nothing is round the axis
    near(off(&[ring(2.0, [12.0, 0.0], 720)]), 14.0);
}

/// Cut with a beam, a part stays in the sheet by bridges as wide as asked; its holes are cut out whole.
#[test]
fn a_cut_leaves_tabs() {
    use construct_slice::{check, tabs::Tabs};
    let refused = |r: Result<(), String>, a: &str, b: &str| { let e = r.unwrap_err(); assert!(e.contains(a) && e.contains(b), "{e}") };
    let frame = blocks(&[0.0, 20.0, 80.0, 100.0], &[0.0, 20.0, 40.0, 60.0], &[0.0, 3.0], |i, j, _| i != 1 || j != 1);
    let c = CutSettings { kerf: 0.2, tabs: Tabs { count: 4, width: 1.5, height: 0.0 }, ..Default::default() };
    let (loops, code, len) = profile_cut(&frame, &c).unwrap();
    check::cut(&frame, &c, &code).unwrap();
    // a hole of 60 x 20 and an outline of 100 x 60, half the kerf off both, less four times the bridge and a kerf
    let theory = (160.0 - 0.8) + (320.0 + std::f64::consts::TAU * 0.1) - 4.0 * 1.7;
    assert!(loops.len() == 2 && (len - theory).abs() < 0.1, "{len} {theory}");
    // the ways as they are written: one whole, and four with 1.5 mm of material between the end of one and the next
    let mut ways: Vec<Vec<[f64; 2]>> = vec![];
    let mut r = Reader::new();
    for l in code.lines() {
        let Some((_, b, rapid)) = r.next(l) else { continue };
        if rapid { ways.push(vec![]) }
        ways.last_mut().unwrap().push([b[0], b[1]]);
    }
    let gap = |a: &[f64; 2], b: &[f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let open: Vec<&Vec<[f64; 2]>> = ways.iter().filter(|w| gap(&w[0], &w[w.len() - 1]) > 0.01).collect();
    assert!(ways.len() == 5 && open.len() == 4, "{} {}", ways.len(), open.len());
    for w in &open {
        let next = open.iter().map(|o| gap(&w[w.len() - 1], &o[0])).fold(f64::INFINITY, f64::min);
        assert!((next - 0.2 - 1.5).abs() < 0.01, "{next}");
    }
    // a program that cuts one through is found out, and so are settings that cannot be
    let whole = profile_cut(&frame, &CutSettings { tabs: Tabs::default(), ..c.clone() }).unwrap().1;
    refused(check::cut(&frame, &c, &whole), "line ", "cuts into the tab");
    let e = |t: Tabs| profile_cut(&frame, &CutSettings { tabs: t, ..c.clone() }).unwrap_err();
    assert!(e(Tabs { count: 2, width: 0.0, height: 0.0 }).contains("width over 0") && e(Tabs { count: 2, width: 30.0, height: 0.0 }).contains("no place for a tab"));
    // on a sheet as well, turned or not
    let parts = vec![NestPart { name: "frame".into(), mesh: frame.clone(), qty: 3 }];
    let s = NestSettings { sheet: [140.0, 220.0], spacing: 4.0, cell: 0.5, ..Default::default() };
    let n = nest(&parts, &s).unwrap();
    let (g, len) = nest_gcode(&parts, &n, &c).unwrap();
    check::nested(&parts, &n, &s, &c, &g).unwrap();
    assert!(n.placements.len() == 3 && (len - 3.0 * theory).abs() < 0.3, "{len}");
    let whole = nest_gcode(&parts, &n, &CutSettings { tabs: Tabs::default(), ..c.clone() }).unwrap().0;
    refused(check::nested(&parts, &n, &s, &c, &whole), "line ", "cuts into the tab");
}

/// The whole of a cut is looked at, not its ends alone: such a program says no height, and its ways had no length for that.
#[test]
fn a_cut_right_across_a_part_is_found() {
    let plate = blocks(&[0.0, 100.0], &[0.0, 60.0], &[0.0, 3.0], |_, _, _| true);
    let across = "G21 G90 G17 G94\nG0 X-10 Y30\nM3 S1000\nG4 P0.2\nG1 X110 Y30 F1200\nM5\nM30\n";
    let e = construct_slice::check::cut(&plate, &CutSettings::default(), across).unwrap_err();
    assert!(e.contains("line 5") && e.contains("into a part"), "{e}");
}
