//! Milling from one or more sides with a straight tool: what stays is what no tool reaches.
//!
//! A tool can stand where its whole disc is clear, on that layer and on all above it to the side
//! it comes from. It takes away what its disc covers. A cell stays that no side's tool takes.

use rayon::prelude::*;

/// Largest and smallest with slopes, as norms of this power.
const POWER: f64 = 40.0;

pub struct Mill {
    dims: [usize; 3],
    /// Axis a tool comes along, and whether from its high end.
    pub sides: Vec<(usize, bool)>,
    /// The cells of a tool's disc, across its axis.
    disc: Vec<[i64; 2]>,
}

/// What stays, with what is needed to turn slopes back.
pub struct Milled {
    pub density: Vec<f64>,
    wanted: Vec<f64>,
    /// Of each side: whether a tool can stand in each cell, and what it leaves.
    sides: Vec<[Vec<f64>; 2]>,
}

/// The `POWER`-norm of some values from 0 to about 1.
fn largest(values: impl Iterator<Item = f64> + Clone) -> f64 {
    let most = values.clone().fold(0.0, f64::max);
    if most <= 0.0 { 0.0 } else { most * values.map(|v| (v.max(0.0) / most).powf(POWER)).sum::<f64>().powf(1.0 / POWER) }
}

/// The slope of [`largest`] by one of its values.
fn share(v: f64, largest: f64) -> f64 {
    if v <= 0.0 || largest <= 0.0 { 0.0 } else { (v / largest).powf(POWER - 1.0) }
}

impl Mill {
    /// `radius` is the tool's, in cells.
    pub fn new(dims: [usize; 3], sides: &[(usize, bool)], radius: f64) -> Result<Mill, String> {
        if sides.is_empty() {
            return Err("milling needs a side the tool comes from".into());
        }
        if sides.iter().any(|s| s.0 > 2) {
            return Err("a tool comes along x, y or z".into());
        }
        if !(radius.is_finite() && radius >= 0.0) {
            return Err("the tool's radius must be 0 or more".into());
        }
        let r = radius as i64;
        let disc = (-r..=r).flat_map(|a| (-r..=r).map(move |b| [a, b])).filter(|[a, b]| ((a * a + b * b) as f64).sqrt() <= radius + 1e-9).collect();
        let mut sides = sides.to_vec();
        sides.sort_unstable();
        sides.dedup();
        Ok(Mill { dims, sides, disc })
    }

    fn sizes(&self, axis: usize) -> (usize, [usize; 2]) {
        (self.dims[axis], [self.dims[(axis + 1) % 3], self.dims[(axis + 2) % 3]])
    }

    /// The cell at a depth from the side a tool comes from.
    fn cell(&self, (axis, high): (usize, bool), depth: usize, [b, c]: [usize; 2]) -> usize {
        let mut at = [0; 3];
        at[axis] = if high { self.dims[axis] - 1 - depth } else { depth };
        at[(axis + 1) % 3] = b;
        at[(axis + 2) % 3] = c;
        (at[2] * self.dims[1] + at[1]) * self.dims[0] + at[0]
    }

