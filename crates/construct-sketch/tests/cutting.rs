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
    // not joined: refused with the reason
    let mut s = Sketch2d::default();
    let (w, _) = s.add_spline(&WAVE, false);
    let (l, ..) = s.add_line_xy([0.0, 20.0], [40.0, 20.0]);
    s.constrain(Kind::Tangent(w, l));
    assert!(format!("{:?}", solve(&mut s, &lengths).dimension_errors).contains("joined"));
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
    let Geom::Nurbs { ctrl, weights, knots, degree } = s.curve(e).unwrap().geom.clone() else { panic!() };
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
