//! From what the optimiser moves to what is there: a density filter with its radius in mm, and
//! three steps from it to nearly full or empty: thinned, as designed, and thickened.
//!
//! The thinned design has to carry the loads, so what is designed keeps a smallest size (Wang,
//! Lazarov, Sigmund 2011): where the filtered field reaches [`THIN`], it cannot fall below
//! [`EVEN`] within 0.2538 of the filter's radius, for a cone filter in space. So there is a ball
//! of 0.507 of the radius round every place the thinned design needs, whatever the field; full
//! members come out thicker, see `PLATE` in lib.rs.

use super::same::Same;
use rayon::prelude::*;

/// Where the thinned design starts, and the design itself.
pub const THIN: f64 = 0.75;
pub const EVEN: f64 = 0.5;

pub struct Filter {
    dims: [usize; 3],
    reach: usize,
    /// The box with room for the filter all round.
    wide: [usize; 3],
    /// Rows of the cone: layers and rows away, and its weights along x.
    rows: Vec<([usize; 2], Vec<f64>)>,
    /// What surrounds the cells that can change: 1 for solid.
    fixed: Vec<f64>,
}

impl Filter {
    /// `around` says what each place outside the box or not to be designed counts as; it is
    /// asked for (i, j, k) from `-reach`.
    pub fn new(dims: [usize; 3], radius: f64, around: impl Fn([i64; 3]) -> f64 + Sync) -> Filter {
        Filter::weighted(dims, radius, |far| (radius - far).max(0.0), around)
    }

    /// All cells within a ball counting the same, with nothing round the box.
    pub fn ball(dims: [usize; 3], radius: f64) -> Filter {
        Filter::weighted(dims, radius, |far| (far < radius) as u8 as f64, |_| 0.0)
    }

    fn weighted(dims: [usize; 3], radius: f64, weight: impl Fn(f64) -> f64, around: impl Fn([i64; 3]) -> f64 + Sync) -> Filter {
        let reach = (radius.ceil() as usize).max(1) - 1;
        let wide = dims.map(|n| n + 2 * reach);
        let span = 2 * reach + 1;
        let off = |n: usize| (n as f64 - reach as f64).powi(2);
        let mut rows: Vec<([usize; 2], Vec<f64>)> = Vec::new();
        for k in 0..span {
            for j in 0..span {
                let w: Vec<f64> = (0..span).map(|i| weight((off(i) + off(j) + off(k)).sqrt())).collect();
                if w.iter().any(|w| *w > 0.0) {
                    rows.push(([k, j], w));
                }
            }
        }
        let all: f64 = rows.iter().flat_map(|r| &r.1).sum();
        rows.iter_mut().flat_map(|r| &mut r.1).for_each(|w| *w /= all);
        let r = reach as i64;
        let fixed = (0..wide[0] * wide[1] * wide[2]).into_par_iter().map(|e| around([(e % wide[0]) as i64 - r, (e / wide[0] % wide[1]) as i64 - r, (e / wide[0] / wide[1]) as i64 - r])).collect();
        Filter { dims, reach, wide, rows, fixed }
    }

    /// Looks only across the axis, as if everything went on for ever along it: for what is the
    /// same all the way through a plate, whose faces are no edges of its members.
    pub fn through(&mut self, axis: usize) {
        let (span, r) = (2 * self.reach + 1, self.reach);
        let mut flat = vec![0.0; span * span * span];
        for ([k, j], w) in &self.rows {
            for (i, w) in w.iter().enumerate() {
                let mut at = [i, *j, *k];
                at[axis] = r;
                flat[(at[2] * span + at[1]) * span + at[0]] += w;
            }
        }
        self.rows = flat.chunks(span).enumerate().filter(|(_, w)| w.iter().any(|w| *w > 0.0)).map(|(e, w)| ([e / span, e % span], w.to_vec())).collect();
    }

    /// From now on this cell of the box counts as full, not as one to be designed.
    pub fn keep(&mut self, [i, j, k]: [usize; 3]) {
        let at = self.within([i, j, k]);
        self.fixed[at] = 1.0;
    }

    /// The box of cells within the wide one.
    fn within(&self, [i, j, k]: [usize; 3]) -> usize {
        ((k + self.reach) * self.wide[1] + j + self.reach) * self.wide[0] + i + self.reach
    }

    /// The weighted mean round each cell. `x` fills the cells for which `design` is set; with
    /// `alone` nothing else counts, which is what a change of `x` changes.
    fn mean(&self, x: &[f64], design: &[bool], alone: bool) -> Vec<f64> {
        let [nx, ny, nz] = self.dims;
        let mut all = if alone { vec![0.0; self.fixed.len()] } else { self.fixed.clone() };
        for k in 0..nz {
            for j in 0..ny {
                let (e, w) = ((k * ny + j) * nx, self.within([0, j, k]));
                for i in 0..nx {
                    if design[e + i] {
                        all[w + i] = x[e + i];
                    }
                }
            }
        }
        let mut out = vec![0.0; nx * ny * nz];
        out.par_chunks_mut(nx * ny).enumerate().for_each(|(k, layer)| {
            for (j, row) in layer.chunks_mut(nx).enumerate() {
                for ([dk, dj], w) in &self.rows {
                    let from = ((k + dk) * self.wide[1] + j + dj) * self.wide[0];
                    for (di, w) in w.iter().enumerate().filter(|w| *w.1 > 0.0) {
                        for (o, v) in row.iter_mut().zip(&all[from + di..]) {
                            *o += w * v;
                        }
                    }
                }
            }
        });
        out
    }

    pub fn apply(&self, x: &[f64], design: &[bool]) -> Vec<f64> {
        self.mean(x, design, false)
    }

    /// From what each filtered value changes a figure by, to what each `x` does. The cone is
    /// the same both ways.
    pub fn back(&self, g: &[f64], design: &[bool]) -> Vec<f64> {
        let inside = vec![true; g.len()];
        let mut out = self.mean(g, &inside, true);
        out.iter_mut().zip(design).filter(|d| !d.1).for_each(|d| *d.0 = 0.0);
        out
    }
}

/// A smooth step from 0 to 1 at `at`, the sharper the larger `beta`, and its slope.
pub fn step(v: f64, beta: f64, at: f64) -> (f64, f64) {
    let all = (beta * at).same_tanh() + (beta * (1.0 - at)).same_tanh();
    let t = (beta * (v - at)).same_tanh();
    (((beta * at).same_tanh() + t) / all, beta * (1.0 - t * t) / all)
}
