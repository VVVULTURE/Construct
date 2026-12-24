//! The method of moving asymptotes (Svanberg 1987) for one limit and designs from 0 to 1.

pub struct Mma {
    before: [Vec<f64>; 2],
    low: Vec<f64>,
    high: Vec<f64>,
    steps: usize,
    /// What each limit cost in the step before, to start from.
    price: Vec<f64>,
}

/// The furthest a value goes in one step.
const MOVE: f64 = 0.2;

impl Mma {
    pub fn new(n: usize) -> Mma {
        Mma { before: [vec![0.0; n], vec![0.0; n]], low: vec![0.0; n], high: vec![0.0; n], steps: 0, price: vec![] }
    }

    /// Starts afresh, as after the problem itself changed.
    pub fn forget(&mut self) {
        self.steps = 0;
    }

    /// The next design for a figure with slopes `df`, that keeps `g + dg·(x' − x)` below 0.
    /// `free` are the values that can change.
    pub fn next(&mut self, x: &[f64], df: &[f64], g: f64, dg: &[f64], free: &[usize]) -> Vec<f64> {
        self.asymptotes(x, free);
        // each value alone, once the price of the limit is known: p / (U − x) + q / (x − L)
        struct One {
            e: usize,
            p: [f64; 2],
            q: [f64; 2],
            from: f64,
            to: f64,
        }
        let largest = free.iter().map(|e| df[*e].abs()).fold(1e-30, f64::max);
        let mut rest = g;
        let ones: Vec<One> = free
            .iter()
            .map(|&e| {
                let (u, l) = (self.high[e] - x[e], x[e] - self.low[e]);
                let split = |d: f64, some: f64| [u * u * (d.max(0.0) + 0.001 * d.abs() + some), l * l * ((-d).max(0.0) + 0.001 * d.abs() + some)];
                let (f, h) = (split(df[e], 1e-6 * largest), split(dg[e], 0.0));
                rest -= h[0] / u + h[1] / l;
                One { e, p: [f[0], h[0]], q: [f[1], h[1]], from: (x[e] - MOVE).max(x[e] - 0.9 * l).max(0.0), to: (x[e] + MOVE).min(x[e] + 0.9 * u).min(1.0) }
            })
            .collect();
        let at = |o: &One, price: f64| {
            let (p, q) = ((o.p[0] + price * o.p[1]).sqrt(), (o.q[0] + price * o.q[1]).sqrt());
            ((p * self.low[o.e] + q * self.high[o.e]) / (p + q)).clamp(o.from, o.to)
        };
        let over = |price: f64| rest + ones.iter().map(|o| { let v = at(o, price); o.p[1] / (self.high[o.e] - v) + o.q[1] / (v - self.low[o.e]) }).sum::<f64>();
        let mut price = 0.0;
        if over(0.0) > 0.0 {
            let (mut lo, mut hi) = (0.0, 1.0);
            while over(hi) > 0.0 && hi < 1e30 {
                (lo, hi) = (hi, hi * 8.0);
            }
            for _ in 0..80 {
                price = 0.5 * (lo + hi);
                if hi - lo <= 1e-12 * hi {
                    break;
                }
                if over(price) > 0.0 { lo = price } else { hi = price }
            }
        }
        let mut out = x.to_vec();
        for o in &ones {
            out[o.e] = at(o, price);
        }
        self.before = [x.to_vec(), std::mem::take(&mut self.before[0])];
        self.steps += 1;
        out
    }

    /// Moves each value's asymptotes: apart while it goes on one way, together when it swings.
    fn asymptotes(&mut self, x: &[f64], free: &[usize]) {
        for &e in free {
            let (a, b) = (x[e] - self.before[0][e], self.before[0][e] - self.before[1][e]);
            if self.steps < 2 {
                (self.low[e], self.high[e]) = (x[e] - 0.5, x[e] + 0.5);
            } else {
                let by = if a * b < 0.0 { 0.7 } else if a * b > 0.0 { 1.2 } else { 1.0 };
                let was = self.before[0][e];
                self.low[e] = x[e] - (by * (was - self.low[e])).clamp(0.01, 10.0);
                self.high[e] = x[e] + (by * (self.high[e] - was)).clamp(0.01, 10.0);
            }
        }
    }

