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

    /// The point at parameter `u` and how it moves there as `u` grows.
    pub fn eval_d(&self, u: f64) -> ([f64; 2], [f64; 2]) {
        let p = self.degree;
        let k = self.span(u);
        let mut d: Vec<[f64; 3]> = (0..=p)
            .map(|j| {
                let (c, w) = (self.ctrl[j + k - p], self.weights[j + k - p]);
                [c[0] * w, c[1] * w, w]
            })
            .collect();
        let mut slope = [0.0; 3];
        for r in 1..=p {
            if r == p {
                let den = self.knots[k + 1] - self.knots[k];
                for t in 0..3 {
                    slope[t] = p as f64 * (d[p][t] - d[p - 1][t]) / den;
                }
            }
            for j in (r..=p).rev() {
                let i = j + k - p;
                let den = self.knots[i + p + 1 - r] - self.knots[i];
                let a = if den.abs() < 1e-300 { 0.0 } else { (u - self.knots[i]) / den };
                for t in 0..3 {
                    d[j][t] = (1.0 - a) * d[j - 1][t] + a * d[j][t];
                }
            }
        }
        let w = d[p][2];
        let q = [d[p][0] / w, d[p][1] / w];
        (q, [(slope[0] - slope[2] * q[0]) / w, (slope[1] - slope[2] * q[1]) / w])
    }

    /// The part between two parameters, exactly, with the same parameters.
    pub fn piece(&self, from: f64, to: f64) -> Nurbs2 {
        let p = self.degree;
        let near = 1e-12 * (self.domain().1 - self.domain().0);
        // a cut a hair beside a knot is meant to be at it
        let at = |u: f64| self.knots.iter().copied().find(|k| (k - u).abs() <= near).unwrap_or(u);
        let (a, b) = (at(from), at(to));
        let mut c = self.clone();
        for u in [a, b] {
            for _ in c.knots.iter().filter(|k| **k == u).count()..p {
                c.insert(u);
            }
        }
        // the curve passes through a control point at each cut
        let first = c.knots.iter().rposition(|k| *k <= a).unwrap_or(p);
        let last = c.knots.iter().position(|k| *k >= b).unwrap_or(c.ctrl.len());
        let mut knots = vec![a; p + 1];
        knots.extend(&c.knots[first + 1..last]);
        knots.extend(std::iter::repeat_n(b, p + 1));
        Nurbs2 { degree: p, knots, ctrl: c.ctrl[first - p..last].to_vec(), weights: c.weights[first - p..last].to_vec() }
    }

    /// This curve and then `o`, which is of the same degree and starts where this one ends.
    pub fn then(&self, o: &Nurbs2) -> Nurbs2 {
        let p = self.degree;
        let (shift, scale) = (self.domain().1 - o.domain().0, self.weights[self.weights.len() - 1] / o.weights[0]);
        let mut out = self.clone();
        out.knots.pop();
        out.knots.extend(o.knots[p + 1..].iter().map(|k| k + shift));
        out.ctrl.extend(&o.ctrl[1..]);
        out.weights.extend(o.weights[1..].iter().map(|w| w * scale));
        out
    }

    /// How sharply the curve turns at its start or end, to the left positive, running the way
    /// it does.
    pub fn end_curvature(&self, last: bool) -> f64 {
        if last {
            return -self.reversed().end_curvature(false);
        }
        let p = self.degree;
        if p < 2 || self.ctrl.len() < 3 {
            return 0.0;
        }
        let h = |i: usize| { let (c, w) = (self.ctrl[i], self.weights[i]); [c[0] * w, c[1] * w, w] };
        let (a, b, c) = (h(0), h(1), h(2));
        let (t1, t2) = (self.knots[p + 1] - self.knots[0], self.knots[p + 2] - self.knots[0]);
        let first: [f64; 3] = std::array::from_fn(|i| p as f64 * (b[i] - a[i]) / t1);
        let then: [f64; 3] = std::array::from_fn(|i| p as f64 * (c[i] - b[i]) / t2);
        let second: [f64; 3] = std::array::from_fn(|i| (p - 1) as f64 * (then[i] - first[i]) / t1);
        let at = self.ctrl[0];
        let v: [f64; 2] = std::array::from_fn(|i| (first[i] - first[2] * at[i]) / a[2]);
        let w: [f64; 2] = std::array::from_fn(|i| (second[i] - 2.0 * first[2] * v[i] - second[2] * at[i]) / a[2]);
        let speed = v[0].hypot(v[1]);
        if speed < 1e-12 { 0.0 } else { (v[0] * w[1] - v[1] * w[0]) / speed.powi(3) }
    }

    /// The curve with its last stretch going on as it runs, `by` times that stretch's own
    /// parameter length further. None where it would run off to infinity on the way.
    pub fn continued(&self, by: f64) -> Option<Nurbs2> {
        let p = self.degree;
        let (lo, hi) = self.domain();
        let from = self.knots.iter().rev().copied().find(|k| *k < hi)?;
        let end = self.piece(from, hi);
        let h: Vec<[f64; 3]> = end.ctrl.iter().zip(&end.weights).map(|(c, w)| [c[0] * w, c[1] * w, *w]).collect();
        let to = 1.0 + by;
        // control point i is the polar form at `to` i times and 0 the other times
        let long: Vec<[f64; 3]> = (0..=p)
            .map(|i| {
                let mut d = h.clone();
                for r in 0..p {
                    let t = if r < i { to } else { 0.0 };
                    for j in 0..p - r {
                        d[j] = std::array::from_fn(|k| (1.0 - t) * d[j][k] + t * d[j + 1][k]);
                    }
                }
                d[0]
            })
            .collect();
        if long.iter().any(|q| q[2] < 1e-6 * h[p][2]) {
            return None;
        }
        let end = hi + by * (hi - from);
        let mut knots = vec![from; p + 1];
        knots.extend(std::iter::repeat_n(end, p + 1));
        let last = Nurbs2 { degree: p, knots, ctrl: long.iter().map(|q| [q[0] / q[2], q[1] / q[2]]).collect(), weights: long.iter().map(|q| q[2]).collect() };
        Some(if from > lo { self.piece(lo, from).then(&last) } else { last })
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

    /// Points along the curve close enough together to draw it without corners, however few
    /// stretches it has.
    pub fn smooth(&self) -> Vec<[f64; 2]> {
        let p = self.degree;
        if p < 2 {
            return self.sample(1);
        }
        let spans = self.knots[p..self.knots.len() - p].windows(2).filter(|w| w[1] > w[0]).count();
        self.sample((96 / spans.max(1)).max(16))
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

/// The derivatives of those by `u`.
fn basis_slopes(knots: &[f64], p: usize, n_ctrl: usize, u: f64) -> Vec<f64> {
    let low = basis_all(knots, p - 1, n_ctrl + 1, u);
    let part = |i: usize| {
        let w = knots[i + p] - knots[i];
        if w > 0.0 { p as f64 / w * low[i] } else { 0.0 }
    };
    (0..n_ctrl).map(|i| part(i) - part(i + 1)).collect()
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
    fit_spline_with(pts, closed, &[])
}

/// Consecutive duplicates left out, as chord-length parameters need distinct points, with where
/// each point went.
fn distinct(pts: &[[f64; 2]], closed: bool) -> (Vec<[f64; 2]>, Vec<usize>) {
    let mut q: Vec<[f64; 2]> = Vec::new();
    let mut at = Vec::with_capacity(pts.len());
    for p in pts {
        if q.last().is_none_or(|l| d2(*l, *p) > 1e-9) {
            q.push(*p);
        }
        at.push(q.len() - 1);
    }
    if closed && q.len() > 1 && d2(q[0], q[q.len() - 1]) < 1e-9 {
        q.pop();
        at.iter_mut().filter(|i| **i == q.len()).for_each(|i| *i = 0);
    }
    (q, at)
}

/// What a handle of length 1 at point `i` is as a derivative by the parameter, which goes from 0
/// to 1: a handle is a third of the way to the next point where the curve is even, as in a
/// Bézier curve, and of the mean way where its two sides differ.
fn handle_scale(q: &[[f64; 2]], closed: bool, i: usize) -> f64 {
    let n = q.len();
    let way = |j: usize| d2(q[j % n], q[(j + 1) % n]);
    let total: f64 = (0..if closed { n } else { n - 1 }).map(way).sum();
    let near = match (closed, i) {
        (false, 0) => way(0),
        (false, i) if i == n - 1 => way(n - 2),
        _ => (way((i + n - 1) % n) + way(i)) / 2.0,
    };
    3.0 * total / near
}

/// The handle at fit point `i` that changes nothing: from the point, the way the curve runs there.
pub fn natural_handle(pts: &[[f64; 2]], closed: bool, handles: &[(usize, [f64; 2])], i: usize) -> Option<[f64; 2]> {
    let c = fit_spline_with(pts, closed, handles).ok()?;
    let (q, at) = distinct(pts, closed);
    let i = *at.get(i)?;
    let n = q.len();
    let way = |to: usize| (0..to).map(|j| d2(q[j % n], q[(j + 1) % n])).sum::<f64>();
    let u = way(i) / way(if closed { n } else { n - 1 });
    let (_, d) = c.eval_d(u);
    let k = handle_scale(&q, closed, i);
    Some([d[0] / k, d[1] / k])
}

/// The same as [`fit_spline`], held to a direction at some of its points: `handles` has the
/// point's place in `pts` and the way from it to the handle's end. The longer the handle, the
/// longer the curve keeps to it. An open curve keeps an even curvature (C2) through them, a
/// closed one only its direction and speed (C1). A handle of no length is none.
pub fn fit_spline_with(pts: &[[f64; 2]], closed: bool, handles: &[(usize, [f64; 2])]) -> Result<Nurbs2, String> {
    let (q, at) = distinct(pts, closed);
    let mut held: Vec<(usize, [f64; 2])> = Vec::new();
    for (i, h) in handles {
        let Some(&i) = at.get(*i) else { return Err("a handle of the spline is at no point of it".into()) };
        if h[0].hypot(h[1]) > 1e-9 && held.iter().all(|o| o.0 != i) {
            held.push((i, *h));
        }
    }
    held.sort_by_key(|h| h.0);
    if q.len() >= 2 {
        for (i, h) in &mut held {
            let k = handle_scale(&q, closed, *i);
            *h = [h[0] * k, h[1] * k];
        }
    }
    if closed {
        if q.len() < 3 {
            return Err("a closed spline needs at least three distinct points".into());
        }
        return fit_closed(&q, &held);
    }
    if q.len() < 2 {
        return Err("a spline needs at least two distinct points".into());
    }
    let n = q.len();
    let all = n + held.len();
    let p = 3.min(all - 1);
    // chord-length parameters on [0, 1]
    let mut t = vec![0.0; n];
    for i in 1..n {
        t[i] = t[i - 1] + d2(q[i - 1], q[i]);
    }
    let total = t[n - 1];
    for v in &mut t {
        *v /= total;
    }
    // averaged knots (The NURBS Book, eq. 9.8); with less than four points each handle counts as
    // its point once more
    let mut data = t.clone();
    if n < 4 {
        data.extend(held.iter().map(|h| t[h.0]));
        data.sort_by(f64::total_cmp);
    }
    let mut knots = vec![0.0; p + 1];
    for j in 1..data.len() - p {
        knots.push(data[j..j + p].iter().sum::<f64>() / p as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, p + 1));
    if n >= 4 {
        // one more knot for each handle, beside the others: what the curve could be before it
        // still can be, so a handle along the curve changes nothing
        for (i, _) in &held {
            let u = match *i {
                0 => knots[p + 1] / 2.0,
                i if i == n - 1 => (knots[knots.len() - p - 2] + 1.0) / 2.0,
                i => t[i],
            };
            let k = knots.partition_point(|x| *x <= u);
            knots.insert(k, u);
        }
    }
    let mut a: Vec<Vec<f64>> = t.iter().map(|&u| basis_all(&knots, p, all, u)).collect();
    let mut b = q.clone();
    for (i, h) in held {
        a.push(basis_slopes(&knots, p, all, t[i]));
        b.push(h);
    }
    let ctrl = solve2(a, b).ok_or("the spline points give a singular fit")?;
    Ok(Nurbs2 { degree: p, knots, weights: vec![1.0; all], ctrl })
}

/// Closed cubic interpolation: a periodic spline (C2 at the seam), then clamped by knot
/// insertion at the seam so the result is an ordinary clamped curve. A derivative held at a point
/// doubles the knot there.
fn fit_closed(q: &[[f64; 2]], held: &[(usize, [f64; 2])]) -> Result<Nurbs2, String> {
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
    let mut once: Vec<f64> = u[..n].iter().copied().chain(held.iter().map(|h| u[h.0])).collect();
    once.sort_by(f64::total_cmp);
    let points = n;
    let n = once.len();
    let h = |i: isize| -> f64 {
        // knot at index i of the infinite periodic sequence
        let k = i.rem_euclid(n as isize) as usize;
        let wraps = i.div_euclid(n as isize) as f64;
        once[k] + wraps
    };
    // Uniform-in-index periodic B-spline: knots t_j = h(j - p) for j = 0..n+2p+1, control
    // P_0..P_{n-1} repeated for the first p after the end. Basis peaks are shifted so that
    // point i is matched at u_i, which lies in span [h(i), h(i+1)) at its start.
    let knots: Vec<f64> = (0..(n + 2 * p + 1) as isize).map(|j| h(j - p as isize)).collect();
    let m = n + p; // control points in the unrolled curve
    let mut a = vec![vec![0.0; n]; n];
    for (i, row) in a.iter_mut().enumerate() {
        // evaluate the unrolled basis at u_i (shifted into the domain [knots[p], knots[m]])
        let b = if i < points { basis_all(&knots, p, m, u[i]) } else { basis_slopes(&knots, p, m, u[held[i - points].0]) };
        for (j, v) in b.iter().enumerate() {
            row[j % n] += v;
        }
    }
    let b = q.iter().copied().chain(held.iter().map(|h| h.1)).collect();
    let ctrl = solve2(a, b).ok_or("the spline points give a singular fit")?;
    let unrolled: Vec<[f64; 2]> = (0..m).map(|j| ctrl[j % n]).collect();
    let mut c = Nurbs2 { degree: p, knots: knots.clone(), weights: vec![1.0; m], ctrl: unrolled };
    // clamp at the domain ends [0, 1] by inserting each end knot until multiplicity p
    let (lo, hi) = (knots[p], knots[m]);
    for end in [lo, hi] {
        for _ in c.knots.iter().filter(|k| (**k - end).abs() < 1e-12).count()..p {
            c.insert(end);
        }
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

/// The largest degree of a control-point spline.
pub const CP_MAX_DEGREE: usize = 5;

/// A control-point (B-spline) curve of `ctrl`, pulled towards but not through its
/// control points, except at the ends of an open curve and at the seam of a closed one.
///
/// An open curve is clamped: it starts at `ctrl[0]` and ends at the last point, with the end
/// knots repeated `degree + 1` times, so it satisfies [`Nurbs2`]'s invariant.
///
/// A closed curve is the periodic uniform B-spline over one period, converted to clamped form
/// by knot insertion at the seam, so its start, end and tangent all match there. It needs at
/// least `degree + 1` control points and no two of them may coincide.
pub fn cp_spline(ctrl: &[[f64; 2]], closed: bool, degree: usize) -> Result<Nurbs2, String> {
    if !(1..=CP_MAX_DEGREE).contains(&degree) {
        return Err(format!(
            "a control-point spline has degree 1 to {CP_MAX_DEGREE}, not {degree}"
        ));
    }
    let need = if closed { 3.max(degree + 1) } else { degree + 1 };
    if ctrl.len() < need {
        return Err(format!(
            "a {} control-point spline of degree {degree} needs at least {need} points, it has {}",
            if closed { "closed" } else { "open" },
            ctrl.len()
        ));
    }
    for p in ctrl {
        if !p[0].is_finite() || !p[1].is_finite() {
            return Err("a control-point spline point is not a finite number".into());
        }
    }
    if closed {
        // two equal points would make the periodic curve kink or stop
        for i in 0..ctrl.len() {
            for j in i + 1..ctrl.len() {
                if d2(ctrl[i], ctrl[j]) < 1e-9 {
                    return Err(format!(
                        "a closed control-point spline cannot repeat a point ({} and {} are the same)",
                        i, j
                    ));
                }
            }
        }
        return cp_closed(ctrl, degree);
    }
    cp_open(ctrl, degree)
}

/// An open clamped control-point spline: uniform knots on [0, 1], end knots repeated
/// `degree + 1` times. Degree is capped at the number of points minus one.
fn cp_open(ctrl: &[[f64; 2]], degree: usize) -> Result<Nurbs2, String> {
    let n = ctrl.len();
    let p = degree.min(n - 1);
    // clamped uniform: p + 1 zeros, interior knots spread over the rest, p + 1 ones
    let inner = n - p - 1;
    let mut knots = vec![0.0; p + 1];
    for j in 1..=inner {
        knots.push(j as f64 / (inner + 1) as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, p + 1));
    debug_assert_eq!(knots.len(), n + p + 1);
    Ok(Nurbs2 {
        degree: p,
        knots,
        ctrl: ctrl.to_vec(),
        weights: vec![1.0; n],
    })
}

/// A closed control-point spline: the periodic uniform B-spline over one period, made clamped
/// by inserting the seam knot until it has multiplicity `degree + 1` at both ends of the
/// period. The result starts and ends at the same point with the same tangent.
fn cp_closed(ctrl: &[[f64; 2]], degree: usize) -> Result<Nurbs2, String> {
    let n = ctrl.len();
    let p = degree;
    // Periodic uniform B-spline: knots t_j = j for j = 0..n + 2p, and the unrolled control
    // points Q_i = P_{i mod n} for i = 0..n + p - 1. One period is [t_p, t_{n+p}] = [p, n+p].
    let knots: Vec<f64> = (0..(n + 2 * p + 1) as isize).map(|j| j as f64).collect();
    let unrolled: Vec<[f64; 2]> = (0..(n + p)).map(|i| ctrl[i % n]).collect();
    let mut c = Nurbs2 {
        degree: p,
        knots,
        ctrl: unrolled,
        weights: vec![1.0; n + p],
    };
    // The seam is at u = p, where the curve is C(p) = (P_0 + 4 P_1 + P_2) / 6 for a cubic.
    // Insert it `degree - 1` times so it reaches multiplicity `degree`, then the rebuild below
    // adds one more at each end to reach the clamped multiplicity `degree + 1`.
    let seam = p as f64;
    let far = (n + p) as f64;
    for _ in 0..p.saturating_sub(1) {
        c.insert(seam);
        c.insert(far);
    }
    // Keep only one period, clamped at both ends: drop the knots outside [seam, far].
    let first = c.knots.iter().position(|k| (*k - seam).abs() < 1e-9).ok_or("the seam knot is missing")?;
    let last = c
        .knots
        .iter()
        .rposition(|k| (*k - far).abs() < 1e-9)
        .ok_or("the far knot is missing")?;
    let knots: Vec<f64> = std::iter::once(seam)
        .chain(c.knots[first..=last].iter().copied())
        .chain(std::iter::once(far))
        .collect();
    // With the seam of multiplicity p + 1 starting at index `first`, the clamped curve's first
    // control point is the one just before it.
    let start = first - 1;
    let n_ctrl = knots.len() - p - 1;
    if start + n_ctrl > c.ctrl.len() {
        return Err("the closed spline could not be clamped".into());
    }
    let mut out = Nurbs2 {
        degree: p,
        knots,
        weights: vec![1.0; n_ctrl],
        ctrl: c.ctrl[start..start + n_ctrl].to_vec(),
    };
    // A clamped curve ends on its last control point; for a closed one that must be the first.
    out.ctrl[n_ctrl - 1] = out.ctrl[0];
    Ok(out)
}

/// A conic arc from `a` to `b` whose end tangents meet at `apex`, with shape factor `rho`.
///
/// This is exactly one rational quadratic B-spline with control points `a, apex, b` and middle
/// weight `rho / (1 - rho)`. `rho` decides the kind: below 1/2 part of an ellipse, at 1/2 of a
/// parabola, above it of a hyperbola.
pub fn conic(a: [f64; 2], apex: [f64; 2], b: [f64; 2], rho: f64) -> Result<Nurbs2, String> {
    if !rho.is_finite() || !(rho > 0.0 && rho < 1.0) {
        return Err(format!("a conic's rho must be between 0 and 1, it is {rho}"));
    }
    for p in [a, apex, b] {
        if !p[0].is_finite() || !p[1].is_finite() {
            return Err("a conic point is not a finite number".into());
        }
    }
    // The three points must not be in a line: then there is no apex and no arc.
    let u = [apex[0] - a[0], apex[1] - a[1]];
    let v = [b[0] - a[0], b[1] - a[1]];
    if (u[0] * v[1] - u[1] * v[0]).abs() < 1e-12 {
        return Err("a conic's three points are in a line".into());
    }
    let w = rho / (1.0 - rho);
    Ok(Nurbs2 {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        weights: vec![1.0, w, 1.0],
        ctrl: vec![a, apex, b],
    })
}

/// Part of an ellipse, exactly: the places `c + u cos a + v sin a` for `a` from `from` on, as
/// far as `turn` goes, which is backwards where that is negative.
pub fn ellipse_arc(c: [f64; 2], u: [f64; 2], v: [f64; 2], from: f64, turn: f64) -> Nurbs2 {
    let n = (turn.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().max(1.0) as usize;
    let step = turn / n as f64;
    let mid = (step / 2.0).cos();
    let at = |a: f64, far: f64| [0, 1].map(|i| c[i] + (u[i] * a.cos() + v[i] * a.sin()) * far);
    let (mut ctrl, mut weights, mut knots) = (vec![at(from, 1.0)], vec![1.0], vec![0.0; 3]);
    for k in 0..n {
        let a = from + step * k as f64;
        ctrl.extend([at(a + step / 2.0, 1.0 / mid), at(a + step, 1.0)]);
        weights.extend([mid, 1.0]);
        let t = (k + 1) as f64 / n as f64;
        knots.extend(std::iter::repeat_n(t, if k + 1 == n { 3 } else { 2 }));
    }
    Nurbs2 { degree: 2, knots, ctrl, weights }
}

/// The angles, as [`ellipse_arc`] takes them, at which part of an ellipse with semi-axis `u` and
/// minor radius `rb` starts and how far it turns, counter-clockwise from the direction of one
/// place to that of another. `None` where there is no such part.
pub fn ellipse_turn(c: [f64; 2], u: [f64; 2], rb: f64, from: [f64; 2], to: [f64; 2]) -> Option<(f64, f64)> {
    let ra = u[0].hypot(u[1]);
    if !(ra > 1e-9 && rb > 1e-9) {
        return None;
    }
    let place = |p: [f64; 2]| {
        let d = [p[0] - c[0], p[1] - c[1]];
        (d[0].hypot(d[1]) > 1e-9).then(|| ((u[0] * d[1] - u[1] * d[0]) / (ra * rb)).atan2((d[0] * u[0] + d[1] * u[1]) / (ra * ra)))
    };
    let (a, b) = (place(from)?, place(to)?);
    let turn = (b - a).rem_euclid(std::f64::consts::TAU);
    (1e-9..std::f64::consts::TAU - 1e-9).contains(&turn).then_some((a, turn))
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

    /// A handle along the curve changes nothing; one pulled elsewhere gives the curve its
    /// direction there and leaves it through its points and smooth.
    #[test]
    fn handles_hold_a_spline() {
        let far = [[0.0, 0.0], [10.0, 8.0], [25.0, -3.0], [27.0, 5.0], [50.0, 0.0], [70.0, 30.0]];
        for closed in [false, true] {
            for n in if closed { 3 } else { 2 }..=6 {
                let pts = &far[..n];
                let plain = fit_spline(pts, closed).unwrap();
                let way = |to: usize| (0..to).map(|j| d2(pts[j % n], pts[(j + 1) % n])).sum::<f64>();
                let u = |i: usize| way(i) / way(if closed { n } else { n - 1 });
                // every choice of points with a handle
                for set in 1..1usize << n {
                    let on: Vec<usize> = (0..n).filter(|i| set >> i & 1 == 1).collect();
                    let mut hs: Vec<(usize, [f64; 2])> = vec![];
                    for &i in &on {
                        hs.push((i, natural_handle(pts, closed, &hs, i).unwrap()));
                    }
                    let same = fit_spline_with(pts, closed, &hs).unwrap();
                    for k in 0..=200 {
                        let k = k as f64 / 200.0;
                        assert!(d2(same.eval(k), plain.eval(k)) < 1e-8, "{closed} {n} {on:?} {k}: {:?} {:?}", same.eval(k), plain.eval(k));
                    }
                    // turned and made longer
                    for (j, (_, h)) in hs.iter_mut().enumerate() {
                        let (s, c) = (0.7 + j as f64).sin_cos();
                        *h = [(h[0] * c - h[1] * s) * 1.6, (h[0] * s + h[1] * c) * 1.6];
                    }
                    let bent = fit_spline_with(pts, closed, &hs).unwrap();
                    assert_eq!(bent.knots.len(), bent.ctrl.len() + bent.degree + 1);
                    for (i, p) in pts.iter().enumerate() {
                        assert!(d2(bent.eval(u(i)), *p) < 1e-8, "{closed} {on:?} {i}");
                    }
                    for (i, h) in &hs {
                        let (_, d) = bent.eval_d(u(*i));
                        let (l, k) = (d[0].hypot(d[1]), h[0].hypot(h[1]));
                        assert!((d[0] * h[1] - d[1] * h[0]).abs() < 1e-7 * l * k && d[0] * h[0] + d[1] * h[1] > 0.0, "{closed} {on:?} {i}");
                    }
                    // no corners, at the seam of a closed one neither
                    let e = 1e-7;
                    for k in 1..400 {
                        let k = k as f64 / 400.0;
                        for k in bent.knots.iter().copied().filter(|x| *x > 0.0 && *x < 1.0).chain([k]) {
                            let (a, b) = (bent.eval_d(k - e).1, bent.eval_d(k + e).1);
                            assert!(d2(a, b) < 1e-2 * (1.0 + a[0].hypot(a[1])), "{closed} {on:?} {k} {a:?} {b:?}");
                        }
                    }
                    if closed {
                        assert!(d2(bent.eval_d(0.0).1, bent.eval_d(1.0).1) < 1e-6 && bent.is_closed());
                    }
                }
            }
        }
        // a point given twice, a handle of no length, one at no point
        let twice = [[0.0, 0.0], [0.0, 0.0], [10.0, 8.0], [25.0, -3.0]];
        assert_eq!(fit_spline_with(&twice, false, &[(2, [0.0, 3.0])]).unwrap(), fit_spline_with(&twice[1..], false, &[(1, [0.0, 3.0])]).unwrap());
        assert_eq!(fit_spline_with(&far, true, &[(2, [0.0, 0.0])]).unwrap(), fit_spline(&far, true).unwrap());
        assert!(fit_spline_with(&far, true, &[(6, [1.0, 0.0])]).is_err());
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

    /// Signed area enclosed by a closed curve, from its sampled points (shoelace).
    fn sampled_area(c: &Nurbs2, per_span: usize) -> f64 {
        let pts = c.sample(per_span);
        let n = pts.len();
        (0..n)
            .map(|i| {
                let (a, b) = (pts[i], pts[(i + 1) % n]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            * 0.5
    }

    #[test]
    fn open_cp_spline_is_clamped_and_starts_on_its_first_point() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let s = cp_spline(&pts, false, 3).unwrap();
        assert_eq!(s.degree, 3);
        // the invariant Nurbs2 documents
        assert_eq!(s.knots.len(), s.ctrl.len() + s.degree + 1);
        assert_eq!(s.knots.first(), Some(&0.0));
        assert_eq!(s.knots.last(), Some(&1.0));
        // clamped: it starts at the first and ends at the last control point
        assert!(d2(s.eval(s.domain().0), pts[0]) < 1e-12);
        assert!(d2(s.eval(s.domain().1), pts[3]) < 1e-12);
        // four points and degree three leave no interior knot: it is the cubic Bezier
        assert_eq!(s.knots, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        // and the Bezier's midpoint is (7.5, 5)
        assert!(d2(s.eval(0.5), [7.5, 5.0]) < 1e-12);
    }

    #[test]
    fn open_cp_spline_area_with_its_chord_is_sixty() {
        // The task's case: (0,0) (10,0) (10,10) (0,10), closed by the line back to the start.
        // x(t) = 30t(1-t), y(t) = 10t^2(3-2t), so the area between curve and chord is
        // int x dy = int 1800 t^2 (1-t)^2 dt = 1800/30 = 60.
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let s = cp_spline(&pts, false, 3).unwrap();
        // Close the loop by walking the chord back from (0,10) to (0,0); it lies on x = 0 and
        // contributes nothing, so the shoelace over curve + chord is the area.
        let mut poly = s.sample(20000);
        poly.push([0.0, 10.0]);
        poly.push([0.0, 0.0]);
        let n = poly.len();
        let area: f64 = (0..n)
            .map(|i| {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            * 0.5;
        assert!((area.abs() - 60.0).abs() < 1e-6, "{area}");
    }

    #[test]
    fn closed_cp_spline_is_closed_smooth_and_encloses_610_over_9() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let s = cp_spline(&pts, true, 3).unwrap();
        assert_eq!(s.degree, 3);
        assert_eq!(s.knots.len(), s.ctrl.len() + s.degree + 1);
        // start equals end
        let (a, b) = s.domain();
        assert!(d2(s.eval(a), s.eval(b)) < 1e-9, "{:?} vs {:?}", s.eval(a), s.eval(b));
        // the seam is at (50/6, 10/6): C(p) = (P_0 + 4 P_1 + P_2)/6 for a cubic
        assert!(d2(s.eval(a), [50.0 / 6.0, 10.0 / 6.0]) < 1e-9, "{:?}", s.eval(a));
        // tangent continuous at the seam
        let e = 1e-7;
        let t0 = [s.eval(a + e)[0] - s.eval(a)[0], s.eval(a + e)[1] - s.eval(a)[1]];
        let t1 = [s.eval(b)[0] - s.eval(b - e)[0], s.eval(b)[1] - s.eval(b - e)[1]];
        let cos = (t0[0] * t1[0] + t0[1] * t1[1]) / (d2(t0, [0.0, 0.0]) * d2(t1, [0.0, 0.0]));
        assert!(cos > 0.999999, "seam cos {cos}");
        // enclosed area, exactly 610/9. The inscribed polygon underestimates by O(h^2); at
        // 20 000 points per span that is 7e-8, far below the tolerance claimed here.
        let area = sampled_area(&s, 20000).abs();
        assert!((area - 610.0 / 9.0).abs() < 1e-6, "{area} vs {}", 610.0 / 9.0);
    }

    /// Where a closed curve starts does not matter: the same area whichever point comes first,
    /// for every degree; degree 1 is the polygon itself.
    #[test]
    fn a_closed_cp_spline_is_the_same_from_any_point() {
        let pts = [[0.0, 0.0], [12.0, -3.0], [20.0, 6.0], [11.0, 15.0], [4.0, 9.0], [-5.0, 8.0], [-7.0, 2.0]];
        let polygon = (0..7).map(|i| pts[i][0] * pts[(i + 1) % 7][1] - pts[(i + 1) % 7][0] * pts[i][1]).sum::<f64>() / 2.0;
        let mut last = f64::INFINITY;
        for degree in 1..=5 {
            let areas: Vec<f64> = (0..7)
                .map(|k| {
                    let turned: Vec<[f64; 2]> = (0..7).map(|i| pts[(i + k) % 7]).collect();
                    let c = cp_spline(&turned, true, degree).unwrap();
                    assert_eq!(c.knots.len(), c.ctrl.len() + degree + 1);
                    let (a, b) = c.domain();
                    assert!(d2(c.eval(a), c.eval(b)) < 1e-12);
                    let (e, f) = (c.eval(a + 1e-6), c.eval(b - 1e-6));
                    let way = |p: [f64; 2], q: [f64; 2]| [(q[0] - p[0]) / 1e-6, (q[1] - p[1]) / 1e-6];
                    if degree > 1 {
                        assert!(d2(way(c.eval(a), e), way(f, c.eval(b))) < 1e-3, "degree {degree} from {k}");
                    }
                    sampled_area(&c, 4000)
                })
                .collect();
            assert!(areas.iter().all(|a| (a - areas[0]).abs() < 1e-5), "{areas:?}");
            if degree == 1 {
                assert!((areas[0] - polygon).abs() < 1e-9);
            }
            // the higher the degree the further it draws in
            assert!(areas[0] < last, "{degree}: {} {last}", areas[0]);
            last = areas[0];
        }
    }

    #[test]
    fn cp_spline_refuses_bad_degrees_and_points() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        // degree outside 1..=5
        assert!(cp_spline(&pts, false, 0).is_err());
        assert!(cp_spline(&pts, false, 6).is_err());
        // too few points for the degree: closed needs max(3, degree + 1)
        let e = cp_spline(&pts[..2], false, 3).unwrap_err();
        assert!(e.contains("at least 4"), "{e}");
        let e = cp_spline(&pts[..3], true, 3).unwrap_err();
        assert!(e.contains("at least 4"), "{e}");
        // a closed curve may not repeat a point: three points, two of them the same
        let e = cp_spline(&[[0.0, 0.0], [10.0, 0.0], [0.0, 0.0]], true, 1).unwrap_err();
        assert!(e.contains("repeat"), "{e}");
        // and a closed curve needs at least three points whatever the degree
        let e = cp_spline(&[[0.0, 0.0], [10.0, 0.0]], true, 1).unwrap_err();
        assert!(e.contains("at least 3"), "{e}");
        // non-finite points
        assert!(cp_spline(&[[0.0, 0.0], [f64::NAN, 0.0]], false, 1).is_err());
    }

    #[test]
    fn conic_with_rho_half_is_a_parabola_and_covers_two_thirds() {
        // a = (0,0), b = (1,0), apex = (0.5, 1); rho = 0.5 gives middle weight 1, so the curve
        // is the quadratic Bezier x = t, y = 2t(1-t). The area between it and the chord ab is
        // int_0^1 (2x - 2x^2) dx = 1/3, and the triangle a-b-apex has area 1/2, so 2/3 of it.
        let c = conic([0.0, 0.0], [0.5, 1.0], [1.0, 0.0], 0.5).unwrap();
        assert_eq!(c.degree, 2);
        // rho = 0.5 gives middle weight 1, so the curve is an ordinary quadratic Bezier and is
        // not rational; that is what makes it exactly a parabola.
        assert!(!c.is_rational());
        // it is the parabola y = 2x - 2x^2
        for i in 0..=100 {
            let t = i as f64 / 100.0;
            let p = c.eval(t);
            assert!((p[0] - t).abs() < 1e-12, "{p:?}");
            assert!((p[1] - (2.0 * t - 2.0 * t * t)).abs() < 1e-12, "{p:?}");
        }
        // area between curve and chord = 2/3 of the triangle. The loop a -> ... -> b -> a runs
        // clockwise here, so the signed area is negative; its magnitude is what matters.
        let mut poly: Vec<[f64; 2]> = (0..=20000).map(|i| c.eval(i as f64 / 20000.0)).collect();
        poly.push([0.0, 0.0]); // chord back to a
        let n = poly.len();
        let area: f64 = (0..n)
            .map(|i| {
                let (a, b) = (poly[i], poly[(i + 1) % n]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            * 0.5;
        // triangle a-b-apex: base 1 along x, apex 1 above it, so area 1/2
        let triangle = 0.5;
        assert!((area.abs() - 2.0 / 3.0 * triangle).abs() < 1e-9, "{area}");
    }

    #[test]
    fn conic_with_rho_sqrt2_minus_1_is_a_quarter_circle() {
        // a = (10,0), b = (0,10), apex = (10,10), rho = sqrt(2) - 1: middle weight
        // rho/(1-rho) = 1/sqrt(2), which is exactly the quarter circle of radius 10.
        let rho = std::f64::consts::SQRT_2 - 1.0;
        let c = conic([10.0, 0.0], [10.0, 10.0], [0.0, 10.0], rho).unwrap();
        assert!(d2(c.eval(0.0), [10.0, 0.0]) < 1e-12);
        assert!(d2(c.eval(1.0), [0.0, 10.0]) < 1e-12);
        for i in 0..=1000 {
            let p = c.eval(i as f64 / 1000.0);
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((r - 10.0).abs() < 1e-12, "radius {r} at t = {}", i as f64 / 1000.0);
        }
    }

    #[test]
    fn conic_refuses_bad_rho_and_collinear_points() {
        for rho in [0.0, 1.0, -0.5, 2.0, f64::NAN, f64::INFINITY] {
            let e = conic([10.0, 0.0], [10.0, 10.0], [0.0, 10.0], rho).unwrap_err();
            assert!(e.contains("rho"), "{rho}: {e}");
        }
        // the three points in a line: no apex, no arc
        let e = conic([0.0, 0.0], [5.0, 0.0], [10.0, 0.0], 0.5).unwrap_err();
        assert!(e.contains("line"), "{e}");
        // non-finite points
        assert!(conic([0.0, 0.0], [f64::NAN, 0.0], [1.0, 0.0], 0.5).is_err());
    }
}
