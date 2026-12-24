//! The method of moving asymptotes (Svanberg 1987) for one limit and designs from 0 to 1.

pub struct Mma {
    before: [Vec<f64>; 2],
    low: Vec<f64>,
    high: Vec<f64>,
    steps: usize,
}

/// The furthest a value goes in one step.
const MOVE: f64 = 0.2;

impl Mma {
    pub fn new(n: usize) -> Mma {
        Mma { before: [vec![0.0; n], vec![0.0; n]], low: vec![0.0; n], high: vec![0.0; n], steps: 0 }
    }

    /// Starts afresh, as after the problem itself changed.
    pub fn forget(&mut self) {
        self.steps = 0;
    }

    /// The next design for a figure with slopes `df`, that keeps `g + dg·(x' − x)` below 0.
    /// `free` are the values that can change.
    pub fn next(&mut self, x: &[f64], df: &[f64], g: f64, dg: &[f64], free: &[usize]) -> Vec<f64> {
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
}
