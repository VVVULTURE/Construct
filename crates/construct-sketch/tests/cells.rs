//! What crossing and branching curves enclose, against areas worked out by hand and against each other.

use construct_sketch::profile::{Region, Seg, Shapes, point_in_polygon};
use construct_sketch::{Geom, Sketch2d};
use std::f64::consts::PI;

fn areas(s: &Sketch2d) -> Vec<f64> {
    let mut v: Vec<f64> = s.shapes().picks().map(|r| r.area).collect();
    v.sort_by(f64::total_cmp);
    v
}

/// (round shapes are measured by 96 chords to the turn)
fn are(s: &Sketch2d, want: &[f64], why: &str) {
    let (mut want, got) = (want.to_vec(), areas(s));
    want.sort_by(f64::total_cmp);
    assert!(got.len() == want.len() && got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 2e-3 * b.max(1.0)), "{why}: {got:?} for {want:?}");
}

#[test]
fn two_circles_that_cross_make_three_shapes() {
    let mut s = Sketch2d::default();
    let (a, _) = s.add_circle([0.0, 0.0], 5.0);
    let (b, _) = s.add_circle([6.0, 0.0], 5.0);
    let lens = 2.0 * 25.0 * (0.6f64).acos() - 3.0 * 8.0;
    are(&s, &[25.0 * PI - lens, 25.0 * PI - lens, lens], "circles");
    let Shapes { regions, open, divided, .. } = s.shapes();
    // what "all" means is as it was, and neither whole circle is one to pick
    assert_eq!((regions.len(), divided.len(), open.len()), (2, 2, 3));
    // the keys stay when a circle grows
    let keys = |s: &Sketch2d| s.shapes().open.iter().map(|r| r.key.clone()).collect::<Vec<_>>();
    let was = keys(&s);
    assert!(was.contains(&format!("~{a}+{b}+")), "{was:?}");
    let c = s.curves.iter_mut().find(|c| c.id == a).unwrap();
    let Geom::Circle { r, .. } = &mut c.geom else { panic!() };
    *r = 4.0;
    assert_eq!(keys(&s), was);
}

#[test]
fn a_line_across_a_plate_parts_it() {
    // past the edges on both sides, from edge to edge, and from corner to corner
    for (from, to, want) in [([15.0, -5.0], [15.0, 25.0], [300.0, 500.0]), ([10.0, 0.0], [30.0, 20.0], [400.0, 400.0]), ([0.0, 0.0], [40.0, 20.0], [400.0, 400.0])] {
        let mut s = Sketch2d::default();
        s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        s.add_line_xy(from, to);
        are(&s, &want, "plate");
    }
}

#[test]
fn a_grid_of_lines() {
    let mut s = Sketch2d::default();
    for i in 0..4 {
        let at = [0.0, 1.0, 3.0, 6.0][i];
        s.add_line_xy([at, -2.0], [at, 9.0]);
        s.add_line_xy([-2.0, at], [9.0, at]);
    }
    let want: Vec<f64> = [1.0, 2.0, 3.0].iter().flat_map(|a| [1.0, 2.0, 3.0].map(|b| a * b)).collect();
    are(&s, &want, "grid");
    let shapes = s.shapes();
    let mut keys: Vec<_> = shapes.picks().map(|r| r.key.clone()).collect();
    assert!(keys.iter().all(|k| !k.contains('#')), "{keys:?}");
    keys.dedup();
    assert_eq!(keys.len(), 9);
}

#[test]
fn loose_ends_and_bridges_enclose_nothing() {
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    s.add_line_xy([10.0, 0.0], [10.0, 8.0]);
    are(&s, &[800.0], "a stub");
    let one = s.shapes();
    // still the rectangle that it was, with the edge in one piece
    assert!(one.divided.is_empty() && one.open.is_empty() && one.regions[0].outer.segs.len() == 4);
    // a square within, tied to the outline by a line
    s.add_rectangle([20.0, 5.0], [30.0, 15.0]);
    s.add_line_xy([30.0, 10.0], [40.0, 10.0]);
    are(&s, &[700.0, 100.0], "a bridge");
}

#[test]
fn what_touches_from_within_is_left_out_once() {
    // a disc against the edge, with a line that makes them one drawing
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    s.add_circle([20.0, 5.0], 5.0);
    s.add_line_xy([30.0, 0.0], [30.0, 20.0]);
    let disc = 25.0 * PI;
    are(&s, &[disc, 600.0 - disc, 200.0], "touching");
}

#[test]
fn nested_in_what_was_parted() {
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    s.add_line_xy([20.0, -1.0], [20.0, 21.0]);
    let (hole, _) = s.add_circle([10.0, 10.0], 4.0);
    let (dot, _) = s.add_circle([10.0, 10.0], 1.0);
    are(&s, &[400.0, 400.0 - 16.0 * PI, 15.0 * PI, PI], "holes");
    let shapes = s.shapes();
    assert!(shapes.picks().any(|r| r.key == format!("{hole}|{dot}")) && shapes.picks().any(|r| r.key == dot.to_string()));
}

