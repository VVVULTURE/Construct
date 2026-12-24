//! Tetrahedra of ten nodes that follow the surface: four corners and the middle of each edge, which
//! may lie off the straight line between its ends. Strain runs linearly through each, so bending and
//! the stress at a surface come out right with few of them, where cells of equal cubes have steps.

use super::*;
use nalgebra::Matrix3;
use rayon::prelude::*;
use std::collections::HashMap;

/// The corners each middle node lies between.
pub(crate) const MIDDLE: [[usize; 2]; 6] = [[0, 1], [1, 2], [2, 0], [0, 3], [1, 3], [2, 3]];
/// The nodes of each side, corners first, counter-clockwise from outside; middles follow their corners.
const SIDES: [[usize; 6]; 4] = [[0, 2, 1, 6, 5, 4], [0, 1, 3, 4, 8, 7], [1, 2, 3, 5, 9, 8], [2, 0, 3, 6, 7, 9]];
/// The four places a tetrahedron is summed at: this near to one corner, and this to the others.
const NEAR: f64 = 0.585_410_196_624_968_5;
const FAR: f64 = 0.138_196_601_125_010_5;

/// Tetrahedra of ten nodes.
#[derive(Debug, Clone, Default)]
pub struct TetMesh {
    pub nodes: Vec<DVec3>,
    /// Corners, then the middles of edges 0-1, 1-2, 2-0, 0-3, 1-3, 2-3.
    pub tets: Vec<[u32; 10]>,
    /// The sides on the outside: three corners counter-clockwise from there, then the middles after each.
    pub sides: Vec<[u32; 6]>,
}

/// The slopes of the ten shape functions by the first three of the four weights that make a place.
fn slopes(l: [f64; 4]) -> [[f64; 3]; 10] {
    let mut by = [[0.0; 4]; 10];
    for i in 0..4 {
        by[i][i] = 4.0 * l[i] - 1.0;
    }
    for (k, [a, b]) in MIDDLE.into_iter().enumerate() {
        by[4 + k][a] = 4.0 * l[b];
        by[4 + k][b] = 4.0 * l[a];
    }
    // the fourth weight is what the others leave of one
    by.map(|d| [d[0] - d[3], d[1] - d[3], d[2] - d[3]])
}

pub(crate) fn weights(l: [f64; 4]) -> [f64; 10] {
    std::array::from_fn(|n| if n < 4 { l[n] * (2.0 * l[n] - 1.0) } else { let [a, b] = MIDDLE[n - 4]; 4.0 * l[a] * l[b] })
}

pub(crate) fn places() -> [[f64; 4]; 4] {
    std::array::from_fn(|q| std::array::from_fn(|i| if i == q { NEAR } else { FAR }))
}

/// Where an element is summed, and the weights there, which make one. With straight edges the four places are
/// exact. Curved ones take fourteen, exact to the fifth power (Walkington 2000): with fewer the outside of a
/// curved element does not balance that of its neighbour, and constant strain would not be exact.
pub(crate) fn sums(p: &[DVec3; 10]) -> Vec<([f64; 4], f64)> {
    let size = (p[1] - p[0]).length_squared();
    if MIDDLE.iter().enumerate().all(|(k, [a, b])| (p[4 + k] - (p[*a] + p[*b]) / 2.0).length_squared() < 1e-24 * size) {
        return places().map(|l| (l, 0.25)).to_vec();
    }
    let one = |a: f64, w: f64| (0..4).map(move |q| (std::array::from_fn(|i| if i == q { 1.0 - 3.0 * a } else { a }), w));
    let a = 0.045_503_704_125_649_65;
    let two = MIDDLE.map(|m| (std::array::from_fn(|i| if m.contains(&i) { a } else { 0.5 - a }), 0.042_546_020_777_081_466));
    one(0.310_885_919_263_300_6, 0.112_687_925_718_015_85).chain(one(0.092_735_250_310_891_23, 0.073_493_043_116_361_95)).chain(two).collect()
}

/// Slopes in x, y and z at a place, and six times the volume a unit of the weights has there; negative
/// where the element is turned inside out.
pub(crate) fn real_slopes(p: &[DVec3; 10], l: [f64; 4]) -> ([[f64; 3]; 10], f64) {
    let s = slopes(l);
    let mut j = Matrix3::<f64>::zeros();
    for (d, x) in s.iter().zip(p) {
        for a in 0..3 {
            for b in 0..3 {
                j[(a, b)] += d[a] * x[b];
            }
        }
    }
    let det = j.determinant();
    let inv = j.try_inverse().unwrap_or_else(Matrix3::zeros);
    // (corner 3 is where the first three weights are nothing: that turns the sign)
    (s.map(|d| { let g = inv * nalgebra::Vector3::from(d); [g.x, g.y, g.z] }), -det)
}

impl TetMesh {
    /// Whether one of two tetrahedra is the other way round.
    pub(crate) fn turned(p: [DVec3; 4], q: [DVec3; 4]) -> bool {
        let v = |p: [DVec3; 4]| (p[1] - p[0]).cross(p[2] - p[0]).dot(p[3] - p[0]);
        v(p) * v(q) <= 0.0
    }

    /// From tetrahedra of four corners each, whichever way round they are; middles lie halfway.
    pub fn from_corners(points: Vec<DVec3>, tets: &[[u32; 4]]) -> TetMesh {
        let mut m = TetMesh { nodes: points, ..Default::default() };
        let mut middle: HashMap<[u32; 2], u32> = HashMap::new();
        for t in tets {
            let mut t = *t;
            let p = t.map(|n| m.nodes[n as usize]);
            if (p[1] - p[0]).cross(p[2] - p[0]).dot(p[3] - p[0]) < 0.0 {
                t.swap(0, 1);
            }
            let mut all = [0; 10];
            all[..4].copy_from_slice(&t);
            for (k, [a, b]) in MIDDLE.into_iter().enumerate() {
                let (a, b) = (t[a], t[b]);
                all[4 + k] = *middle.entry([a.min(b), a.max(b)]).or_insert_with(|| {
                    m.nodes.push((m.nodes[a as usize] + m.nodes[b as usize]) / 2.0);
                    m.nodes.len() as u32 - 1
                });
            }
            m.tets.push(all);
        }
        // a side that only one of them has is on the outside
        let mut seen: HashMap<[u32; 3], Option<[u32; 6]>> = HashMap::new();
        for t in &m.tets {
            for s in SIDES {
                let s = s.map(|n| t[n]);
                let mut k = [s[0], s[1], s[2]];
                k.sort_unstable();
                seen.entry(k).and_modify(|v| *v = None).or_insert(Some(s));
            }
        }
        m.sides = seen.into_values().flatten().collect();
        m.sides.sort_unstable();
        m
    }