    /// Like [`Mma::next`] for any number of limits, each `g + dg·(x' − x) ≤ 0`. Limits that
    /// cannot all be met in one step are missed by as little as `most`, the highest price of
    /// one, buys; it should be well above what a unit of a limit is worth in the figure. No
    /// value goes further than `reach`.
    pub fn next_many(&mut self, x: &[f64], df: &[f64], limits: &[(f64, &[f64])], free: &[usize], most: f64, reach: f64) -> Vec<f64> {
        self.asymptotes(x, free);
        let m = limits.len();
        let largest = free.iter().map(|e| df[*e].abs()).fold(1e-30, f64::max);
        let mut rest: Vec<f64> = limits.iter().map(|l| l.0).collect();
        // by value: the figure's p and q, then each limit's
        let mut pq = Vec::with_capacity(free.len() * 2 * (m + 1));
        for &e in free {
            let (u, l) = (self.high[e] - x[e], x[e] - self.low[e]);
            let split = |d: f64, some: f64| [u * u * (d.max(0.0) + 0.001 * d.abs() + some), l * l * ((-d).max(0.0) + 0.001 * d.abs() + some)];
            pq.extend(split(df[e], 1e-6 * largest));
            for (r, g) in rest.iter_mut().zip(limits) {
                let h = split(g.1[e], 0.0);
                *r -= h[0] / u + h[1] / l;
                pq.extend(h);
            }
        }
        let range = |e: usize| {
            let (u, l) = (self.high[e] - x[e], x[e] - self.low[e]);
            ((x[e] - reach).max(x[e] - 0.9 * l).max(0.0), (x[e] + reach).min(x[e] + 0.9 * u).min(1.0))
        };
        // the best values at these prices, what the whole comes to, its slopes and curvatures
        let at = |price: &[f64], out: Option<&mut Vec<f64>>| {
            let (mut whole, mut g, mut h) = (0.0, rest.clone(), vec![0.0; m * m]);
            let mut turn = vec![0.0; m];
            let mut values = Vec::new();
            for (e, c) in free.iter().zip(pq.chunks_exact(2 * (m + 1))) {
                let (mut p, mut q) = (c[0], c[1]);
                for (n, price) in price.iter().enumerate() {
                    p += price * c[2 * n + 2];
                    q += price * c[2 * n + 3];
                }
                let (lo, hi) = (self.low[*e], self.high[*e]);
                let (from, to) = range(*e);
                let (rp, rq) = (p.sqrt(), q.sqrt());
                let free_v = (rp * lo + rq * hi) / (rp + rq);
                let v = free_v.clamp(from, to);
                let (a, b) = (1.0 / (hi - v), 1.0 / (v - lo));
                whole += p * a + q * b;
                for n in 0..m {
                    g[n] += c[2 * n + 2] * a + c[2 * n + 3] * b;
                    turn[n] = c[2 * n + 2] * a * a - c[2 * n + 3] * b * b;
                }
                if v == free_v {
                    let bend = 2.0 * (p * a * a * a + q * b * b * b);
                    for i in 0..m {
                        for j in 0..m {
                            h[i * m + j] += turn[i] * turn[j] / bend;
                        }
                    }
                }
                values.push(v);
            }
            whole += price.iter().zip(&rest).map(|(p, r)| p * r).sum::<f64>();
            if let Some(out) = out {
                *out = values;
            }
            (whole, g, h)
        };
        // the prices that make the whole largest, by Newton's steps held between 0 and `most`
        let mut price = if self.price.len() == m { self.price.iter().map(|p| p.min(most)).collect() } else { vec![0.0; m] };
        let (mut whole, mut g, mut h) = at(&price, None);
        for _ in 0..200 {
            let moves: Vec<usize> = (0..m).filter(|n| !(price[*n] <= 0.0 && g[*n] <= 0.0 || price[*n] >= most && g[*n] >= 0.0)).collect();
            if moves.iter().all(|n| g[*n].abs() < 1e-10) {
                break;
            }
            let a = nalgebra::DMatrix::from_fn(moves.len(), moves.len(), |i, j| h[moves[i] * m + moves[j]] + if i == j { 1e-12 + 1e-9 * h[moves[i] * m + moves[i]] } else { 0.0 });
            let b = nalgebra::DVector::from_iterator(moves.len(), moves.iter().map(|n| g[*n]));
            let step = a.cholesky().map_or_else(|| b.clone(), |c| c.solve(&b));
            let mut by = 1.0;
            let better = loop {
                let mut next = price.clone();
                moves.iter().zip(step.iter()).for_each(|(n, s)| next[*n] = (price[*n] + by * s).clamp(0.0, most));
                let new = at(&next, None);
                let gain: f64 = (0..m).map(|n| g[n] * (next[n] - price[n])).sum();
                if new.0 >= whole + 1e-4 * gain && gain > 0.0 {
                    price = next;
                    break Some(new);
                }
                by *= 0.3;
                // where every value is at its end nothing bends, and the first step is far too long
                if by < 1e-30 {
                    break None;
                }
            };
            let Some(new) = better else { break };
            (whole, g, h) = new;
        }
        let mut values = Vec::new();
        at(&price, Some(&mut values));
        let mut out = x.to_vec();
        free.iter().zip(values).for_each(|(e, v)| out[*e] = v);
        self.price = price;
        self.before = [x.to_vec(), std::mem::take(&mut self.before[0])];
        self.steps += 1;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With one limit it is the plain step.
    #[test]
    fn many_limits_with_one_are_the_plain_step() {
        let n = 400;
        let free: Vec<usize> = (0..n).filter(|e| e % 7 != 0).collect();
        let x: Vec<f64> = (0..n).map(|e| 0.2 + 0.6 * ((e * 37 % 101) as f64 / 101.0)).collect();
        let df: Vec<f64> = (0..n).map(|e| -0.1 - (e * 53 % 97) as f64 / 97.0).collect();
        let dg = vec![1.0 / n as f64; n];
        let (mut a, mut b) = (Mma::new(n), Mma::new(n));
        let (mut u, mut v) = (x.clone(), x);
        for _ in 0..5 {
            let over = |x: &[f64]| x.iter().sum::<f64>() / n as f64 - 0.45;
            (u, v) = (a.next(&u, &df, over(&u), &dg, &free), b.next_many(&v, &df, &[(over(&v), &dg)], &free, 1e9, MOVE));
            let far = u.iter().zip(&v).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
            assert!(far < 1e-6, "{far}");
        }
    }

    /// Three bars of areas a, b, c = x + 0.1: the least a + b + c with 0.2/a + 0.1/b ≤ 1 and
    /// 0.1/b + 0.2/c ≤ 1. By hand: both limits rule, at one price p for each as a and c are
    /// alike. The slopes give 1 = 0.2 p/a² and 1 = 2 · 0.1 p/b², so a = b, and 0.3/a = 1.
    /// All areas are 0.3, and x is 0.2.
    #[test]
    fn two_limits_that_rule_are_both_met() {
        let mut m = Mma::new(3);
        let mut x = vec![0.9, 0.7, 0.8];
        for _ in 0..80 {
            let [a, b, c] = [x[0] + 0.1, x[1] + 0.1, x[2] + 0.1];
            let g = [0.2 / a + 0.1 / b - 1.0, 0.1 / b + 0.2 / c - 1.0];
            let d = [[-0.2 / (a * a), -0.1 / (b * b), 0.0], [0.0, -0.1 / (b * b), -0.2 / (c * c)]];
            x = m.next_many(&x, &[1.0, 1.0, 1.0], &[(g[0], &d[0]), (g[1], &d[1])], &[0, 1, 2], 1e3, MOVE);
        }
        assert!(x.iter().all(|v| (v - 0.2).abs() < 1e-3), "{x:?}");
    }

    /// Limits that nothing can meet: it goes as far as it can and gives numbers.
    #[test]
    fn limits_out_of_reach_are_missed_by_little() {
        let mut m = Mma::new(2);
        let mut x = vec![0.5, 0.5];
        for _ in 0..30 {
            x = m.next_many(&x, &[1.0, 1.0], &[(3.0 - x[0] - x[1], &[-1.0, -1.0])], &[0, 1], 1e3, MOVE);
        }
        assert!(x.iter().all(|v| (v - 1.0).abs() < 1e-3), "{x:?}");
    }
}
