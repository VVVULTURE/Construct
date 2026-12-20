//! Curves at a distance from another. The offset of a spline or an ellipse is no spline itself:
//! it is followed by cubic pieces that start and end on it and run its way there, as many as it
//! takes to stay within [`TOL`] of it.

use crate::spline::Nurbs2;
use crate::dist;

type P = [f64; 2];

/// How far the pieces may be off, in millimetres.
pub const TOL: f64 = 1e-6;

fn unit(v: P) -> P {
    let l = v[0].hypot(v[1]);
    [v[0] / l, v[1] / l]
}
fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// The place `d` to the left of the curve at `u`, and the way it runs there.
pub fn beside(n: &Nurbs2, u: f64, d: f64) -> (P, P) {
    let (p, v) = n.eval_d(u);
    let t = unit(v);
    ([p[0] - t[1] * d, p[1] + t[0] * d], t)
}

/// Refuses curves with corners, and those bending more tightly than the offset can follow.
fn followable(n: &Nurbs2, d: f64) -> Result<(), String> {
    let p = n.degree;
    let inner: Vec<f64> = n.knots[p..n.knots.len() - p].windows(2).filter(|w| w[1] > w[0]).map(|w| w[0]).collect();
    let (lo, hi) = n.domain();
    let eps = (hi - lo) * 1e-9;
    for &k in inner.iter().skip(1) {
        if cross(unit(n.eval_d(k - eps).1), unit(n.eval_d(k).1)).abs() > 1e-4 {
            return Err("the curve has a corner in it, so it cannot be offset as one curve".into());
        }
    }
    let mut ends = inner;
    ends.push(hi);
    let mut tight = f64::INFINITY;
    for w in ends.windows(2) {
        const N: usize = 200;
        let at: Vec<(P, P)> = (0..=N)
            .map(|i| {
                let u = w[0] + (w[1] - w[0]) * i as f64 / N as f64;
                let (q, v) = n.eval_d(if i == N { u - eps } else { u });
                (q, unit(v))
            })
            .collect();
        for x in at.windows(2) {
            let turn = cross(x[0].1, x[1].1).atan2(dot(x[0].1, x[1].1));
            // towards the side it bends to
            if turn * d > 0.0 {
                tight = tight.min(dist(x[0].0, x[1].0) / turn.abs());
            }
        }
    }
    if tight <= d.abs() * (1.0 + 1e-6) {
        return Err(format!("the curve bends more tightly (radius {tight:.3}) than it is offset there; take a smaller distance"));
    }
    Ok(())
}

/// A cubic from the offset at `a` to that at `b`: its four points, and how far it is off.
fn cubic(n: &Nurbs2, d: f64, a: f64, b: f64) -> ([P; 4], f64) {
    let ((p, s), (q, t)) = (beside(n, a, d), beside(n, b, d));
    let piece = |h: [f64; 2]| [p, [p[0] + s[0] * h[0], p[1] + s[1] * h[0]], [q[0] - t[0] * h[1], q[1] - t[1] * h[1]], q];
    // how far the cubic is past the offset, at a place along it
    let off = |c: &[P; 4], x: f64| {
        let y = 1.0 - x;
        let w = [y * y * y, 3.0 * x * y * y, 3.0 * x * x * y, x * x * x];
        let at = [0, 1].map(|i| (0..4).map(|k| w[k] * c[k][i]).sum::<f64>());
        // square to the curve from there, by the secant of how it leans
        let lean = |u: f64| {
            let (c, v) = n.eval_d(u);
            dot([at[0] - c[0], at[1] - c[1]], unit(v))
        };
        let (mut lo, mut hi) = (a, b);
        let mut u = a + (b - a) * x;
        for _ in 0..60 {
            let g = lean(u);
            if g > 0.0 { lo = u } else { hi = u }
            if g == 0.0 || hi - lo < 1e-15 * (1.0 + u.abs()) {
                break;
            }
            let h = (b - a) * 1e-5;
            let slope = (lean((u + h).min(b)) - lean((u - h).max(a))) / ((u + h).min(b) - (u - h).max(a));
            let next = u - g / slope;
            let next = if slope < 0.0 && next > lo && next < hi { next } else { (lo + hi) / 2.0 };
            if (next - u).abs() < 1e-14 * (b - a) {
                u = next;
                break;
            }
            u = next;
        }
        let (c, v) = n.eval_d(u);
        let v = unit(v);
        dot([at[0] - c[0], at[1] - c[1]], [-v[1], v[0]]) - d
    };
    let chord = dist(p, q);
    let mut h = [chord / 3.0; 2];
    const AT: [f64; 7] = [0.12, 0.25, 0.38, 0.5, 0.62, 0.75, 0.88];
    for _ in 0..12 {
        let c = piece(h);
        let e = AT.map(|x| off(&c, x));
        let step = chord * 1e-5;
        let (cx, cy) = (piece([h[0] + step, h[1]]), piece([h[0], h[1] + step]));
        let jx: [f64; 7] = std::array::from_fn(|i| (off(&cx, AT[i]) - e[i]) / step);
        let jy: [f64; 7] = std::array::from_fn(|i| (off(&cy, AT[i]) - e[i]) / step);
        let sum = |a: &[f64; 7], b: &[f64; 7]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        // a straight piece is right whatever the two lengths are
        let (xx, yy, xy) = (sum(&jx, &jx) + 1e-12, sum(&jy, &jy) + 1e-12, sum(&jx, &jy));
        let (gx, gy) = (sum(&jx, &e), sum(&jy, &e));
        let den = xx * yy - xy * xy;
        let (dx, dy) = ((gx * yy - gy * xy) / den, (gy * xx - gx * xy) / den);
        if !(dx.is_finite() && dy.is_finite()) {
            break;
        }
        // not past a sensible length in one go
        let most = chord * 0.2;
        h = [h[0] - dx.clamp(-most, most), h[1] - dy.clamp(-most, most)];
        if dx.abs().max(dy.abs()) < chord * 1e-9 {
            break;
        }
    }
    if h[0] < chord * 0.05 || h[1] < chord * 0.05 || h[0] > chord * 2.0 || h[1] > chord * 2.0 {
        return (piece(h), f64::INFINITY);
    }
    let c = piece(h);
    let worst = (1..32).map(|i| off(&c, i as f64 / 32.0).abs()).fold(0.0, f64::max);
    (c, worst)
}

