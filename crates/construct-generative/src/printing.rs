//! Printing layer by layer: what is there once every cell without enough beneath it has fallen
//! off. The idea is Langelaar's (2016), a filter that builds the design up from the plate.
//!
//! A cell is held by those one layer below it, straight or to the side as far as the overhang
//! allows. It is there as far as the design wants it and the best of these is there. Where the
//! overhang allows less than a cell to the side a layer, one beside holds it only on top of
//! several full ones: such a stair is as steep as asked, or steeper.

use rayon::prelude::*;

/// A largest that has slopes: the `POWER`-norm. It is a little over the largest, up to 4 % for
/// five alike. Langelaar bends its root to take that back, but then a lone cell passes on less
/// than it is, and a thin support is worn away layer by layer.
const POWER: f64 = 40.0;
/// How round the corner of the smaller of two is.
const ROUND: f64 = 1e-4;
/// The largest lean from the build direction (degrees). Beyond it a cell would have to look for what holds it among hundreds.
const FLATTEST: f64 = 80.0;

pub struct Printer {
    dims: [usize; 3],
    axis: usize,
    /// Whether layer 0 is at the high end.
    down: bool,
    /// How far to the sides what holds a cell may be, in cells across the build direction.
    around: Vec<[i64; 2]>,
    /// How many full ones one beside has to stand on; 1 where a single one will do.
    stands: usize,
}

/// A print, with what is needed to turn slopes back.
pub struct Print {
    pub density: Vec<f64>,
    /// Of each cell: its slope by the design, and by what holds it.
    slopes: Vec<[f64; 2]>,
    /// How far each cell and the 1, 2 … beneath it are all there, with its slopes by the cell and by the one beneath.
    runs: Vec<(Vec<f64>, Vec<[f64; 2]>)>,
}

/// The smaller of two with a round corner, and its slopes.
fn smaller(a: f64, b: f64) -> (f64, [f64; 2]) {
    let gap = a - b;
    let root = (gap * gap + ROUND).sqrt();
    (0.5 * (a + b - root + ROUND.sqrt()), [0.5 * (1.0 - gap / root), 0.5 * (1.0 + gap / root)])
}

/// What may hold a cell one layer up, and how many full ones it has to stand on.
fn holders(overhang: f64) -> (Vec<[i64; 2]>, usize) {
    let far = overhang.to_radians().tan() + 1e-9;
    if far < 1.0 {
        // one to the side for so many up; straight up nothing to the side ever will do
        let stands = (1.0 / far - 1e-6).ceil();
        return if stands > 60.0 { (vec![[0, 0]], 1) } else { (vec![[0, 0], [1, 0], [-1, 0], [0, 1], [0, -1]], stands as usize) };
    }
    let r = far as i64;
    ((-r..=r).flat_map(|a| (-r..=r).map(move |b| [a, b])).filter(|[a, b]| ((a * a + b * b) as f64).sqrt() <= far).collect(), 1)
}

impl Printer {
    /// `overhang` is the largest lean from the build direction in degrees.
    pub fn new(dims: [usize; 3], axis: usize, down: bool, overhang: f64) -> Result<Printer, String> {
        if !(0.0..=90.0).contains(&overhang) {
            return Err("the lowest angle that prints without supports is between 0°, flat on the bed, and 90°, upright".into());
        }
        if overhang > FLATTEST + 1e-9 {
            return Err(format!("walls lower than {:.0}° from the bed are taken as flat ones, which nothing holds up: enter {:.0}° or more, or choose Unrestricted if your printer does without supports at any angle", 90.0 - FLATTEST, 90.0 - FLATTEST));
        }
        let (around, stands) = holders(overhang);
        Ok(Printer { dims, axis, down, around, stands })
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

    /// The cells that can hold one of `layer`, and whether each is beside it.
    fn holds(&self, layer: usize, at: [usize; 2]) -> impl Iterator<Item = (usize, bool)> + '_ {
        let n = self.sizes().1;
        self.around.iter().filter_map(move |d| {
            let q = [0, 1].map(|a| at[a] as i64 + d[a]);
            (0..2).all(|a| q[a] >= 0 && q[a] < n[a] as i64).then(|| (self.cell(layer - 1, q.map(|v| v as usize)), *d != [0, 0]))
        })
    }

