//! Printing layer by layer: what is there once every cell without enough beneath it has fallen
//! off. The idea is Langelaar's (2016), a filter that builds the design up from the plate.
//!
//! A cell is held by those one layer below it, straight or to the side as far as the overhang
//! allows. It is there as far as the design wants it and the best of these is there. Where the
//! overhang allows less than a cell to the side a layer, one beside holds it only on top of
//! several full ones: such a stair is as steep as asked, or steeper.

use super::same::Same;
use rayon::prelude::*;

/// A largest that has slopes: the `POWER`-norm. It is a little over the largest, up to 4 % for
/// five alike. Langelaar bends its root to take that back, but then a lone cell passes on less
/// than it is, and a thin support is worn away layer by layer.
const POWER: f64 = 40.0;
/// How round the corner of the smaller of two is.
const ROUND: f64 = 1e-4;
/// The largest lean from the build direction (degrees). Beyond it a cell would have to look for what holds it among hundreds.
const FLATTEST: f64 = 80.0;

/// What a cell is to the printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    /// The search has it or not.
    Free,
    /// It is there whatever comes, and the search has to put something beneath it.
    Carried,
    /// It is there, and nothing in the room can be put beneath it: it hangs.
    Hangs,
    /// It is of a part that exists already: it is there when the print is used, and not while it is made.
    Apart,
}

pub struct Printer {
    /// For each cell, or nothing where all are free.
    own: Vec<Own>,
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
    /// How far each cell that has to be carried is; 1 for all others.
    pub held: Vec<f64>,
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
    let far = overhang.to_radians().same_tan() + 1e-9;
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
        Ok(Printer { own: vec![], dims, axis, down, around, stands })
    }

    /// Tells it which cells are there whatever the search does, and which of these are of parts that exist already. Which of the
    /// others can be carried, it finds with all the room there is.
    pub fn stays(&mut self, may: &[bool], kept: &[bool], apart: &[bool], overhang: f64) {
        let (layers, n) = self.sizes();
        let mut there: Vec<bool> = vec![false; may.len()];
        self.own = vec![Own::Free; may.len()];
        let by = Holds::new(self.dims, self.axis, if self.down { -1 } else { 1 }, overhang);
        for layer in 0..layers {
            for i in 0..n[0] * n[1] {
                let e = self.cell(layer, [i % n[0], i / n[0]]);
                if apart[e] {
                    self.own[e] = Own::Apart;
                    continue;
                }
                let held = may[e] && by.held(&there, e);
                there[e] = held || kept[e];
                if kept[e] {
                    self.own[e] = if held { Own::Carried } else { Own::Hangs };
                }
            }
        }
    }

    pub fn own(&self) -> &[Own] {
        &self.own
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
        (most, self.holds(layer, at).map(|q| (of(q) / most).same_powf(POWER)).sum::<f64>().same_powf(1.0 / POWER))
    }

    pub fn print(&self, wanted: &[f64]) -> Print {
        let (layers, n) = self.sizes();
        let mut density: Vec<f64> = vec![0.0; wanted.len()];
        let mut held = vec![1.0; wanted.len()];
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
            for (e, v, s) in done {
                // what stays is there, and holds what is over it; how far it is held itself is told apart
                (density[e], slopes[e]) = match self.own.get(e) {
                    None | Some(Own::Free) => (v.max(0.0), s),
                    Some(Own::Carried) => {
                        held[e] = v.clamp(0.0, 1.0);
                        (1.0, s)
                    }
                    Some(Own::Hangs) => (1.0, [0.0; 2]),
                    Some(Own::Apart) => (0.0, [0.0; 2]),
                };
            }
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
        Print { density, held, slopes, runs }
    }

    /// Slopes by the printed cells turned into slopes by the wanted ones; `carried` are those by how far a cell is held.
    pub fn back(&self, p: &Print, by: &[f64], carried: Option<&[f64]>) -> Vec<f64> {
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
            // what stays is as it is, whatever is asked of it
            if !self.own.is_empty() {
                for i in 0..n[0] * n[1] {
                    let e = self.cell(layer, [i % n[0], i / n[0]]);
                    match self.own[e] {
                        Own::Free => {}
                        Own::Carried => by[e] = carried.filter(|_| p.held[e] < 1.0).map_or(0.0, |c| c[e]),
                        Own::Hangs | Own::Apart => by[e] = 0.0,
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
                        let g = pull * (v / most / norm).same_powf(POWER - 1.0);
                        if stands { of[last - 1][q] += g } else { by[q] += g }
                    });
                }
            }
        }
        by.iter().zip(&p.slopes).map(|(b, s)| b * s[0]).collect()
    }
}

/// What holds a cell, by the finished shape alone: `up` is +1 or -1 along `axis`, and what is on the lowest layer lies on the
/// plate.
pub struct Holds {
    n: [usize; 3],
    axis: usize,
    up: i64,
    plate: i64,
    /// So many layers it takes to come one cell further out.
    deep: i64,
    /// Straight down first, then further and further out.
    sides: Vec<[i64; 2]>,
}