#[test]
fn edges_drawn_twice_count_once() {
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [10.0, 10.0]);
    s.add_rectangle([10.0, 0.0], [20.0, 5.0]);
    s.add_line_xy([5.0, -1.0], [5.0, 11.0]);
    are(&s, &[50.0, 50.0, 50.0], "side by side");
}

#[test]
fn curves_that_leave_along_each_other() {
    // an arc that leaves an edge of a square along it, and a line across: the order at that place is told by how they bend
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [20.0, 20.0]);
    s.add_circle([10.0, 6.0], 6.0);
    s.add_line_xy([10.0, 0.0], [10.0, 20.0]);
    let half = 18.0 * PI;
    are(&s, &[half, half, 200.0 - half, 200.0 - half], "tangent");
}

#[test]
fn a_wave_and_a_line_tell_their_shapes_apart() {
    let mut s = Sketch2d::default();
    let pts: Vec<[f64; 2]> = (0..9).map(|i| [i as f64 * 5.0, if i % 2 == 0 { -4.0 } else { 4.0 }]).collect();
    let ids: Vec<_> = pts.iter().map(|p| s.add_point(p[0], p[1])).collect();
    let id = s.next_id + 1;
    s.next_id = id;
    s.curves.push(construct_sketch::SCurve { id, geom: Geom::Spline { pts: ids, closed: false, handles: vec![] }, construction: false });
    s.add_line_xy([-1.0, 0.0], [41.0, 0.0]);
    let shapes = s.shapes();
    let keys: Vec<_> = shapes.picks().map(|r| r.key.clone()).collect();
    assert_eq!(keys.len(), 7, "{keys:?}");
    assert!(keys.iter().any(|k| k.ends_with("#1/4")) && keys.iter().any(|k| k.ends_with("#3/3")), "{keys:?}");
    assert!(shapes.picks().all(|r| r.outer.segs.len() == 2 && r.outer.segs.iter().any(|s| matches!(s, Seg::Spline { .. }))));
}

fn holds((outer, holes): &(Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>), p: [f64; 2]) -> bool {
    point_in_polygon(p, outer) && !holes.iter().any(|h| point_in_polygon(p, h))
}

/// Random lines, circles, rectangles and ovals: every loop closes, no place lies in two shapes, and a place lies in one just
/// when no way leads from it to the outside. That is told by painting: from the border inwards, up to the curves.
#[test]
fn random_drawings_are_parted_as_paint_would_run() {
    let mut n = 77_003u64;
    let mut d = |lo: f64, hi: f64| {
        n ^= n << 13;
        n ^= n >> 7;
        n ^= n << 17;
        lo + (hi - lo) * ((n >> 11) as f64 / (1u64 << 53) as f64)
    };
    let mut shapes = 0;
    for case in 0..150 {
        let mut s = Sketch2d::default();
        for _ in 0..(d(2.0, 7.99) as usize) {
            match d(0.0, 3.99) as usize {
                0 => drop(s.add_line_xy([d(-9.0, 9.0), d(-9.0, 9.0)], [d(-9.0, 9.0), d(-9.0, 9.0)])),
                1 => drop(s.add_circle([d(-5.0, 5.0), d(-5.0, 5.0)], d(1.0, 4.0))),
                2 => drop(s.add_rectangle([d(-9.0, 0.0), d(-9.0, 0.0)], [d(1.0, 9.0), d(1.0, 9.0)])),
                _ => {
                    let (c, a) = (s.add_point(d(-4.0, 4.0), d(-4.0, 4.0)), s.add_point(d(5.0, 8.0), d(-3.0, 3.0)));
                    let id = s.next_id + 1;
                    s.next_id = id;
                    s.curves.push(construct_sketch::SCurve { id, geom: Geom::Ellipse { c, a, rb: d(1.0, 3.0) }, construction: false });
                }
            }
        }
        let all = s.shapes();
        let picks: Vec<&Region> = all.picks().collect();
        shapes += picks.len();
        for r in &picks {
            for l in std::iter::once(&r.outer).chain(&r.holes) {
                let p: Vec<_> = l.segs.iter().map(|s| s.sample(96)).collect();
                for (i, q) in p.iter().enumerate().filter(|_| l.segs.len() > 1) {
                    let (e, f) = (q[q.len() - 1], p[(i + 1) % p.len()][0]);
                    assert!((e[0] - f[0]).hypot(e[1] - f[1]) < 1e-6, "{case}: {} does not close", r.key);
                }
            }
        }
        // paint on a grid; places by a curve are left alone
        const N: usize = 121;
        let at = |i: usize, j: usize| [-15.0 + 30.0 * i as f64 / (N - 1) as f64 + 0.0137, -15.0 + 30.0 * j as f64 / (N - 1) as f64 + 0.0071];
        let lines: Vec<Vec<[f64; 2]>> = s.curves.iter().filter_map(|c| all_points(&s, c.id)).collect();
        let near = |p: [f64; 2]| lines.iter().flat_map(|l| l.windows(2)).map(|w| to_piece(p, w[0], w[1])).fold(f64::INFINITY, f64::min);
        let step = 30.0 / (N - 1) as f64;
        let wall: Vec<bool> = (0..N * N).map(|k| near(at(k % N, k / N)) < step * 0.75).collect();
        let mut out = vec![false; N * N];
        let mut todo = vec![0usize];
        while let Some(k) = todo.pop() {
            if out[k] || wall[k] {
                continue;
            }
            out[k] = true;
            let (i, j) = (k % N, k / N);
            if i > 0 { todo.push(k - 1) }
            if i + 1 < N { todo.push(k + 1) }
            if j > 0 { todo.push(k - N) }
            if j + 1 < N { todo.push(k + N) }
        }
        let polys: Vec<(Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>)> = picks.iter().map(|r| (r.outer.polygon(), r.holes.iter().map(|h| h.polygon()).collect())).collect();
        let mut told = vec![false; N * N];
        for k in (0..N * N).filter(|k| !wall[*k]) {
            let p = at(k % N, k / N);
            let held = polys.iter().filter(|r| holds(r, p)).count();
            // what paint reached is outside; what it did not reach may still be, through a gap finer than the grid
            assert!(held <= 1 && !(out[k] && held == 1), "{case}: {p:?} lies in {held} shapes, outside {}", out[k]);
            if !out[k] && held == 0 && !told[k] {
                assert!(leaks(&lines, p), "{case}: {p:?} is enclosed and in no shape");
                // and with it all that hangs together with it
                let mut todo = vec![k];
                while let Some(k) = todo.pop() {
                    if told[k] || wall[k] {
                        continue;
                    }
                    told[k] = true;
                    let (i, j) = (k % N, k / N);
                    if i > 0 { todo.push(k - 1) }
                    if i + 1 < N { todo.push(k + 1) }
                    if j > 0 { todo.push(k - N) }
                    if j + 1 < N { todo.push(k + N) }
                }
            }
        }
    }
    assert!(shapes > 600, "{shapes}");
}

