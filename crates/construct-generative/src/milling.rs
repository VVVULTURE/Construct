//! Milling with a straight tool from one or more directions: what stays is what no tool reaches.
//!
//! A tool can stand where its whole disc is clear, there and all the way out to the side it comes from. It takes away
//! what its disc covers. A cell stays that no direction's tool takes. A direction goes from cell to cell by whole steps,
//! so a tilted one is exact on the cells as well; what is only reached from between the directions given stays.

use super::same::Same;
use rayon::prelude::*;

/// Largest and smallest with slopes, as norms of this power.
const POWER: f64 = 40.0;
/// A tilted tool is taken to be this wide at least (cells, radius), or it would slip through between two cells that meet
/// at an edge.
const TILTED: f64 = 0.72;

/// A direction a tool comes from.
struct Way {
    /// From a cell to the next one further out.
    step: [i64; 3],
    /// The cells it covers between a place and the next one out, from that place.
    disc: Vec<[i64; 3]>,
    /// All cells, each after the one further out, in lines along the way.
    lines: Vec<Line>,
}

struct Line {
    /// The outermost cell, and how many there are.
    first: usize,
    long: usize,
    /// What a tilted tool still covers of the box when its middle is outside already: for each place from the outermost in.
    /// Empty for those that cover none.
    rim: Vec<Vec<usize>>,
}

/// Goes on in a line: what is in the way so far, as its largest and a sum by that.
#[derive(Clone, Copy, Default)]
struct So {
    most: f64,
    sum: f64,
}

impl So {
    fn on(&mut self, of: impl Iterator<Item = f64> + Clone) -> f64 {
        let new = of.clone().fold(self.most, f64::max);
        if new > 0.0 {
            // the sum so far by the new largest
            self.sum = if self.most > 0.0 { self.sum * (self.most / new).same_powf(POWER) } else { 0.0 };
            self.sum += of.map(|v| (v.max(0.0) / new).same_powf(POWER)).sum::<f64>();
        }
        self.most = new;
        if new > 0.0 { new * self.sum.same_powf(1.0 / POWER) } else { 0.0 }
    }
}

pub struct Mill {
    dims: [usize; 3],
    ways: Vec<Way>,
}

/// What stays, with what is needed to turn slopes back.
pub struct Milled {
    pub density: Vec<f64>,
    wanted: Vec<f64>,
    /// Of each direction: whether a tool can stand in each cell, and what it leaves.
    ways: Vec<[Vec<f64>; 2]>,
}

/// The `POWER`-norm of some values from 0 to about 1.
fn largest(values: impl Iterator<Item = f64> + Clone) -> f64 {
    let most = values.clone().fold(0.0, f64::max);
    if most <= 0.0 { 0.0 } else { most * values.map(|v| (v.max(0.0) / most).same_powf(POWER)).sum::<f64>().same_powf(1.0 / POWER) }
}

/// The slope of [`largest`] by one of its values.
fn share(v: f64, largest: f64) -> f64 {
    if v <= 0.0 || largest <= 0.0 { 0.0 } else { (v / largest).same_powf(POWER - 1.0) }
}

/// The directions from which a tool comes that turns round an axis: every 22.5 or 26.6 degrees.
pub fn round(axis: usize) -> Vec<[i64; 3]> {
    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
    let quarter = [[1, 0], [2, 1], [1, 1], [1, 2]];
    let all = (0..4).flat_map(|q| quarter.iter().map(move |[x, y]| match q { 0 => [*x, *y], 1 => [-y, *x], 2 => [-x, -y], _ => [*y, -x] }));
    all.map(|[x, y]| { let mut d = [0; 3]; (d[b], d[c]) = (x, y); d }).collect()
}

/// The directions from which a tool comes that can be tilted any way: to the faces, edges and corners of a cube.
pub fn all_round() -> Vec<[i64; 3]> {
    (0..27).map(|q| [q % 3 - 1, q / 3 % 3 - 1, q / 9 - 1]).filter(|d| *d != [0; 3]).collect()
}

