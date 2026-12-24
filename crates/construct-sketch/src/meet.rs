//! Where curves meet: the nearest place on a NURBS curve, and the crossings of two.

use crate::dist;
use crate::spline::{Nurbs2, ellipse};

type P = [f64; 2];

/// A straight piece as a curve.
pub fn straight(a: P, b: P) -> Nurbs2 {
    Nurbs2 { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![a, b], weights: vec![1.0; 2] }
}

/// A whole circle as a curve.
pub fn circle(c: P, r: f64) -> Nurbs2 {
    ellipse(c, [r, 0.0], r)
}

/// Places along the curve close enough together for what lies between two to be nearly
/// straight, each with its parameter.
fn places(n: &Nurbs2) -> Vec<(f64, P)> {
    let per = if n.degree == 1 { 1 } else { 24 };
    let (p, m) = (n.degree, n.knots.len());
    let mut out = Vec::new();
    for w in n.knots[p..m - p].windows(2).filter(|w| w[1] > w[0]) {
        out.extend((0..per).map(|i| w[0] + (w[1] - w[0]) * i as f64 / per as f64));
    }
    out.push(n.domain().1);
    out.into_iter().map(|u| (u, n.eval(u))).collect()
}

/// The parameter and place on the curve nearest to `p`.
pub fn nearest(n: &Nurbs2, p: P) -> (f64, P) {
    let at = places(n);
    let d: Vec<f64> = at.iter().map(|a| dist(a.1, p)).collect();
    let last = at.len() - 1;
    let mut best = (0..=last).min_by(|a, b| d[*a].total_cmp(&d[*b])).map(|i| at[i]).unwrap_or(at[0]);
    // the line from p to the curve is square to the curve there
    let lean = |u: f64| {
        let (q, d) = n.eval_d(u);
        (q[0] - p[0]) * d[0] + (q[1] - p[1]) * d[1]
    };
    // round every place nearer than those beside it: the nearest of all may lie between two
    // that are not themselves the nearest, and on both sides of where a closed curve starts
    for i in (0..=last).filter(|&i| (i == 0 || d[i] <= d[i - 1]) && (i == last || d[i] <= d[i + 1])) {
        let (lo, hi) = (at[i.saturating_sub(1)].0, at[(i + 1).min(last)].0);
        let (mut a, mut b) = (lo, hi);
        if !(lean(a) < 0.0 && lean(b) > 0.0) {
            continue;
        }
        let mut u = at[i].0.clamp(a, b);
        for _ in 0..60 {
            let g = lean(u);
            if g == 0.0 {
                break;
            }
            if g < 0.0 { a = u } else { b = u }
            let h = (b - a).min((hi - lo) * 1e-4).max(1e-12);
            let slope = (lean(u + h) - lean(u - h)) / (2.0 * h);
            let next = u - g / slope;
            // Newton's step where it stays between the two, else halfway
            let next = if slope > 0.0 && next > a && next < b { next } else { (a + b) / 2.0 };
            if (next - u).abs() < 1e-15 * (1.0 + u.abs()) {
                u = next;
                break;
            }
            u = next;
        }
        let q = n.eval(u);
        if dist(q, p) < dist(best.1, p) {
            best = (u, q);
        }
    }
    best
}

