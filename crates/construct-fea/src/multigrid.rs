//! Solves roughly, and quickly, for a matrix of elasticity: smoothed aggregation (Vaněk, Mandel and Brezina
//! 1996). Nodes are put together in small groups that each move as a rigid body would, those groups again,
//! until few are left that can be solved outright. What bends over the whole part is found on the coarse
//! levels, what is left between neighbours by smoothing on the fine ones.

use super::*;
use nalgebra::{DMatrix, DVector};
use rayon::prelude::*;

/// A sparse matrix by rows.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sparse {
    pub from: Vec<usize>,
    pub at: Vec<u32>,
    pub v: Vec<f64>,
    pub wide: usize,
}

impl Sparse {
    pub fn rows(&self) -> usize {
        self.from.len() - 1
    }

    fn row(&self, i: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        (self.from[i]..self.from[i + 1]).map(|q| (self.at[q] as usize, self.v[q]))
    }

    pub fn from_rows(rows: Vec<Vec<(u32, f64)>>, wide: usize) -> Sparse {
        let mut m = Sparse { from: vec![0], wide, ..Default::default() };
        for r in rows {
            for (a, v) in r {
                m.at.push(a);
                m.v.push(v);
            }
            m.from.push(m.at.len());
        }
        m
    }

    fn times(&self, x: &[f64]) -> Vec<f64> {
        (0..self.rows()).into_par_iter().with_min_len(256).map(|i| self.row(i).map(|(j, v)| v * x[j]).sum()).collect()
    }

    fn turned(&self) -> Sparse {
        let mut from = vec![0; self.wide + 1];
        self.at.iter().for_each(|a| from[*a as usize + 1] += 1);
        (0..self.wide).for_each(|i| from[i + 1] += from[i]);
        let mut next = from.clone();
        let (mut at, mut v) = (vec![0; self.at.len()], vec![0.0; self.at.len()]);
        for i in 0..self.rows() {
            for (j, x) in self.row(i) {
                (at[next[j]], v[next[j]]) = (i as u32, x);
                next[j] += 1;
            }
        }
        Sparse { from, at, v, wide: self.rows() }
    }

