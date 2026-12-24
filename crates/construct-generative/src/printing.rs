//! Printing layer by layer: what is there once every cell without enough beneath it has fallen
//! off. The idea is Langelaar's (2016), a filter that builds the design up from the plate.
//!
//! A cell is held by those one layer below it, straight or to the side as far as the overhang
//! allows. It is there as far as the design wants it and the best of these is there.

use rayon::prelude::*;

/// A largest that has slopes: the `POWER`-norm. It is a little over the largest, up to 4 % for
/// five alike. Langelaar bends its root to take that back, but then a lone cell passes on less
/// than it is, and a thin support is worn away layer by layer.
const POWER: f64 = 40.0;
/// How round the corner of the smaller of two is.
const ROUND: f64 = 1e-4;

pub struct Printer {
    dims: [usize; 3],
    axis: usize,
    /// Whether layer 0 is at the high end.
    down: bool,
    /// How far to the sides what holds a cell may be, in cells across the build direction.
    around: Vec<[i64; 2]>,
}

/// A print, with what is needed to turn slopes back.
pub struct Print {
    pub density: Vec<f64>,
    /// Of each cell: its slope by the design, and by what holds it.
    slopes: Vec<[f64; 2]>,
}

impl Printer {
    /// `overhang` is the largest lean from the build direction in degrees.
    pub fn new(dims: [usize; 3], axis: usize, down: bool, overhang: f64) -> Result<Printer, String> {
        if !(45.0..=70.0).contains(&overhang) {
            return Err("the overhang angle from the build direction must be from 45° to 70°: equal cells cannot lean less than 45° from layer to layer".into());
        }
        let far = overhang.to_radians().tan() + 1e-9;
        let r = far as i64;
        let around: Vec<[i64; 2]> = (-r..=r).flat_map(|a| (-r..=r).map(move |b| [a, b])).filter(|[a, b]| ((a * a + b * b) as f64).sqrt() <= far).collect();
        Ok(Printer { dims, axis, down, around })
    }

    /// Cells along the build direction and in a layer, and where each is.
    fn sizes(&self) -> (usize, [usize; 2]) {
        let [b, c] = [(self.axis + 1) % 3, (self.axis + 2) % 3];
        (self.dims[self.axis], [self.dims[b], self.dims[c]])
    }

    fn cell(&self, layer: usize, [b, c]: [usize; 2]) -> usize {
        let mut at = [0; 3];
        at[self.axis] = if self.down { self.dims[self.axis] - 1 - layer } else { layer };
        at[(self.axis + 1) % 3] = b;
        at[(self.axis + 2) % 3] = c;
        (at[2] * self.dims[1] + at[1]) * self.dims[0] + at[0]
    }

    /// The cells that can hold one of `layer`.
    fn holds(&self, layer: usize, at: [usize; 2]) -> impl Iterator<Item = usize> + '_ {
        let n = self.sizes().1;
        self.around.iter().filter_map(move |d| {
            let q = [0, 1].map(|a| at[a] as i64 + d[a]);
            (0..2).all(|a| q[a] >= 0 && q[a] < n[a] as i64).then(|| self.cell(layer - 1, q.map(|v| v as usize)))
        })
    }

    /// The largest of what can hold a cell, and the norm by it.
    fn held(&self, layer: usize, at: [usize; 2], density: &[f64]) -> (f64, f64) {
        let most = self.holds(layer, at).map(|q| density[q]).fold(0.0, f64::max);
        if most <= 0.0 {
            return (0.0, 0.0);
        }
        (most, self.holds(layer, at).map(|q| (density[q] / most).powf(POWER)).sum::<f64>().powf(1.0 / POWER))
    }

    pub fn print(&self, wanted: &[f64]) -> Print {
        let (layers, n) = self.sizes();
        let mut density: Vec<f64> = vec![0.0; wanted.len()];
        let mut slopes = vec![[0.0; 2]; wanted.len()];
        for layer in 0..layers {
            let done: Vec<(usize, f64, [f64; 2])> = (0..n[0] * n[1])
                .into_par_iter()
                .map(|i| {
                    let at = [i % n[0], i / n[0]];
                    let e = self.cell(layer, at);
                    if layer == 0 {
                        return (e, wanted[e], [1.0, 0.0]);
                    }
                    let (most, norm) = self.held(layer, at, &density);
                    let held = most * norm;
                    let gap = wanted[e] - held;
                    let root = (gap * gap + ROUND).sqrt();
                    (e, 0.5 * (wanted[e] + held - root + ROUND.sqrt()), [0.5 * (1.0 - gap / root), 0.5 * (1.0 + gap / root)])
                })
                .collect();
            done.into_iter().for_each(|(e, v, s)| (density[e], slopes[e]) = (v.max(0.0), s));
        }
        Print { density, slopes }
    }

    /// Slopes by the printed cells turned into slopes by the wanted ones.
    pub fn back(&self, p: &Print, by: &[f64]) -> Vec<f64> {
        let (layers, n) = self.sizes();
        let mut by = by.to_vec();
        for layer in (1..layers).rev() {
            for i in 0..n[0] * n[1] {
                let at = [i % n[0], i / n[0]];
                let e = self.cell(layer, at);
                let pull = by[e] * p.slopes[e][1];
                if pull == 0.0 {
                    continue;
                }
                let (most, norm) = self.held(layer, at, &p.density);
                if most > 0.0 {
                    self.holds(layer, at).for_each(|q| by[q] += pull * (p.density[q] / most / norm).powf(POWER - 1.0));
                }
            }
        }
        by.iter().zip(&p.slopes).map(|(b, s)| b * s[0]).collect()
    }
}

