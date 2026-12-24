//! The linear solver: conjugate gradients on a box of equal cells whose stiffness varies, with
//! geometric multigrid as preconditioner.
//!
//! The coarse operators are Galerkin products, so they know the empty regions and the supports.
//! The preconditioner works in single precision, the iteration itself in double. Work is shared
//! out by layers in z and every sum is taken layer by layer, so the answer is the same bit for
//! bit whatever the number of threads.

use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub trait Real: Copy + Send + Sync + Default + std::ops::Add<Output = Self> + std::ops::Sub<Output = Self> + std::ops::Mul<Output = Self> + std::ops::AddAssign + 'static {
    fn of(v: f64) -> Self;
    fn wide(self) -> f64;
}
impl Real for f32 {
    fn of(v: f64) -> f32 {
        v as f32
    }
    fn wide(self) -> f64 {
        f64::from(self)
    }
}
impl Real for f64 {
    fn of(v: f64) -> f64 {
        v
    }
    fn wide(self) -> f64 {
        self
    }
}

/// Cells handled at once along x.
const LANES: usize = 16;
type Lanes<T> = [[T; LANES]; 24];

/// A box of cells and the layout of a vector on its nodes: by layer in z, then by component,
/// then by row.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    pub cells: [usize; 3],
}

impl Shape {
    fn row(&self) -> usize {
        self.cells[0] + 1
    }
    fn face(&self) -> usize {
        self.row() * (self.cells[1] + 1)
    }
    /// Numbers in one layer of nodes.
    pub fn layer(&self) -> usize {
        3 * self.face()
    }
    pub fn len(&self) -> usize {
        self.layer() * (self.cells[2] + 1)
    }
    pub fn count(&self) -> usize {
        self.cells[0] * self.cells[1] * self.cells[2]
    }
    /// Where component `a` of node (i, j, k) is.
    pub fn at(&self, a: usize, [i, j, k]: [usize; 3]) -> usize {
        self.layer() * k + self.face() * a + self.row() * j + i
    }
    fn coarser(&self) -> Shape {
        Shape { cells: self.cells.map(|n| n.div_ceil(2)) }
    }
}

/// The stiffness of a cube in the sums and differences of its corners. An isotropic cube looks
/// the same in a mirror, so these fall apart into eight blocks of three.
struct Cube<T> {
    blocks: [[[T; 3]; 3]; 8],
}

impl<T: Real> Cube<T> {
    fn new(k: &[[f64; 24]; 24]) -> Cube<T> {
        // k by component and corner, turned over from both sides
        let mut m = vec![[0.0; 24]; 24];
        for (r, row) in m.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = k[3 * (r % 8) + r / 8][3 * (c % 8) + c / 8];
            }
        }
        let sign = |p: usize, q: usize| if (p & q).count_ones() % 2 == 1 { -1.0 } else { 1.0 };
        let turned = |a: usize, p: usize, b: usize, q: usize| -> f64 { (0..8).map(|i| sign(p, i) * (0..8).map(|j| sign(q, j) * m[8 * a + i][8 * b + j]).sum::<f64>()).sum::<f64>() / 64.0 };
        Cube { blocks: std::array::from_fn(|r| std::array::from_fn(|a| std::array::from_fn(|b| T::of(turned(a, r ^ (1 << a), b, r ^ (1 << b)))))) }
    }

    #[inline(always)]
    fn times(&self, u: &mut Lanes<T>) {
        for a in 0..3 {
            flip(u, 8 * a);
        }
        for (r, b) in self.blocks.iter().enumerate() {
            let [x, y, z] = [r ^ 1, 8 + (r ^ 2), 16 + (r ^ 4)];
            for l in 0..LANES {
                let v = [u[x][l], u[y][l], u[z][l]];
                u[x][l] = b[0][0] * v[0] + b[0][1] * v[1] + b[0][2] * v[2];
                u[y][l] = b[1][0] * v[0] + b[1][1] * v[1] + b[1][2] * v[2];
                u[z][l] = b[2][0] * v[0] + b[2][1] * v[1] + b[2][2] * v[2];
            }
        }
        for a in 0..3 {
            flip(u, 8 * a);
        }
    }
}