fn all_points(s: &Sketch2d, id: u32) -> Option<Vec<[f64; 2]>> {
    let c = s.curve(id)?;
    Some(match &c.geom {
        Geom::Line { a, b } => vec![s.pos(*a)?, s.pos(*b)?],
        Geom::Circle { c, r } => { let c = s.pos(*c)?; (0..=720).map(|i| { let a = i as f64 * PI / 360.0; [c[0] + r * a.cos(), c[1] + r * a.sin()] }).collect() }
        _ => s.nurbs(id)?.sample(200),
    })
}

fn to_piece(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-300)).clamp(0.0, 1.0);
    (p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t)
}

/// Whether paint gets out from `p` on a grid twelve times finer.
fn leaks(lines: &[Vec<[f64; 2]>], p: [f64; 2]) -> bool {
    const N: i64 = 1500;
    let step = 30.0 / N as f64;
    let mut wall = std::collections::HashSet::new();
    for w in lines.iter().flat_map(|l| l.windows(2)) {
        let n = ((w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]) / (step * 0.2)).ceil().max(1.0) as usize;
        for i in 0..=n {
            let t = i as f64 / n as f64;
            let q = [w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t];
            wall.insert((((q[0] + 15.0) / step).floor() as i64, ((q[1] + 15.0) / step).floor() as i64));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut todo = vec![(((p[0] + 15.0) / step).floor() as i64, ((p[1] + 15.0) / step).floor() as i64)];
    while let Some((i, j)) = todo.pop() {
        if i < 0 || j < 0 || i >= N || j >= N {
            return true;
        }
        if wall.contains(&(i, j)) || !seen.insert((i, j)) {
            continue;
        }
        todo.extend([(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]);
    }
    false
}

/// (a look at how long it takes; no limit is held against it)
#[test]
fn a_large_drawing() {
    let mut s = Sketch2d::default();
    for i in 0..30 {
        s.add_line_xy([i as f64, -1.0], [i as f64, 30.0]);
        s.add_line_xy([-1.0, i as f64], [30.0, i as f64]);
    }
    for i in 0..400 {
        s.add_circle([(i % 29) as f64 + 0.5, (i / 29) as f64 + 0.5], 0.3);
    }
    let t = std::time::Instant::now();
    let n = s.shapes().picks().count();
    println!("{n} shapes of 460 curves in {:?}", t.elapsed());
    assert_eq!(n, 29 * 29 + 400);
}