    /// The largest of what can hold a cell, and the norm by it. Those beside count as far as they stand on enough.
    fn held(&self, layer: usize, at: [usize; 2], density: &[f64], standing: &[f64]) -> (f64, f64) {
        let of = |(q, beside): (usize, bool)| if beside { standing[q] } else { density[q] }.max(0.0);
        let most = self.holds(layer, at).map(of).fold(0.0, f64::max);
        if most <= 0.0 {
            return (0.0, 0.0);
        }
        (most, self.holds(layer, at).map(|q| (of(q) / most).powf(POWER)).sum::<f64>().powf(1.0 / POWER))
    }

    pub fn print(&self, wanted: &[f64]) -> Print {
        let (layers, n) = self.sizes();
        let mut density: Vec<f64> = vec![0.0; wanted.len()];
        let mut slopes = vec![[0.0; 2]; wanted.len()];
        let mut runs: Vec<(Vec<f64>, Vec<[f64; 2]>)> = vec![(vec![0.0; wanted.len()], vec![[0.0; 2]; wanted.len()]); self.stands - 1];
        for layer in 0..layers {
            let standing = runs.last().map_or(&density, |r| &r.0);
            let done: Vec<(usize, f64, [f64; 2])> = (0..n[0] * n[1])
                .into_par_iter()
                .map(|i| {
                    let at = [i % n[0], i / n[0]];
                    let e = self.cell(layer, at);
                    if layer == 0 {
                        return (e, wanted[e], [1.0, 0.0]);
                    }
                    let (most, norm) = self.held(layer, at, &density, standing);
                    let (v, s) = smaller(wanted[e], most * norm);
                    (e, v, s)
                })
                .collect();
            done.into_iter().for_each(|(e, v, s)| (density[e], slopes[e]) = (v.max(0.0), s));
            for k in 0..runs.len() {
                for i in 0..n[0] * n[1] {
                    let at = [i % n[0], i / n[0]];
                    let e = self.cell(layer, at);
                    // the bed holds as well as any number of layers
                    let (v, s) = if layer == 0 {
                        (density[e], [1.0, 0.0])
                    } else {
                        let under = self.cell(layer - 1, at);
                        smaller(density[e], if k == 0 { density[under] } else { runs[k - 1].0[under] })
                    };
                    (runs[k].0[e], runs[k].1[e]) = (v, s);
                }
            }
        }
        Print { density, slopes, runs }
    }