/// Where the curve comes nearest to a line or circle or is farthest to one side of it: how far
/// it is from it there, where that is least. `off` tells how far a place is to the side, and
/// which way that grows. `None` where the curve only runs past, never alongside.
pub fn touching(n: &Nurbs2, off: impl Fn(P) -> (f64, P)) -> Option<f64> {
    let slope = |u: f64| {
        let (q, d) = n.eval_d(u);
        let (_, w) = off(q);
        w[0] * d[0] + w[1] * d[1]
    };
    let at: Vec<(f64, f64)> = places(n).into_iter().map(|(u, _)| (u, slope(u))).collect();
    let mut best: Option<f64> = None;
    for w in at.windows(2) {
        let ((mut a, mut fa), (mut b, mut fb)) = (w[0], w[1]);
        if fa * fb > 0.0 {
            continue;
        }
        for i in 0..80 {
            if fa == 0.0 || fb == 0.0 || b - a < 1e-15 * (1.0 + a.abs()) {
                break;
            }
            // the secant, and every third time the middle
            let m = if i % 3 == 2 { (a + b) / 2.0 } else { (a * fb - b * fa) / (fb - fa) };
            let m = if m > a && m < b { m } else { (a + b) / 2.0 };
            let fm = slope(m);
            if fm * fa > 0.0 { (a, fa) = (m, fm) } else { (b, fb) = (m, fm) }
        }
        let d = off(n.eval(if fa.abs() < fb.abs() { a } else { b })).0;
        if best.is_none_or(|x| d.abs() < x.abs()) {
            best = Some(d);
        }
    }
    best
}

/// Where two curves run the same way side by side, between their ends: how far they are apart
/// there, to one side of `b`, where that is least. Without such a place, how much the best one
/// lacks, as a length, and `false`.
pub fn alongside(a: &Nurbs2, b: &Nurbs2) -> (f64, bool) {
    let (all, lack) = side_by_side(a, b);
    match all.iter().map(|x| x.2).min_by(|x, y| x.abs().total_cmp(&y.abs())) {
        Some(far) => (far, true),
        None => (lack, false),
    }
}

/// Every place where two curves run the same way side by side between their ends, as the
/// parameters on both and how far apart they are, to one side of `b`; and how much the best
/// other place lacks of being one.
fn side_by_side(a: &Nurbs2, b: &Nurbs2) -> (Vec<(f64, f64, f64)>, f64) {
    let unit = |d: P| {
        let k = d[0].hypot(d[1]).max(1e-300);
        [d[0] / k, d[1] / k]
    };
    // a closed curve goes on where it starts
    let round = |v: f64, n: &Nurbs2| {
        let (lo, hi) = n.domain();
        if n.is_closed() { lo + (v - lo).rem_euclid(hi - lo) } else { v }
    };
    // how much they turn away from each other, and how far the two places are from being
    // straight across from each other
    let miss = |u: f64, t: f64| {
        let ((p, d), (q, e)) = (a.eval_d(round(u, a)), b.eval_d(round(t, b)));
        let (d, e) = (unit(d), unit(e));
        ([d[0] * e[1] - d[1] * e[0], (p[0] - q[0]) * e[0] + (p[1] - q[1]) * e[1]], (q[0] - p[0]) * e[1] - (q[1] - p[1]) * e[0])
    };
    let (pa, pb) = (places(a), places(b));
    let size = dist(pa[0].1, pa[pa.len() - 1].1).max(dist(pb[0].1, pb[pb.len() - 1].1)).max(1e-9);
    let (da, db) = (a.domain(), b.domain());
    let inside = |v: f64, d: (f64, f64), n: &Nurbs2| n.is_closed() || (v > d.0 && v < d.1);
    // the place of b across from each of a
    let across: Vec<(f64, f64, [f64; 2])> = pa
        .iter()
        .map(|(u, p)| {
            let t = pb.iter().min_by(|x, y| dist(x.1, *p).total_cmp(&dist(y.1, *p))).map_or(db.0, |x| x.0);
            (*u, t, miss(*u, t).0)
        })
        .collect();
    let mut out = Vec::new();
    for w in across.windows(2).filter(|w| w[0].2[0] * w[1].2[0] <= 0.0) {
        let (mut u, mut t) = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0);
        // on both sides of where a closed curve starts
        if b.is_closed() && (w[0].1 - w[1].1).abs() > (db.1 - db.0) / 2.0 {
            t += (db.1 - db.0) / 2.0;
        }
        let mut settled = false;
        for _ in 0..40 {
            let (f, _) = miss(u, t);
            let (hu, ht) = ((da.1 - da.0) * 1e-6, (db.1 - db.0) * 1e-6);
            let (x0, x1, y0, y1) = (miss(u - hu, t).0, miss(u + hu, t).0, miss(u, t - ht).0, miss(u, t + ht).0);
            let j = [[(x1[0] - x0[0]) / (2.0 * hu), (y1[0] - y0[0]) / (2.0 * ht)], [(x1[1] - x0[1]) / (2.0 * hu), (y1[1] - y0[1]) / (2.0 * ht)]];
            let den = j[0][0] * j[1][1] - j[0][1] * j[1][0];
            if den.abs() < 1e-14 {
                break;
            }
            let (su, st) = ((f[0] * j[1][1] - f[1] * j[0][1]) / den, (f[1] * j[0][0] - f[0] * j[1][0]) / den);
            // not farther than a tenth of the curve at once
            let k = (0.1 / ((su / (da.1 - da.0)).abs()).max((st / (db.1 - db.0)).abs()).max(0.1)).min(1.0);
            (u, t) = (u - su * k, t - st * k);
            if !inside(u, da, a) || !inside(t, db, b) {
                break;
            }
            if su.abs() < 1e-10 * (da.1 - da.0) && st.abs() < 1e-10 * (db.1 - db.0) {
                settled = true;
                break;
            }
        }
        if settled {
            out.push((round(u, a), round(t, b), miss(u, t).1));
        }
    }
    let lack = across.iter().map(|x| x.2[0]).min_by(|x, y| x.abs().total_cmp(&y.abs())).unwrap_or(1.0);
    (out, lack * size)
}