/// The curve `d` to the left of `n` (to the right where `d` is negative), running the same way.
pub fn offset(n: &Nurbs2, d: f64) -> Result<Nurbs2, String> {
    followable(n, d)?;
    let (lo, hi) = n.domain();
    let mut todo = vec![(lo, hi)];
    let mut done: Vec<[P; 4]> = Vec::new();
    while let Some((a, b)) = todo.pop() {
        // a whole turn has no chord to measure by
        let (c, e) = if dist(beside(n, a, d).0, beside(n, b, d).0) < 1e-6 { ([[0.0; 2]; 4], f64::INFINITY) } else { cubic(n, d, a, b) };
        if e <= TOL {
            done.push(c);
            if done.len() > 400 {
                break;
            }
            continue;
        }
        let mid = (a + b) / 2.0;
        let slack = (b - a) * 1e-3;
        // at one of its own knots where there is one inside, for it changes there
        let at = n.knots.iter().copied().filter(|k| *k > a + slack && *k < b - slack).min_by(|x, y| (x - mid).abs().total_cmp(&(y - mid).abs())).unwrap_or(mid);
        if b - a < (hi - lo) * 1e-5 {
            return Err("the offset could not be followed closely enough".into());
        }
        todo.push((at, b));
        todo.push((a, at));
    }
    if !todo.is_empty() {
        return Err("the offset takes too many pieces to follow".into());
    }
    // one smooth curve: how long each piece lasts makes the speed the same on both sides
    let (mut knots, mut ctrl, mut t, mut h) = (vec![0.0; 4], vec![done[0][0], done[0][1]], 0.0, 1.0);
    for (i, c) in done.iter().enumerate() {
        if i > 0 {
            h *= dist(c[0], c[1]) / dist(done[i - 1][2], done[i - 1][3]);
            knots.extend([t, t]);
            ctrl.push(c[1]);
        }
        ctrl.push(c[2]);
        t += h;
    }
    ctrl.push(done[done.len() - 1][3]);
    knots.extend([t; 4]);
    let knots = knots.into_iter().map(|k| k / t).collect();
    Ok(Nurbs2 { degree: 3, knots, weights: vec![1.0; ctrl.len()], ctrl })
}