impl Holds {
    pub fn new(n: [usize; 3], axis: usize, up: i64, overhang: f64) -> Holds {
        let far = overhang.to_radians().same_tan() + 1e-9;
        let deep = if far >= 1.0 { 1 } else { (1.0 / far - 1e-6).ceil().min(n[axis] as f64 + 1.0) as i64 };
        let reach = far.max(1.0) as i64;
        let mut sides: Vec<[i64; 2]> = (-reach..=reach).flat_map(|a| (-reach..=reach).map(move |b| [a, b])).filter(|[a, b]| { let beside = ((a * a + b * b) as f64).sqrt(); !(beside > far.max(1.0) || beside > 0.0 && far < 1.0 / 60.0) }).collect();
        sides.sort_by_key(|[a, b]| a * a + b * b);
        Holds { n, axis, up, plate: if up > 0 { 0 } else { n[axis] as i64 - 1 }, deep, sides }
    }

    /// The `k`-th cell down one way from `e`: None beside the room; itself where nothing is to be asked for, beneath the plate.
    fn down(&self, e: usize, [a, b]: [i64; 2], k: i64) -> Option<usize> {
        let (n, axis) = (self.n, self.axis);
        let mut q = [(e % n[0]) as i64, (e / n[0] % n[1]) as i64, (e / n[0] / n[1]) as i64];
        q[axis] -= self.up * k;
        q[(axis + 1) % 3] += a;
        q[(axis + 2) % 3] += b;
        if (q[axis] - self.plate) * self.up < 0 {
            return Some(e);
        }
        (0..3).all(|a| q[a] >= 0 && q[a] < n[a] as i64).then(|| ((q[2] as usize) * n[1] + q[1] as usize) * n[0] + q[0] as usize)
    }

    /// Whether all cells that hold `e` one way pass.
    fn way(&self, e: usize, side: [i64; 2], pass: impl Fn(usize) -> bool) -> bool {
        (1..=if side != [0, 0] { self.deep } else { 1 }).all(|k| self.down(e, side, k).is_some_and(|q| q == e || pass(q)))
    }

    fn on_plate(&self, e: usize) -> bool {
        (e / [1, self.n[0], self.n[0] * self.n[1]][self.axis] % self.n[self.axis]) as i64 == self.plate
    }

    pub fn held(&self, solid: &[bool], e: usize) -> bool {
        self.on_plate(e) || self.sides.iter().any(|s| self.way(e, *s, |q| solid[q]))
    }

    /// Puts posts beneath those of `kept` that nothing holds, where `may` allows: each goes the way that takes the least down to what
    /// is there, leaning over to it as far as is allowed, or to the plate, and is `wide` cells to each side of its middle. Gives the
    /// middles of the posts, from cell to cell.
    pub fn carry(&self, solid: &mut [bool], kept: &[bool], may: &[bool], wide: f64) -> Vec<[usize; 2]> {
        let step = [1, self.n[0], self.n[0] * self.n[1]][self.axis];
        let layer = |e: usize| { let k = e / step % self.n[self.axis]; if self.up > 0 { k } else { self.n[self.axis] - 1 - k } };
        let mut can: Vec<bool> = vec![false; solid.len()];
        let mut order: Vec<usize> = (0..solid.len()).collect();
        order.sort_by_key(|e| layer(*e));
        for e in &order {
            can[*e] = kept[*e] || may[*e] && self.held(&can, *e);
        }
        let solid0 = solid.to_vec();
        let r = wide.floor() as i64;
        let disc: Vec<[i64; 2]> = (-r..=r).flat_map(|a| (-r..=r).map(move |b| [a, b])).filter(|[a, b]| ((a * a + b * b) as f64).sqrt() <= wide).collect();
        let around = |e: usize, up: i64| {
            let at = [(e % self.n[0]) as i64, (e / self.n[0] % self.n[1]) as i64, (e / self.n[0] / self.n[1]) as i64];
            disc.iter().filter_map(move |d| {
                let mut q = at;
                q[self.axis] += self.up * up;
                q[(self.axis + 1) % 3] += d[0];
                q[(self.axis + 2) % 3] += d[1];
                (0..3).all(|a| q[a] >= 0 && q[a] < self.n[a] as i64).then(|| ((q[2] as usize) * self.n[1] + q[1] as usize) * self.n[0] + q[0] as usize)
            })
        };
        // how much of a post there would be cut off by where nothing may be
        let cut = |e: usize| disc.len() - around(e, 0).filter(|q| may[*q] || solid0[*q]).count();
        let mut posts = Vec::new();
        // the lowest first: what is put beneath it may hold those over it
        for start in order.iter().copied().filter(|e| kept[*e]) {
            if self.held(solid, start) {
                continue;
            }
            // the least that has to be added, and then the shortest way
            let mut best: std::collections::HashMap<usize, (usize, usize)> = [(start, (0, start))].into();
            let mut todo = std::collections::BinaryHeap::from([std::cmp::Reverse((0usize, start))]);
            let mut end = None;
            while let Some(std::cmp::Reverse((cost, e))) = todo.pop() {
                if cost > best[&e].0 {
                    continue;
                }
                if e != start && solid[e] || self.held(solid, e) {
                    end = Some(e);
                    break;
                }
                for side in &self.sides {
                    if !self.way(e, *side, |q| solid[q] || can[q]) {
                        continue;
                    }
                    let cells: Vec<usize> = (1..=if *side != [0, 0] { self.deep } else { 1 }).filter_map(|k| self.down(e, *side, k)).filter(|q| *q != e).collect();
                    let Some(last) = cells.last().copied() else { continue };
                    let cost = cost + cut(last) * 32 / disc.len() + cells.iter().filter(|q| !solid[**q]).count() * 16 + (side[0].abs() + side[1].abs()) as usize;
                    if best.get(&last).is_none_or(|b| cost < b.0) {
                        best.insert(last, (cost, e));
                        todo.push(std::cmp::Reverse((cost, last)));
                    }
                }
            }
            let Some(mut e) = end else { continue };
            while e != start {
                let over = best[&e].1;
                posts.push([over, e]);
                // all layers from the one over it down to this, as wide as a post in each
                for k in 0..(layer(over) - layer(e)) as i64 {
                    around(e, k).for_each(|q| solid[q] |= may[q]);
                }
                e = over;
            }
        }
        posts
    }
}