/// Sums and differences of eight corners along x, y and z.
#[inline(always)]
fn flip<T: Real>(u: &mut Lanes<T>, at: usize) {
    for bit in [1, 2, 4] {
        for q in (0..8).filter(|q| q & bit == 0) {
            for l in 0..LANES {
                let (a, b) = (u[at + q][l], u[at + q + bit][l]);
                u[at + q][l] = a + b;
                u[at + q + bit][l] = a - b;
            }
        }
    }
}

/// Runs `work` on every layer of cells with the two layers of nodes it adds to: first the even
/// ones side by side, then the odd ones.
fn by_layers<T: Real>(s: Shape, y: &mut [T], work: impl Fn(usize, &mut [T]) + Sync) {
    let l = s.layer();
    y.par_chunks_mut(l).for_each(|v| v.fill(T::default()));
    for first in 0..2 {
        y[first * l..].par_chunks_mut(2 * l).enumerate().for_each(|(c, two)| {
            let k = first + 2 * c;
            if k < s.cells[2] {
                work(k, two);
            }
        });
    }
}

/// y = K x for equal cubes times `scale`; `x` is 0 where held.
fn cubes_times<T: Real>(s: Shape, cube: &Cube<T>, scale: &[T], free: &[T], x: &[T], y: &mut [T]) {
    let [nx, ny, _] = s.cells;
    by_layers(s, y, |k, two| {
        let mut u: Lanes<T> = [[T::default(); LANES]; 24];
        for j in 0..ny {
            for i in (0..nx).step_by(LANES) {
                let n = LANES.min(nx - i);
                let sc = &scale[(k * ny + j) * nx + i..][..n];
                if sc.iter().all(|v| v.wide() == 0.0) {
                    continue;
                }
                for (r, lane) in u.iter_mut().enumerate() {
                    let q = r % 8;
                    let from = s.at(r / 8, [i + (q & 1), j + (q >> 1 & 1), k + (q >> 2)]);
                    lane[..n].copy_from_slice(&x[from..from + n]);
                    lane[n..].fill(T::default());
                }
                cube.times(&mut u);
                for (r, lane) in u.iter().enumerate() {
                    let q = r % 8;
                    let to = s.at(r / 8, [i + (q & 1), j + (q >> 1 & 1), q >> 2]);
                    for ((y, v), c) in two[to..to + n].iter_mut().zip(lane).zip(sc) {
                        *y += *v * *c;
                    }
                }
            }
        }
    });
    y.par_chunks_mut(s.layer()).zip(free.par_chunks(s.layer())).for_each(|(y, f)| y.iter_mut().zip(f).for_each(|(y, f)| *y = *y * *f));
}

type Block = [f32; 576];

/// One of the coarser grids.
struct Level {
    shape: Shape,
    /// The stiffness of each cell; empty for none.
    cells: Vec<Block>,
    used: Vec<bool>,
}

fn blocks_times(l: &Level, x: &[f32], y: &mut [f32]) {
    let s = l.shape;
    let [nx, ny, _] = s.cells;
    by_layers(s, y, |k, two| {
        for j in 0..ny {
            for i in 0..nx {
                let e = (k * ny + j) * nx + i;
                if !l.used[e] {
                    continue;
                }
                let mut f = [0.0f32; 24];
                for c in 0..24 {
                    let v = x[s.at(c % 3, [i + (c / 3 & 1), j + (c / 3 >> 1 & 1), k + (c / 3 >> 2)])];
                    // symmetric: its columns are its rows
                    for (f, m) in f.iter_mut().zip(&l.cells[e][24 * c..24 * c + 24]) {
                        *f += v * m;
                    }
                }
                for (r, f) in f.iter().enumerate() {
                    two[s.at(r % 3, [i + (r / 3 & 1), j + (r / 3 >> 1 & 1), r / 3 >> 2])] += *f;
                }
            }
        }
    });
}

