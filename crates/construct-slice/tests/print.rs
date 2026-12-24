//! Printing: what comes out of the nozzle, read from the G-code, against the part.
use construct_mesh::TriMesh;
use construct_slice::{Settings, gcode, slice};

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

/// Follows a print: the volume that goes down on each layer (mm³), from the filament pushed, and
/// the area its lines cover (mm², cells of 0.05).
fn printed(code: &str, s: &Settings) -> Vec<(f64, f64)> {
    let fa = std::f64::consts::PI * (s.filament_diameter / 2.0).powi(2);
    let mut out: Vec<(f64, std::collections::HashSet<(i32, i32)>)> = vec![];
    let (mut at, mut e, mut most) = ([0.0f64; 2], 0.0, 0.0f64);
    for line in code.lines().skip_while(|l| !l.starts_with(";LAYER:0")).take_while(|l| !l.starts_with("M107")) {
        if line.starts_with(";LAYER") { out.push((0.0, Default::default())); }
        let words = line.split(';').next().unwrap();
        let (mut to, mut push) = (at, None);
        for w in words.split_whitespace() {
            match w.as_bytes()[0] { b'X' => to[0] = w[1..].parse().unwrap(), b'Y' => to[1] = w[1..].parse().unwrap(), b'E' => push = Some(w[1..].parse::<f64>().unwrap()), _ => {} }
        }
        if let Some(p) = push {
            let len = (to[0] - at[0]).hypot(to[1] - at[1]);
            if p > most + 1e-9 && len > 1e-6 {
                let vol = (p - most) * fa;
                let l = out.last_mut().unwrap();
                l.0 += vol;
                let half = vol / len / s.layer_height / 2.0;
                let n = (len / 0.03).ceil() as i32;
                let k = (half / 0.05).ceil() as i32 + 1;
                for q in 0..=n {
                    let c = [0, 1].map(|i| at[i] + (to[i] - at[i]) * q as f64 / n as f64);
                    let m = c.map(|v| (v / 0.05).floor() as i32);
                    for i in -k..=k { for j in -k..=k {
                        let d = (((m[0] + i) as f64 + 0.5) * 0.05 - c[0]).hypot(((m[1] + j) as f64 + 0.5) * 0.05 - c[1]);
                        if d <= half { l.1.insert((m[0] + i, m[1] + j)); }
                    } }
                }
                most = p;
            }
            e = p;
        }
        at = to;
    }
    let _ = e;
    out.into_iter().map(|(v, c)| (v, c.len() as f64 * 0.0025)).collect()
}

fn join(a: &TriMesh, b: &TriMesh, by: [f32; 3], inside_out: bool) -> TriMesh {
    let mut m = a.clone();
    let base = m.positions.len() as u32;
    m.positions.extend(b.positions.iter().map(|p| [p[0] + by[0], p[1] + by[1], p[2] + by[2]]));
    for t in b.indices.chunks_exact(3) { m.indices.extend(if inside_out { [t[0], t[2], t[1]] } else { [t[0], t[1], t[2]] }.map(|i| i + base)); }
    m
}
fn brick(x: f64, y: f64, z: f64) -> TriMesh { blocks(&[0.0, x], &[0.0, y], &[0.0, z], |_, _, _| true) }
fn turn(mut m: TriMesh, by: f32) -> TriMesh { let (s, c) = by.sin_cos(); m.positions.iter_mut().for_each(|p| (p[0], p[1]) = (p[0] * c - p[1] * s, p[0] * s + p[1] * c)); m }

/// What of a layer's material goes down, and what of its area is covered, as shares; and what is
/// said to be left out.
fn layer(m: &TriMesh, area: f64) -> (f64, f64, Option<String>) {
    let s = Settings { infill_density: 1.0, ..Settings::default() };
    let sl = slice(m, &s).unwrap();
    let l = printed(&gcode(&sl).0, &s)[2];
    (l.0 / s.layer_height / area, l.1 / area, sl.left_out_text())
}

/// A wall one line fits is one line as wide as the wall; a gap between two lines is filled. The
/// thinnest are left out, and that is said.
#[test]
fn thin_walls_are_printed_or_reported() {
    for angle in [0.0, 0.4] {
        for t in [0.1, 0.15, 0.2] {
            let (vol, _, left) = layer(&turn(brick(20.0, t, 2.0), angle), 20.0 * t);
            let left = left.unwrap();
            assert!(vol == 0.0 && left.contains("on 10 of 10 layers; the first on layer 1 (z 0.20 mm)") && left.contains("on the bed at x 110."), "{t}: {vol} {left}");
        }
        for t in [0.25, 0.3, 0.4, 0.45, 0.5, 0.6, 0.65, 1.2, 1.35, 1.5] {
            let (vol, covered, left) = layer(&turn(brick(20.0, t, 2.0), angle), 20.0 * t);
            assert!(vol > 0.96 && vol < 1.01 && covered > 0.8 && left.is_none(), "{t} at {angle}: {vol} {covered} {left:?}");
        }
        // two lines, or a solid middle: as before
        for t in [0.8, 0.9, 1.8, 2.5, 3.0] {
            let (vol, covered, left) = layer(&turn(brick(20.0, t, 2.0), angle), 20.0 * t);
            assert!(vol > 0.98 && vol < 1.14 && covered > 0.95 && left.is_none(), "{t} at {angle}: {vol} {covered} {left:?}");
        }
    }
    // a pin, and a frame whose walls meet in corners
    let (vol, _, left) = layer(&turn(brick(0.4, 0.4, 2.0), 0.3), 0.16);
    assert!(vol > 0.9 && vol < 1.2 && left.is_none(), "{vol}");
    let (vol, covered, _) = layer(&blocks(&[0.0, 0.6, 19.4, 20.0], &[0.0, 0.6, 9.4, 10.0], &[0.0, 2.0], |i, j, _| i != 1 || j != 1), 200.0 - 18.8 * 8.8);
    assert!(vol > 0.97 && vol < 1.03 && covered > 0.97, "{vol} {covered}");
    // a fin on a block: one line that joins it, and nothing but a word when it is too thin
    let fin = |t: f64| blocks(&[0.0, 10.0, 20.0], &[0.0, 4.0, 4.0 + t, 10.0], &[0.0, 2.0], |i, j, _| i == 0 || j == 1);
    let (vol, covered, left) = layer(&fin(0.5), 105.0);
    assert!(vol < 1.06 && covered > 0.95 && left.is_none(), "{vol} {covered} {left:?}");
    assert!(layer(&fin(0.2), 102.0).2.is_some_and(|l| l.contains("9.8 mm long")));
    // corners of a thick part are no thin walls
    for k in 0..12 {
        assert_eq!(layer(&turn(brick(20.0, 15.0, 1.0), k as f32 * 0.13), 300.0).2, None, "turned {k}");
    }
}