/// Whether a line through these points crosses itself; a closed one may meet at its ends.
pub fn crosses_itself(p: &[P]) -> bool {
    let closed = dist(p[0], p[p.len() - 1]) < 1e-6;
    let n = p.len() - 1;
    let side = |a: P, b: P, c: P| cross([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
    (0..n).any(|i| {
        (i + 2..n).any(|j| {
            if closed && i == 0 && j == n - 1 {
                return false;
            }
            let (a, b, c, d) = (p[i], p[i + 1], p[j], p[j + 1]);
            side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
        })
    })
}

/// Twice the signed area within a closed curve, for the way round it runs.
pub fn turns_left(n: &Nurbs2) -> bool {
    let p = n.sample(24);
    p.windows(2).map(|w| cross(w[0], w[1])).sum::<f64>() > 0.0
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::meet::nearest;
    use crate::spline::{conic, cp_spline, ellipse, fit_spline};

    /// Every place on the offset is as far from the curve as asked, on the side asked.
    fn check(n: &Nurbs2, d: f64) -> Nurbs2 {
        let o = offset(n, d).unwrap_or_else(|e| panic!("{d}: {e}"));
        assert_eq!(o.knots.len(), o.ctrl.len() + o.degree + 1);
        assert!(o.knots.windows(2).all(|w| w[1] >= w[0]));
        let (lo, hi) = n.domain();
        assert!(dist(o.eval(0.0), beside(n, lo, d).0) < 1e-12 && dist(o.eval(1.0), beside(n, hi, d).0) < 1e-12);
        for i in 0..=1500 {
            let p = o.eval(i as f64 / 1500.0);
            let (u, q) = nearest(n, p);
            assert!((dist(p, q) - d.abs()).abs() < 2.0 * TOL, "{d} at {i}: {}", dist(p, q));
            let v = n.eval_d(u).1;
            assert!(cross(v, [p[0] - q[0], p[1] - q[1]]) * d > 0.0);
        }
        // smooth all along
        for k in o.knots.iter().filter(|k| **k > 0.0 && **k < 1.0) {
            let (a, b) = (o.eval_d(k - 1e-10).1, o.eval_d(*k).1);
            assert!(dist(a, b) < 1e-5 * dist(a, [0.0; 2]), "{a:?} {b:?}");
        }
        o
    }

    #[test]
    fn offsets_keep_their_distance() {
        let wave = fit_spline(&[[0.0, 0.0], [10.0, 8.0], [20.0, -6.0], [30.0, 5.0], [42.0, 0.0]], false).unwrap();
        for d in [0.5, -0.5, 1.5, -1.5] {
            let o = check(&wave, d);
            assert!(o.ctrl.len() < 90, "{}", o.ctrl.len());
        }
        let arc = conic([0.0, 0.0], [6.0, 9.0], [14.0, 1.0], 0.5).unwrap();
        check(&arc, 2.0);
        check(&arc, -2.0);
        let blob = cp_spline(&[[0.0, 0.0], [25.0, -5.0], [40.0, 15.0], [20.0, 30.0], [-5.0, 20.0]], true, 3).unwrap();
        check(&blob, 2.0);
        check(&blob, -4.0);
        // a straight one stays straight
        let line = fit_spline(&[[0.0, 0.0], [3.0, 3.0], [10.0, 10.0], [12.0, 12.0]], false).unwrap();
        assert_eq!(check(&line, 1.0).ctrl.len(), 4);
    }

    #[test]
    fn an_ellipse_grows_by_the_book() {
        let e = ellipse([3.0, -2.0], [8.0, 0.0], 3.0);
        let polygon = |n: &Nurbs2| {
            let p = n.sample(400);
            let area = p.windows(2).map(|w| cross(w[0], w[1])).sum::<f64>() / 2.0;
            (area, p.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>())
        };
        let (a, l) = (std::f64::consts::PI * 24.0, polygon(&e).1);
        assert!(turns_left(&e));
        for d in [-5.0, -1.0, 1.0, 1.12] {
            // Steiner: a convex shape grown by r has r times its outline and a disc more
            let want = a - l * d + std::f64::consts::PI * d * d;
            let got = polygon(&check(&e, d)).0;
            assert!((got - want).abs() < 2e-3, "{d}: {got} {want}");
        }
        // its ends are bent to a radius of 3 * 3 / 8 = 1.125
        let no = offset(&e, 1.13).unwrap_err();
        assert!(no.contains("1.125"), "{no}");
        assert!(offset(&cp_spline(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]], false, 1).unwrap(), -1.0).unwrap_err().contains("corner"));
    }

    #[test]
    fn crossings_with_itself() {
        assert!(crosses_itself(&[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [5.0, 5.0], [5.0, -5.0]]));
        assert!(!crosses_itself(&[[0.0, 0.0], [10.0, 0.0], [10.0, 5.0], [0.0, 5.0], [0.0, 0.0]]));
    }
}