    fn by(&self, o: &Sparse) -> Sparse {
        let rows = (0..self.rows())
            .into_par_iter()
            .map_init(
                || (vec![0.0; o.wide], vec![false; o.wide]),
                |(sum, seen), i| {
                    let mut which = vec![];
                    for (j, a) in self.row(i) {
                        for (k, b) in o.row(j) {
                            if !std::mem::replace(&mut seen[k], true) {
                                which.push(k as u32);
                            }
                            sum[k] += a * b;
                        }
                    }
                    which.sort_unstable();
                    which.into_iter().map(|k| { seen[k as usize] = false; (k, std::mem::take(&mut sum[k as usize])) }).filter(|e| e.1 != 0.0).collect()
                },
            )
            .collect();
        Sparse::from_rows(rows, o.wide)
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.par_chunks(4096).zip(b.par_chunks(4096)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>()).collect::<Vec<_>>().iter().sum()
}

/// The largest factor by which a matrix over its own diagonal stretches anything, a little over it.
pub(crate) fn stretch(n: usize, apply: impl Fn(&[f64]) -> Vec<f64>) -> f64 {
    // a start that has something of everything, the same every time
    let mut x: Vec<f64> = (0..n).map(|i| ((i as f64 * 12.9898).sin() * 43_758.547).fract()).collect();
    let mut most = 1.0;
    for _ in 0..12 {
        let long = dot(&x, &x).sqrt().max(1e-300);
        x.par_iter_mut().for_each(|v| *v /= long);
        x = apply(&x);
        most = dot(&x, &x).sqrt();
    }
    1.15 * most
}

/// Smooths `x` towards the answer by a polynomial of Chebyshev over the upper part of what the matrix does.
/// `over` is the matrix over its diagonal. The same before and after a coarse level, so that all of it is
/// symmetrical, as conjugate gradients need it.
pub(crate) fn smooth(steps: usize, most: f64, b: &[f64], x: Option<Vec<f64>>, times: impl Fn(&[f64]) -> Vec<f64>, over: impl Fn(&[f64]) -> Vec<f64>) -> Vec<f64> {
    let (hi, lo) = (most, most / 6.0);
    let (mid, half) = ((hi + lo) / 2.0, (hi - lo) / 2.0);
    let (mut x, mut r) = match x {
        Some(x) => { let a = times(&x); let r = b.par_iter().zip(a).map(|(b, a)| b - a).collect::<Vec<f64>>(); (x, r) }
        None => (vec![0.0; b.len()], b.to_vec()),
    };
    let mut rho = half / mid;
    let mut d: Vec<f64> = over(&r).into_par_iter().map(|v| v / mid).collect();
    for k in 0..steps {
        x.par_iter_mut().zip(&d).for_each(|(x, d)| *x += d);
        if k + 1 == steps {
            break;
        }
        let a = times(&d);
        r.par_iter_mut().zip(a).for_each(|(r, a)| *r -= a);
        let next = 1.0 / (2.0 * mid / half - rho);
        let z = over(&r);
        d.par_iter_mut().zip(z).for_each(|(d, z)| *d = next * rho * *d + 2.0 * next / half * z);
        rho = next;
    }
    x
}

struct Level {
    a: Sparse,
    /// One over the diagonal.
    own: Vec<f64>,
    most: f64,
    /// From the level below, and to it.
    up: Sparse,
    down: Sparse,
}

pub(crate) struct Multigrid {
    levels: Vec<Level>,
    last: Option<nalgebra::Cholesky<f64, nalgebra::Dyn>>,
}

/// So few unknowns are solved outright.
const FEW: usize = 600;

impl Multigrid {
    /// For a matrix with three unknowns a node; rows of what is held are nothing but a one of their own.
    pub fn new(a: Sparse, at: &[DVec3], held: &[[bool; 3]]) -> Multigrid {
        // how each unknown moves when the whole part is shifted or turned
        let mid = at.iter().copied().sum::<DVec3>() / at.len().max(1) as f64;
        let far = at.iter().map(|p| p.distance(mid)).fold(1e-300, f64::max);
        let mut rigid: Vec<[f64; 6]> = Vec::with_capacity(3 * at.len());
        for (p, h) in at.iter().zip(held) {
            let q = (*p - mid) / far;
            let all = [[1.0, 0.0, 0.0, 0.0, q.z, -q.y], [0.0, 1.0, 0.0, -q.z, 0.0, q.x], [0.0, 0.0, 1.0, q.y, -q.x, 0.0]];
            (0..3).for_each(|k| rigid.push(if h[k] { [0.0; 6] } else { all[k] }));
        }
        let mut levels = vec![];
        let (mut a, mut block) = (a, 3);
        while a.rows() > FEW && levels.len() < 12 {
            let own: Vec<f64> = (0..a.rows()).map(|i| a.row(i).find(|e| e.0 == i).map_or(1.0, |e| if e.1 > 0.0 { 1.0 / e.1 } else { 1.0 })).collect();
            let most = stretch(a.rows(), |x| a.times(x).into_iter().zip(&own).map(|(v, d)| v * d).collect());
            let Some((rough, coarse)) = groups(&a, block, &rigid) else { break };
            // smoothed once: P = (1 - ω D⁻¹ A) P₀
            let ap = a.by(&rough);
            let w = 4.0 / 3.0 / most;
            let up = Sparse::from_rows(
                (0..a.rows())
                    .into_par_iter()
                    .map(|i| {
                        let mut row: std::collections::BTreeMap<u32, f64> = rough.row(i).map(|(j, v)| (j as u32, v)).collect();
                        // what is held does not move with its neighbours
                        if rigid[i] != [0.0; 6] {
                            ap.row(i).for_each(|(j, v)| *row.entry(j as u32).or_default() -= w * own[i] * v);
                        }
                        row.into_iter().collect()
                    })
                    .collect(),
                rough.wide,
            );
            let down = up.turned();
            let mut next = down.by(&a.by(&up));
            // a way to move that no node of a group has left stands alone
            let empty: Vec<bool> = (0..next.rows()).map(|i| next.row(i).find(|e| e.0 == i).is_none_or(|e| e.1 <= 1e-14)).collect();
            if empty.contains(&true) {
                let rows = (0..next.rows()).map(|i| if empty[i] { vec![(i as u32, 1.0)] } else { next.row(i).filter(|e| !empty[e.0]).map(|(j, v)| (j as u32, v)).collect() }).collect();
                next = Sparse::from_rows(rows, next.wide);
            }
            levels.push(Level { a, own, most, up, down });
            (a, block, rigid) = (next, 6, coarse);
        }
        let n = a.rows();
        let mut full = DMatrix::zeros(n, n);
        (0..n).for_each(|i| a.row(i).for_each(|(j, v)| full[(i, j)] = v));
        let last = (n <= 4 * FEW).then(|| full.cholesky()).flatten();
        Multigrid { levels, last }
    }