/// How much of coarse corner `to` reaches corner `q` of child cell `c`.
fn share(c: usize, q: usize, to: usize) -> f64 {
    (0..3).map(|a| { let t = ((c >> a & 1) + (q >> a & 1)) as f64 / 2.0; if to >> a & 1 == 1 { t } else { 1.0 - t } }).product()
}

/// Pᵀ K P for child `c`.
fn lifted(c: usize, k: impl Fn(usize, usize) -> f64) -> Vec<f64> {
    let w: [[f64; 8]; 8] = std::array::from_fn(|q| std::array::from_fn(|to| share(c, q, to)));
    let mut half = [[0.0; 24]; 24];
    for (r, row) in half.iter_mut().enumerate() {
        for q in 0..8 {
            for b in 0..3 {
                let v = k(r, 3 * q + b);
                if v != 0.0 {
                    for to in 0..8 {
                        row[3 * to + b] += v * w[q][to];
                    }
                }
            }
        }
    }
    let mut out = vec![0.0; 576];
    for (r, row) in half.iter().enumerate() {
        for to in 0..8 {
            let f = w[r / 3][to];
            if f != 0.0 {
                for (o, v) in out[24 * (3 * to + r % 3)..][..24].iter_mut().zip(row) {
                    *o += f * v;
                }
            }
        }
    }
    out
}

/// Vectors one level needs while the preconditioner runs, and its smoother.
struct Work {
    x: Vec<f32>,
    b: Vec<f32>,
    r: Vec<f32>,
    d: Vec<f32>,
    /// One over the diagonal; 0 where nothing is there or it is held.
    inv: Vec<f32>,
    top: f64,
}

impl Work {
    fn new(n: usize) -> Work {
        Work { x: vec![0.0; n], b: vec![0.0; n], r: vec![0.0; n], d: vec![0.0; n], inv: vec![], top: 0.0 }
    }
}

/// Steps of the smoother before and after each coarser grid.
const SMOOTH: usize = 3;
/// The part of the spectrum the smoother takes: from the largest down to this fraction of it.
const REACH: f64 = 0.1;
/// A grid with no more unknowns than this is solved outright.
const SMALL: usize = 500;

/// One set of supports on a box of cells, with its stiffness and preconditioner.
pub struct Solver {
    pub shape: Shape,
    wide: Cube<f64>,
    narrow: Cube<f32>,
    stiffness: Box<[[f64; 24]; 24]>,
    free: Vec<f64>,
    free32: Vec<f32>,
    scale: Vec<f64>,
    scale32: Vec<f32>,
    /// Pᵀ K P of a full cell none of whose nodes is held, for each place in its parent.
    lifted: Vec<Vec<f64>>,
    levels: Vec<Level>,
    work: Vec<Work>,
    bottom: Option<nalgebra::Cholesky<f64, nalgebra::Dyn>>,
}

fn dot(s: Shape, a: &[f64], b: &[f64]) -> f64 {
    let parts: Vec<f64> = a.par_chunks(s.layer()).zip(b.par_chunks(s.layer())).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a * b).sum()).collect();
    parts.iter().sum()
}

/// Goes over several vectors at once, a layer at a time.
fn each<A: Send, B: Sync>(s: Shape, a: &mut [A], b: &[B], f: impl Fn(&mut A, &B) + Sync) {
    a.par_chunks_mut(s.layer()).zip(b.par_chunks(s.layer())).for_each(|(a, b)| a.iter_mut().zip(b).for_each(|(a, b)| f(a, b)));
}

impl Solver {
    /// `free` is 1 for each number of a vector that can move and 0 for one that is held.
    pub fn new(shape: Shape, stiffness: &[[f64; 24]; 24], free: Vec<f64>) -> Solver {
        let mut work = vec![Work::new(shape.len())];
        let mut levels = Vec::new();
        let mut s = shape;
        while s.len() > SMALL && s.cells != [1; 3] {
            s = s.coarser();
            levels.push(Level { shape: s, cells: vec![[0.0; 576]; s.count()], used: vec![false; s.count()] });
            work.push(Work::new(s.len()));
        }
        let free32 = free.iter().map(|v| *v as f32).collect();
        Solver {
            shape,
            wide: Cube::new(stiffness),
            narrow: Cube::new(stiffness),
            lifted: (0..8).map(|c| lifted(c, |r, q| stiffness[r][q])).collect(),
            stiffness: Box::new(*stiffness),
            free,
            free32,
            scale: vec![0.0; shape.count()],
            scale32: vec![0.0; shape.count()],
            levels,
            work,
            bottom: None,
        }
    }