/// Square of the distance of a cell from the line through 0 along `step`, and how far along it lies, both times the step's
/// length squared.
fn beside(q: [i64; 3], step: [i64; 3]) -> (i64, i64) {
    let dot = |a: [i64; 3], b: [i64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (on, long) = (dot(q, step), dot(step, step));
    (dot(q, q) * long - on * on, on)
}

impl Mill {
    /// `radius` is the tool's, in cells.
    pub fn new(dims: [usize; 3], from: &[[i64; 3]], radius: f64) -> Result<Mill, String> {
        if from.is_empty() {
            return Err("milling needs a side the tool comes from".into());
        }
        if from.iter().any(|s| *s == [0; 3] || s.iter().any(|v| v.abs() > 3)) {
            return Err("a tool comes along x, y or z, or tilted between them".into());
        }
        if !(radius.is_finite() && radius >= 0.0) {
            return Err("the tool's radius must be 0 or more".into());
        }
        let mut from = from.to_vec();
        from.sort_unstable();
        from.dedup();
        let ways = from.into_iter().map(|step| { let disc = disc(step, radius); Way { step, lines: lines(dims, step, &disc), disc } }).collect();
        Ok(Mill { dims, ways })
    }

    fn at(&self, e: usize) -> [i64; 3] {
        [(e % self.dims[0]) as i64, (e / self.dims[0] % self.dims[1]) as i64, (e / self.dims[0] / self.dims[1]) as i64]
    }

    /// The cell so far from another, if it is in the box; beyond that a tool is clear.
    fn off(&self, at: [i64; 3], d: [i64; 3], times: i64) -> Option<usize> {
        let q = [0, 1, 2].map(|a| at[a] + times * d[a]);
        (0..3).all(|a| q[a] >= 0 && q[a] < self.dims[a] as i64).then(|| ((q[2] as usize) * self.dims[1] + q[1] as usize) * self.dims[0] + q[0] as usize)
    }

    /// What a tool that stands in a cell covers there.
    fn covers<'a>(&'a self, w: &'a Way, e: usize) -> impl Iterator<Item = usize> + Clone + 'a {
        let at = self.at(e);
        w.disc.iter().filter_map(move |d| self.off(at, *d, 1))
    }

    /// Where a tool stands that covers a cell.
    fn over<'a>(&'a self, w: &'a Way, e: usize) -> impl Iterator<Item = usize> + Clone + 'a {
        let at = self.at(e);
        w.disc.iter().filter_map(move |d| self.off(at, *d, -1))
    }

    /// The cells of a line, from the outermost in.
    fn line<'a>(&'a self, w: &'a Way, l: &Line) -> impl DoubleEndedIterator<Item = usize> + 'a {
        let by = (w.step[2] * self.dims[1] as i64 + w.step[1]) * self.dims[0] as i64 + w.step[0];
        let first = l.first as i64;
        (0..l.long as i64).map(move |k| (first - k * by) as usize)
    }

    pub fn mill(&self, wanted: &[f64]) -> Milled {
        let ways: Vec<[Vec<f64>; 2]> = self
            .ways
            .iter()
            .map(|w| {
                // in the way of a tool standing here: all that its disc covers from here out
                let columns: Vec<Vec<f64>> = w
                    .lines
                    .par_iter()
                    .map(|l| {
                        let mut so = So::default();
                        for r in &l.rim {
                            so.on(r.iter().map(|q| wanted[*q]));
                        }
                        self.line(w, l).map(|e| so.on(self.covers(w, e).map(|q| wanted[q]))).collect()
                    })
                    .collect();
                let mut stand = vec![0.0; wanted.len()];
                for (l, c) in w.lines.iter().zip(&columns) {
                    self.line(w, l).zip(c).for_each(|(e, v)| stand[e] = *v);
                }
                // left standing: the clearest place a tool that covers this cell can be
                let left = (0..wanted.len()).into_par_iter().map(|e| 1.0 - largest(self.over(w, e).map(|p| 1.0 - stand[p]))).collect();
                [stand, left]
            })
            .collect();
        let density = (0..wanted.len()).into_par_iter().map(|e| (1.0 - largest(ways.iter().map(|s| 1.0 - s[1][e]))).clamp(0.0, 1.0)).collect();
        Milled { density, wanted: wanted.to_vec(), ways }
    }

    pub fn back(&self, m: &Milled, by: &[f64]) -> Vec<f64> {
        let mut out = vec![0.0; by.len()];
        let taken: Vec<f64> = (0..by.len()).into_par_iter().map(|e| largest(m.ways.iter().map(|s| 1.0 - s[1][e]))).collect();
        for (w, [stand, left]) in self.ways.iter().zip(&m.ways) {
            // where all is taken or left the value is held at 0 or 1 and does not move
            let of: Vec<f64> = (0..by.len()).into_par_iter().map(|e| if (0.0..=1.0).contains(&(1.0 - taken[e])) { by[e] * share(1.0 - left[e], taken[e]) } else { 0.0 }).collect();
            let mut pull: Vec<f64> = (0..by.len()).into_par_iter().map(|p| self.covers(w, p).filter(|e| of[*e] != 0.0).map(|e| of[e] * share(1.0 - stand[p], 1.0 - left[e])).sum()).collect();
            // what is in the way further out is in the way of all further in: gathered from the innermost
            let gathered: Vec<Vec<f64>> = w
                .lines
                .par_iter()
                .map(|l| {
                    let mut sum = 0.0;
                    let mut inner = 0.0;
                    self.line(w, l)
                        .rev()
                        .map(|e| {
                            sum = pull[e] + sum * share(stand[e], inner);
                            inner = stand[e];
                            sum
                        })
                        .collect()
                })
                .collect();
            for (l, c) in w.lines.iter().zip(&gathered) {
                self.line(w, l).rev().zip(c).for_each(|(e, v)| pull[e] = *v);
                // and on, where only its rim is in the box
                let mut so = So::default();
                let at: Vec<f64> = l.rim.iter().map(|r| so.on(r.iter().map(|q| m.wanted[*q]))).collect();
                let (mut sum, mut inner) = (pull[l.first], stand[l.first]);
                for (r, v) in l.rim.iter().zip(&at).rev() {
                    (sum, inner) = (sum * share(*v, inner), *v);
                    if sum == 0.0 {
                        break;
                    }
                    r.iter().for_each(|q| out[*q] += sum * share(m.wanted[*q], *v));
                }
            }
            out.par_iter_mut().enumerate().for_each(|(q, o)| *o += self.over(w, q).filter(|p| pull[*p] != 0.0).map(|p| pull[p] * share(m.wanted[q], stand[p])).sum::<f64>());
        }
        out
    }

    /// How far a tool that reaches each place stays off a shape, for a field that is negative within it: the tool's own
    /// widest way in. Where that is negative none reaches.
    pub fn open(&self, shape: &[f32]) -> Vec<f32> {
        let mut out = vec![f32::NEG_INFINITY; shape.len()];
        for w in &self.ways {
            let columns: Vec<Vec<f32>> = w
                .lines
                .par_iter()
                .map(|l| {
                    let mut least = l.rim.iter().flatten().map(|q| shape[*q]).fold(f32::INFINITY, f32::min);
                    self.line(w, l).map(|e| { least = self.covers(w, e).map(|q| shape[q]).fold(least, f32::min); least }).collect()
                })
                .collect();
            let mut stand = vec![0.0; shape.len()];
            for (l, c) in w.lines.iter().zip(&columns) {
                self.line(w, l).zip(c).for_each(|(e, v)| stand[e] = *v);
            }
            out.par_iter_mut().enumerate().for_each(|(e, o)| *o = self.over(w, e).map(|p| stand[p]).fold(*o, f32::max));
        }
        out
    }

    /// The exact thing for a finished shape: all that no tool reaches is solid.
    pub fn leave(&self, solid: &[bool]) -> Vec<bool> {
        let mut out = vec![true; solid.len()];
        for w in &self.ways {
            let clear = |l: &Line| if l.rim.iter().flatten().any(|q| solid[*q]) { 0 } else { self.line(w, l).take_while(|e| !self.covers(w, *e).any(|q| solid[q])).count() };
            let deep: Vec<usize> = w.lines.par_iter().map(clear).collect();
            let mut stands = vec![false; solid.len()];
            for (l, deep) in w.lines.iter().zip(deep) {
                self.line(w, l).take(deep).for_each(|e| stands[e] = true);
            }
            out.par_iter_mut().enumerate().filter(|(_, o)| **o).for_each(|(e, o)| *o = !self.over(w, e).any(|p| stands[p]));
        }
        out
    }
}

fn disc(step: [i64; 3], radius: f64) -> Vec<[i64; 3]> {
    let straight = step.iter().filter(|v| **v != 0).count() == 1;
    let radius = if straight { radius } else { radius.max(TILTED) };
    let long = step.iter().map(|v| v * v).sum::<i64>();
    let r = (radius + (long as f64).sqrt()).ceil() as i64;
    let all = (0..(2 * r + 1).pow(3)).map(|q| [q % (2 * r + 1) - r, q / (2 * r + 1) % (2 * r + 1) - r, q / (2 * r + 1).pow(2) - r]);
    all.filter(|q| { let (far, on) = beside(*q, step); on >= 0 && on < long && (far as f64 / long as f64).sqrt() <= radius + 1e-9 }).collect()
}

fn lines(n: [usize; 3], step: [i64; 3], disc: &[[i64; 3]]) -> Vec<Line> {
    let inside = |q: [i64; 3]| (0..3).all(|a| q[a] >= 0 && q[a] < n[a] as i64);
    (0..n[0] * n[1] * n[2])
        .into_par_iter()
        .filter_map(|e| {
            let at = [(e % n[0]) as i64, (e / n[0] % n[1]) as i64, (e / n[0] / n[1]) as i64];
            let off = |k: i64| [0, 1, 2].map(|a| at[a] - k * step[a]);
            (!inside(off(-1))).then(|| {
                let straight = step.iter().filter(|v| **v != 0).count() == 1;
                let wide = disc.iter().flatten().map(|v| v.abs()).max().unwrap_or(0);
                let mut rim: Vec<Vec<usize>> = (1..=if straight { 0 } else { 2 * wide + 1 })
                    .rev()
                    .map(|k| {
                        let c = off(-k);
                        let all = disc.iter().map(|d| [0, 1, 2].map(|a| c[a] + d[a])).filter(|q| inside(*q));
                        all.map(|q| ((q[2] as usize) * n[1] + q[1] as usize) * n[0] + q[0] as usize).collect()
                    })
                    .collect();
                if rim.iter().all(|r: &Vec<usize>| r.is_empty()) {
                    rim.clear();
                }
                Line { first: e, long: (0..).take_while(|k| inside(off(*k))).count(), rim }
            })
        })
        .collect()
}

/// Empty cells of `part` that no straight tool of `radius` cells reaches from any of the directions.
pub fn unreached(solid: &[bool], part: &[bool], n: [usize; 3], from: &[[i64; 3]], radius: f64) -> Vec<usize> {
    let mut left: Vec<bool> = solid.iter().zip(part).map(|(s, p)| *p && !s).collect();
    // one direction at a time: what each needs is large
    for step in from {
        if let Ok(m) = Mill::new(n, &[*step], radius) {
            left.iter_mut().zip(m.leave(solid)).for_each(|(l, s)| *l &= s);
        }
    }
    (0..left.len()).filter(|e| left[*e]).collect()
}

/// The same by trying every place of the tool one by one: whether all is clear in the endless cylinder out from there.
#[cfg(test)]
pub fn unreached_by_trying(solid: &[bool], part: &[bool], n: [usize; 3], from: &[[i64; 3]], radius: f64) -> Vec<usize> {
    let mut left: Vec<usize> = (0..solid.len()).filter(|e| part[*e] && !solid[*e]).collect();
    for step in from {
        let straight = step.iter().filter(|v| **v != 0).count() == 1;
        let long = step.iter().map(|v| v * v).sum::<i64>();
        let r = (if straight { radius } else { radius.max(TILTED) } + 1e-9).powi(2) * long as f64;
        let reach = radius.max(1.0).ceil() as i64 + 1;
        let place = |e: usize| [(e % n[0]) as i64, (e / n[0] % n[1]) as i64, (e / n[0] / n[1]) as i64];
        // a cell of the shape is in the way of all places that have it ahead and near enough
        let clear: Vec<bool> = (0..solid.len())
            .into_par_iter()
            .map(|t| {
                let c = place(t);
                // slice by slice across the longest part of the way
                let a = (0..3).max_by_key(|a| (step[*a].abs(), *a)).unwrap();
                let (u, w) = ((a + 1) % 3, (a + 2) % 3);
                let end = if step[a] > 0 { n[a] as i64 - 1 - c[a] } else { c[a] };
                (-reach..=end).all(|k| {
                    let ka = k * step[a].signum();
                    let mid = |b: usize| (ka * step[b]) as f64 / step[a] as f64;
                    let span = |b: usize| { let m = mid(b); let far = (reach as f64) * (long as f64).sqrt() / step[a].abs() as f64; ((m - far).floor() as i64)..=((m + far).ceil() as i64) };
                    span(u).all(|x| span(w).all(|y| {
                        let mut d = [0; 3];
                        (d[a], d[u], d[w]) = (ka, x, y);
                        let q = [0, 1, 2].map(|b| c[b] + d[b]);
                        let (far, on) = beside(d, *step);
                        !(0..3).all(|b| q[b] >= 0 && q[b] < n[b] as i64) || on < 0 || far as f64 > r || !solid[((q[2] as usize) * n[1] + q[1] as usize) * n[0] + q[0] as usize]
                    }))
                })
            })
            .collect();
        let disc = disc(*step, radius);
        left.retain(|e| {
            let c = place(*e);
            !disc.iter().any(|d| {
                let t = [0, 1, 2].map(|b| c[b] - d[b]);
                (0..3).all(|b| t[b] >= 0 && t[b] < n[b] as i64) && clear[((t[2] as usize) * n[1] + t[1] as usize) * n[0] + t[0] as usize]
            })
        });
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: [i64; 3] = [0, 0, 1];
    const DOWN: [i64; 3] = [0, 0, -1];

    /// A bar across, 2 up from the floor and 1 thick, in a box 7 wide and 5 high.
    #[test]
    fn nothing_is_taken_from_under_a_bar() {
        let n = [7, 1, 5];
        let bar: Vec<bool> = (0..35).map(|e| e / 7 == 2 && (2..5).contains(&(e % 7))).collect();
        let rows = |s: &[bool]| (0..5).rev().map(|k| (0..7).map(|i| if s[k * 7 + i] { '#' } else { '.' }).collect::<String>()).collect::<Vec<_>>();
        let top = Mill::new(n, &[UP], 0.0).unwrap();
        assert_eq!(rows(&top.leave(&bar)), [".......", ".......", "..###..", "..###..", "..###.."]);
        assert_eq!(rows(&Mill::new(n, &[UP, DOWN], 0.0).unwrap().leave(&bar)), rows(&bar));
        // the smooth one says the same
        let w: Vec<f64> = bar.iter().map(|b| *b as u8 as f64).collect();
        assert_eq!(top.mill(&w).density.iter().map(|v| *v > 0.5).collect::<Vec<_>>(), top.leave(&bar));
        assert_eq!(unreached(&bar, &[true; 35], n, &[UP], 0.0), [2, 3, 4, 9, 10, 11]);
        assert!(unreached(&top.leave(&bar), &[true; 35], n, &[UP], 0.0).is_empty());
        assert!(Mill::new(n, &[], 0.0).is_err() && Mill::new(n, &[UP], f64::NAN).is_err() && Mill::new(n, &[[0; 3]], 1.0).is_err());
    }

    /// A slot 2 wide between two walls takes a tool of radius 0 but not one of 2 cells, 5 across.
    #[test]
    fn a_slot_is_only_there_for_a_tool_that_fits() {
        let n = [12, 6, 4];
        let walls: Vec<bool> = (0..288).map(|e| (3..5).contains(&(e % 12)) || (7..9).contains(&(e % 12))).collect();
        let empty = |r: f64| { let s = Mill::new(n, &[UP], r).unwrap().leave(&walls); assert!(unreached(&s, &[true; 288], n, &[UP], r).is_empty()); !s[24 + 5] };
        assert!(empty(0.0) && !empty(2.0));
    }

    #[test]
    fn slopes_of_milling_agree_with_differences() {
        let n = [6, 5, 5];
        let x: Vec<f64> = (0..150).map(|e| 0.05 + 0.8 * ((e * 37 % 101) as f64 / 101.0)).collect();
        let w: Vec<f64> = (0..150).map(|e| ((e * 53 % 97) as f64 / 97.0) - 0.4).collect();
        for (sides, r) in [(vec![UP], 0.0), (vec![UP, DOWN], 1.0), (vec![[1, 0, 1], [-1, 2, 0]], 0.0), (vec![[1, 1, 1], [0, -1, 1], UP], 1.3), (vec![[-1, 0, 0], [0, 1, 0], UP], 1.5)] {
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

    /// Under a roof that leans over a floor: from above nothing beneath it is reached, tilted by 45 degrees what lies in the
    /// open that way is, and from all round everything but the middle of a closed box.
    #[test]
    fn a_tilted_tool_reaches_under() {
        let n = [12, 5, 8];
        let id = |i: usize, j: usize, k: usize| (k * 5 + j) * 12 + i;
        // a wall at the left with a roof 5 long, 5 over the floor
        let mut s = vec![false; 480];
        for j in 0..5 { for k in 0..8 { s[id(0, j, k)] = true; } for i in 0..6 { s[id(i, j, 7)] = true; } }
        let part = vec![true; 480];
        let from = |d: &[[i64; 3]], r: f64| { let l = Mill::new(n, d, r).unwrap().leave(&s); let u = unreached_by_trying(&s, &part, n, d, r); assert_eq!(unreached(&s, &part, n, d, r), u); assert_eq!((0..480).filter(|e| l[*e] && !s[*e]).collect::<Vec<_>>(), u, "{d:?} {r}"); u };
        // straight down: all that is under the roof, 5 wide, 5 deep, 7 high
        assert_eq!(from(&[UP], 0.0).len(), 5 * 5 * 7);
        // coming in at 45 degrees from the open side it passes the roof's edge from (6, 6) down to (1, 1), and touches (1, 2)
        let u = from(&[[1, 0, 1]], 0.0);
        assert!(u.contains(&id(1, 2, 6)) && u.contains(&id(1, 2, 3)) && !u.contains(&id(1, 2, 1)) && !u.contains(&id(5, 2, 1)) && !u.contains(&id(8, 2, 0)));
        // along x it gets everywhere
        assert!(from(&[[1, 0, 0]], 0.0).is_empty() && from(&round(1), 0.0).is_empty() && from(&all_round(), 1.0).is_empty());
        // a thicker tool is kept out of more, and a closed box from everywhere
        assert!(from(&[[1, 0, 1]], 2.0).len() > u.len());
        let shut: Vec<bool> = (0..480).map(|e| { let (i, j, k) = (e % 12, e / 12 % 5, e / 60); !((3..6).contains(&i) && (1..4).contains(&j) && (2..5).contains(&k)) }).collect();
        assert_eq!(unreached(&shut, &part, n, &all_round(), 0.0).len(), 27);
        assert_eq!((round(2).len(), all_round().len()), (16, 26));
        assert!(round(2).iter().all(|d| d[2] == 0 && round(2).contains(&d.map(|v| -v))));
    }

    /// On cells thrown in at random both ways to look at it agree, for every direction and several tools.
    #[test]
    fn what_is_left_is_what_no_tool_reaches() {
        let n = [9, 8, 7];
        for seed in 0..3usize {
            let s: Vec<bool> = (0..504).map(|e| (e * 7919 + seed * 104_729 + (e * e) % 1013) % 23 == 0).collect();
            for r in [0.0, 1.0, 1.6] {
                for d in all_round().iter().chain(&round(0)) {
                    let l = Mill::new(n, &[*d], r).unwrap().leave(&s);
                    let left: Vec<usize> = (0..504).filter(|e| l[*e] && !s[*e]).collect();
                    assert_eq!(left, unreached_by_trying(&s, &[true; 504], n, &[*d], r), "{d:?} {r} {seed}");
                    assert_eq!(left, unreached(&s, &[true; 504], n, &[*d], r), "{d:?} {r} {seed}");
                }
                assert_eq!(unreached(&s, &[true; 504], n, &all_round(), r), unreached_by_trying(&s, &[true; 504], n, &all_round(), r), "all {r} {seed}");
            }
        }
    }
}