    /// The places of a disc round one that are over the box; beyond it a tool is clear.
    fn disc(&self, n: [usize; 2], at: [usize; 2]) -> impl Iterator<Item = [usize; 2]> + Clone + '_ {
        self.disc.iter().filter_map(move |d| {
            let q = [0, 1].map(|a| at[a] as i64 + d[a]);
            (0..2).all(|a| q[a] >= 0 && q[a] < n[a] as i64).then(|| q.map(|v| v as usize))
        })
    }

    pub fn mill(&self, wanted: &[f64]) -> Milled {
        let sides: Vec<[Vec<f64>; 2]> = self
            .sides
            .iter()
            .map(|&side| {
                let (deep, n) = self.sizes(side.0);
                // in the way of a tool standing here: the column of discs down to this cell
                let columns: Vec<Vec<f64>> = (0..n[0] * n[1])
                    .into_par_iter()
                    .map(|i| {
                        let at = [i % n[0], i / n[0]];
                        let of = |d: usize| self.disc(n, at).map(move |q| wanted[self.cell(side, d, q)]);
                        let (mut most, mut sum) = (0.0f64, 0.0f64);
                        (0..deep)
                            .map(|d| {
                                let new = of(d).fold(most, f64::max);
                                if new > 0.0 {
                                    // the sum so far by the new largest
                                    sum = if most > 0.0 { sum * (most / new).powf(POWER) } else { 0.0 };
                                    sum += of(d).map(|v| (v.max(0.0) / new).powf(POWER)).sum::<f64>();
                                }
                                most = new;
                                if most > 0.0 { most * sum.powf(1.0 / POWER) } else { 0.0 }
                            })
                            .collect()
                    })
                    .collect();
                let mut stand = vec![0.0; wanted.len()];
                for (i, c) in columns.iter().enumerate() {
                    c.iter().enumerate().for_each(|(d, v)| stand[self.cell(side, d, [i % n[0], i / n[0]])] = *v);
                }
                // left standing: the clearest place a tool that covers this cell can be
                let mut left = vec![0.0; wanted.len()];
                let done: Vec<(usize, f64)> = (0..deep * n[0] * n[1])
                    .into_par_iter()
                    .map(|q| {
                        let (d, at) = (q / (n[0] * n[1]), [q % n[0], q / n[0] % n[1]]);
                        (self.cell(side, d, at), 1.0 - largest(self.disc(n, at).map(|p| 1.0 - stand[self.cell(side, d, p)])))
                    })
                    .collect();
                done.into_iter().for_each(|(e, v)| left[e] = v);
                [stand, left]
            })
            .collect();
        let density = (0..wanted.len()).into_par_iter().map(|e| (1.0 - largest(sides.iter().map(|s| 1.0 - s[1][e]))).clamp(0.0, 1.0)).collect();
        Milled { density, wanted: wanted.to_vec(), sides }
    }

    pub fn back(&self, m: &Milled, by: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; by.len()];
        let taken: Vec<f64> = (0..by.len()).map(|e| largest(m.sides.iter().map(|s| 1.0 - s[1][e]))).collect();
        for (&side, [stand, left]) in self.sides.iter().zip(&m.sides) {
            let (deep, n) = self.sizes(side.0);
            let mut pull = vec![0.0; by.len()];
            for d in 0..deep {
                for i in 0..n[0] * n[1] {
                    let at = [i % n[0], i / n[0]];
                    let e = self.cell(side, d, at);
                    let g = by[e] * share(1.0 - left[e], taken[e]);
                    // where all is taken or left the value is held at 0 or 1 and does not move
                    if g == 0.0 || !(0.0..=1.0).contains(&(1.0 - taken[e])) {
                        continue;
                    }
                    for p in self.disc(n, at).map(|p| self.cell(side, d, p)) {
                        pull[p] += g * share(1.0 - stand[p], 1.0 - left[e]);
                    }
                }
            }
            let columns: Vec<Vec<(usize, f64)>> = (0..n[0] * n[1])
                .into_par_iter()
                .map(|i| {
                    let at = [i % n[0], i / n[0]];
                    let mut some = Vec::new();
                    // a cell is in the way at its own depth and all below: gathered from the bottom,
                    // each part by its own largest
                    for d in 0..deep {
                        for q in self.disc(n, at).map(|q| self.cell(side, d, q)) {
                            let v = m.wanted[q];
                            let g: f64 = (d..deep).map(|b| self.cell(side, b, at)).filter(|b| pull[*b] != 0.0).map(|b| pull[b] * share(v, stand[b])).sum();
                            if g != 0.0 {
                                some.push((q, g));
                            }
                        }
                    }
                    some
                })
                .collect();
            columns.into_iter().flatten().for_each(|(q, g)| out[q] += g);
        }
        out
    }

    /// The exact thing for a finished shape: all that no tool reaches is solid.
    pub fn leave(&self, solid: &[bool]) -> Vec<bool> {
        let mut out = vec![true; solid.len()];
        for &side in &self.sides {
            let (deep, n) = self.sizes(side.0);
            let mut blocked = vec![false; n[0] * n[1]];
            for d in 0..deep {
                (0..n[0] * n[1]).for_each(|i| blocked[i] |= self.disc(n, [i % n[0], i / n[0]]).any(|q| solid[self.cell(side, d, q)]));
                for i in 0..n[0] * n[1] {
                    let at = [i % n[0], i / n[0]];
                    if self.disc(n, at).any(|q| !blocked[q[1] * n[0] + q[0]]) {
                        out[self.cell(side, d, at)] = false;
                    }
                }
            }
        }
        out
    }
}