    /// Sets how stiff each cell is, as a part of a full one, and prepares the coarser grids.
    pub fn set(&mut self, scale: &[f64]) {
        self.scale.copy_from_slice(scale);
        self.scale32 = scale.iter().map(|v| *v as f32).collect();
        for l in 0..self.levels.len() {
            let (before, rest) = self.levels.split_at_mut(l);
            let to = &mut rest[0];
            let [nx, ny, nz] = before.last().map_or(self.shape, |f| f.shape).cells;
            let s = to.shape;
            let (shape, free, stiffness, whole) = (self.shape, &self.free, &self.stiffness, &self.lifted);
            to.cells.par_iter_mut().zip(to.used.par_iter_mut()).enumerate().for_each(|(e, (cell, used))| {
                let at = [e % s.cells[0], e / s.cells[0] % s.cells[1], e / s.cells[0] / s.cells[1]];
                let mut sum = [0.0f64; 576];
                *used = false;
                for c in 0..8 {
                    let [i, j, k] = [2 * at[0] + (c & 1), 2 * at[1] + (c >> 1 & 1), 2 * at[2] + (c >> 2)];
                    if i >= nx || j >= ny || k >= nz {
                        continue;
                    }
                    let child = (k * ny + j) * nx + i;
                    let mut add = |m: &[f64], by: f64| sum.iter_mut().zip(m).for_each(|(s, m)| *s += by * m);
                    match before.last() {
                        Some(f) if f.used[child] => add(&lifted(c, |r, q| f64::from(f.cells[child][24 * r + q])), 1.0),
                        None if scale[child] != 0.0 => {
                            let open: [bool; 24] = std::array::from_fn(|r| free[shape.at(r % 3, [i + (r / 3 & 1), j + (r / 3 >> 1 & 1), k + (r / 3 >> 2)])] != 0.0);
                            if open.iter().all(|o| *o) {
                                add(&whole[c], scale[child]);
                            } else {
                                add(&lifted(c, |r, q| if open[r] && open[q] { stiffness[r][q] } else { 0.0 }), scale[child]);
                            }
                        }
                        _ => continue,
                    }
                    *used = true;
                }
                cell.iter_mut().zip(&sum).for_each(|(c, s)| *c = *s as f32);
            });
        }
        for l in 0..=self.levels.len() {
            self.prepare_smoother(l);
        }
        self.bottom = self.factor();
    }

    fn level_shape(&self, l: usize) -> Shape {
        if l == 0 { self.shape } else { self.levels[l - 1].shape }
    }