/// Solid cells with nothing in the layer beneath that holds them, by going over the finished shape alone.
pub fn unheld(solid: &[bool], n: [usize; 3], axis: usize, up: i64, overhang: f64) -> Vec<usize> {
    let by = Holds::new(n, axis, up, overhang);
    (0..solid.len()).into_par_iter().filter(|e| solid[*e] && !by.held(solid, *e)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One held cell high in an empty room, at its edge: the post beneath is as wide as asked in every layer, leans in from the edge
    /// to be so, and joins a bar that is there where that takes less than going down to the plate.
    #[test]
    fn a_post_is_as_thick_as_a_member() {
        let n = [20, 20, 16];
        let at = |x: usize, y: usize, z: usize| (z * n[1] + y) * n[0] + x;
        let (mut kept, may) = (vec![false; 6400], vec![true; 6400]);
        kept[at(0, 10, 15)] = true;
        let layer = |s: &[bool], z: usize| (0..400).filter(|c| s[z * 400 + c]).count();
        let mut solid = kept.clone();
        let posts = Holds::new(n, 2, 1, 45.0).carry(&mut solid, &kept, &may, 2.0);
        // 13 cells are no further than two from the middle one
        assert!(posts.len() == 15 && (0..=11).all(|z| layer(&solid, z) == 13), "{:?}", (0..16).map(|z| layer(&solid, z)).collect::<Vec<_>>());
        assert!(unheld(&solid, n, 2, 1, 45.0).iter().all(|e| !kept[*e]));
        let mut solid = kept.clone();
        (0..=12).for_each(|z| (4..8).for_each(|x| (8..12).for_each(|y| solid[at(x, y, z)] = true)));
        Holds::new(n, 2, 1, 45.0).carry(&mut solid, &kept, &may, 2.0);
        assert!((0..8).all(|z| layer(&solid, z) == 16), "{:?}", (0..16).map(|z| layer(&solid, z)).collect::<Vec<_>>());
    }

    /// Bars of one to four cells, where four are asked for: those of one and two are thin, wherever they go, and three may be what
    /// is left of four.
    #[test]
    fn thin_members_are_found_in_cells() {
        let n = [24; 3];
        for (wide, thin) in [(1, true), (2, true), (3, false), (4, false)] {
            for axis in 0..3 {
                let solid: Vec<bool> = (0..13824).map(|e| { let at = [e % 24, e / 24 % 24, e / 576]; (0..3).all(|a| a == axis || (8..8 + wide).contains(&at[a])) }).collect();
                let found = crate::measure::thin_cells(&solid, n, 4.0, &vec![false; 13824]);
                assert!(found.is_empty() != thin && found.iter().all(|e| solid[*e]), "{wide} {axis}: {}", found.len());
                assert!(crate::measure::thin_cells(&solid, n, 4.0, &solid).is_empty());
            }
        }
    }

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
        let g = p.back(&p.print(&vec![1e-9; 120]), &w, None);
        assert!(g.iter().all(|v| v.is_finite() && v.abs() < 10.0), "{g:?}");
        for (axis, down, angle) in [(2, false, 45.0), (0, true, 45.0), (1, false, 60.0), (2, false, 30.0), (0, true, 20.0), (1, false, 0.0), (2, true, 75.0)] {
            let p = Printer::new(n, axis, down, angle).unwrap();
            let of = |x: &[f64]| p.print(x).density.iter().zip(&w).map(|(a, b)| a * b).sum::<f64>();
            let g = p.back(&p.print(&x), &w, None);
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
