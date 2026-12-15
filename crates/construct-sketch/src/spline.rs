//! Exact NURBS curves for sketches: fit-point splines (interpolating cubic B-splines with
//! chord-length parameters, open or closed) and ellipses (rational quadratic, exact).
//!
//! Every curve produced here is clamped (end knots repeated degree + 1 times), so it starts
//! at its first control point and ends at its last, which is what kernels expect of an
//! edge's curve.

use serde::{Deserialize, Serialize};

/// A clamped NURBS curve in sketch coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Nurbs2 {
    pub degree: usize,
    /// Full knot vector: `ctrl.len() + degree + 1` values, clamped.
    pub knots: Vec<f64>,
    pub ctrl: Vec<[f64; 2]>,
    /// One weight per control point; all 1.0 for a polynomial spline.
    pub weights: Vec<f64>,
}

impl Nurbs2 {
    pub fn domain(&self) -> (f64, f64) {
        (self.knots[self.degree], self.knots[self.knots.len() - 1 - self.degree])
    }

    pub fn is_rational(&self) -> bool {
        self.weights.iter().any(|w| (w - 1.0).abs() > 1e-12)
    }

    /// Whether the curve ends where it starts.
    pub fn is_closed(&self) -> bool {
        let (a, b) = (self.ctrl[0], self.ctrl[self.ctrl.len() - 1]);
        ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() < 1e-9
    }

    fn span(&self, u: f64) -> usize {
        let n = self.ctrl.len() - 1;
        let p = self.degree;
        if u >= self.knots[n + 1] {
            return n;
        }
        if u <= self.knots[p] {
            return p;
        }
        let (mut lo, mut hi) = (p, n + 1);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if u < self.knots[mid] {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        lo
    }

    /// The point at parameter `u` (de Boor in homogeneous coordinates).
    pub fn eval(&self, u: f64) -> [f64; 2] {
        let p = self.degree;
        let k = self.span(u);
        let mut d: Vec<[f64; 3]> = (0..=p)
            .map(|j| {
                let c = self.ctrl[j + k - p];
                let w = self.weights[j + k - p];
                [c[0] * w, c[1] * w, w]
            })
            .collect();
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = j + k - p;
                let den = self.knots[i + p + 1 - r] - self.knots[i];
                let a = if den.abs() < 1e-300 { 0.0 } else { (u - self.knots[i]) / den };
                for t in 0..3 {
                    d[j][t] = (1.0 - a) * d[j - 1][t] + a * d[j][t];
                }
            }
        }
        [d[p][0] / d[p][2], d[p][1] / d[p][2]]
    }

    /// Points along the curve, `per_span` per non-empty knot span, ends included.
    pub fn sample(&self, per_span: usize) -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        let p = self.degree;
        let spans: Vec<(f64, f64)> = self.knots[p..self.knots.len() - p]
            .windows(2)
            .filter(|w| w[1] > w[0])
            .map(|w| (w[0], w[1]))
            .collect();
        for (a, b) in &spans {
            for i in 0..per_span {
                out.push(self.eval(a + (b - a) * i as f64 / per_span as f64));
            }
        }
        out.push(self.eval(self.domain().1));
        out
    }

    /// The same curve traversed the other way.
    pub fn reversed(&self) -> Nurbs2 {
        let (a, b) = (self.knots[0], self.knots[self.knots.len() - 1]);
        Nurbs2 {
            degree: self.degree,
            knots: self.knots.iter().rev().map(|k| a + b - k).collect(),
            ctrl: self.ctrl.iter().rev().copied().collect(),
            weights: self.weights.iter().rev().copied().collect(),
        }
    }

    /// The curve mapped through an affine map of its control points (exact for NURBS).
    pub fn mapped(&self, f: impl Fn([f64; 2]) -> [f64; 2]) -> Nurbs2 {
        Nurbs2 {
            ctrl: self.ctrl.iter().map(|c| f(*c)).collect(),
            ..self.clone()
        }
    }

    /// Inserts knot `u` once (Boehm), leaving the curve unchanged.
    fn insert(&mut self, u: f64) {
        let p = self.degree;
        // largest k with knots[k] <= u (not clamped to the domain: insertion may happen at
        // the domain's end of an unclamped curve)
        let k = self.knots.iter().rposition(|t| *t <= u).unwrap_or(0).min(self.knots.len() - 2);
        let hom: Vec<[f64; 3]> = self
            .ctrl
            .iter()
            .zip(&self.weights)
            .map(|(c, w)| [c[0] * w, c[1] * w, *w])
            .collect();
        let mut out = Vec::with_capacity(hom.len() + 1);
        for i in 0..=hom.len() {
            if i + p <= k {
                out.push(hom[i]);
            } else if i > k {
                out.push(hom[i - 1]);
            } else {
                let den = self.knots[i + p] - self.knots[i];
                let a = if den > 0.0 { (u - self.knots[i]) / den } else { 0.0 };
                if a <= 0.0 || i >= hom.len() {
                    out.push(hom[i - 1]);
                    continue;
                }
                let mut q = [0.0; 3];
                for t in 0..3 {
                    q[t] = (1.0 - a) * hom[i - 1][t] + a * hom[i][t];
                }
                out.push(q);
            }
        }
        self.knots.insert(k + 1, u);
        self.ctrl = out.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect();
        self.weights = out.iter().map(|h| h[2]).collect();
    }
}