    pub(crate) fn corners(&self, t: &[u32; 10]) -> [DVec3; 10] {
        t.map(|n| self.nodes[n as usize])
    }

    /// How the worst element is formed: its smallest part of volume anywhere it is looked at, over its mean.
    /// 1 for straight edges; 0 or less where one is turned inside out.
    pub fn least_form(&self) -> f64 {
        self.tets.par_iter().map(|t| self.form(t)).reduce(|| f64::INFINITY, f64::min)
    }

    fn form(&self, t: &[u32; 10]) -> f64 {
        let p = self.corners(t);
        let corner = |i: usize| std::array::from_fn(|k| (k == i) as u8 as f64);
        let middle = MIDDLE.map(|m| std::array::from_fn(|k| if m.contains(&k) { 0.5 } else { 0.0 }));
        let all: Vec<f64> = places().into_iter().chain((0..4).map(corner)).chain(middle).map(|l| real_slopes(&p, l).1).collect();
        let mean = all[..4].iter().sum::<f64>() / 4.0;
        if mean > 0.0 { all.into_iter().fold(f64::INFINITY, f64::min) / mean } else { -1.0 }
    }

    /// The elements that are formed worse than this.
    pub(crate) fn bent(&self, least: f64) -> Vec<usize> {
        (0..self.tets.len()).into_par_iter().filter(|t| self.form(&self.tets[*t]) < least).collect()
    }

    pub fn volume(&self) -> f64 {
        self.tets.iter().map(|t| { let p = self.corners(t); sums(&p).iter().map(|(l, w)| real_slopes(&p, *l).1 * w / 6.0).sum::<f64>() }).sum()
    }
}

/// A matrix of 3×3 blocks by rows, with its rows' first places.
pub(crate) struct Blocks {
    from: Vec<usize>,
    at: Vec<u32>,
    v: Vec<[f64; 9]>,
}

impl Blocks {
    /// All nothing, with a place for each two nodes that share an element.
    fn beside(m: &TetMesh) -> Blocks {
        let mut beside: Vec<Vec<u32>> = vec![vec![]; m.nodes.len()];
        for t in &m.tets {
            t.iter().for_each(|a| beside[*a as usize].extend(t));
        }
        beside.par_iter_mut().for_each(|b| { b.sort_unstable(); b.dedup() });
        let mut k = Blocks { from: vec![0], at: vec![], v: vec![] };
        for b in beside {
            k.at.extend(b);
            k.from.push(k.at.len());
        }
        k.v = vec![[0.0; 9]; k.at.len()];
        k
    }