/// Two lines share a wall that is not twice as wide as one, and a third or the infill comes in only
/// where there is room: a wall holds what it is made of, whatever its thickness.
#[test]
fn two_lines_share_a_wall() {
    for perimeters in [1, 2, 3] {
        let s = Settings { infill_density: 1.0, perimeters, ..Settings::default() };
        let of = |m: &TriMesh, area: f64| {
            let sl = slice(m, &s).unwrap();
            let l = printed(&gcode(&sl).0, &s)[2];
            (l.0 / s.layer_height / area, l.1 / area)
        };
        // the last two lines of a wall that is all lines, too
        let deep = [1.7, 1.8, 1.9, 2.0].into_iter().filter(|_| perimeters > 1);
        for angle in [0.0, 0.4, 1.1] {
            for t in [0.7, 0.75, 0.8, 0.85, 0.9, 0.95, 1.0, 1.05, 1.1, 1.12].into_iter().chain(deep.clone()) {
                let (vol, covered) = of(&turn(brick(20.0, t, 2.0), angle), 20.0 * t);
                // (the area is counted in cells of 0.05 mm)
                assert!(vol > 0.94 && vol < 1.03 && covered > 0.94, "{t} at {angle}, {perimeters} perimeters: {vol} {covered}");
            }
            // just too wide for two: no gap opens there
            for t in [1.125, 1.13, 1.14, 1.16] {
                let (vol, covered) = of(&turn(brick(20.0, t, 2.0), angle), 20.0 * t);
                assert!(vol > 0.98 && vol < 1.2 && covered > 0.95, "{t} at {angle}, {perimeters} perimeters: {vol} {covered}");
            }
        }
        // a frame of such walls, and one that gets thicker along its length
        let frame = blocks(&[0.0, 1.0, 19.0, 20.0], &[0.0, 1.0, 9.0, 10.0], &[0.0, 2.0], |i, j, _| i != 1 || j != 1);
        let (vol, covered) = of(&frame, 200.0 - 18.0 * 8.0);
        assert!(vol > 0.97 && vol < 1.03 && covered > 0.96, "frame, {perimeters} perimeters: {vol} {covered}");
        let mut wedge = brick(40.0, 1.0, 2.0);
        wedge.positions.iter_mut().for_each(|p| p[1] *= if p[0] > 1.0 { 1.12 } else { 0.7 });
        let (vol, covered) = of(&wedge, 40.0 * 0.91);
        assert!(vol > 0.97 && vol < 1.03 && covered > 0.96, "wedge, {perimeters} perimeters: {vol} {covered}");
    }
}

/// Bodies that overlap are one solid, hollows stay hollow: the same as one body of that shape, on
/// every machine.
#[test]
fn overlapping_bodies_are_one() {
    use construct_slice::{cam, check, resin};
    let mut x = 11u64;
    let mut dice = |n: u64| {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (x >> 33) % n
    };
    let s = Settings { infill_density: 1.0, ..Settings::default() };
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
        let volume = |m: &TriMesh| gcode(&slice(m, &s).unwrap()).1.volume;
        let (a, b) = (volume(&apart), volume(&one));
        assert!((a - b).abs() < 0.002 * b, "{n}: printed {a} of {b} {boxes:?}");
        let r = resin::ResinSettings { layer_height: 1.0, supersample: 1, ..Default::default() };
        let (a, b) = (resin::slice(&apart, &r).unwrap().volume_ml, resin::slice(&one, &r).unwrap().volume_ml);
        assert!((a - b).abs() < 1e-3 * b, "{n}: resin {a} of {b} {boxes:?}");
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

/// Settings that would write "inf" into the program are refused.
#[test]
fn settings_of_nothing_are_refused() {
    let zero: [fn(&mut Settings); 5] = [|s| s.filament_diameter = 0.0, |s| s.travel_speed = 0.0, |s| s.print_speed = 0.0, |s| s.first_layer_speed = -1.0, |s| s.retract_speed = f64::NAN];
    for f in zero {
        let mut s = Settings::default();
        f(&mut s);
        assert!(slice(&brick(10.0, 10.0, 1.0), &s).is_err_and(|e| e.contains("must be positive")));
    }
}