/// B-spline basis values N_{i,p}(u) for every i (Cox-de Boor; right end included).
fn basis_all(knots: &[f64], p: usize, n_ctrl: usize, u: f64) -> Vec<f64> {
    let m = knots.len() - 1;
    let last = knots[m - p];
    let mut n: Vec<f64> = (0..m)
        .map(|i| {
            let inside = (knots[i] <= u && u < knots[i + 1])
                || (u >= last && knots[i] < last && knots[i + 1] >= last && knots[i + 1] == last);
            if inside { 1.0 } else { 0.0 }
        })
        .collect();
    for d in 1..=p {
        for i in 0..m - d {
            let l = knots[i + d] - knots[i];
            let r = knots[i + d + 1] - knots[i + 1];
            let a = if l > 0.0 { (u - knots[i]) / l * n[i] } else { 0.0 };
            let b = if r > 0.0 { (knots[i + d + 1] - u) / r * n[i + 1] } else { 0.0 };
            n[i] = a + b;
        }
    }
    n.truncate(n_ctrl);
    n
}

/// Solves `a x = b` for two right-hand sides by Gaussian elimination with partial pivoting.
fn solve2(mut a: Vec<Vec<f64>>, mut b: Vec<[f64; 2]>) -> Option<Vec<[f64; 2]>> {
    let n = b.len();
    for col in 0..n {
        let piv = (col..n).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs()))?;
        if a[piv][col].abs() < 1e-14 {
            return None;
        }
        a.swap(col, piv);
        b.swap(col, piv);
        for r in col + 1..n {
            let f = a[r][col] / a[col][col];
            if f == 0.0 {
                continue;
            }
            for c in col..n {
                a[r][c] -= f * a[col][c];
            }
            b[r][0] -= f * b[col][0];
            b[r][1] -= f * b[col][1];
        }
    }
    let mut x = vec![[0.0; 2]; n];
    for r in (0..n).rev() {
        let mut s = b[r];
        for c in r + 1..n {
            s[0] -= a[r][c] * x[c][0];
            s[1] -= a[r][c] * x[c][1];
        }
        x[r] = [s[0] / a[r][r], s[1] / a[r][r]];
    }
    Some(x)
}