    fn add(&mut self, tets: &[[u32; 10]], done: &[SMatrix<f64, 30, 30>]) -> Result<(), String> {
        for (t, ke) in tets.iter().zip(done) {
            for (i, a) in t.iter().enumerate() {
                let row = self.from[*a as usize]..self.from[*a as usize + 1];
                for (j, b) in t.iter().enumerate() {
                    let at = row.start + self.at[row.clone()].binary_search(b).map_err(|_| "the mesh does not hang together")?;
                    for x in 0..3 {
                        for y in 0..3 {
                            self.v[at][3 * x + y] += ke[(3 * i + x, 3 * j + y)];
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn times(&self, x: &[DVec3]) -> Vec<DVec3> {
        let mut to = vec![DVec3::ZERO; x.len()];
        self.times_into(x, &mut to);
        to
    }

    /// The same into what is there already.
    pub fn times_into(&self, x: &[DVec3], to: &mut [DVec3]) {
        to.par_chunks_mut(256).enumerate().for_each(|(c, to)| {
            for (k, to) in to.iter_mut().enumerate() {
                let i = 256 * c + k;
                let mut s = DVec3::ZERO;
                let row = self.from[i]..self.from[i + 1];
                for (b, at) in self.v[row.clone()].iter().zip(&self.at[row]) {
                    let x = x[*at as usize];
                    s += DVec3::new(b[0] * x.x + b[1] * x.y + b[2] * x.z, b[3] * x.x + b[4] * x.y + b[5] * x.z, b[6] * x.x + b[7] * x.y + b[8] * x.z);
                }
                *to = s;
            }
        });
    }
}

/// The matrix of all elements, some at a time for the memory and added up in order.
pub(crate) fn assemble(m: &TetMesh, element: impl Fn(usize) -> SMatrix<f64, 30, 30> + Sync) -> Result<Blocks, String> {
    let mut k = Blocks::beside(m);
    for (k0, some) in m.tets.chunks(4096).enumerate() {
        go_on()?;
        let done: Vec<_> = (0..some.len()).into_par_iter().map(|i| element(4096 * k0 + i)).collect();
        k.add(some, &done)?;
    }
    Ok(k)
}

/// What an element gives to the matrix: 10×10 blocks of 3×3.
pub(crate) fn stiffness(p: &[DVec3; 10], d: &M6) -> SMatrix<f64, 30, 30> {
    let mut k = SMatrix::<f64, 30, 30>::zeros();
    for (l, w) in sums(p) {
        let (g, det) = real_slopes(p, l);
        let mut b = SMatrix::<f64, 6, 30>::zeros();
        for (n, g) in g.into_iter().enumerate() {
            b.fixed_view_mut::<6, 3>(0, 3 * n).copy_from(&b_block(g));
        }
        k += b.transpose() * (d * b) * (det * w / 6.0);
    }
    k
}

/// The corners of a mesh, numbered by themselves, and its matrix seen from them.
struct Corners {
    /// By node the one or two corners it moves with.
    of: Vec<[u32; 2]>,
    number: Vec<u32>,
    at: Vec<DVec3>,
    rows: Vec<std::collections::BTreeMap<u32, f64>>,
}

struct Coarse {
    of: Vec<[u32; 2]>,
    levels: multigrid::Multigrid,
    /// Which corners are held: they are in no equation but their own.
    mine: Vec<[bool; 3]>,
}

impl Corners {
    fn new(m: &TetMesh) -> Corners {
        let mut number = vec![u32::MAX; m.nodes.len()];
        let mut at = vec![];
        for t in &m.tets {
            for v in &t[..4] {
                if number[*v as usize] == u32::MAX {
                    number[*v as usize] = at.len() as u32;
                    at.push(m.nodes[*v as usize]);
                }
            }
        }
        let mut of: Vec<[u32; 2]> = number.iter().map(|n| [*n; 2]).collect();
        for t in &m.tets {
            for (k, e) in MIDDLE.into_iter().enumerate() {
                of[t[4 + k] as usize] = e.map(|c| number[t[c] as usize]);
            }
        }
        Corners { of, number, rows: vec![Default::default(); 3 * at.len()], at }
    }

    fn add(&mut self, tets: &[[u32; 10]], each: &[SMatrix<f64, 30, 30>], held: &[[bool; 3]]) {
        // how the ten nodes move with the four corners
        let mut q = SMatrix::<f64, 10, 4>::zeros();
        (0..4).for_each(|i| q[(i, i)] = 1.0);
        MIDDLE.into_iter().enumerate().for_each(|(k, e)| e.into_iter().for_each(|c| q[(4 + k, c)] = 0.5));
        let done: Vec<SMatrix<f64, 12, 12>> = tets
            .par_iter()
            .zip(each)
            .map(|(t, k)| {
                let mut p = SMatrix::<f64, 30, 12>::zeros();
                for (i, n) in t.iter().enumerate() {
                    for a in (0..3).filter(|a| !held[*n as usize][*a]) {
                        (0..4).filter(|c| !held[t[*c] as usize][a]).for_each(|c| p[(3 * i + a, 3 * c + a)] = q[(i, c)]);
                    }
                }
                p.transpose() * k * p
            })
            .collect();
        for (t, k) in tets.iter().zip(done) {
            let at: [usize; 12] = std::array::from_fn(|i| 3 * self.number[t[i / 3] as usize] as usize + i % 3);
            for i in 0..12 {
                for j in 0..12 {
                    if k[(i, j)] != 0.0 {
                        *self.rows[at[i]].entry(at[j] as u32).or_default() += k[(i, j)];
                    }
                }
            }
        }
    }

    fn done(self, held: &[[bool; 3]]) -> Coarse {
        let mut mine = vec![[false; 3]; self.at.len()];
        self.number.iter().zip(held).filter(|n| *n.0 != u32::MAX).for_each(|(n, h)| mine[*n as usize] = *h);
        let wide = self.rows.len();
        let rows = self.rows.into_iter().enumerate().map(|(i, r)| if mine[i / 3][i % 3] || r.is_empty() { vec![(i as u32, 1.0)] } else { r.into_iter().collect() }).collect();
        Coarse { of: self.of, levels: multigrid::Multigrid::new(multigrid::Sparse::from_rows(rows, wide), &self.at, &mine), mine }
    }
}

impl Coarse {
    fn up(&self, x: &[f64], held: &[[bool; 3]]) -> Vec<f64> {
        self.of.par_iter().zip(held).flat_map_iter(|([a, b], h)| [0, 1, 2].map(|k| if h[k] { 0.0 } else { (x[3 * *a as usize + k] + x[3 * *b as usize + k]) / 2.0 })).collect()
    }

    fn down(&self, r: &[f64], held: &[[bool; 3]]) -> Vec<f64> {
        let mut out = vec![0.0; 3 * self.mine.len()];
        for ((c, h), r) in self.of.iter().zip(held).zip(r.chunks_exact(3)) {
            for k in (0..3).filter(|k| !h[*k]) {
                c.iter().filter(|c| !self.mine[**c as usize][k]).for_each(|c| out[3 * *c as usize + k] += r[k] / 2.0);
            }
        }
        out
    }
}

/// What a study with these elements found.
#[derive(Debug, Clone)]
pub struct TetResults {
    pub displacement: Vec<DVec3>,
    /// xx, yy, zz, xy, yz, zx at every node (MPa), from the elements round it, see [`at_nodes`].
    pub stress: Vec<[f64; 6]>,
    pub von_mises: Vec<f64>,
    /// How far the stress inside each element lies from that of its nodes, as von Mises (MPa): how much it is in doubt.
    pub doubt: Vec<f64>,
    pub iterations: usize,
    pub converged: bool,
}

/// Solves with some of the movements given (node, axis, mm) and forces at nodes (N).
pub fn solve_tets(m: &TetMesh, material: &Material, given: &[(u32, usize, f64)], force: &[DVec3], tolerance: f64, most: usize) -> Result<TetResults, String> {
    solve_warm(m, material, given, force, None, tolerance, most)
}

/// The same with a rise of temperature at each node (K), by which the part would grow if it could.
pub(crate) fn solve_warm(m: &TetMesh, material: &Material, given: &[(u32, usize, f64)], force: &[DVec3], warm: Option<&[f64]>, tolerance: f64, most: usize) -> Result<TetResults, String> {
    solve_by(m, material, given, force, warm, tolerance, most, false)
}

/// `plain` takes each node's own block alone to guide it: many more steps, and nothing else in common with the
/// quick way, to check that by.
#[allow(clippy::too_many_arguments)]
pub(crate) fn solve_by(m: &TetMesh, material: &Material, given: &[(u32, usize, f64)], force: &[DVec3], warm: Option<&[f64]>, tolerance: f64, most: usize, plain: bool) -> Result<TetResults, String> {
    if m.least_form() <= 0.0 {
        return Err("an element is turned inside out".into());
    }
    let d = elasticity(material);
    // the strain of a free part there, which makes no stress
    let grown = |t: &[u32; 10], l: [f64; 4]| {
        let rise = warm.map_or(0.0, |w| weights(l).iter().zip(t).map(|(a, n)| a * w[*n as usize]).sum::<f64>());
        SVector::<f64, 6>::from([1.0, 1.0, 1.0, 0.0, 0.0, 0.0]) * (rise * material.expansion)
    };
    let mut force = force.to_vec();
    if warm.is_some() {
        for t in &m.tets {
            let p = m.corners(t);
            for (l, w) in sums(&p) {
                let (g, det) = real_slopes(&p, l);
                let s = d * grown(t, l) * (det * w / 6.0);
                for (g, n) in g.into_iter().zip(t) {
                    let v = b_block(g).transpose() * s;
                    force[*n as usize] += DVec3::new(v.x, v.y, v.z);
                }
            }
        }
    }
    let (u, iterations, converged) = balance(m, given, &force, |t| stiffness(&m.corners(&m.tets[t]), &d), tolerance, most, plain)?;
    // the stress is best at the four places
    let best: Vec<[(DVec3, [f64; 6]); 4]> = m
        .tets
        .par_iter()
        .map(|t| {
            let x = m.corners(t);
            places().map(|l| {
                let g = real_slopes(&x, l).0;
                let mut e = SVector::<f64, 6>::zeros();
                for (g, n) in g.into_iter().zip(t) {
                    let v = u[*n as usize];
                    e += b_block(g) * nalgebra::Vector3::new(v.x, v.y, v.z);
                }
                (weights(l).iter().zip(x).map(|(w, x)| x * *w).sum(), (d * (e - grown(t, l))).into())
            })
        })
        .collect();
    go_on()?;
    let stress = at_nodes(m, &best);
    go_on()?;
    let mises = |[x, y, z, a, b, c]: &[f64; 6]| (((x - y).powi(2) + (y - z).powi(2) + (z - x).powi(2)) / 2.0 + 3.0 * (a * a + b * b + c * c)).sqrt();
    let von_mises = stress.iter().map(mises).collect();
    let doubt = m.tets.par_iter().zip(&best).map(|(t, own)| places().iter().zip(own).map(|(l, (_, s))| { let w = weights(*l); mises(&std::array::from_fn(|j| (0..10).map(|n| w[n] * stress[t[n] as usize][j]).sum::<f64>() - s[j])) }).fold(0.0, f64::max)).collect();
    Ok(TetResults { displacement: u, stress, von_mises, doubt, iterations, converged })
}

/// The movements at which elements as stiff as `element` says balance forces at the nodes, with some movements given;
/// how many steps that took, and whether it settled.
pub(crate) fn balance(m: &TetMesh, given: &[(u32, usize, f64)], force: &[DVec3], element: impl Fn(usize) -> SMatrix<f64, 30, 30> + Sync, tolerance: f64, most: usize, plain: bool) -> Result<(Vec<DVec3>, usize, bool), String> {
    let n = m.nodes.len();
    let mut held = vec![[false; 3]; n];
    let mut u = vec![DVec3::ZERO; n];
    for (node, a, v) in given {
        held[*node as usize][*a] = true;
        u[*node as usize][*a] = *v;
    }
    let ground = Ground::new(m, held, element)?;
    let free = |i: usize, v: DVec3| ground.free(i, v);
    let ease = |r: &[DVec3]| if plain { ground.plainly(r) } else { ground.ease(r) };
    // in pieces of one size, whatever the threads
    let dot = |a: &[DVec3], b: &[DVec3]| a.par_chunks(4096).zip(b.par_chunks(4096)).map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.dot(*b)).sum::<f64>()).collect::<Vec<_>>().iter().sum::<f64>();
    let mut r: Vec<DVec3> = ground.times(&u).into_iter().zip(force).enumerate().map(|(i, (k, f))| free(i, *f - k)).collect();
    let whole = dot(&r, &r).sqrt();
    let mut z = ease(&r);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let (mut iterations, mut converged) = (0, whole == 0.0);
    while !converged && iterations < most {
        if stopped() {
            return Err(STOPPED.into());
        }
        iterations += 1;
        let kp: Vec<DVec3> = ground.times(&p).into_iter().enumerate().map(|(i, v)| free(i, v)).collect();
        let a = rz / dot(&p, &kp);
        if !(a.is_finite() && a > 0.0) {
            break;
        }
        u.par_iter_mut().zip(&p).for_each(|(u, p)| *u += *p * a);
        r.par_iter_mut().zip(&kp).for_each(|(r, k)| *r -= *k * a);
        converged = dot(&r, &r).sqrt() <= tolerance * whole;
        z = ease(&r);
        let next = dot(&r, &z);
        let b = next / rz;
        rz = next;
        p.par_iter_mut().zip(&z).for_each(|(p, z)| *p = *z + *p * b);
    }
    Ok((u, iterations, converged))
}

/// All elements as one matrix with some directions held, and the quick way to about what balances forces on it.
pub(crate) struct Ground {
    k: Blocks,
    held: Vec<[bool; 3]>,
    /// Each node's own block, with what is held taken out, turned round.
    own: Vec<Matrix3<f64>>,
    grid: Coarse,
    stretch: f64,
}

fn flat(v: &[DVec3]) -> Vec<f64> {
    v.iter().flat_map(|v| v.to_array()).collect()
}

fn nodes(v: &[f64]) -> Vec<DVec3> {
    v.chunks_exact(3).map(DVec3::from_slice).collect()
}

impl Ground {
    pub fn new(m: &TetMesh, held: Vec<[bool; 3]>, element: impl Fn(usize) -> SMatrix<f64, 30, 30> + Sync) -> Result<Ground, String> {
        let n = m.nodes.len();
        let mut k = Blocks::beside(m);
        // the same with the corners alone, middles moving halfway between them: the first coarse level
        let mut coarse = Corners::new(m);
        // some at a time, for the memory, and added up in order, so that the threads do not matter
        for (k0, some) in m.tets.chunks(4096).enumerate() {
            go_on()?;
            let done: Vec<_> = (0..some.len()).into_par_iter().map(|i| element(4096 * k0 + i)).collect();
            coarse.add(some, &done, &held);
            k.add(some, &done)?;
        }
        let own: Vec<Matrix3<f64>> = (0..n)
            .into_par_iter()
            .map(|i| {
                let q = k.from[i] + k.at[k.from[i]..k.from[i + 1]].binary_search(&(i as u32)).unwrap_or(0);
                let b = Matrix3::from_fn(|x, y| if held[i][x] || held[i][y] { (x == y) as u8 as f64 } else { k.v[q][3 * x + y] });
                b.try_inverse().unwrap_or_else(Matrix3::identity)
            })
            .collect();
        go_on()?;
        let grid = coarse.done(&held);
        go_on()?;
        let mut g = Ground { k, held, own, grid, stretch: 0.0 };
        g.stretch = multigrid::stretch(3 * n, |x| g.over(&g.through(x)));
        Ok(g)
    }

    fn free(&self, i: usize, v: DVec3) -> DVec3 {
        DVec3::from_array([0, 1, 2].map(|a| if self.held[i][a] { 0.0 } else { v[a] }))
    }

    pub fn times(&self, x: &[DVec3]) -> Vec<DVec3> {
        self.k.times(x)
    }

    fn over(&self, r: &[f64]) -> Vec<f64> {
        r.par_chunks(3).zip(&self.own).enumerate().flat_map_iter(|(i, (r, b))| { let v = b * nalgebra::Vector3::new(r[0], r[1], r[2]); self.free(i, DVec3::new(v.x, v.y, v.z)).to_array() }).collect()
    }

    fn through(&self, x: &[f64]) -> Vec<f64> {
        flat(&self.times(&nodes(x)).into_iter().enumerate().map(|(i, v)| self.free(i, v)).collect::<Vec<_>>())
    }

    /// By each node's own block alone.
    fn plainly(&self, r: &[DVec3]) -> Vec<DVec3> {
        nodes(&self.over(&flat(r)))
    }

    /// About the movements that balance these forces.
    pub fn ease(&self, r: &[DVec3]) -> Vec<DVec3> {
        let b = flat(r);
        let (through, over) = (|x: &[f64]| self.through(x), |r: &[f64]| self.over(r));
        let mut x = multigrid::smooth(3, self.stretch, &b, None, through, over);
        let left: Vec<f64> = b.iter().zip(through(&x)).map(|(b, a)| b - a).collect();
        let more = self.grid.down(&left, &self.held);
        x.iter_mut().zip(self.grid.up(&self.grid.levels.solve(&more), &self.held)).for_each(|(x, m)| *x += m);
        nodes(&multigrid::smooth(3, self.stretch, &b, Some(x), through, over))
    }
}

/// Stress at the nodes from what it is at the best places of the elements, as Zienkiewicz and Zhu have it (The
/// superconvergent patch recovery, 1992): round each corner a polynomial of the second degree goes as near
/// as it can to all of them, the nearest above all, and tells the stress there. On the outside, where few elements meet, those round
/// their other corners count too. A middle takes the mean of what is told round its two ends.
pub(crate) fn at_nodes(m: &TetMesh, best: &[[(DVec3, [f64; 6]); 4]]) -> Vec<[f64; 6]> {
    let n = m.nodes.len();
    let mut round: Vec<Vec<u32>> = vec![vec![]; n];
    for (i, t) in m.tets.iter().enumerate() {
        t[..4].iter().for_each(|v| round[*v as usize].push(i as u32));
    }
    let powers = |p: DVec3| [1.0, p.x, p.y, p.z, p.x * p.x, p.y * p.y, p.z * p.z, p.x * p.y, p.y * p.z, p.z * p.x];
    type Told = (DVec3, f64, SMatrix<f64, 10, 6>);
    let told: Vec<Option<Told>> = (0..n)
        .into_par_iter()
        .map(|v| {
            let own = round[v].first()?;
            let at = m.nodes[v];
            let mut all = round[v].clone();
            // so many that the ten terms are told several times over, also at an edge
            if all.len() < 15 {
                let mut more: Vec<u32> = all.iter().flat_map(|t| m.tets[*t as usize][..4].iter().flat_map(|c| round[*c as usize].iter().copied())).collect();
                more.sort_unstable();
                more.dedup();
                all = more;
            }
            let far = all.iter().flat_map(|t| best[*t as usize].iter().map(|b| b.0.distance(at))).fold(0.0, f64::max).max(1e-300);
            let (mut a, mut b) = (SMatrix::<f64, 10, 10>::zeros(), SMatrix::<f64, 10, 6>::zeros());
            // counted alike, a steep corner at the rim of the ring would bend the polynomial far off in its middle
            // (and the very nearest alone, where small elements meet large ones, would make it swing)
            let ring = round[v].iter().flat_map(|t| best[*t as usize].iter().map(|b| b.0.distance(at))).sum::<f64>() / (4 * round[v].len()) as f64;
            for (p, s) in all.iter().flat_map(|t| best[*t as usize]) {
                let w = 1.0 / (1.0 + (p.distance(at) / (0.5 * ring)).powi(4));
                let q = powers((p - at) / far);
                for i in 0..10 {
                    for j in 0..10 {
                        a[(i, j)] += w * q[i] * q[j];
                    }
                    for j in 0..6 {
                        b[(i, j)] += w * q[i] * s[j];
                    }
                }
            }
            // where the places do not tell all ten terms, those that are not told stay near nothing
            let many = a[(0, 0)];
            (1..10).for_each(|i| a[(i, i)] += 1e-9 * many);
            let c = a.cholesky().map(|c| c.solve(&b)).filter(|c| c.iter().all(|v| v.is_finite())).unwrap_or_else(|| {
                let mut c = SMatrix::<f64, 10, 6>::zeros();
                (0..6).for_each(|j| c[(0, j)] = best[*own as usize].iter().map(|b| b.1[j]).sum::<f64>() / 4.0);
                c
            });
            Some((at, far, c))
        })
        .collect();
    let read = |v: usize, p: DVec3| told[v].as_ref().map(|(at, far, c)| { let q = powers((p - *at) / *far); [0, 1, 2, 3, 4, 5].map(|j| (0..10).map(|i| q[i] * c[(i, j)]).sum::<f64>()) });
    let mut out: Vec<[f64; 6]> = (0..n).into_par_iter().map(|v| read(v, m.nodes[v]).unwrap_or_default()).collect();
    for t in &m.tets {
        for (k, [a, b]) in MIDDLE.into_iter().enumerate() {
            let v = t[4 + k] as usize;
            if let (Some(x), Some(y)) = (read(t[a] as usize, m.nodes[v]), read(t[b] as usize, m.nodes[v])) {
                out[v] = std::array::from_fn(|j| (x[j] + y[j]) / 2.0);
            }
        }
    }
    out
}

/// Forces at the nodes that a pull of so many N/mm³ makes within the elements, told by the place.
pub(crate) fn pull_in(m: &TetMesh, pull: impl Fn(DVec3) -> DVec3) -> Vec<DVec3> {
    let mut f = vec![DVec3::ZERO; m.nodes.len()];
    for t in &m.tets {
        let p = m.corners(t);
        for (l, w) in sums(&p) {
            let full = weights(l);
            let at: DVec3 = full.iter().zip(p).map(|(w, x)| x * *w).sum();
            let q = pull(at) * (real_slopes(&p, l).1 * w / 6.0);
            t.iter().zip(full).for_each(|(n, w)| f[*n as usize] += q * w);
        }
    }
    f
}

/// Forces at the nodes that a push of so many MPa in some direction makes over sides, told by the place
/// and the way out there. Summed at seven places, right for curved sides as well.
pub fn push_on(m: &TetMesh, sides: &[[u32; 6]], pull: impl Fn(DVec3, DVec3) -> DVec3) -> Vec<DVec3> {
    let mut f = vec![DVec3::ZERO; m.nodes.len()];
    let (a, b) = (0.101_286_507_323_456_3, 0.470_142_064_105_115_1);
    let three = |s: f64| [[1.0 - 2.0 * s, s, s], [s, 1.0 - 2.0 * s, s], [s, s, 1.0 - 2.0 * s]];
    let all = std::iter::once(([1.0 / 3.0; 3], 0.225)).chain(three(a).map(|l| (l, 0.125_939_180_544_827_2))).chain(three(b).map(|l| (l, 0.132_394_152_788_506_2)));
    let all: Vec<_> = all.collect();
    for s in sides {
        let p = s.map(|n| m.nodes[n as usize]);
        for (l, w) in &all {
            // as the side of a tetrahedron whose fourth weight is nothing: its nodes there are these
            const HERE: [usize; 6] = [0, 1, 2, 4, 5, 6];
            let (ten, by) = (weights([l[0], l[1], l[2], 0.0]), slopes([l[0], l[1], l[2], 0.0]));
            let (full, slope) = (HERE.map(|n| ten[n]), HERE.map(|n| by[n]));
            let (mut at, mut du, mut dv) = (DVec3::ZERO, DVec3::ZERO, DVec3::ZERO);
            for k in 0..6 {
                at += p[k] * full[k];
                du += p[k] * (slope[k][1] - slope[k][0]);
                dv += p[k] * (slope[k][2] - slope[k][0]);
            }
            let n = du.cross(dv);
            let q = pull(at, n.normalize_or_zero()) * (n.length() / 2.0 * w);
            for k in 0..6 {
                f[s[k] as usize] += q * full[k];
            }
        }
    }
    f
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Blocks of six tetrahedra each, laid out in a box of 1×1×1 and moved from there, middles as well.
    pub fn mapped(n: [u32; 3], to: impl Fn(DVec3) -> DVec3) -> TetMesh {
        let id = |c: [u32; 3]| (c[2] * (n[1] + 1) + c[1]) * (n[0] + 1) + c[0];
        let mut points = vec![];
        for k in 0..=n[2] { for j in 0..=n[1] { for i in 0..=n[0] { points.push(DVec3::new(i as f64 / n[0] as f64, j as f64 / n[1] as f64, k as f64 / n[2] as f64)) } } }
        let mut tets = vec![];
        for k in 0..n[2] { for j in 0..n[1] { for i in 0..n[0] {
            for [a, b, c] in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
                let mut at = [i, j, k];
                let mut t = [id(at); 4];
                for (q, x) in [a, b, c].into_iter().enumerate() { at[x] += 1; t[q + 1] = id(at); }
                tets.push(t);
            }
        } } }
        let mut m = TetMesh::from_corners(points, &tets);
        m.nodes.iter_mut().for_each(|p| *p = to(*p));
        m
    }

    pub fn sides_where(m: &TetMesh, on: impl Fn(DVec3) -> bool) -> Vec<[u32; 6]> {
        m.sides.iter().filter(|s| s.iter().all(|n| on(m.nodes[*n as usize]))).copied().collect()
    }

    pub fn held(m: &TetMesh, axis: usize, on: impl Fn(DVec3) -> bool) -> Vec<(u32, usize, f64)> {
        (0..m.nodes.len()).filter(|n| on(m.nodes[*n])).map(|n| (n as u32, axis, 0.0)).collect()
    }

    /// Whatever the elements look like: when the outside moves by a linear rule, so does the inside, and the
    /// stress is that of the rule everywhere.
    #[test]
    fn constant_strain_is_exact() {
        let bend = |p: DVec3| {
            let inner = p.to_array().iter().all(|v| *v > 0.01 && *v < 0.99);
            // the inner corners and middles shaken, the middles off their lines as well
            let shake = |s: f64| 0.012 * (p.x * 51.0 * s + p.y * 37.0 + p.z * 23.0 / s).sin();
            10.0 * (p + if inner { DVec3::new(shake(1.0), shake(2.0), shake(3.0)) } else { DVec3::ZERO })
        };
        let m = mapped([3, 3, 3], bend);
        assert!(m.least_form() > 0.2, "{}", m.least_form());
        assert!((m.volume() - 1000.0).abs() < 1e-9);
        let rule = |p: DVec3| DVec3::new(1e-3 * p.x + 2e-4 * p.y, -3e-4 * p.y + 5e-4 * p.z, 1e-4 * p.x + 7e-4 * p.z);
        let outer = |p: DVec3| p.to_array().iter().any(|v| *v < 1e-9 || *v > 10.0 - 1e-9);
        let given: Vec<_> = (0..m.nodes.len()).filter(|n| outer(m.nodes[*n])).flat_map(|n| (0..3).map(move |a| (n, a))).map(|(n, a)| (n as u32, a, rule(m.nodes[n])[a])).collect();
        assert!(given.len() < 3 * m.nodes.len());
        let r = solve_tets(&m, &Material::STEEL, &given, &vec![DVec3::ZERO; m.nodes.len()], 1e-13, 2000).unwrap();
        assert!(r.converged);
        let strain = SVector::<f64, 6>::from([1e-3, -3e-4, 7e-4, 2e-4, 5e-4, 1e-4]);
        let expected = elasticity(&Material::STEEL) * strain;
        let off = r.stress.iter().flat_map(|s| (0..6).map(|i| (s[i] - expected[i]).abs())).fold(0.0, f64::max) / expected.amax();
        let moved = m.nodes.iter().zip(&r.displacement).map(|(p, u)| (*u - rule(*p)).length()).fold(0.0, f64::max) / 0.01;
        // von Mises by another way: from the three main stresses, which are the roots of the tensor
        let e = expected;
        let main = Matrix3::new(e[0], e[3], e[5], e[3], e[1], e[4], e[5], e[4], e[2]).symmetric_eigenvalues();
        let one = (((main[0] - main[1]).powi(2) + (main[1] - main[2]).powi(2) + (main[2] - main[0]).powi(2)) / 2.0).sqrt();
        assert!(e[3].abs() > 0.05 * one && r.von_mises.iter().all(|v| (v / one - 1.0).abs() < 1e-9), "{one}");
        println!("stress off by {off:.1e}, movement by {moved:.1e}, form {:.2}", m.least_form());
        assert!(off < 1e-9 && moved < 1e-9, "{off} {moved}");
    }

    /// 100 × 10 × 5 bent by 100 N at its end, by Timoshenko's beam: F L³ / 3 E I + F L / κ G A, with
    /// Cowper's κ = 10 (1 + ν) / (12 + 11 ν) for a rectangle.
    #[test]
    fn a_slender_beam_bends_as_it_should() {
        let s = Material::STEEL;
        let (inertia, area) = (5.0 * 1000.0 / 12.0, 50.0);
        let shear = s.youngs / (2.0 * (1.0 + s.poisson)) * area * 10.0 * (1.0 + s.poisson) / (12.0 + 11.0 * s.poisson);
        let expected = 100.0 * 1e6 / (3.0 * s.youngs * inertia) + 100.0 * 100.0 / shear;
        for n in [[10, 1, 1], [20, 2, 1]] {
            let m = mapped(n, |p| p * DVec3::new(100.0, 10.0, 5.0));
            let given: Vec<_> = (0..3).flat_map(|a| held(&m, a, |p| p.x < 1e-9)).collect();
            let f = push_on(&m, &sides_where(&m, |p| p.x > 100.0 - 1e-9), |_, _| DVec3::new(0.0, -100.0 / area, 0.0));
            assert!((f.iter().copied().sum::<DVec3>() - DVec3::new(0.0, -100.0, 0.0)).length() < 1e-9);
            let r = solve_tets(&m, &s, &given, &f, 1e-10, 5000).unwrap();
            let end: Vec<f64> = (0..m.nodes.len()).filter(|n| m.nodes[*n].x > 100.0 - 1e-9).map(|n| -r.displacement[n].y).collect();
            let got = end.iter().sum::<f64>() / end.len() as f64;
            println!("{n:?}: {got:.6} of {expected:.6} mm, {:+.2} %, {} steps", 100.0 * (got / expected - 1.0), r.iterations);
            assert!(r.converged && (got / expected - 1.0).abs() < if n[0] == 10 { 0.03 } else { 0.01 });
        }
    }

    /// Lamé: a tube of radius 10 to 20 under 100 MPa from within, its length held: hoop stress
    /// p (ro² + ri²) / (ro² - ri²) = 166.667 MPa inside and 2 p ri² / (ro² - ri²) = 66.667 outside.
    #[test]
    fn a_thick_tube_has_lames_stress() {
        let mut off = vec![];
        for n in [2u32, 4, 8] {
            let m = mapped([n, 2 * n, 1], |p| { let (r, a) = (10.0 + 10.0 * p.x, p.y * std::f64::consts::FRAC_PI_2); DVec3::new(r * a.cos(), r * a.sin(), p.z * 10.0 / n as f64) });
            assert!(m.least_form() > 0.0);
            let far = |p: DVec3| p.x.hypot(p.y);
            let given = [held(&m, 0, |p| p.x.abs() < 1e-9), held(&m, 1, |p| p.y.abs() < 1e-9), held(&m, 2, |p| p.z < 1e-9 || p.z > 10.0 / n as f64 - 1e-9)].concat();
            let f = push_on(&m, &sides_where(&m, |p| (far(p) - 10.0).abs() < 1e-6), |_, out| -out * 100.0);
            let r = solve_tets(&m, &Material::STEEL, &given, &f, 1e-11, 5000).unwrap();
            assert!(r.converged);
            // the worst of all nodes at a radius, not the mean
            let hoop = |at: f64, expected: f64| {
                (0..m.nodes.len()).filter(|n| (far(m.nodes[*n]) - at).abs() < 1e-6).map(|n| {
                    let (p, s) = (m.nodes[n], r.stress[n]);
                    let (c, k) = (p.x / at, p.y / at);
                    let v = s[0] * k * k + s[1] * c * c - 2.0 * s[3] * c * k;
                    (v / expected - 1.0).abs()
                }).fold(0.0, f64::max)
            };
            off.push([hoop(10.0, 500.0 / 3.0), hoop(20.0, 200.0 / 3.0)]);
            println!("{n} through the wall, {} elements: worst off {:.3} % inside, {:.3} % outside, {} steps", m.tets.len(), 100.0 * off[off.len() - 1][0], 100.0 * off[off.len() - 1][1], r.iterations);
        }
        assert!(off.windows(2).all(|w| w[1][0] < 0.6 * w[0][0] && w[1][1] < 0.6 * w[0][1]), "{off:?}");
        assert!(off[2][0] < 0.02 && off[2][1] < 0.02, "{off:?}");
    }

    /// A strip pulled along with a round hole a fifth as wide as it. The highest stress over the mean in the
    /// section that is left is 3.000 - 3.140 x + 3.667 x² - 1.527 x³ with x = d/D (Pilkey, Formulas for Stress,
    /// Strain, and Structural Matrices, 2nd edition, as amesweb.info gives it): 2.507 here. Heywood's
    /// 2 + (1 - x)³ is 2.512.
    #[test]
    fn a_hole_in_a_strip_has_the_known_factor() {
        let x: f64 = 0.2;
        let expected = 3.0 - 3.14 * x + 3.667 * x * x - 1.527 * x * x * x;
        // without sideways contraction the strip is in plane stress, whatever its thickness
        let steel = Material { poisson: 0.0, ..Material::STEEL };
        let mut off = vec![];
        for n in [6u32, 12, 24] {
            // a quarter: the hole of radius 1 at the corner, 5 to the side, 20 along
            let m = mapped([n, 2 * n, 1], |p| {
                let a = p.y * std::f64::consts::FRAC_PI_2;
                let from = DVec3::new(a.cos(), a.sin(), 0.0);
                // the outer end runs up the far edge, then back along the side
                let to = if p.y <= 0.5 { DVec3::new(20.0, 10.0 * p.y, 0.0) } else { DVec3::new(20.0 * (2.0 - 2.0 * p.y), 5.0, 0.0) };
                from.lerp(to, (5.0 * p.x).exp_m1() / 5f64.exp_m1()) + DVec3::Z * p.z * 0.3
            });
            assert!(m.least_form() > 0.0, "{}", m.least_form());
            let given = [held(&m, 0, |p| p.x.abs() < 1e-9), held(&m, 1, |p| p.y.abs() < 1e-9), held(&m, 2, |p| p.z < 1e-9)].concat();
            let f = push_on(&m, &sides_where(&m, |p| p.x > 20.0 - 1e-9), |_, _| DVec3::X * 100.0);
            let r = solve_tets(&m, &steel, &given, &f, 1e-10, 20_000).unwrap();
            assert!(r.converged);
            let top = r.stress.iter().map(|s| s[0]).fold(0.0, f64::max) / (100.0 / 0.8);
            println!("{n}: {top:.4} of {expected:.4}, {} steps", r.iterations);
            off.push((top / expected - 1.0).abs());
        }
        assert!(off[1] < 0.01 && off[2] < 0.01, "{off:?}");
    }

    /// NAFEMS LE10, a thick plate under pressure (The Standard NAFEMS Benchmarks, TNSB Rev. 3, 1990): a quarter
    /// between the ellipses 2 × 1 and 3.25 × 2.75 m, 0.6 m thick, 1 MPa on top. Its outer side is held in x and y
    /// and at half its height in z. The stress along y at the inner end of the long axis, on top: -5.38 MPa.
    /// Shape and supports as in the case files of Fino (seamplex.com, 012-nafems-le10).
    #[test]
    fn nafems_le10_thick_plate() {
        let material = Material { youngs: 210e3, poisson: 0.3, ..Material::STEEL };
        let mut off = vec![];
        for n in [[8u32, 12, 4], [12, 18, 6]] {
            let m = mapped(n, |p| {
                let (s, c) = (p.y * std::f64::consts::FRAC_PI_2).sin_cos();
                DVec3::new(2.0 * c, s, 0.0).lerp(DVec3::new(3.25 * c, 2.75 * s, 0.0), p.x) + DVec3::Z * 0.6 * p.z
            });
            let outer = |p: DVec3| ((p.x / 3.25).powi(2) + (p.y / 2.75).powi(2) - 1.0).abs() < 1e-9;
            let given = [held(&m, 0, |p| p.x.abs() < 1e-9 || outer(p)), held(&m, 1, |p| p.y.abs() < 1e-9 || outer(p)), held(&m, 2, |p| outer(p) && (p.z - 0.3).abs() < 1e-9)].concat();
            let f = push_on(&m, &sides_where(&m, |p| p.z > 0.6 - 1e-9), |_, _| -DVec3::Z);
            let r = solve_tets(&m, &material, &given, &f, 1e-10, 20_000).unwrap();
            assert!(r.converged);
            let d = (0..m.nodes.len()).find(|n| m.nodes[*n].distance(DVec3::new(2.0, 0.0, 0.6)) < 1e-9).unwrap();
            println!("{n:?}: {} nodes, {:.3} of -5.38 MPa, {} steps", m.nodes.len(), r.stress[d][1], r.iterations);
            off.push((r.stress[d][1] / -5.38 - 1.0).abs());
        }
        // finer still, 27,489 nodes give -5.379
        assert!(off[0] < 0.02 && off[1] < 0.005, "{off:?}");
    }

    #[test]
    fn elements_inside_out_are_refused() {
        let mut m = mapped([1, 1, 1], |p| p);
        assert_eq!(m.sides.len(), 12);
        let mid = m.tets[0][4] as usize;
        m.nodes[mid] += DVec3::splat(2.0);
        assert!(m.least_form() < 0.0);
        assert!(solve_tets(&m, &Material::STEEL, &[], &vec![DVec3::ZERO; m.nodes.len()], 1e-9, 10).unwrap_err().contains("inside out"));
    }
}