    fn prepare_smoother(&mut self, l: usize) {
        let s = self.level_shape(l);
        let mut diagonal = vec![0.0f64; s.len()];
        let [nx, ny, nz] = s.cells;
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let e = (k * ny + j) * nx + i;
                    if if l == 0 { self.scale[e] == 0.0 } else { !self.levels[l - 1].used[e] } {
                        continue;
                    }
                    for r in 0..24 {
                        let v = if l == 0 { self.scale[e] * self.stiffness[r][r] } else { f64::from(self.levels[l - 1].cells[e][25 * r]) };
                        diagonal[s.at(r % 3, [i + (r / 3 & 1), j + (r / 3 >> 1 & 1), k + (r / 3 >> 2)])] += v;
                    }
                }
            }
        }
        let largest = diagonal.iter().copied().fold(0.0, f64::max);
        // what rounding left of a held or empty corner is nothing
        let inv: Vec<f32> = diagonal.iter().enumerate().map(|(i, d)| if *d > 1e-12 * largest && (l > 0 || self.free[i] != 0.0) { (1.0 / d) as f32 } else { 0.0 }).collect();
        // the largest eigenvalue of D⁻¹K by a few steps of the power method, and some more
        let mut w = std::mem::replace(&mut self.work[l], Work::new(0));
        w.inv = inv;
        for (i, x) in w.x.iter_mut().enumerate() {
            // no pattern the grid has too
            let v = (i as u32).wrapping_mul(2_654_435_761) >> 16;
            *x = if w.inv[i] != 0.0 { v as f32 / 65_536.0 - 0.5 } else { 0.0 };
        }
        let mut top = 1.0;
        for _ in 0..12 {
            self.times32(l, &w.x, &mut w.r);
            each(s, &mut w.r, &w.inv, |r, i| *r *= i);
            let parts: Vec<[f64; 2]> = w.r.par_chunks(s.layer()).zip(w.x.par_chunks(s.layer())).map(|(r, x)| [r.iter().map(|v| f64::from(*v).powi(2)).sum(), x.iter().map(|v| f64::from(*v).powi(2)).sum()]).collect();
            let [r2, x2] = parts.iter().fold([0.0, 0.0], |a, b| [a[0] + b[0], a[1] + b[1]]);
            if !(r2 > 0.0 && x2 > 0.0) {
                break;
            }
            top = (r2 / x2).sqrt();
            let by = (1.0 / r2.sqrt()) as f32;
            each(s, &mut w.x, &w.r, |x, r| *x = r * by);
        }
        w.top = 1.15 * top;
        self.work[l] = w;
    }

    fn factor(&self) -> Option<nalgebra::Cholesky<f64, nalgebra::Dyn>> {
        let l = self.levels.last()?;
        let (s, n) = (l.shape, l.shape.len());
        let inv = &self.work[self.levels.len()].inv;
        let mut m = nalgebra::DMatrix::<f64>::zeros(n, n);
        let [nx, ny, _] = s.cells;
        for (e, c) in l.cells.iter().enumerate().filter(|(e, _)| l.used[*e]) {
            let at: [usize; 24] = std::array::from_fn(|r| s.at(r % 3, [e % nx + (r / 3 & 1), e / nx % ny + (r / 3 >> 1 & 1), e / nx / ny + (r / 3 >> 2)]));
            for r in 0..24 {
                for q in 0..24 {
                    if inv[at[r]] != 0.0 && inv[at[q]] != 0.0 {
                        m[(at[r], at[q])] += f64::from(c[24 * r + q] + c[24 * q + r]) / 2.0;
                    }
                }
            }
        }
        for i in 0..n {
            if inv[i] == 0.0 {
                m[(i, i)] = 1.0;
            }
        }
        // single precision may have made it a little indefinite
        [1e-7, 1e-6, 1e-5, 1e-4, 1e-3].into_iter().find_map(|more| {
            let mut m = m.clone();
            (0..n).for_each(|i| m[(i, i)] *= 1.0 + more);
            m.cholesky()
        })
    }

    fn times32(&self, l: usize, x: &[f32], y: &mut [f32]) {
        if l == 0 { cubes_times(self.shape, &self.narrow, &self.scale32, &self.free32, x, y) } else { blocks_times(&self.levels[l - 1], x, y) }
    }

    /// y = K x.
    pub fn times(&self, x: &[f64], y: &mut [f64]) {
        cubes_times(self.shape, &self.wide, &self.scale, &self.free, x, y);
    }

    /// Chebyshev steps on K x = b, from x = 0 when `fresh`.
    fn smooth(&self, l: usize, w: &mut Work, fresh: bool) {
        let s = self.level_shape(l);
        let (mid, half) = (w.top * (1.0 + REACH) / 2.0, w.top * (1.0 - REACH) / 2.0);
        let sigma = mid / half;
        let mut rho = 1.0 / sigma;
        if fresh {
            w.x.par_chunks_mut(s.layer()).for_each(|v| v.fill(0.0));
            each(s, &mut w.r, &w.b, |r, b| *r = *b);
        } else {
            self.residual(l, w);
        }
        let first = (1.0 / mid) as f32;
        w.d.par_chunks_mut(s.layer()).zip(w.r.par_chunks(s.layer())).zip(w.inv.par_chunks(s.layer())).for_each(|((d, r), i)| d.iter_mut().zip(r).zip(i).for_each(|((d, r), i)| *d = r * i * first));
        each(s, &mut w.x, &w.d, |x, d| *x += d);
        for _ in 1..SMOOTH {
            self.residual(l, w);
            let next = 1.0 / (2.0 * sigma - rho);
            let (a, b) = ((next * rho) as f32, (2.0 * next / half) as f32);
            rho = next;
            w.d.par_chunks_mut(s.layer()).zip(w.r.par_chunks(s.layer())).zip(w.inv.par_chunks(s.layer())).for_each(|((d, r), i)| d.iter_mut().zip(r).zip(i).for_each(|((d, r), i)| *d = a * *d + b * r * i));
            each(s, &mut w.x, &w.d, |x, d| *x += d);
        }
    }

    /// r = b − K x.
    fn residual(&self, l: usize, w: &mut Work) {
        self.times32(l, &w.x, &mut w.r);
        each(self.level_shape(l), &mut w.r, &w.b, |r, b| *r = b - *r);
    }

    /// One V-cycle on K x = b.
    fn cycle(&self, l: usize, work: &mut [Work]) {
        let (here, below) = work.split_first_mut().expect("a level for each grid");
        if below.is_empty() {
            if let Some(c) = &self.bottom {
                let mut v = nalgebra::DVector::from_iterator(here.b.len(), here.b.iter().zip(&here.inv).map(|(b, i)| if *i == 0.0 { 0.0 } else { f64::from(*b) }));
                c.solve_mut(&mut v);
                here.x.iter_mut().zip(v.iter()).for_each(|(x, v)| *x = *v as f32);
            } else {
                self.smooth(l, here, true);
            }
            return;
        }
        self.smooth(l, here, true);
        self.residual(l, here);
        let (s, c) = (self.level_shape(l), self.level_shape(l + 1));
        restrict(s, c, &here.r, &mut below[0].b);
        self.cycle(l + 1, below);
        prolong(s, c, &below[0].x, &here.inv, &mut here.x);
        self.smooth(l, here, false);
    }

    /// Solves K x = f from `x` as a first guess until the residual is `tolerance` of the load.
    /// Returns the steps taken and whether it got there.
    pub fn solve(&mut self, f: &[f64], x: &mut [f64], tolerance: f64, most: usize, stop: &AtomicBool) -> (usize, bool) {
        let s = self.shape;
        each(s, x, &self.free, |x, f| *x *= f);
        let mut b = f.to_vec();
        each(s, &mut b, &self.free, |b, f| *b *= f);
        let size = dot(s, &b, &b).sqrt();
        if size == 0.0 {
            x.fill(0.0);
            return (0, true);
        }
        let mut ap = vec![0.0; b.len()];
        self.times(x, &mut ap);
        let mut r = b;
        each(s, &mut r, &ap, |r, a| *r -= a);
        let mut work = std::mem::take(&mut self.work);
        let mut before = vec![0.0; r.len()];
        let mut z = vec![0.0; r.len()];
        let mut p = vec![0.0; r.len()];
        let (mut rz, mut steps, mut there) = (0.0, 0, false);
        loop {
            let left = dot(s, &r, &r).sqrt();
            if left <= tolerance * size {
                there = true;
                break;
            }
            if steps >= most || !left.is_finite() || stop.load(Relaxed) {
                break;
            }
            // single precision has its own range
            let by = 1.0 / left;
            each(s, &mut work[0].b, &r, |b, r| *b = (r * by) as f32);
            self.cycle(0, &mut work);
            each(s, &mut z, &work[0].x, |z, x| *z = f64::from(*x) * left);
            let new = dot(s, &r, &z);
            // the preconditioner is only nearly symmetric in single precision
            let beta = if steps == 0 { 0.0 } else { ((new - dot(s, &before, &z)) / rz).max(0.0) };
            rz = new;
            each(s, &mut p, &z, |p, z| *p = z + beta * *p);
            self.times(&p, &mut ap);
            let pap = dot(s, &p, &ap);
            if !(pap > 0.0) {
                break;
            }
            let alpha = dot(s, &r, &p) / pap;
            each(s, x, &p, |x, p| *x += alpha * p);
            before.copy_from_slice(&r);
            each(s, &mut r, &ap, |r, a| *r -= alpha * a);
            steps += 1;
        }
        self.work = work;
        (steps, there)
    }

    /// 1 for each movement that is free, 0 where held.
    pub fn free(&self) -> &[f64] {
        &self.free
    }

    /// uᵀ k u of every cell as if it were full.
    pub fn energies(&self, u: &[f64]) -> Vec<f64> {
        let s = self.shape;
        let [nx, ny, _] = s.cells;
        let mut out = vec![0.0; s.count()];
        out.par_chunks_mut(nx * ny).enumerate().for_each(|(k, layer)| {
            for j in 0..ny {
                for i in (0..nx).step_by(LANES) {
                    let n = LANES.min(nx - i);
                    let mut v: Lanes<f64> = [[0.0; LANES]; 24];
                    for (r, lane) in v.iter_mut().enumerate() {
                        let q = r % 8;
                        let from = s.at(r / 8, [i + (q & 1), j + (q >> 1 & 1), k + (q >> 2)]);
                        lane[..n].copy_from_slice(&u[from..from + n]);
                    }
                    let was = v;
                    self.wide.times(&mut v);
                    for (l, e) in layer[j * nx + i..][..n].iter_mut().enumerate() {
                        *e = (0..24).map(|r| was[r][l] * v[r][l]).sum();
                    }
                }
            }
        });
        out
    }
}