    pub fn solve(&self, b: &[f64]) -> Vec<f64> {
        self.from(0, b)
    }

    fn from(&self, k: usize, b: &[f64]) -> Vec<f64> {
        let Some(l) = self.levels.get(k) else {
            return match &self.last {
                Some(c) => c.solve(&DVector::from_column_slice(b)).as_slice().to_vec(),
                None => b.to_vec(),
            };
        };
        let over = |r: &[f64]| -> Vec<f64> { r.iter().zip(&l.own).map(|(r, d)| r * d).collect() };
        let mut x = smooth(2, l.most, b, None, |x| l.a.times(x), over);
        let left: Vec<f64> = b.iter().zip(l.a.times(&x)).map(|(b, a)| b - a).collect();
        let more = l.up.times(&self.from(k + 1, &l.down.times(&left)));
        x.iter_mut().zip(more).for_each(|(x, m)| *x += m);
        smooth(2, l.most, b, Some(x), |x| l.a.times(x), over)
    }
}

/// Puts nodes of `block` unknowns together with their neighbours. How each unknown moves with the six ways
/// its group can, and how those move with the whole; none when nothing is gained.
fn groups(a: &Sparse, block: usize, rigid: &[[f64; 6]]) -> Option<(Sparse, Vec<[f64; 6]>)> {
    let n = a.rows() / block;
    // neighbours that pull on each other
    let size = |i: usize, j: usize, all: &std::collections::BTreeMap<u32, f64>| all.get(&(j as u32)).copied().unwrap_or(0.0) * (i != j) as u8 as f64;
    let blocks: Vec<std::collections::BTreeMap<u32, f64>> = (0..n)
        .into_par_iter()
        .map(|i| {
            let mut m = std::collections::BTreeMap::new();
            (0..block).for_each(|k| a.row(i * block + k).for_each(|(j, v)| *m.entry((j / block) as u32).or_insert(0.0) += v * v));
            m
        })
        .collect();
    let own: Vec<f64> = (0..n).map(|i| blocks[i].get(&(i as u32)).copied().unwrap_or(0.0)).collect();
    // (groups are smoothed into each other, so that on coarse levels all that touch are neighbours)
    let least = if block == 3 { 0.02f64.powi(2) } else { 1e-12 };
    let beside: Vec<Vec<u32>> = (0..n).map(|i| blocks[i].keys().copied().filter(|j| size(i, *j as usize, &blocks[i]) > least * (own[i] * own[*j as usize]).sqrt()).collect()).collect();
    const NONE: u32 = u32::MAX;
    let mut group = vec![NONE; n];
    let mut many = 0;
    // what does not move at all needs no group
    let still: Vec<bool> = (0..n).map(|i| rigid[i * block..(i + 1) * block].iter().all(|r| *r == [0.0; 6])).collect();
    for i in 0..n {
        if !still[i] && group[i] == NONE && beside[i].iter().all(|j| group[*j as usize] == NONE) && !beside[i].is_empty() {
            group[i] = many;
            beside[i].iter().filter(|j| !still[**j as usize]).for_each(|j| group[*j as usize] = many);
            many += 1;
        }
    }
    let first = group.clone();
    for i in 0..n {
        if !still[i] && group[i] == NONE && let Some(j) = beside[i].iter().find(|j| first[**j as usize] != NONE) {
            group[i] = first[*j as usize];
        }
    }
    for i in 0..n {
        if !still[i] && group[i] == NONE {
            group[i] = many;
            for j in &beside[i] {
                if !still[*j as usize] && group[*j as usize] == NONE {
                    group[*j as usize] = many;
                }
            }
            many += 1;
        }
    }
    if many as usize * 6 * 10 > a.rows() * 9 {
        return None;
    }
    let mut of: Vec<Vec<u32>> = vec![vec![]; many as usize];
    group.iter().enumerate().filter(|g| *g.1 != NONE).for_each(|(i, g)| of[*g as usize].push(i as u32));
    // the six ways, made square to each other within each group
    let done: Vec<(Vec<[f64; 6]>, [[f64; 6]; 6])> = of
        .par_iter()
        .map(|nodes| {
            let mut q: Vec<[f64; 6]> = nodes.iter().flat_map(|n| (0..block).map(move |k| rigid[*n as usize * block + k])).collect();
            let mut r = [[0.0; 6]; 6];
            let whole = q.iter().flatten().map(|v| v * v).sum::<f64>().sqrt();
            for c in 0..6 {
                for _ in 0..2 {
                    for b in 0..c {
                        let s: f64 = q.iter().map(|v| v[b] * v[c]).sum();
                        q.iter_mut().for_each(|v| v[c] -= s * v[b]);
                        r[b][c] += s;
                    }
                }
                let long = q.iter().map(|v| v[c] * v[c]).sum::<f64>().sqrt();
                let keep = long > 1e-8 * whole;
                q.iter_mut().for_each(|v| v[c] = if keep { v[c] / long } else { 0.0 });
                r[c][c] = if keep { long } else { 0.0 };
            }
            (q, r)
        })
        .collect();
    let mut rows: Vec<Vec<(u32, f64)>> = vec![vec![]; a.rows()];
    let mut coarse = Vec::with_capacity(6 * many as usize);
    for (g, (nodes, (q, r))) in of.iter().zip(done).enumerate() {
        for (i, q) in nodes.iter().flat_map(|n| (0..block).map(move |k| *n as usize * block + k)).zip(q) {
            rows[i] = (0..6).filter(|c| q[*c] != 0.0).map(|c| ((6 * g + c) as u32, q[c])).collect();
        }
        coarse.extend(r);
    }
    Some((Sparse::from_rows(rows, 6 * many as usize), coarse))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of springs between two walls and across: what it solves is what the matrix says, it is the same
    /// seen from either side, as conjugate gradients need it, and what is held stays.
    #[test]
    fn it_solves_and_is_the_same_from_both_sides() {
        let (nx, ny) = (60usize, 12usize);
        let n = nx * ny;
        let at: Vec<DVec3> = (0..n).map(|i| DVec3::new((i % nx) as f64, (i / nx) as f64, 0.0)).collect();
        let held: Vec<[bool; 3]> = (0..n).map(|i| [i % nx == 0; 3]).collect();
        // springs along each link that hold a little across as well
        let mut rows: Vec<std::collections::BTreeMap<u32, f64>> = vec![Default::default(); 3 * n];
        for i in 0..n {
            for (dx, dy) in [(1i64, 0i64), (0, 1), (1, 1), (1, -1)] {
                let (x, y) = ((i % nx) as i64 + dx, (i / nx) as i64 + dy);
                if x < 0 || y < 0 || x >= nx as i64 || y >= ny as i64 {
                    continue;
                }
                let j = y as usize * nx + x as usize;
                let d = (at[j] - at[i]).normalize();
                for a in 0..3 {
                    for b in 0..3 {
                        let k = d[a] * d[b] + if a == b { 0.05 } else { 0.0 };
                        for (p, q, k) in [(i, i, k), (j, j, k), (i, j, -k), (j, i, -k)] {
                            if !held[p][a] && !held[q][b] && k != 0.0 {
                                *rows[3 * p + a].entry((3 * q + b) as u32).or_default() += k;
                            }
                        }
                    }
                }
            }
        }
        let rows = rows.into_iter().enumerate().map(|(i, r)| if held[i / 3][i % 3] { vec![(i as u32, 1.0)] } else { r.into_iter().collect() }).collect();
        let a = Sparse::from_rows(rows, 3 * n);
        let m = Multigrid::new(a.clone(), &at, &held);
        assert!(!m.levels.is_empty() && m.last.is_some());
        let some = |s: f64| -> Vec<f64> { (0..3 * n).map(|i| if held[i / 3][i % 3] { 0.0 } else { (i as f64 * s).sin() }).collect() };
        let (x, y) = (some(0.7), some(1.9));
        let (mx, my) = (m.solve(&x), m.solve(&y));
        assert!((dot(&mx, &y) / dot(&x, &my) - 1.0).abs() < 1e-9);
        assert!(dot(&x, &mx) > 0.0 && (0..n).filter(|i| held[*i][0]).all(|i| mx[3 * i].abs() < 1e-12));
        // over and over what is left gets smaller by a good part each time
        let mut r = x.clone();
        let mut sum = vec![0.0; 3 * n];
        let first = dot(&r, &r).sqrt();
        for _ in 0..15 {
            sum.iter_mut().zip(m.solve(&r)).for_each(|(s, d)| *s += d);
            r = x.iter().zip(a.times(&sum)).map(|(b, a)| b - a).collect();
        }
        let left = dot(&r, &r).sqrt() / first;
        println!("{left:.1e} left after 15 times");
        assert!(left < 1e-4, "{left}");
    }
}