fn d2(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// The interpolating spline through `pts` (cubic when there are four or more points, else
/// the highest degree the points allow). A closed spline passes through every point and
/// back to the first with a smooth (C2) join; it needs at least three points.
pub fn fit_spline(pts: &[[f64; 2]], closed: bool) -> Result<Nurbs2, String> {
    // drop consecutive duplicates; chord-length parameters need distinct points
    let mut q: Vec<[f64; 2]> = Vec::new();
    for p in pts {
        if q.last().is_none_or(|l| d2(*l, *p) > 1e-9) {
            q.push(*p);
        }
    }
    if closed && q.len() > 1 && d2(q[0], q[q.len() - 1]) < 1e-9 {
        q.pop();
    }
    if closed {
        if q.len() < 3 {
            return Err("a closed spline needs at least three distinct points".into());
        }
        return fit_closed(&q);
    }
    if q.len() < 2 {
        return Err("a spline needs at least two distinct points".into());
    }
    let n = q.len();
    let p = 3.min(n - 1);
    // chord-length parameters on [0, 1]
    let mut t = vec![0.0; n];
    for i in 1..n {
        t[i] = t[i - 1] + d2(q[i - 1], q[i]);
    }
    let total = t[n - 1];
    for v in &mut t {
        *v /= total;
    }
    // averaged knots (The NURBS Book, eq. 9.8)
    let mut knots = vec![0.0; p + 1];
    for j in 1..n - p {
        knots.push(t[j..j + p].iter().sum::<f64>() / p as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, p + 1));
    let a: Vec<Vec<f64>> = t.iter().map(|&u| basis_all(&knots, p, n, u)).collect();
    let ctrl = solve2(a, q.clone()).ok_or("the spline points give a singular fit")?;
    Ok(Nurbs2 { degree: p, knots, weights: vec![1.0; n], ctrl })
}

/// Closed cubic interpolation: a periodic spline (C2 at the seam), then clamped by knot
/// insertion at the seam so the result is an ordinary clamped curve.
fn fit_closed(q: &[[f64; 2]]) -> Result<Nurbs2, String> {
    let n = q.len();
    let p = 3;
    // periodic chord-length parameters: point i at u_i, the seam at u_n = total
    let mut u = vec![0.0; n + 1];
    for i in 1..=n {
        u[i] = u[i - 1] + d2(q[i - 1], q[i % n]);
    }
    let total = u[n];
    for v in &mut u {
        *v /= total;
    }
    let h = |i: isize| -> f64 {
        // knot at index i of the infinite periodic sequence
        let k = i.rem_euclid(n as isize) as usize;
        let wraps = i.div_euclid(n as isize) as f64;
        u[k] + wraps
    };
    // Uniform-in-index periodic B-spline: knots t_j = h(j - p) for j = 0..n+2p+1, control
    // P_0..P_{n-1} repeated for the first p after the end. Basis peaks are shifted so that
    // point i is matched at u_i, which lies in span [h(i), h(i+1)) at its start.
    let knots: Vec<f64> = (0..(n + 2 * p + 1) as isize).map(|j| h(j - p as isize)).collect();
    let m = n + p; // control points in the unrolled curve
    let mut a = vec![vec![0.0; n]; n];
    for (i, row) in a.iter_mut().enumerate() {
        // evaluate the unrolled basis at u_i (shifted into the domain [knots[p], knots[m]])
        let ui = u[i];
        let b = basis_all(&knots, p, m, ui);
        for (j, v) in b.iter().enumerate() {
            row[j % n] += v;
        }
    }
    let ctrl = solve2(a, q.to_vec()).ok_or("the spline points give a singular fit")?;
    let unrolled: Vec<[f64; 2]> = (0..m).map(|j| ctrl[j % n]).collect();
    let mut c = Nurbs2 { degree: p, knots: knots.clone(), weights: vec![1.0; m], ctrl: unrolled };
    // clamp at the domain ends [0, 1] by inserting each end knot until multiplicity p
    let (lo, hi) = (knots[p], knots[m]);
    for _ in 0..p - 1 {
        c.insert(lo);
        c.insert(hi);
    }
    // drop the now-unused leading/trailing knots and control points
    let first = c.knots.iter().position(|k| (*k - lo).abs() < 1e-12).unwrap();
    let last = c.knots.iter().rposition(|k| (*k - hi).abs() < 1e-12).unwrap();
    let knots: Vec<f64> = std::iter::once(lo)
        .chain(c.knots[first..=last].iter().copied())
        .chain(std::iter::once(hi))
        .collect();
    // with `lo` now of multiplicity p from index `first`, the curve at lo is control
    // point first - 1, which becomes the clamped curve's first control point
    let start = first - 1;
    let n_ctrl = knots.len() - p - 1;
    let ctrl = c.ctrl[start..start + n_ctrl].to_vec();
    let mut out = Nurbs2 { degree: p, knots, weights: vec![1.0; n_ctrl], ctrl };
    // the clamped curve starts and ends exactly on the first point
    out.ctrl[0] = q[0];
    out.ctrl[n_ctrl - 1] = q[0];
    Ok(out)
}

/// An exact full ellipse: centre `c`, semi-axis vector `major` (the direction and length of
/// the major radius), minor radius `rb`. Starts at `c + major`, counter-clockwise.
pub fn ellipse(c: [f64; 2], major: [f64; 2], rb: f64) -> Nurbs2 {
    let ra = (major[0] * major[0] + major[1] * major[1]).sqrt();
    let ux = [major[0] / ra, major[1] / ra];
    let uy = [-ux[1], ux[0]];
    let at = |x: f64, y: f64| [c[0] + ux[0] * x * ra + uy[0] * y * rb, c[1] + ux[1] * x * ra + uy[1] * y * rb];
    let ctrl = vec![
        at(1.0, 0.0),
        at(1.0, 1.0),
        at(0.0, 1.0),
        at(-1.0, 1.0),
        at(-1.0, 0.0),
        at(-1.0, -1.0),
        at(0.0, -1.0),
        at(1.0, -1.0),
        at(1.0, 0.0),
    ];
    let w = std::f64::consts::FRAC_1_SQRT_2;
    Nurbs2 {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0],
        weights: vec![1.0, w, 1.0, w, 1.0, w, 1.0, w, 1.0],
        ctrl,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nearest(c: &Nurbs2, p: [f64; 2]) -> f64 {
        c.sample(20000).iter().map(|q| d2(*q, p)).fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn open_spline_passes_through_every_point() {
        let pts = [[0.0, 0.0], [10.0, 8.0], [25.0, -3.0], [40.0, 5.0], [50.0, 0.0]];
        let s = fit_spline(&pts, false).unwrap();
        assert_eq!(s.degree, 3);
        assert_eq!(s.knots.len(), s.ctrl.len() + 4);
        assert!(d2(s.eval(0.0), pts[0]) < 1e-9 && d2(s.eval(1.0), pts[4]) < 1e-9);
        for p in pts {
            assert!(nearest(&s, p) < 1e-3, "{p:?} off by {}", nearest(&s, p));
        }
        // fewer points: line and parabola
        assert_eq!(fit_spline(&pts[..2], false).unwrap().degree, 1);
        let q = fit_spline(&pts[..3], false).unwrap();
        assert_eq!(q.degree, 2);
        assert!(nearest(&q, pts[1]) < 1e-3);
        assert!(fit_spline(&[[1.0, 1.0], [1.0, 1.0]], false).is_err());
    }

    #[test]
    fn spline_through_collinear_points_is_the_line() {
        let s = fit_spline(&[[0.0, 0.0], [3.0, 3.0], [7.0, 7.0], [10.0, 10.0]], false).unwrap();
        for p in s.sample(20) {
            assert!((p[0] - p[1]).abs() < 1e-9);
        }
    }

    #[test]
    fn closed_spline_is_closed_smooth_and_interpolating() {
        // points on a circle of radius 10: the closed spline should be very nearly the circle
        let pts: Vec<[f64; 2]> = (0..8)
            .map(|i| {
                let a = i as f64 * std::f64::consts::TAU / 8.0;
                [10.0 * a.cos(), 10.0 * a.sin()]
            })
            .collect();
        let s = fit_spline(&pts, true).unwrap();
        assert!(s.is_closed());
        for p in &pts {
            assert!(nearest(&s, *p) < 1e-3, "{p:?} off by {}", nearest(&s, *p));
        }
        for p in s.sample(40) {
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((r - 10.0).abs() < 0.1, "radius {r}");
        }
        // smooth across the seam: the tangent just before and just after the start agree
        let (a, b) = s.domain();
        let e = 1e-6;
        let t0 = [s.eval(a + e)[0] - s.eval(a)[0], s.eval(a + e)[1] - s.eval(a)[1]];
        let t1 = [s.eval(b)[0] - s.eval(b - e)[0], s.eval(b)[1] - s.eval(b - e)[1]];
        let cos = (t0[0] * t1[0] + t0[1] * t1[1]) / (d2(t0, [0.0, 0.0]) * d2(t1, [0.0, 0.0]));
        assert!(cos > 0.9999, "seam cos {cos}");
    }

    #[test]
    fn ellipse_is_exact() {
        let e = ellipse([5.0, -2.0], [0.0, 8.0], 3.0); // major axis vertical
        for i in 0..100 {
            let p = e.eval(i as f64 / 100.0);
            let (x, y) = (p[0] - 5.0, p[1] + 2.0);
            // major along y (8), minor along x (3)
            let v = (x / 3.0).powi(2) + (y / 8.0).powi(2);
            assert!((v - 1.0).abs() < 1e-12, "{v}");
        }
        assert!(e.is_closed() && e.is_rational());
        let r = e.reversed();
        assert!(d2(r.eval(0.3), e.eval(0.7)) < 1e-12);
    }

    #[test]
    fn knot_insertion_keeps_the_curve() {
        let s = fit_spline(&[[0.0, 0.0], [10.0, 8.0], [25.0, -3.0], [40.0, 5.0], [50.0, 0.0]], false).unwrap();
        let mut t = s.clone();
        t.insert(0.37);
        t.insert(0.37);
        for i in 0..=50 {
            let u = i as f64 / 50.0;
            assert!(d2(s.eval(u), t.eval(u)) < 1e-9);
        }
    }
}