/// Where two curves cross or touch, or an end of one lies on the other, as the parameters on
/// both.
pub fn crossings(a: &Nurbs2, b: &Nurbs2) -> Vec<(f64, f64)> {
    const ON: f64 = 1e-7;
    let (pa, pb) = (places(a), places(b));
    let mut out: Vec<(f64, f64)> = Vec::new();
    let add = |out: &mut Vec<(f64, f64)>, ua: f64, ub: f64| {
        let q = a.eval(ua);
        if dist(q, b.eval(ub)) < ON && out.iter().all(|(v, _)| dist(a.eval(*v), q) > ON) {
            out.push((ua, ub));
        }
    };
    for u in [a.domain().0, a.domain().1] {
        add(&mut out, u, nearest(b, a.eval(u)).0);
    }
    for u in [b.domain().0, b.domain().1] {
        add(&mut out, nearest(a, b.eval(u)).0, u);
    }
    let within = |u: f64, n: &Nurbs2| u.clamp(n.domain().0, n.domain().1);
    let settle = |u: f64, t: f64| {
        let (mut ua, mut ub) = (within(u, a), within(t, b));
        for _ in 0..30 {
            let ((qa, da), (qb, db)) = (a.eval_d(ua), b.eval_d(ub));
            let f = [qa[0] - qb[0], qa[1] - qb[1]];
            let den = da[1] * db[0] - da[0] * db[1];
            if den == 0.0 {
                break;
            }
            let (sa, sb) = ((f[0] * db[1] - f[1] * db[0]) / den, (f[0] * da[1] - f[1] * da[0]) / den);
            (ua, ub) = (within(ua + sa, a), within(ub + sb, b));
            if sa.abs() < 1e-15 && sb.abs() < 1e-15 {
                break;
            }
        }
        (ua, ub)
    };
    for v in pa.windows(2) {
        let ((u0, p), (u1, q)) = (v[0], v[1]);
        for w in pb.windows(2) {
            let ((t0, r), (t1, s)) = (w[0], w[1]);
            // what lies between may bulge past the straight line
            let slack = 0.1 * (dist(p, q) + dist(r, s));
            let apart = |i: usize| p[i].min(q[i]) > r[i].max(s[i]) + slack || r[i].min(s[i]) > p[i].max(q[i]) + slack;
            if apart(0) || apart(1) {
                continue;
            }
            let (d, e) = ([q[0] - p[0], q[1] - p[1]], [s[0] - r[0], s[1] - r[1]]);
            let den = d[0] * e[1] - d[1] * e[0];
            if den.abs() < 1e-14 {
                continue;
            }
            let g = [r[0] - p[0], r[1] - p[1]];
            let (x, y) = ((g[0] * e[1] - g[1] * e[0]) / den, (g[0] * d[1] - g[1] * d[0]) / den);
            if !(-0.5..=1.5).contains(&x) || !(-0.5..=1.5).contains(&y) {
                continue;
            }
            let (ua, ub) = settle(u0 + (u1 - u0) * x, t0 + (t1 - t0) * y);
            add(&mut out, ua, ub);
        }
    }
    // where they only touch: two that go through each other by less than can be told do so once
    let sides = side_by_side(a, b).0;
    let step = pa.windows(2).chain(pb.windows(2)).map(|w| dist(w[0].1, w[1].1)).fold(0.0, f64::max);
    // two that reach a little into each other cross on both sides of there, closer together
    // than the places looked at
    let (lo, hi) = a.domain();
    for (u, _, _) in sides.iter().filter(|x| x.2.abs() >= ON && x.2.abs() < step) {
        for k in 0..14 {
            let far = (hi - lo) * 0.05 / f64::powi(2.0, k);
            for v in [u - far, u + far] {
                let v = if a.is_closed() { lo + (v - lo).rem_euclid(hi - lo) } else { within(v, a) };
                let (ua, ub) = settle(v, nearest(b, a.eval(v)).0);
                add(&mut out, ua, ub);
            }
        }
    }
    for (u, t, _) in sides.into_iter().filter(|x| x.2.abs() < ON) {
        let same = |v: f64| (1..=4).all(|i| {
            let q = a.eval(u + (v - u) * i as f64 / 4.0);
            dist(nearest(b, q).1, q) < ON
        });
        let ends = [a.domain().0, a.domain().1];
        if !out.iter().any(|(v, _)| ends.contains(v) && same(*v)) {
            out.retain(|(v, _)| !same(*v));
            out.push((u, t));
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spline::{conic, cp_spline, fit_spline};

    fn wave() -> Nurbs2 {
        fit_spline(&[[0.0, 0.0], [10.0, 8.0], [20.0, -6.0], [30.0, 5.0], [42.0, 0.0]], false).unwrap()
    }

    #[test]
    fn slopes_pieces_and_joins_are_exact() {
        let curves = [wave(), ellipse([3.0, -2.0], [9.0, 4.0], 5.0), conic([0.0, 0.0], [6.0, 9.0], [14.0, 1.0], 0.7).unwrap(), cp_spline(&[[0.0, 0.0], [5.0, 9.0], [12.0, 2.0], [9.0, -7.0], [1.0, -5.0]], true, 4).unwrap()];
        for n in &curves {
            let (lo, hi) = n.domain();
            let at = |f: f64| lo + (hi - lo) * f;
            for i in 1..40 {
                let u = at(i as f64 / 40.0 + 0.003);
                if u > hi - 1e-4 {
                    continue;
                }
                let h = (hi - lo) * 1e-6;
                let (p, d) = n.eval_d(u);
                assert_eq!(p, n.eval(u));
                let (a, b) = (n.eval(u + h), n.eval(u - h));
                let num = [(a[0] - b[0]) / (2.0 * h), (a[1] - b[1]) / (2.0 * h)];
                assert!(dist(num, d) < 1e-4 * (1.0 + dist(d, [0.0; 2])), "{num:?} {d:?}");
            }
            // two pieces, the second cut at one of the curve's own knots where it has any
            let knot = n.knots.iter().copied().find(|k| *k > at(0.4) && *k < at(0.95)).unwrap_or(at(0.6));
            let (x, y) = (n.piece(at(0.13), knot), n.piece(knot, hi));
            for (c, a, b) in [(&x, at(0.13), knot), (&y, knot, hi)] {
                assert_eq!(c.knots.len(), c.ctrl.len() + c.degree + 1);
                assert_eq!(c.domain(), (a, b));
                for i in 0..=30 {
                    let u = a + (b - a) * i as f64 / 30.0;
                    assert!(dist(c.eval(u), n.eval(u)) < 1e-11, "{u}");
                }
            }
            // and together again
            let z = x.then(&y);
            assert_eq!(z.knots.len(), z.ctrl.len() + z.degree + 1);
            for i in 0..=60 {
                let u = at(0.13) + (hi - at(0.13)) * i as f64 / 60.0;
                assert!(dist(z.eval(u), n.eval(u)) < 1e-11, "{u}");
            }
        }
    }

    #[test]
    fn nearest_places() {
        let c = circle([2.0, 3.0], 5.0);
        for k in 0..50 {
            let t = k as f64 * 0.37;
            for r in [0.5, 4.9, 5.0, 12.0] {
                let q = nearest(&c, [2.0 + r * t.cos(), 3.0 + r * t.sin()]).1;
                assert!(dist(q, [2.0 + 5.0 * t.cos(), 3.0 + 5.0 * t.sin()]) < 1e-9, "{k} {r} {q:?}");
            }
        }
        // on both sides of where a closed curve starts
        for e in [1e-3, 1e-2, -1e-3, -1e-2] {
            let p = [2.0 + 5.0 * f64::cos(e), 3.0 + 5.0 * f64::sin(e)];
            assert!(dist(nearest(&c, p).1, p) < 1e-9, "{e}");
        }
        // never farther than any of many places looked at, and square to the curve inside it
        let w = wave();
        for p in [[5.0, 12.0], [21.0, 0.0], [-9.0, 3.0], [60.0, 1.0], [10.0, 8.0]] {
            let (u, q) = nearest(&w, p);
            for i in 0..=5000 {
                assert!(dist(w.eval(i as f64 / 5000.0), p) > dist(q, p) - 1e-9);
            }
            let d = w.eval_d(u).1;
            assert!(u == 0.0 || u == 1.0 || ((q[0] - p[0]) * d[0] + (q[1] - p[1]) * d[1]).abs() < 1e-6, "{p:?} {u}");
        }
        assert_eq!(nearest(&w, [-9.0, 3.0]).0, 0.0);
    }

    #[test]
    fn curves_side_by_side() {
        // an ellipse and a circle beside it: 20 - 9 - 5 apart, along the line of their middles
        let (e, c) = (ellipse([0.0, 0.0], [9.0, 0.0], 4.0), circle([20.0, 0.0], 5.0));
        let (d, there) = alongside(&e, &c);
        assert!(there && (d.abs() - 6.0).abs() < 1e-9, "{d}");
        // and as far apart seen from the other
        assert!((alongside(&c, &e).0.abs() - 6.0).abs() < 1e-9);
        // two waves, one lifted: they cross no less than they touch when it is not lifted
        let w = wave();
        let up = w.mapped(|p| [p[0], p[1] + 30.0]);
        let (d, there) = alongside(&up, &w);
        // the low of the upper over the high of the lower is not where they are nearest; checked
        // against a walk along both
        let mut near = f64::MAX;
        for i in 1..1500 {
            let p = up.eval(i as f64 / 1500.0);
            near = near.min((1..1500).step_by(5).map(|k| dist(p, w.eval(k as f64 / 1500.0))).fold(f64::MAX, f64::min));
        }
        assert!(there && (d.abs() - near).abs() < 1e-2, "{d} {near}");
        // two that cross are not touching where they cross
        let (d, there) = alongside(&w, &straight([-5.0, 1.0], [50.0, 1.0]));
        assert!(there && d.abs() > 0.5, "{d}");
    }

    /// Curves that touch without crossing do so once, wherever on them it is, also when they are
    /// a hair apart or a hair into each other, and not when they are farther.
    #[test]
    fn touching_counts_once() {
        let mut n = 0;
        for k in 0..60 {
            // an ellipse, and what touches it at a place where theory gives its slope and bend
            let (t, big, small) = (0.05 + k as f64 * 0.1037, 8.0, 3.0);
            let e = ellipse([0.0, 0.0], [big, 0.0], small);
            let q = [big * f64::cos(t), small * f64::sin(t)];
            let out = [q[0] / (big * big), q[1] / (small * small)];
            let m = out[0].hypot(out[1]);
            let (out, bend) = ([out[0] / m, out[1] / m], big * small / (big * f64::sin(t)).hypot(small * f64::cos(t)).powi(3));
            for gap in [0.0, 3e-9, -3e-9] {
                let off = |d: f64| [q[0] + out[0] * (d + gap), q[1] + out[1] * (d + gap)];
                let c = off(0.0);
                let line = straight([c[0] - out[1] * 30.0, c[1] + out[0] * 30.0], [c[0] + out[1] * 17.0, c[1] - out[0] * 17.0]);
                // round it from outside, and inside it with a tighter bend than its own
                let outer = circle(off(5.0), 5.0);
                let inner = circle(off(-0.5 / bend.max(8.0 / 9.0)), 0.5 / bend.max(8.0 / 9.0));
                let curve = fit_spline(&[off(3.0), [off(0.0)[0] + out[1], off(0.0)[1] - out[0]], [off(4.0)[0] + 9.0 * out[1], off(4.0)[1] - 9.0 * out[0]]], false).unwrap();
                for o in [&line, &outer, &inner] {
                    for (x, y) in [(&e, o), (o, &e)] {
                        let hits = crossings(x, y);
                        assert_eq!(hits.len(), 1, "{k} {gap}: {hits:?}");
                        assert!(dist(x.eval(hits[0].0), q) < 1e-4 && dist(y.eval(hits[0].1), q) < 1e-4);
                        n += 1;
                    }
                }
                // through it and not along it: as many as from the other side
                assert_eq!(crossings(&curve, &e).len(), crossings(&e, &curve).len());
            }
            let clear = [q[0] + out[0] * 5.001, q[1] + out[1] * 5.001];
            assert!(crossings(&e, &circle(clear, 5.0)).is_empty());
            let deep = [q[0] + out[0] * 4.999, q[1] + out[1] * 4.999];
            assert_eq!(crossings(&e, &circle(deep, 5.0)).len(), 2);
        }
        assert_eq!(n, 1080);
    }

    #[test]
    fn crossings_are_found_once_each() {
        // four of a circle and an ellipse, where theory puts them
        let (c, e) = (circle([0.0, 0.0], 5.0), ellipse([0.0, 0.0], [8.0, 0.0], 3.0));
        let hits = crossings(&c, &e);
        assert_eq!(hits.len(), 4, "{hits:?}");
        let x2 = (1.0 - 25.0 / 9.0) / (1.0 / 64.0 - 1.0 / 9.0);
        for (u, v) in &hits {
            let (p, q) = (c.eval(*u), e.eval(*v));
            assert!(dist(p, q) < 1e-9 && (p[0] * p[0] - x2).abs() < 1e-8, "{p:?}");
        }
        // a wave and a line through it: at its ends too
        let w = wave();
        assert_eq!(crossings(&w, &straight([-5.0, 0.0], [50.0, 0.0])).len(), 4);
        // a line that stops on the curve, and one that stops short
        let on = w.eval(0.3);
        assert_eq!(crossings(&w, &straight([on[0], 30.0], on)).len(), 1);
        assert_eq!(crossings(&w, &straight([on[0], 30.0], [on[0], on[1] + 0.01])).len(), 0);
        // itself moved up: checked against a fine walk along both
        let up = w.mapped(|p| [p[0] + 3.0, p[1] + 1.0]);
        for (a, b) in crossings(&w, &up) {
            assert!(dist(w.eval(a), up.eval(b)) < 1e-9);
        }
    }
}