/// b on the coarser grid: each node gathers from the finer ones round it.
fn restrict(s: Shape, c: Shape, r: &[f32], b: &mut [f32]) {
    b.par_chunks_mut(c.layer()).enumerate().for_each(|(k, layer)| {
        layer.fill(0.0);
        for dk in 0..3 {
            let Some(fk) = (2 * k + dk).checked_sub(1).filter(|v| *v <= s.cells[2]) else { continue };
            for a in 0..3 {
                for j in 0..=c.cells[1] {
                    let to = &mut layer[c.at(a, [0, j, 0])..][..c.cells[0] + 1];
                    for dj in 0..3 {
                        let Some(fj) = (2 * j + dj).checked_sub(1).filter(|v| *v <= s.cells[1]) else { continue };
                        let w = (if dk == 1 { 1.0 } else { 0.5 }) * (if dj == 1 { 1.0 } else { 0.5 });
                        let from = &r[s.at(a, [0, fj, fk])..][..s.cells[0] + 1];
                        for (i, t) in to.iter_mut().enumerate() {
                            let near = |v: Option<usize>| v.and_then(|v| from.get(v)).copied().unwrap_or(0.0);
                            *t += w * (near(Some(2 * i)) + 0.5 * (near((2 * i).checked_sub(1)) + near(Some(2 * i + 1))));
                        }
                    }
                }
            }
        }
    });
}

/// Adds the coarser grid's x to the finer one's.
fn prolong(s: Shape, c: Shape, from: &[f32], inv: &[f32], x: &mut [f32]) {
    x.par_chunks_mut(s.layer()).zip(inv.par_chunks(s.layer())).enumerate().for_each(|(k, (layer, inv))| {
        let mut row = vec![0.0f32; c.cells[0] + 1];
        for a in 0..3 {
            for j in 0..=s.cells[1] {
                row.fill(0.0);
                for (ck, cj) in [(k / 2, j / 2), (k.div_ceil(2), j / 2), (k / 2, j.div_ceil(2)), (k.div_ceil(2), j.div_ceil(2))] {
                    for (r, v) in row.iter_mut().zip(&from[c.at(a, [0, cj, ck])..]) {
                        *r += 0.25 * v;
                    }
                }
                let at = s.at(a, [0, j, 0]);
                for (i, (x, free)) in layer[at..=at + s.cells[0]].iter_mut().zip(&inv[at..=at + s.cells[0]]).enumerate() {
                    if *free != 0.0 {
                        *x += 0.5 * (row[i / 2] + row[i.div_ceil(2)]);
                    }
                }
            }
        }
    });
}