/// Solid cells with nothing in the layer beneath that holds them, by going over the finished
/// shape alone: `up` is +1 or -1 along `axis`, and what is on the lowest layer lies on the plate.
pub fn unheld(solid: &[bool], n: [usize; 3], axis: usize, up: i64, overhang: f64) -> Vec<usize> {
    let far = overhang.to_radians().tan() + 1e-9;
    let is = |q: [i64; 3]| (0..3).all(|a| q[a] >= 0 && q[a] < n[a] as i64) && solid[((q[2] as usize) * n[1] + q[1] as usize) * n[0] + q[0] as usize];
    let plate = if up > 0 { 0 } else { n[axis] as i64 - 1 };
    (0..solid.len())
        .filter(|e| {
            let at = [(e % n[0]) as i64, (e / n[0] % n[1]) as i64, (e / n[0] / n[1]) as i64];
            if !solid[*e] || at[axis] == plate {
                return false;
            }
            let r = far as i64;
            !(-r..=r).any(|a| {
                (-r..=r).any(|b| {
                    let mut q = at;
                    q[axis] -= up;
                    q[(axis + 1) % 3] += a;
                    q[(axis + 2) % 3] += b;
                    ((a * a + b * b) as f64).sqrt() <= far && is(q)
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table: a post 2 wide under a top 10 wide. At 45° each layer may reach one cell further,
    /// so of the top only the post and one cell each side stay; on its head all of it stays.
    #[test]
    fn what_hangs_free_falls_off() {
        let n = [10, 1, 6];
        let table: Vec<f64> = (0..60).map(|e| if e / 10 == 5 || (4..6).contains(&(e % 10)) { 1.0 } else { 0.0 }).collect();
        let up = Printer::new(n, 2, false, 45.0).unwrap().print(&table);
        let row = |p: &Print, k: usize| (0..10).map(|i| if p.density[k * 10 + i] > 0.5 { '#' } else { '.' }).collect::<String>();
        assert_eq!((row(&up, 5), row(&up, 3)), ("...####...".into(), "....##....".into()));
        let down = Printer::new(n, 2, true, 45.0).unwrap().print(&table);
        assert_eq!((row(&down, 5), row(&down, 0)), ("##########".into(), "....##....".into()));
        // two cells further at 64°, whose tangent is 2.05
        assert_eq!(row(&Printer::new(n, 2, false, 64.0).unwrap().print(&table), 5), "..######..");
        let solid: Vec<bool> = table.iter().map(|v| *v > 0.5).collect();
        assert_eq!(unheld(&solid, n, 2, 1, 45.0), [50, 51, 52, 57, 58, 59]);
        assert!(unheld(&solid, n, 2, -1, 45.0).is_empty());
        assert!(Printer::new(n, 2, false, 30.0).is_err() && Printer::new(n, 2, false, f64::NAN).is_err());
    }

    /// A slope of one cell a layer is not worn away over 60 layers.
    #[test]
    fn a_long_lean_bar_stays_whole() {
        let n = [70, 3, 60];
        let bar: Vec<f64> = (0..70 * 3 * 60).map(|e| { let (i, k) = (e % 70, e / 210); if i >= k && i < k + 5 { 1.0 } else { 0.0 } }).collect();
        let p = Printer::new(n, 2, false, 45.0).unwrap().print(&bar);
        let least = bar.iter().zip(&p.density).filter(|b| *b.0 == 1.0).map(|b| *b.1).fold(1.0, f64::min);
        assert!(least > 0.9, "{least}");
    }

    #[test]
    fn slopes_of_a_print_agree_with_differences() {
        let n = [5, 4, 6];
        let x: Vec<f64> = (0..120).map(|e| 0.1 + 0.85 * ((e * 37 % 101) as f64 / 101.0)).collect();
        let w: Vec<f64> = (0..120).map(|e| ((e * 53 % 97) as f64 / 97.0) - 0.4).collect();
        // nearly empty all over: numbers that vanish when taken to a power
        let p = Printer::new(n, 2, false, 45.0).unwrap();
        let g = p.back(&p.print(&vec![1e-9; 120]), &w);
        assert!(g.iter().all(|v| v.is_finite() && v.abs() < 10.0), "{g:?}");
        for (axis, down, angle) in [(2, false, 45.0), (0, true, 45.0), (1, false, 60.0)] {
            let p = Printer::new(n, axis, down, angle).unwrap();
            let of = |x: &[f64]| p.print(x).density.iter().zip(&w).map(|(a, b)| a * b).sum::<f64>();
            let g = p.back(&p.print(&x), &w);
            for e in (0..120).step_by(7) {
                let at = |by: f64| { let mut x = x.clone(); x[e] += by; of(&x) };
                let by = (at(1e-6) - at(-1e-6)) / 2e-6;
                assert!((by - g[e]).abs() < 1e-6, "{axis} {e}: {by} {}", g[e]);
            }
        }
    }
}