    /// Slopes by the printed cells turned into slopes by the wanted ones.
    pub fn back(&self, p: &Print, by: &[f64]) -> Vec<f64> {
        let (layers, n) = self.sizes();
        let mut by = by.to_vec();
        let mut of: Vec<Vec<f64>> = vec![vec![0.0; by.len()]; p.runs.len()];
        let standing = p.runs.last().map_or(&p.density, |r| &r.0);
        for layer in (0..layers).rev() {
            for k in (0..of.len()).rev() {
                for i in 0..n[0] * n[1] {
                    let at = [i % n[0], i / n[0]];
                    let e = self.cell(layer, at);
                    let (g, s) = (of[k][e], p.runs[k].1[e]);
                    if g == 0.0 {
                        continue;
                    }
                    by[e] += g * s[0];
                    if layer > 0 {
                        let under = self.cell(layer - 1, at);
                        if k == 0 { by[under] += g * s[1] } else { of[k - 1][under] += g * s[1] }
                    }
                }
            }
            if layer == 0 {
                break;
            }
            for i in 0..n[0] * n[1] {
                let at = [i % n[0], i / n[0]];
                let e = self.cell(layer, at);
                let pull = by[e] * p.slopes[e][1];
                if pull == 0.0 {
                    continue;
                }
                let (most, norm) = self.held(layer, at, &p.density, standing);
                if most > 0.0 {
                    let last = of.len();
                    self.holds(layer, at).for_each(|(q, beside)| {
                        let stands = beside && last > 0;
                        let v = if stands { standing[q] } else { p.density[q] }.max(0.0);
                        let g = pull * (v / most / norm).powf(POWER - 1.0);
                        if stands { of[last - 1][q] += g } else { by[q] += g }
                    });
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
    // so many layers it takes to come one cell further out
    let deep = if far >= 1.0 { 1 } else { (1.0 / far - 1e-6).ceil().min(n[axis] as f64 + 1.0) as i64 };
    let reach = far.max(1.0) as i64;
    (0..solid.len())
        .filter(|e| {
            let at = [(e % n[0]) as i64, (e / n[0] % n[1]) as i64, (e / n[0] / n[1]) as i64];
            if !solid[*e] || at[axis] == plate {
                return false;
            }
            !(-reach..=reach).any(|a| {
                (-reach..=reach).any(|b| {
                    let beside = ((a * a + b * b) as f64).sqrt();
                    if beside > far.max(1.0) || beside > 0.0 && far < 1.0 / 60.0 {
                        return false;
                    }
                    (1..=if beside > 0.0 { deep } else { 1 }).all(|k| {
                        let mut q = at;
                        q[axis] -= up * k;
                        q[(axis + 1) % 3] += a;
                        q[(axis + 2) % 3] += b;
                        // beneath the plate there is nothing to ask for
                        (q[axis] - plate) * up < 0 || is(q)
                    })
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
        // 30° from upright are two layers for a cell: over the post, as thick as it is, one each side; and none at all upright
        assert_eq!(row(&Printer::new(n, 2, false, 30.0).unwrap().print(&table), 5), "...####...");
        assert_eq!(row(&Printer::new(n, 2, false, 0.0).unwrap().print(&table), 5), "....##....");
        // (lowest from the bed: 5° is refused with a reason, and so is what is no angle)
        assert!(Printer::new(n, 2, false, 85.0).err().unwrap().contains("Unrestricted") && [f64::NAN, -1.0, 91.0].iter().all(|a| Printer::new(n, 2, false, *a).is_err()));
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
        for (axis, down, angle) in [(2, false, 45.0), (0, true, 45.0), (1, false, 60.0), (2, false, 30.0), (0, true, 20.0), (1, false, 0.0), (2, true, 75.0)] {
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

    /// Every angle from upright to nearly flat: what is printed of cells thrown in at random holds itself by the other way to
    /// look at it, and of a cone that opens as wide as is allowed nothing falls off.
    #[test]
    fn what_is_printed_holds_itself_at_any_angle() {
        let n = [15, 15, 12];
        for lean in [0.0, 5.0, 15.0, 26.0, 27.0, 30.0, 44.0, 45.0, 55.0, 64.0, 70.0, 80.0] {
            for (axis, down) in [(2, false), (0, true)] {
                let p = Printer::new(n, axis, down, lean).unwrap();
                for seed in 0..3usize {
                    let w: Vec<f64> = (0..2700).map(|e| if (e * 7919 + seed * 104_729 + (e * e) % 1013) % 10 < 7 { 1.0 } else { 0.0 }).collect();
                    let s: Vec<bool> = p.print(&w).density.iter().map(|v| *v > 0.5).collect();
                    assert_eq!(unheld(&s, n, axis, if down { -1 } else { 1 }, lean).len(), 0, "{lean} {axis} {seed}");
                }
            }
            // a cone on its tip, 3 wide there: steps of whole cells no lower than the angle
            let out = |k: usize| { let t = lean.to_radians().tan(); if t >= 1.0 { k * t as usize } else { k / (1.0 / t.max(1e-9) - 1e-6).ceil() as usize } };
            let cone: Vec<f64> = (0..2700usize).map(|e| { let (i, j, k) = (e % 15, e / 15 % 15, e / 225); if i.abs_diff(7) + j.abs_diff(7) <= 1 + out(k) { 1.0 } else { 0.0 } }).collect();
            let kept = Printer::new(n, 2, false, lean).unwrap().print(&cone).density;
            let least = cone.iter().zip(&kept).filter(|c| *c.0 == 1.0).map(|c| *c.1).fold(1.0, f64::min);
            assert!(least > 0.85, "{lean}: {least}");
        }
    }
}