/// Empty cells of `part` that no straight tool of `radius` cells reaches from any of `sides`, by
/// trying every place of the tool one by one on the finished shape.
pub fn unreached(solid: &[bool], part: &[bool], n: [usize; 3], sides: &[(usize, bool)], radius: f64) -> Vec<usize> {
    let at = |e: usize| [(e % n[0]) as i64, (e / n[0] % n[1]) as i64, (e / n[0] / n[1]) as i64];
    let r = radius as i64;
    let is = |q: [i64; 3]| solid[((q[2] as usize) * n[1] + q[1] as usize) * n[0] + q[0] as usize];
    let inside = |q: [i64; 3]| (0..3).all(|a| q[a] >= 0 && q[a] < n[a] as i64);
    (0..solid.len())
        .into_par_iter()
        .filter(|e| part[*e] && !solid[*e])
        .filter(|e| {
            let c = at(*e);
            !sides.iter().any(|&(axis, high)| {
                let (b1, b2) = ((axis + 1) % 3, (axis + 2) % 3);
                let across = |q: [i64; 3], a: i64, b: i64| { let mut q = q; q[b1] += a; q[b2] += b; q };
                let disc = || (-r..=r).flat_map(move |a| (-r..=r).map(move |b| (a, b))).filter(|(a, b)| ((a * a + b * b) as f64).sqrt() <= radius + 1e-9);
                disc().map(|(a, b)| across(c, a, b)).filter(|t| inside(*t)).any(|t| {
                    let way: Vec<i64> = if high { (c[axis]..n[axis] as i64).collect() } else { (0..=c[axis]).collect() };
                    way.iter().all(|w| disc().all(|(a, b)| { let mut q = across(t, a, b); q[axis] = *w; !inside(q) || !is(q) }))
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bar across, 2 up from the floor and 1 thick, in a box 7 wide and 5 high.
    #[test]
    fn nothing_is_taken_from_under_a_bar() {
        let n = [7, 1, 5];
        let bar: Vec<bool> = (0..35).map(|e| e / 7 == 2 && (2..5).contains(&(e % 7))).collect();
        let rows = |s: &[bool]| (0..5).rev().map(|k| (0..7).map(|i| if s[k * 7 + i] { '#' } else { '.' }).collect::<String>()).collect::<Vec<_>>();
        let top = Mill::new(n, &[(2, true)], 0.0).unwrap();
        assert_eq!(rows(&top.leave(&bar)), [".......", ".......", "..###..", "..###..", "..###.."]);
        assert_eq!(rows(&Mill::new(n, &[(2, true), (2, false)], 0.0).unwrap().leave(&bar)), rows(&bar));
        // the smooth one says the same
        let w: Vec<f64> = bar.iter().map(|b| *b as u8 as f64).collect();
        assert_eq!(top.mill(&w).density.iter().map(|v| *v > 0.5).collect::<Vec<_>>(), top.leave(&bar));
        assert_eq!(unreached(&bar, &[true; 35], n, &[(2, true)], 0.0), [2, 3, 4, 9, 10, 11]);
        assert!(unreached(&top.leave(&bar), &[true; 35], n, &[(2, true)], 0.0).is_empty());
        assert!(Mill::new(n, &[], 0.0).is_err() && Mill::new(n, &[(2, true)], f64::NAN).is_err() && Mill::new(n, &[(4, true)], 1.0).is_err());
    }

    /// A slot 2 wide between two walls takes a tool of radius 0 but not one of 2 cells, 5 across.
    #[test]
    fn a_slot_is_only_there_for_a_tool_that_fits() {
        let n = [12, 6, 4];
        let walls: Vec<bool> = (0..288).map(|e| (3..5).contains(&(e % 12)) || (7..9).contains(&(e % 12))).collect();
        let empty = |r: f64| { let s = Mill::new(n, &[(2, true)], r).unwrap().leave(&walls); assert!(unreached(&s, &[true; 288], n, &[(2, true)], r).is_empty()); !s[24 + 5] };
        assert!(empty(0.0) && !empty(2.0));
    }

    #[test]
    fn slopes_of_milling_agree_with_differences() {
        let n = [6, 5, 5];
        let x: Vec<f64> = (0..150).map(|e| 0.05 + 0.8 * ((e * 37 % 101) as f64 / 101.0)).collect();
        let w: Vec<f64> = (0..150).map(|e| ((e * 53 % 97) as f64 / 97.0) - 0.4).collect();
        for (sides, r) in [(vec![(2, true)], 0.0), (vec![(2, true), (2, false)], 1.0), (vec![(0, false), (1, true), (2, true)], 1.5)] {
            let m = Mill::new(n, &sides, r).unwrap();
            let of = |x: &[f64]| m.mill(x).density.iter().zip(&w).map(|(a, b)| a * b).sum::<f64>();
            let g = m.back(&m.mill(&x), &w);
            for e in (0..150).step_by(7) {
                let at = |by: f64| { let mut x = x.clone(); x[e] += by; of(&x) };
                let by = (at(1e-6) - at(-1e-6)) / 2e-6;
                assert!((by - g[e]).abs() < 1e-5, "{sides:?} {r} {e}: {by} {}", g[e]);
            }
        }
    }
}
