//! Trim, Break, Extend, points on curves and tangency with splines, ellipses and conics.

use construct_sketch::solve::{joint, solve, solve_drag};
use construct_sketch::*;

type P = [f64; 2];

fn far(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn lengths(t: &str, _: bool) -> Result<f64, String> {
    t.parse().map_err(|_| format!("{t}?"))
}

/// Every place along the curves of a sketch that are not lines, arcs or circles.
fn along(s: &Sketch2d) -> Vec<P> {
    s.curves.iter().filter_map(|c| s.nurbs(c.id)).flat_map(|n| n.sample(20)).collect()
}

const WAVE: [P; 5] = [[0.0, 0.0], [10.0, 8.0], [20.0, -6.0], [30.0, 5.0], [42.0, 0.0]];

#[test]
fn a_spline_elsewhere_does_not_stop_the_tools() {
    let mut s = Sketch2d::default();
    s.add_spline(&WAVE.map(|p| [p[0] + 100.0, p[1]]), false);
    let (l, ..) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
    s.add_line_xy([4.0, -5.0], [4.0, 5.0]);
    s.trim(l, [8.0, 0.0]).unwrap();
    let (a, b) = s.curve(l).unwrap().geom.ends().unwrap();
    assert_eq!((s.pos(a).unwrap(), s.pos(b).unwrap()), ([0.0, 0.0], [4.0, 0.0]));
}

#[test]
fn half_an_ellipse_stays_exact() {
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    let (l, ..) = s.add_line_xy([0.0, -9.0], [0.0, 9.0]);
    s.trim(e, [-7.9, 0.4]).unwrap();
    s.trim(l, [0.0, 8.0]).unwrap();
    s.trim(l, [0.0, -8.0]).unwrap();
    s.validate().unwrap();
    for p in along(&s) {
        assert!((p[0] * p[0] / 64.0 + p[1] * p[1] / 9.0 - 1.0).abs() < 1e-12 && p[0] > -1e-9, "{p:?}");
    }
    // it and the line close a region
    let (r, issues) = s.regions();
    assert_eq!((r.len(), issues.len()), (1, 0), "{issues:?}");
    let area = r[0].outer.signed_area().abs();
    assert!((area - std::f64::consts::PI * 12.0).abs() < 0.1, "{area}");
    // the gap over the ellipse's own seam, at its right end
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    s.add_line_xy([0.0, -9.0], [0.0, 9.0]);
    s.trim(e, [7.9, 0.4]).unwrap();
    assert!(along(&s).iter().all(|p| p[0] < 1e-9 && (p[0] * p[0] / 64.0 + p[1] * p[1] / 9.0 - 1.0).abs() < 1e-12));
    // it survives being saved
    let t: Sketch2d = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(t, s);
    // one crossing cannot cut a closed curve: it goes whole, as a circle does
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    s.add_line_xy([0.0, 0.0], [0.0, 9.0]);
    s.trim(e, [1.0, 3.0]).unwrap();
    assert_eq!(s.curves.len(), 1);
}

#[test]
fn splines_are_cut_where_others_cross() {
    let mut s = Sketch2d::default();
    let (w, pts) = s.add_spline(&WAVE, false);
    let whole = s.nurbs(w).unwrap();
    for x in [5.0, 25.0] {
        s.add_line_xy([x, -20.0], [x, 20.0]);
    }
    let mut broken = s.clone();
    s.trim(w, [15.0, 2.0]).unwrap();
    s.validate().unwrap();
    // both ends are still the points they were; those between went with the curve
    assert_eq!(s.curves.len(), 4);
    assert!(s.point(pts[0]).is_some() && s.point(pts[4]).is_some() && s.point(pts[2]).is_none());
    for p in along(&s) {
        assert!(far(meet::nearest(&whole, p).1, p) < 1e-9 && !(p[0] > 5.0 + 1e-6 && p[0] < 25.0 - 1e-6), "{p:?}");
    }
    let ids = broken.break_at_crossings(w).unwrap();
    assert_eq!(ids.len(), 3);
    // end to end, so they are one path
    let total = construct_sketch::profile::chain_length(&broken.chain(&ids).unwrap());
    let one = construct_sketch::profile::chain_length(&{
        let mut o = Sketch2d::default();
        let (w, _) = o.add_spline(&WAVE, false);
        o.chain(&[w]).unwrap()
    });
    assert!((total - one).abs() < 1e-3 * one, "{total} {one}");
    // a cut piece can be cut again, and by another spline
    broken.add_spline(&[[14.0, -9.0], [15.0, 0.0], [16.5, 9.0]], false);
    assert_eq!(broken.break_at_crossings(ids[1]).unwrap().len(), 2);
    broken.validate().unwrap();
    for p in broken.curves.iter().filter(|c| matches!(c.geom, Geom::Nurbs { .. })).filter_map(|c| broken.nurbs(c.id)).flat_map(|n| n.sample(9)) {
        assert!(far(meet::nearest(&whole, p).1, p) < 1e-9);
    }
}

#[test]
fn closed_splines_break_into_all_of_themselves() {
    let mut s = Sketch2d::default();
    let (c, _) = s.add_cp_spline(&[[0.0, 0.0], [12.0, 1.0], [14.0, 11.0], [3.0, 13.0], [-4.0, 6.0]], true, 3);
    let whole = s.nurbs(c).unwrap();
    s.add_line_xy([-20.0, 6.0], [30.0, 7.0]);
    s.add_line_xy([5.0, -20.0], [6.0, 30.0]);
    let ids = s.break_at_crossings(c).unwrap();
    assert_eq!(ids.len(), 4);
    let mine: Vec<P> = ids.iter().flat_map(|i| s.nurbs(*i).unwrap().sample(40)).collect();
    for p in whole.sample(10) {
        assert!(mine.iter().any(|q| far(*q, p) < 0.2));
    }
    assert!(mine.iter().all(|p| far(meet::nearest(&whole, *p).1, *p) < 1e-9));
    let (r, _) = s.regions();
    assert!(!r.is_empty());
}

#[test]
fn a_cut_conic_is_two_conics() {
    let mut s = Sketch2d::default();
    let (c, ..) = s.add_conic([0.0, 0.0], [10.0, 16.0], [20.0, 0.0], 0.62);
    let whole = s.nurbs(c).unwrap();
    s.add_line_xy([7.0, -5.0], [7.0, 30.0]);
    let ids = s.break_at_crossings(c).unwrap();
    assert_eq!(ids.len(), 2);
    for i in &ids {
        assert!(matches!(s.curve(*i).unwrap().geom, Geom::Conic { .. }));
        assert!(s.nurbs(*i).unwrap().sample(50).iter().all(|p| far(meet::nearest(&whole, *p).1, *p) < 1e-9));
    }
}

#[test]
fn lines_and_arcs_are_extended() {
    let mut s = Sketch2d::default();
    let (w, _) = s.add_spline(&WAVE, false);
    let (l, a, _) = s.add_line_xy([12.0, -20.0], [12.0, -10.0]);
    s.constrain(Kind::Length { l, value: "10".into() });
    s.constrain(Kind::Vertical(l));
    s.extend(l, [12.1, -11.0]).unwrap();
    // the length said of it is gone, its direction is not
    assert_eq!(s.constraints.iter().map(|c| c.kind.label()).collect::<Vec<_>>(), ["Vertical", "Point on curve"]);
    let (p, q) = s.curve(l).unwrap().geom.ends().unwrap();
    assert_eq!(p, a);
    let at = s.pos(q).unwrap();
    assert!((at[0] - 12.0).abs() < 1e-9 && far(meet::nearest(&s.nurbs(w).unwrap(), at).1, at) < 1e-9);
    // the end stays on the spline when that is moved
    let Geom::Spline { pts, .. } = s.curve(w).unwrap().geom.clone() else { panic!() };
    for i in &pts {
        s.point_mut(*i).unwrap().fixed = true;
    }
    s.point_mut(pts[1]).unwrap().y = 14.0;
    assert!(solve(&mut s, &lengths).ok());
    let at = s.pos(q).unwrap();
    assert!(far(meet::nearest(&s.nurbs(w).unwrap(), at).1, at) < 1e-7 && (at[0] - s.pos(p).unwrap()[0]).abs() < 1e-7, "{at:?}");
    // an arc, round to a line; either end
    let half = std::f64::consts::PI;
    for (pick, want) in [([-5.0, 0.1], [-4.0, -3.0]), ([5.0, 0.1], [4.0, -3.0])] {
        let mut s = Sketch2d::default();
        let c = s.add_arc([0.0, 0.0], 5.0, 0.0, half);
        s.add_line_xy([-9.0, -3.0], [9.0, -3.0]);
        s.extend(c, pick).unwrap();
        let (a, b) = s.curve(c).unwrap().geom.ends().unwrap();
        assert!([a, b].iter().any(|e| far(s.pos(*e).unwrap(), want) < 1e-9), "{pick:?}");
        assert!([a, b].iter().any(|e| (s.pos(*e).unwrap()[1]).abs() < 1e-9));
    }
    // to the very end of another line: they share the point, and no constraint is needed
    let mut s = Sketch2d::default();
    let (l, ..) = s.add_line_xy([0.0, 0.0], [5.0, 0.0]);
    let (_, e, _) = s.add_line_xy([9.0, 0.0], [12.0, 7.0]);
    s.extend(l, [5.0, 0.0]).unwrap();
    assert_eq!((s.curve(l).unwrap().geom.ends().unwrap().1, s.constraints.len()), (e, 0));
    // nothing that way
    assert!(s.extend(l, [0.0, 0.0]).unwrap_err().contains("no curve in its way"));
}

#[test]
fn tangent_to_a_spline_and_a_conic() {
    let turn = |s: &Sketch2d, a: P, b: P| {
        let _ = s;
        ((a[0] * b[1] - a[1] * b[0]) / (far(a, [0.0; 2]) * far(b, [0.0; 2]))).abs()
    };
    let dir = |s: &Sketch2d, l: Id| {
        let (a, b) = s.curve(l).unwrap().geom.ends().unwrap();
        let (p, q) = (s.pos(a).unwrap(), s.pos(b).unwrap());
        [q[0] - p[0], q[1] - p[1]]
    };
    // a line on from the end of a spline, one sharing its point and one held to it
    for shared in [true, false] {
        let mut s = Sketch2d::default();
        let (w, pts) = s.add_spline(&WAVE, false);
        for i in &pts {
            s.point_mut(*i).unwrap().fixed = true;
        }
        let end = if shared { pts[4] } else { s.add_point(42.0, 0.0) };
        if !shared {
            s.constrain(Kind::Coincident(end, pts[4]));
        }
        let q = s.add_point(55.0, 9.0);
        let l = s.add_line(end, q);
        assert_eq!(joint(&s, w, l), Some((true, false)));
        s.constrain(Kind::Tangent(w, l));
        let r = solve(&mut s, &lengths);
        assert!(r.ok(), "{:?}", r.status);
        let n = s.nurbs(w).unwrap();
        assert!(turn(&s, n.eval_d(n.domain().1).1, dir(&s, l)) < 1e-8);
        // only how far the line goes is open
        assert_eq!(r.dof, 1, "{shared}");
    }
    // a conic from an arc's end, and a control-point spline on from the conic
    let mut s = Sketch2d::default();
    let arc = s.add_arc([0.0, 0.0], 5.0, 0.0, 1.0);
    let Geom::Arc { c, a, b } = s.curve(arc).unwrap().geom else { panic!() };
    for i in [c, a, b] {
        s.point_mut(i).unwrap().fixed = true;
    }
    let (k, ka, _, kb) = s.add_conic([1.0, 6.0], [-4.0, 12.0], [-14.0, 3.0], 0.4);
    s.constrain(Kind::Coincident(ka, b));
    let (z, zp) = s.add_cp_spline(&[[-14.0, 3.0], [-19.0, 9.0], [-25.0, 0.0], [-30.0, 0.0]], false, 3);
    s.constrain(Kind::Coincident(zp[0], kb));
    s.constrain(Kind::Tangent(arc, k));
    s.constrain(Kind::Tangent(k, z));
    let r = solve(&mut s, &lengths);
    assert!(r.ok(), "{r:?} {s:?}");
    let (kn, zn) = (s.nurbs(k).unwrap(), s.nurbs(z).unwrap());
    let r = s.pos(b).unwrap();
    assert!(turn(&s, kn.eval_d(0.0).1, [-r[1], r[0]]) < 1e-8);
    assert!(turn(&s, kn.eval_d(kn.domain().1).1, zn.eval_d(0.0).1) < 1e-8);
    // a line drawn more than half round from where the spline is heading still goes on from it
    // and does not fold back along it
    for flip in [false, true] {
        let mut s = Sketch2d::default();
        let (w, pts) = s.add_spline(&[[-40.0, 0.0], [-20.0, 18.0], [0.0, -14.0], [20.0, 14.0], [40.0, 0.0]], false);
        let q = s.add_point(60.0, 20.0);
        let l = if flip { s.add_line(q, pts[4]) } else { s.add_line(pts[4], q) };
        s.constrain(if flip { Kind::Tangent(l, w) } else { Kind::Tangent(w, l) });
        assert!(solve(&mut s, &lengths).ok());
        let n = s.nurbs(w).unwrap();
        let (u, p, q) = (n.eval_d(1.0).1, s.pos(pts[4]).unwrap(), s.pos(q).unwrap());
        let v = [q[0] - p[0], q[1] - p[1]];
        assert!(turn(&s, u, v) < 1e-8 && u[0] * v[0] + u[1] * v[1] > 0.0, "{u:?} {v:?}");
        assert!(far(p, [40.0, 0.0]) < 25.0, "{p:?}");
    }
    // two splines that are not joined are brought together
    let mut s = Sketch2d::default();
    let (w, _) = s.add_spline(&WAVE, false);
    let (l, _) = s.add_spline(&WAVE.map(|p| [p[0], p[1] + 30.0]), false);
    s.constrain(Kind::Tangent(w, l));
    assert!(solve(&mut s, &lengths).ok());
    let gap = construct_sketch::meet::alongside(&s.nurbs(w).unwrap(), &s.nurbs(l).unwrap());
    assert!(gap.1 && gap.0.abs() < 1e-9, "{gap:?}");
}

#[test]
fn snapping_to_splines() {
    use construct_sketch::snap::{SnapKind, SnapOpts, anchor, snap};
    let mut s = Sketch2d::default();
    let (w, _) = s.add_spline(&WAVE, false);
    let (e, c, _) = s.add_ellipse([80.0, 0.0], [90.0, 0.0], 6.0);
    let (l, ..) = s.add_line_xy([15.0, -20.0], [15.0, 20.0]);
    let o = SnapOpts { grid: false, align: false, ..Default::default() };
    let n = s.nurbs(w).unwrap();
    let p = n.eval(0.6);
    let on = snap(&s, [p[0] + 0.3, p[1] + 0.2], 10.0, None, &o);
    assert_eq!(on.kind, SnapKind::OnCurve(w));
    assert!(far(meet::nearest(&n, on.p).1, on.p) < 1e-9);
    let x = meet::crossings(&n, &meet::straight([15.0, -20.0], [15.0, 20.0]));
    let x = n.eval(x[0].0);
    let cross = snap(&s, [x[0] + 0.3, x[1] - 0.2], 10.0, None, &o);
    assert!(matches!(cross.kind, SnapKind::Intersection(a, b) if [a, b] == [w, l]) && far(cross.p, x) < 1e-9, "{cross:?}");
    assert_eq!(snap(&s, [80.2, 0.2], 10.0, None, &o).kind, SnapKind::Center(c));
    let side = snap(&s, [85.0, 5.4], 10.0, None, &o);
    assert_eq!(side.kind, SnapKind::OnCurve(e));
    // it stays on when the curve is changed
    let p = s.add_point(on.p[0], on.p[1]);
    anchor(&mut s, &on, p);
    let r = solve(&mut s, &lengths);
    assert!(r.ok() && r.conflicting.is_empty(), "{:?}", r.status);
    let Geom::Spline { pts, .. } = s.curve(w).unwrap().geom.clone() else { panic!() };
    let r = solve_drag(&mut s, &lengths, pts[3], [31.0, 12.0]);
    assert!(r.ok(), "{:?}", r.status);
    let at = s.pos(p).unwrap();
    assert!(far(meet::nearest(&s.nurbs(w).unwrap(), at).1, at) < 1e-7);
}

#[test]
fn damaged_curves_are_refused() {
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    s.add_line_xy([0.0, -9.0], [0.0, 9.0]);
    s.trim(e, [7.0, 0.0]).unwrap();
    // as files from before parts of ellipses had a kind of their own hold them
    let n = s.nurbs(e).unwrap();
    let (a, b) = s.curve(e).unwrap().geom.ends().unwrap();
    let last = n.ctrl.len() - 1;
    let ctrl: Vec<_> = n.ctrl.iter().enumerate().map(|(i, q)| if i == 0 { a } else if i == last { b } else { s.add_point(q[0], q[1]) }).collect();
    let (weights, knots, degree) = (n.weights, n.knots, n.degree);
    let mut with = |g: Geom| {
        s.curves.iter_mut().find(|c| c.id == e).unwrap().geom = g;
        s.validate().is_ok()
    };
    assert!(with(Geom::Nurbs { ctrl: ctrl.clone(), weights: weights.clone(), knots: knots.clone(), degree }));
    for (w, k, d) in [
        (weights[1..].to_vec(), knots.clone(), degree),
        (weights.iter().map(|w| -w).collect(), knots.clone(), degree),
        (weights.clone(), knots[1..].to_vec(), degree),
        (weights.clone(), knots.iter().rev().copied().collect(), degree),
        (weights.clone(), vec![0.0; knots.len()], degree),
        (weights.clone(), knots.iter().map(|k| k * f64::NAN).collect(), degree),
        (weights.clone(), knots.clone(), degree + 1),
        (weights.clone(), knots.clone(), 0),
    ] {
        assert!(!with(Geom::Nurbs { ctrl: ctrl.clone(), weights: w, knots: k, degree: d }));
    }
}

/// How far a place is from a line through points.
fn off(p: P, line: &[P]) -> f64 {
    line.windows(2)
        .map(|w| {
            let (d, e) = ([w[1][0] - w[0][0], w[1][1] - w[0][1]], [p[0] - w[0][0], p[1] - w[0][1]]);
            let t = ((d[0] * e[0] + d[1] * e[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-300)).clamp(0.0, 1.0);
            far(p, [w[0][0] + d[0] * t, w[0][1] + d[1] * t])
        })
        .fold(f64::INFINITY, f64::min)
}

/// The upper half of an ellipse 16 by 6 with its flat side below it.
fn dome() -> (Sketch2d, Vec<Id>) {
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    let (l, ..) = s.add_line_xy([-20.0, 0.0], [20.0, 0.0]);
    s.trim(e, [0.1, -2.9]).unwrap();
    s.trim(l, [-15.0, 0.0]).unwrap();
    s.trim(l, [15.0, 0.0]).unwrap();
    (s, vec![e, l])
}

#[test]
fn offsets_of_splines_turn_corners() {
    let (s, ids) = dome();
    let was: Vec<P> = { let c = s.chain(&ids).unwrap(); c.iter().flat_map(|x| x.sample(2000)).chain([c[1].end()]).collect() };
    let inside = construct_sketch::profile::point_in_polygon;
    for d in [0.8, -0.8, 1.05, -2.0] {
        let mut t = s.clone();
        let new = t.offset_curves(&ids, d).unwrap_or_else(|e| panic!("{d}: {e}"));
        t.validate().unwrap();
        let chain = t.chain(&new).unwrap();
        let line: Vec<P> = chain.iter().flat_map(|x| x.sample(2000)).chain([chain[chain.len() - 1].end()]).collect();
        assert!(far(line[0], line[line.len() - 1]) < 1e-9, "closed again");
        // one side of the outline, nowhere nearer to it than asked, mostly just that far
        let at: Vec<f64> = line.iter().map(|p| off(*p, &was)).collect();
        assert!(at.iter().all(|x| *x > d.abs() - 1e-4), "{d}: {:?}", at.iter().copied().fold(f64::INFINITY, f64::min));
        let just = at.iter().filter(|x| **x < d.abs() + 1e-4).count();
        assert!(just * 10 > at.len() * 8, "{just} of {}", at.len());
        let inward = inside(line[3], &was);
        assert!(line.iter().all(|p| inside(*p, &was) == inward));
        // inwards it is all that lies that far inside, counted on a grid
        if inward {
            let step = 0.04;
            let grid = (0..400).flat_map(|i| (0..80).map(move |j| [-8.0 + step * (i as f64 + 0.5), step * (j as f64 + 0.5)]));
            let want = grid.filter(|p| inside(*p, &was) && off(*p, &was[..]) > d.abs()).count() as f64 * step * step;
            let got = line.windows(2).map(|w| w[0][0] * w[1][1] - w[0][1] * w[1][0]).sum::<f64>().abs() / 2.0;
            assert!((got - want).abs() < 0.02 * want, "{d}: {got} {want}");
        }
        // the two outlines bound the wall between them
        let (r, issues) = t.regions();
        assert!(issues.is_empty() && r.len() == 1 && r[0].holes.len() == 1, "{d} {issues:?}");
    }
    // a thin shape has no room for a larger one: 1.6 from both the flat side and the top
    for d in [1.6, -1.6] {
        let mut t = s.clone();
        let r = t.offset_curves(&ids, d);
        let line: Vec<P> = r.iter().flatten().filter_map(|c| t.chain(&[*c]).ok()).flat_map(|c| c[0].sample(50)).collect();
        assert!(r.is_err() || line.iter().all(|p| !inside(*p, &was)), "{d}");
    }
}

#[test]
fn offsets_of_open_chains_with_splines() {
    // a line, a spline that bends away from it at a corner, and an arc it runs into
    let mut s = Sketch2d::default();
    let (w, pts) = s.add_spline(&WAVE, false);
    let start = pts[0];
    let a = s.add_point(-10.0, -10.0);
    let l = s.add_line(a, start);
    for d in [0.7, -0.7] {
        let mut t = s.clone();
        let was: Vec<P> = t.chain(&[l, w]).unwrap().iter().flat_map(|x| x.sample(4000)).chain([WAVE[4]]).collect();
        let new = t.offset_curves(&[l, w], d).unwrap();
        // one way the corner is cut, the other way both run on to it
        assert!(new.len() == 2 || new.len() == 3, "{new:?}");
        let c = t.chain(&new).unwrap();
        for p in c.iter().flat_map(|x| x.sample(300)) {
            assert!(off(p, &was) > 0.7 - 1e-4, "{d} {p:?}");
        }
        assert!((far(c[0].start(), [-10.0, -10.0]) - 0.7).abs() < 1e-9 && (far(c[c.len() - 1].end(), WAVE[4]) - 0.7).abs() < 1e-9);
    }
    // a closed spline alone grows by a positive distance whichever way it was drawn
    for turn in [false, true] {
        let mut p = vec![[0.0, 0.0], [20.0, -4.0], [32.0, 10.0], [14.0, 22.0], [-5.0, 12.0]];
        if turn {
            p.reverse();
        }
        for d in [2.0, -2.0] {
            let mut s = Sketch2d::default();
            let (c, _) = s.add_spline(&p, true);
            let old = s.regions().0[0].area;
            let free = solve(&mut s, &lengths).dof;
            let new = s.offset_curves(&[c], d).unwrap();
            assert_eq!(new.len(), 2);
            // it stays where it is put and leaves the sketch as free as it was; only the two
            // places where its halves meet are for drawing on to
            let points = s.points.len();
            assert_eq!(solve(&mut s, &lengths).dof, free);
            assert_eq!(points - s.inner_points().len(), p.len() + 2);
            s.curves.retain(|x| x.id != c);
            let now = s.regions().0;
            assert!(now.len() == 1 && (now[0].area > old) == (d > 0.0), "{now:?}");
        }
    }
    // a shape drawn either way round knows which way its offset goes
    for way in [[0, 1, 2, 3], [3, 2, 1, 0]] {
        let mut s = Sketch2d::default();
        let at = [[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]];
        let p = way.map(|i| s.add_point(at[i][0], at[i][1]));
        let q: Vec<Id> = (0..4).map(|i| s.add_line(p[i], p[(i + 1) % 4])).collect();
        let d = if s.offset_goes_inward(&q) { 1.0 } else { -1.0 };
        s.offset_curves(&q, d).unwrap();
        s.curves.retain(|c| !q.contains(&c.id));
        assert!((s.regions().0[0].area - 32.0).abs() < 1e-9);
    }
    // a square inside out is refused
    let mut s = Sketch2d::default();
    let q = s.add_rectangle([0.0, 0.0], [10.0, 6.0]);
    assert!(s.clone().offset_curves(&q, 2.9).is_ok() && s.offset_curves(&q, 3.1).is_err());
}

/// How far the curve reaches to each side of the line through two places, least and most.
fn sides(n: &construct_sketch::spline::Nurbs2, a: P, b: P) -> (f64, f64) {
    let (d, l) = ([b[0] - a[0], b[1] - a[1]], far(a, b));
    let at = n.sample(20000).into_iter().map(|p| (d[0] * (p[1] - a[1]) - d[1] * (p[0] - a[0])) / l);
    at.fold((f64::INFINITY, f64::NEG_INFINITY), |m, x| (m.0.min(x), m.1.max(x)))
}

#[test]
fn tangent_in_the_middle() {
    // an ellipse of a fixed size and turn rolls on to a slanted line, whichever side it is on
    for (cy, upper) in [(9.0, true), (-6.0, false)] {
        for swap in [false, true] {
            let mut s = Sketch2d::default();
            let (e, c, a) = s.add_ellipse([0.0, cy], [8.0, cy], 3.0);
            let (l, p, q) = s.add_line_xy([-20.0, -5.0], [20.0, 7.0]);
            for i in [p, q] {
                s.point_mut(i).unwrap().fixed = true;
            }
            s.constrain(Kind::HorizontalPoints(c, a));
            s.constrain(Kind::HorizontalDistance { a: c, b: a, value: "8".into() });
            let before = solve(&mut s, &lengths).dof;
            s.constrain(if swap { Kind::Tangent(l, e) } else { Kind::Tangent(e, l) });
            let r = solve(&mut s, &lengths);
            assert!(r.ok() && r.dof == before - 1, "{r:?}");
            let (lo, hi) = sides(&s.nurbs(e).unwrap(), [-20.0, -5.0], [20.0, 7.0]);
            assert!(if upper { lo.abs() < 1e-6 && hi > 1.0 } else { hi.abs() < 1e-6 && lo < -1.0 }, "{lo} {hi}");
            // the book: from the middle to a tangent it is sqrt(a2 nx2 + b2 ny2)
            let b = if let Geom::Ellipse { rb, .. } = s.curve(e).unwrap().geom { rb } else { panic!() };
            let (n, m) = ([-12.0 / 1744f64.sqrt(), 40.0 / 1744f64.sqrt()], s.pos(c).unwrap());
            let gap = ((m[0] + 20.0) * n[0] + (m[1] + 5.0) * n[1]).abs();
            assert!((gap - (64.0 * n[0] * n[0] + b * b * n[1] * n[1]).sqrt()).abs() < 1e-7);
        }
    }
    // a circle grows until it touches a spline that stays where it is
    let mut s = Sketch2d::default();
    let (w, pts) = s.add_spline(&WAVE, false);
    let (k, c) = s.add_circle([22.0, 12.0], 3.0);
    for i in pts.into_iter().chain([c]) {
        s.point_mut(i).unwrap().fixed = true;
    }
    s.constrain(Kind::Tangent(w, k));
    let r = solve(&mut s, &lengths);
    assert!(r.ok() && r.dof == 0, "{r:?}");
    let Geom::Circle { r, .. } = s.curve(k).unwrap().geom else { panic!() };
    let near = meet::nearest(&s.nurbs(w).unwrap(), [22.0, 12.0]).1;
    assert!((far(near, [22.0, 12.0]) - r).abs() < 1e-8, "{r} {near:?}");
    // the free middle point of a spline moves until the spline grazes a line
    let mut s = Sketch2d::default();
    let (w, pts) = s.add_spline(&[[0.0, 0.0], [15.0, 6.0], [30.0, 0.0]], false);
    let (l, p, q) = s.add_line_xy([-5.0, 10.0], [40.0, 10.0]);
    for i in [pts[0], pts[2], p, q] {
        s.point_mut(i).unwrap().fixed = true;
    }
    s.constrain(Kind::Tangent(l, w));
    assert!(solve(&mut s, &lengths).ok());
    let (_, hi) = sides(&s.nurbs(w).unwrap(), [-5.0, 10.0], [40.0, 10.0]);
    assert!(hi.abs() < 1e-6, "{hi}");
}

/// Centre and radius of the circle a curve follows near one of its ends, from three places.
fn bend(n: &construct_sketch::spline::Nurbs2, last: bool) -> f64 {
    let (lo, hi) = n.domain();
    let h = 1e-4 * (hi - lo);
    let p = [0.0, 1.0, 2.0].map(|i| n.eval(if last { hi - i * h } else { lo + i * h }));
    let (a, b, c) = (far(p[0], p[1]), far(p[1], p[2]), far(p[0], p[2]));
    let x = (p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[1][1] - p[0][1]) * (p[2][0] - p[0][0]);
    2.0 * x / (a * b * c) * if last { -1.0 } else { 1.0 }
}

#[test]
fn curvature_at_ends_and_smooth_joins() {
    // against three places close together, which is right to a part in a thousand or so
    let ellipse = construct_sketch::spline::ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    assert!((ellipse.end_curvature(false) - 8.0 / 9.0).abs() < 1e-12 && (ellipse.end_curvature(true) - 8.0 / 9.0).abs() < 1e-12);
    let mut s = Sketch2d::default();
    let w = s.add_spline(&WAVE, false).0;
    let k = s.add_conic([0.0, 0.0], [6.0, 9.0], [14.0, 1.0], 0.7).0;
    let z = s.add_cp_spline(&[[0.0, 0.0], [5.0, 9.0], [12.0, 2.0], [9.0, -7.0], [1.0, -5.0]], false, 4).0;
    for c in [w, k, z] {
        let n = s.nurbs(c).unwrap();
        for last in [false, true] {
            let (x, y) = (n.end_curvature(last), bend(&n, last));
            assert!((x - y).abs() < 2e-2 * x.abs().max(0.01), "{c} {last}: {x} {y}");
        }
    }
    // a spline on from an arc, and one on from a line, whichever way round they were drawn
    for flip in [false, true] {
        let mut s = Sketch2d::default();
        let arc = s.add_arc([0.0, 0.0], 10.0, 0.0, 1.5);
        let Geom::Arc { c, a, b } = s.curve(arc).unwrap().geom else { panic!() };
        let mut way = [[10.0 * 1.5f64.cos(), 10.0 * 1.5f64.sin()], [-10.0, 14.0], [-20.0, 4.0], [-30.0, 12.0], [-40.0, 4.5], [-50.0, 6.0]];
        if flip {
            way.reverse();
        }
        let (w, pts) = s.add_spline(&way, false);
        let (near, end) = if flip { (pts[5], pts[0]) } else { (pts[0], pts[5]) };
        let (l, p, q) = s.add_line_xy([-50.0, 6.0], [-70.0, 9.0]);
        for i in [c, a, b, p, q] {
            s.point_mut(i).unwrap().fixed = true;
        }
        s.constrain(Kind::Coincident(near, b));
        s.constrain(Kind::Coincident(end, p));
        s.constrain(Kind::Curvature(arc, w));
        s.constrain(Kind::Curvature(w, l));
        let r = solve(&mut s, &lengths);
        let n = s.nurbs(w).unwrap();
        assert!(r.ok(), "{flip} {r:?} {:?} {} {}", pts.iter().map(|p| s.pos(*p).unwrap()).collect::<Vec<_>>(), n.end_curvature(false), n.end_curvature(true));
        let sign = if flip { -1.0 } else { 1.0 };
        assert!((n.end_curvature(flip) - sign * 0.1).abs() < 1e-8, "{}", n.end_curvature(flip));
        assert!(n.end_curvature(!flip).abs() < 1e-8);
        // and the direction: on from the arc, not back along it
        let (lo, hi) = n.domain();
        let d = n.eval_d(if flip { hi } else { lo }).1;
        let d = [d[0] * sign, d[1] * sign];
        let t = [-1.5f64.sin(), 1.5f64.cos()];
        assert!((d[0] * t[0] + d[1] * t[1]) / far(d, [0.0; 2]) > 1.0 - 1e-12);
    }
    // a gentle curve stays one: it is turned and bent, not thrown about
    for (way, most) in [([[-20.0, 0.0], [0.0, 5.0], [20.0, 2.0], [50.0, 15.0]], 5.0), ([[-20.0, 0.0], [0.0, 15.0], [20.0, 14.0], [40.0, 0.0]], 10.0)] {
        let mut s = Sketch2d::default();
        let (w, pts) = s.add_spline(&way, false);
        let p = s.add_point(-60.0, 0.0);
        let l = s.add_line(p, pts[0]);
        s.constrain(Kind::Curvature(l, w));
        assert!(solve(&mut s, &lengths).ok());
        assert!(s.nurbs(w).unwrap().end_curvature(false).abs() < 1e-8);
        let moved = pts.iter().zip(&way).map(|(i, q)| far(s.pos(*i).unwrap(), *q)).fold(0.0, f64::max);
        assert!(moved < most, "{moved}");
    }
    // nothing that can bend, and nothing joined
    let mut s = Sketch2d::default();
    let (l, _, q) = s.add_line_xy([0.0, 0.0], [5.0, 0.0]);
    let (_, p) = (0, s.add_point(9.0, 4.0));
    let m = s.add_line(q, p);
    s.constrain(Kind::Curvature(l, m));
    assert!(format!("{:?}", solve(&mut s, &lengths).dimension_errors).contains("joined at an end"));
}

#[test]
fn splines_ellipses_and_conics_are_extended() {
    // a quarter of an ellipse, on along the same ellipse to a line, either end
    for (pick, want) in [([7.9, 0.5], -1.0), ([0.2, 3.0], 1.0)] {
        let mut s = Sketch2d::default();
        let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
        let (x, ..) = s.add_line_xy([0.0, 0.0], [20.0, 0.0]);
        let (y, ..) = s.add_line_xy([0.0, 0.0], [0.0, 20.0]);
        s.trim(e, [-7.0, -1.4]).unwrap();
        s.delete(&[x, y]);
        let (l, ..) = s.add_line_xy([-20.0, want], [20.0, want]);
        let (m, ..) = s.add_line_xy([-6.0, -20.0], [-6.0, 20.0]);
        s.extend(e, pick).unwrap();
        s.validate().unwrap();
        let n = s.nurbs(e).unwrap();
        assert!(n.sample(60).iter().all(|p| (p[0] * p[0] / 64.0 + p[1] * p[1] / 9.0 - 1.0).abs() < 1e-9));
        let ends = [n.eval(n.domain().0), n.eval(n.domain().1)];
        if want < 0.0 {
            assert!(ends.iter().any(|p| (p[1] + 1.0).abs() < 1e-9 && p[0] > 0.0), "{ends:?}");
        } else {
            assert!(ends.iter().any(|p| (p[0] + 6.0).abs() < 1e-9 && p[1] > 0.0), "{ends:?}");
        }
        assert!(s.constraints.iter().any(|c| matches!(c.kind, Kind::PointOnCurve(_, o) if o == l || o == m)));
    }
    // a conic stays a conic
    let mut s = Sketch2d::default();
    let (k, ..) = s.add_conic([0.0, 0.0], [6.0, 9.0], [14.0, 1.0], 0.4);
    let was = s.nurbs(k).unwrap();
    s.add_line_xy([-20.0, -4.0], [40.0, -4.0]);
    s.extend(k, [13.9, 1.1]).unwrap();
    assert!(matches!(s.curve(k).unwrap().geom, Geom::Conic { .. }));
    let now = s.nurbs(k).unwrap();
    assert!(far(now.eval(0.0), [0.0, 0.0]) < 1e-12 && (now.eval(1.0)[1] + 4.0).abs() < 1e-9);
    assert!(was.sample(50).iter().all(|p| far(meet::nearest(&now, *p).1, *p) < 1e-9));
    // a spline goes on without a kink and what there was of it stays
    for first in [false, true] {
        let mut s = Sketch2d::default();
        let (w, _) = s.add_spline(&WAVE, false);
        let was = s.nurbs(w).unwrap();
        let x = if first { -3.0 } else { 45.0 };
        s.add_line_xy([x, -100.0], [x, 100.0]);
        s.extend(w, if first { [0.1, 0.0] } else { [41.9, 0.0] }).unwrap();
        s.validate().unwrap();
        let now = s.nurbs(w).unwrap();
        assert!(was.sample(30).iter().all(|p| far(meet::nearest(&now, *p).1, *p) < 1e-9));
        let (lo, hi) = now.domain();
        assert!((now.eval(if first { lo } else { hi })[0] - x).abs() < 1e-9 && far(now.eval(if first { hi } else { lo }), if first { WAVE[4] } else { WAVE[0] }) < 1e-9);
        for k in now.knots.iter().filter(|k| **k > lo && **k < hi) {
            let (a, b) = (now.eval_d(k - 1e-9 * (hi - lo)).1, now.eval_d(*k).1);
            assert!((a[0] * b[1] - a[1] * b[0]).abs() / (far(a, [0.0; 2]) * far(b, [0.0; 2])) < 1e-6);
        }
        // nothing beyond the line, and a closed curve has no end
        assert!(s.extend(w, if first { [42.0, 0.0] } else { [0.0, 0.0] }).unwrap_err().contains("no curve in its way"));
        let (e, ..) = s.add_ellipse([200.0, 0.0], [208.0, 0.0], 3.0);
        assert!(s.extend(e, [208.0, 0.0]).unwrap_err().contains("closed"));
    }
}

/// Two free curves touch between their ends: an ellipse held still and a spline or an ellipse
/// brought to it.
#[test]
fn free_curves_touch_each_other() {
    use construct_sketch::meet::alongside;
    for spline in [true, false] {
        let mut s = Sketch2d::default();
        let (e, c, a) = s.add_ellipse([0.0, 0.0], [30.0, 0.0], 12.0);
        for p in [c, a] {
            s.points.iter_mut().find(|q| q.id == p).unwrap().fixed = true;
        }
        let other = if spline { s.add_spline(&[[-30.0, 30.0], [-10.0, 18.0], [12.0, 19.0], [30.0, 32.0]], false).0 } else { s.add_ellipse([10.0, 40.0], [30.0, 45.0], 9.0).0 };
        let before = alongside(&s.nurbs(other).unwrap(), &s.nurbs(e).unwrap()).0;
        assert!(before.abs() > 1.0, "{before}");
        s.constrain(Kind::Tangent(e, other));
        let r = solve(&mut s, &|_, _| Err("no dimensions".into()));
        assert!(r.ok(), "{r:?}");
        let (n, m) = (s.nurbs(e).unwrap(), s.nurbs(other).unwrap());
        // no place of it inside the ellipse, and one on it
        let Some(construct_sketch::Geom::Ellipse { rb, .. }) = s.curve(e).map(|c| c.geom.clone()) else { panic!() };
        let level = |p: [f64; 2]| (p[0] / 30.0).powi(2) + (p[1] / rb).powi(2) - 1.0;
        let least = (0..=20000).map(|i| { let (a, b) = m.domain(); level(m.eval(a + (b - a) * i as f64 / 20000.0)) }).fold(f64::MAX, f64::min);
        assert!(least.abs() < 1e-6, "{least}");
        assert!(alongside(&m, &n).0.abs() < 1e-9);
    }
}

#[test]
fn part_of_an_ellipse() {
    let mut s = Sketch2d::default();
    // the upper right quarter, turned by a right angle: axes 20 along Y and 8 along X
    let id = s.add_ellipse_arc([5.0, 5.0], [5.0, 25.0], 8.0, [40.0, 5.0], [5.0, 90.0]).unwrap();
    let n = s.nurbs(id).unwrap();
    let (a, b) = s.curve(id).unwrap().geom.ends().unwrap();
    assert!(far(s.pos(a).unwrap(), [13.0, 5.0]) < 1e-12 && far(s.pos(b).unwrap(), [5.0, 25.0]) < 1e-12);
    for p in n.sample(50) {
        assert!((((p[0] - 5.0) / 8.0).powi(2) + ((p[1] - 5.0) / 20.0).powi(2) - 1.0).abs() < 1e-12 && p[0] > 5.0 - 1e-9 && p[1] > 5.0 - 1e-9);
    }
    // the other way round it is the other three quarters
    let id = s.add_ellipse_arc([5.0, 5.0], [5.0, 25.0], 8.0, [5.0, 90.0], [40.0, 5.0]).unwrap();
    assert!(s.nurbs(id).unwrap().sample(50).iter().any(|p| p[0] < -2.9));
    for bad in [([5.0, 5.0], [9.0, 9.0]), ([9.0, 9.0], [13.0, 13.0])] {
        assert!(s.add_ellipse_arc([5.0, 5.0], [5.0, 25.0], 8.0, bad.0, bad.1).is_err());
    }
    assert!(s.add_ellipse_arc([5.0, 5.0], [5.0, 5.0], 8.0, [9.0, 9.0], [0.0, 0.0]).is_err());
}

/// How far the curve is from an ellipse round `c` with the major radius to `a`, at worst.
fn off_ellipse(s: &Sketch2d, id: u32, (c, a, rb): (P, P, f64)) -> f64 {
    let (ux, uy) = (a[0] - c[0], a[1] - c[1]);
    let ra = ux.hypot(uy);
    let level = |p: P| {
        let d = [p[0] - c[0], p[1] - c[1]];
        (((d[0] * ux + d[1] * uy) / ra / ra).powi(2) + ((ux * d[1] - uy * d[0]) / ra / rb).powi(2) - 1.0).abs()
    };
    s.nurbs(id).unwrap().sample(40).into_iter().map(level).fold(0.0, f64::max)
}

fn area_of(s: &Sketch2d) -> f64 {
    let (r, issues) = s.regions();
    assert_eq!((r.len(), issues.len()), (1, 0), "{issues:?}");
    r[0].outer.signed_area().abs()
}

#[test]
fn a_line_that_only_touches_cuts() {
    let mut s = Sketch2d::default();
    let (e, ..) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    s.add_line_xy([-9.0, 3.0], [10.0, 3.0]);
    s.add_line_xy([-9.0, -3.0], [10.0, -3.0]);
    s.trim(e, [8.0, 0.1]).unwrap();
    let (a, b) = s.curve(e).unwrap().geom.ends().unwrap();
    assert!(far(s.pos(a).unwrap(), [0.0, 3.0]) < 1e-6 && far(s.pos(b).unwrap(), [0.0, -3.0]) < 1e-6);
    assert!(s.nurbs(e).unwrap().sample(30).iter().all(|p| p[0] < 1e-6));
    // a spline over a circle, touching its top
    let mut s = Sketch2d::default();
    let (c, _) = s.add_circle([0.0, 0.0], 5.0);
    let (w, ..) = s.add_spline(&[[-12.0, 9.0], [0.0, 5.0], [12.0, 9.0]], false);
    s.add_line_xy([0.0, 0.0], [0.0, -9.0]);
    s.trim(c, [5.0, 0.0]).unwrap();
    assert!(matches!(s.curve(c).unwrap().geom, Geom::Arc { .. }));
    s.trim(w, [6.0, 6.5]).unwrap();
    assert!(s.nurbs(w).unwrap().sample(30).iter().all(|p| p[0] < 1e-6));
}

#[test]
fn what_is_left_of_an_ellipse_is_one_and_has_sizes() {
    let mut s = Sketch2d::default();
    let (e, c, a) = s.add_ellipse([0.0, 0.0], [8.0, 0.0], 3.0);
    s.point_mut(c).unwrap().fixed = true;
    let (l, ..) = s.add_line_xy([-20.0, 0.0], [20.0, 0.0]);
    s.constrain(Kind::Horizontal(l));
    s.constrain(Kind::PointOnCurve(c, l));
    s.constrain(Kind::PointOnCurve(a, l));
    s.trim(e, [0.0, -3.0]).unwrap();
    assert!(matches!(s.curve(e).unwrap().geom, Geom::EllipseArc { .. }), "{:?}", s.curve(e));
    s.trim(l, [19.0, 0.0]).unwrap();
    s.trim(l, [-19.0, 0.0]).unwrap();
    let pi = std::f64::consts::PI;
    assert!((area_of(&s) / (pi * 12.0) - 1.0).abs() < 2e-3, "{}", area_of(&s));
    // half as wide again and twice as high
    s.constrain(Kind::Distance { a: c, b: a, value: "12".into() });
    s.constrain(Kind::Radius { c: e, value: "6".into() });
    assert_eq!(s.measure(&Kind::Radius { c: e, value: String::new() }), Some(3.0));
    let r = solve(&mut s, &lengths);
    assert!(r.ok(), "{r:?}");
    let to = s.pos(a).unwrap();
    assert!((to[0].hypot(to[1]) - 12.0).abs() < 1e-9 && off_ellipse(&s, e, ([0.0; 2], to, 6.0)) < 1e-9, "{}", off_ellipse(&s, e, ([0.0; 2], to, 6.0)));
    assert!((area_of(&s) / (pi * 36.0) - 1.0).abs() < 2e-3, "{}", area_of(&s));
    let t: Sketch2d = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(t, s);
    // out of a damaged file
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut s = s.clone();
        let Geom::EllipseArc { rb, .. } = &mut s.curves.iter_mut().find(|x| x.id == e).unwrap().geom else { panic!() };
        *rb = bad;
        assert!(s.validate().is_err(), "{bad}");
        let _ = s.regions();
    }
}

#[test]
fn pieces_of_an_ellipse_stay_one() {
    let mut s = Sketch2d::default();
    let (e, c, a) = s.add_ellipse([2.0, 1.0], [10.0, 7.0], 4.0);
    for p in [c, a] {
        s.point_mut(p).unwrap().fixed = true;
    }
    s.add_line_xy([2.0, -20.0], [2.0, 20.0]);
    s.add_line_xy([-20.0, 1.0], [20.0, 1.0]);
    let all = s.break_at_crossings(e).unwrap();
    assert_eq!(all.len(), 4);
    let mut higher = s.clone();
    higher.constrain(Kind::Radius { c: all[2], value: "5.5".into() });
    let r = solve(&mut higher, &lengths);
    assert!(r.ok(), "{r:?}");
    for id in &all {
        assert!(off_ellipse(&higher, *id, ([2.0, 1.0], [10.0, 7.0], 5.5)) < 1e-9);
    }
    // one taken away, and the next lengthened over where it was
    let (_, end) = s.curve(all[0]).unwrap().geom.ends().unwrap();
    let to = s.nurbs(all[1]).unwrap();
    let to = to.eval(to.domain().1);
    s.delete(&[all[1]]);
    let at = s.pos(end).unwrap();
    s.extend(all[0], at).unwrap();
    let n = s.nurbs(all[0]).unwrap();
    assert!(far(n.eval(n.domain().1), to) < 1e-6, "{:?} {to:?}", n.eval(n.domain().1));
    assert!(off_ellipse(&s, all[0], ([2.0, 1.0], [10.0, 7.0], 4.0)) < 1e-9);
    // backwards, from its start, as far as the last piece begins: there is a line there
    let start = s.pos(s.curve(all[0]).unwrap().geom.ends().unwrap().0).unwrap();
    s.delete(&[all[3]]);
    s.extend(all[0], start).unwrap();
    assert!(off_ellipse(&s, all[0], ([2.0, 1.0], [10.0, 7.0], 4.0)) < 1e-9);
}

#[test]
fn part_of_an_ellipse_holds_on_to_others() {
    // a line going on from it without a corner, as its height is changed
    let mut s = Sketch2d::default();
    let e = s.add_ellipse_arc([0.0, 0.0], [20.0, 0.0], 8.0, [10.0, 9.0], [-10.0, 9.0]).unwrap();
    let Geom::EllipseArc { c, a, to, .. } = s.curve(e).unwrap().geom else { panic!() };
    for p in [c, a] {
        s.point_mut(p).unwrap().fixed = true;
    }
    let q = s.add_point(-30.0, 2.0);
    let l = s.add_line(to, q);
    s.constrain(Kind::Tangent(e, l));
    s.constrain(Kind::Length { l, value: "15".into() });
    for h in ["8", "13", "5"] {
        s.constraints.retain(|k| !matches!(k.kind, Kind::Radius { .. }));
        s.constrain(Kind::Radius { c: e, value: h.into() });
        let r = solve(&mut s, &lengths);
        assert!(r.ok(), "{h}: {r:?}");
        let (n, rb) = (s.nurbs(e).unwrap(), h.parse::<f64>().unwrap());
        assert!(off_ellipse(&s, e, ([0.0; 2], [20.0, 0.0], rb)) < 1e-9);
        let (p, d) = n.eval_d(n.domain().1);
        let (t, q) = (s.pos(to).unwrap(), s.pos(q).unwrap());
        assert!(far(p, t) < 1e-9 && (d[0] * (q[1] - t[1]) - d[1] * (q[0] - t[0])).abs() < 1e-6 * d[0].hypot(d[1]) * 15.0);
    }
    // its mirror image goes with it
    let (axis, u, v) = s.add_line_xy([30.0, -5.0], [30.0, 5.0]);
    for p in [u, v] {
        s.point_mut(p).unwrap().fixed = true;
    }
    let m = s.mirror_curves(&[e], axis).unwrap()[0];
    s.constraints.retain(|k| !matches!(k.kind, Kind::Radius { .. }));
    s.constrain(Kind::Radius { c: e, value: "9".into() });
    let r = solve(&mut s, &lengths);
    assert!(r.ok(), "{r:?}");
    assert!(off_ellipse(&s, m, ([60.0, 0.0], [40.0, 0.0], 9.0)) < 1e-8);
    // the same stretch of it: the upper side
    assert!(s.nurbs(m).unwrap().sample(20).iter().all(|p| p[1] > 1.0));
    // two on their own made equal
    let (o, ..) = s.add_ellipse([0.0, 50.0], [7.0, 52.0], 2.0);
    s.constrain(Kind::Equal(e, o));
    let r = solve(&mut s, &lengths);
    assert!(r.ok(), "{r:?}");
    let Geom::Ellipse { c, a, rb } = s.curve(o).unwrap().geom else { panic!() };
    assert!((rb - 9.0).abs() < 1e-8 && (far(s.pos(c).unwrap(), s.pos(a).unwrap()) - 20.0).abs() < 1e-8);
}

#[test]
fn a_trimmed_shape_stays_closed() {
    // a plate with a round end, cut out of a circle and lines that ran past each other
    let mut s = Sketch2d::default();
    let (c, o) = s.add_circle([0.0, 0.0], 10.0);
    s.point_mut(o).unwrap().fixed = true;
    let (top, ..) = s.add_line_xy([-20.0, 6.0], [40.0, 6.0]);
    let (low, ..) = s.add_line_xy([-20.0, -6.0], [40.0, -6.0]);
    let (side, ..) = s.add_line_xy([30.0, -20.0], [30.0, 20.0]);
    for l in [top, low] {
        s.constrain(Kind::Horizontal(l));
    }
    s.constrain(Kind::Vertical(side));
    for (l, at) in [(top, [-15.0, 6.0]), (top, [38.0, 6.0]), (low, [-15.0, -6.0]), (low, [38.0, -6.0]), (side, [30.0, 15.0]), (side, [30.0, -15.0]), (c, [10.0, 0.0]), (c, [0.0, 10.0]), (c, [0.0, -10.0])] {
        s.trim(l, at).unwrap();
    }
    let (r, issues) = s.regions();
    assert_eq!((r.len(), issues.len()), (1, 0), "{issues:?}");
    let area = |r: f64, h: f64, x: f64| {
        // left of the middle, the circle between the two lines; right of it, the plate
        let t = (h / r).asin();
        2.0 * h * x + 2.0 * (r * r * t / 2.0 + h * (r * r - h * h).sqrt() / 2.0)
    };
    assert!((area_of(&s) / area(10.0, 6.0, 30.0) - 1.0).abs() < 1e-3, "{}", area_of(&s));
    // every size of it changed
    s.constrain(Kind::Radius { c, value: "14".into() });
    s.constrain(Kind::PointLineDistance { p: o, l: top, value: "8".into() });
    s.constrain(Kind::PointLineDistance { p: o, l: low, value: "8".into() });
    s.constrain(Kind::PointLineDistance { p: o, l: side, value: "50".into() });
    let r = solve(&mut s, &lengths);
    assert!(r.ok() && r.conflicting.is_empty(), "{r:?}");
    assert!((area_of(&s) / area(14.0, 8.0, 50.0) - 1.0).abs() < 1e-3, "{} {}", area_of(&s), area(14.0, 8.0, 50.0));
}
