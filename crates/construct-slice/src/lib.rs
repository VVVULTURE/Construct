//! Programs for machines that take material away: milling, turning, cutting out of sheets and nesting,
//! with what checks them before they are written. (Prints are left to a slicing program.)
//!
//! A part's cross-section is rasterised onto a fine grid. A Euclidean distance transform gives every
//! cell's distance to the part's edge; iso-lines of it, traced by marching squares with linear
//! interpolation, are where the middle of a cutter goes. This handles any topology (holes, islands,
//! thin walls) without polygon offsetting.

pub mod cam;
pub mod check;
pub mod nest;
pub mod ownpost;
pub mod report;
pub mod sheet;
pub mod tabs;
pub mod cam3d;
pub mod even;
pub mod mill;
mod steep;
pub mod turn;
pub mod tools;

use construct_mesh::TriMesh;
use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::fmt::Write;

/// A raster grid over the part's footprint.
struct Grid {
    o: DVec2,
    cell: f64,
    nx: usize,
    ny: usize,
}

impl Grid {
    fn idx(&self, i: usize, j: usize) -> usize {
        j * self.nx + i
    }
    fn centre(&self, i: usize, j: usize) -> DVec2 {
        self.o + DVec2::new((i as f64 + 0.5) * self.cell, (j as f64 + 0.5) * self.cell)
    }
}

type Bits = Vec<u64>;

fn bit(b: &Bits, i: usize) -> bool {
    b[i >> 6] >> (i & 63) & 1 == 1
}
fn set(b: &mut Bits, i: usize) {
    b[i >> 6] |= 1 << (i & 63);
}

/// The section of the mesh at height z, as segments that all go the same way round the material.
pub(crate) fn section(pos: &[DVec3], idx: &[u32], z: f64) -> Vec<(DVec2, DVec2)> {
    let mut out = Vec::new();
    for t in idx.chunks_exact(3) {
        let p = [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]];
        let mut pts = Vec::with_capacity(2);
        let mut down_first = false;
        for k in 0..3 {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            if (a.z < z) != (b.z < z) {
                // from the lower end, whichever way round this triangle has the edge: its neighbour
                // must get the very same place, to the last digit
                let (lo, hi) = if a.z < z { (a, b) } else { (b, a) };
                pts.push((lo + (hi - lo) * ((z - lo.z) / (hi.z - lo.z))).truncate());
                if pts.len() == 1 && a.z >= z {
                    down_first = true;
                }
            }
        }
        if pts.len() == 2 {
            out.push(if down_first { (pts[1], pts[0]) } else { (pts[0], pts[1]) });
        }
    }
    out
}

/// The stretches a line is in the material, from where it crosses the outline and which way
/// round the outline goes there. Counting the turns keeps bodies that overlap solid and hollows
/// hollow. A mesh whose turns do not add up is filled between every other crossing.
fn material(xs: &mut [(f64, i32)], mut each: impl FnMut(f64, f64)) {
    xs.sort_by(|a, b| a.0.total_cmp(&b.0));
    if xs.iter().map(|x| x.1).sum::<i32>() != 0 {
        xs.chunks_exact(2).for_each(|p| each(p[0].0, p[1].0));
        return;
    }
    let (mut turns, mut from) = (0, 0.0);
    for (x, t) in xs.iter() {
        if turns == 0 {
            from = *x;
        }
        turns += t;
        if turns == 0 {
            each(from, *x);
        }
    }
}

/// The stretches of material along the middle of each row of cells: row, from, to.
fn runs(g: &Grid, segs: &[(DVec2, DVec2)], mut each: impl FnMut(usize, f64, f64)) {
    let mut rows: Vec<Vec<(f64, i32)>> = vec![Vec::new(); g.ny];
    for (a, b) in segs {
        let (lo, hi, turn) = if a.y < b.y { (a, b, 1) } else { (b, a, -1) };
        // a row to spare at both ends: whether a row is in is decided below, where a piece that
        // starts exactly on it counts and the one that ends there does not
        let j0 = (((lo.y - g.o.y) / g.cell) - 0.5).floor().max(0.0) as usize;
        let j1 = (((hi.y - g.o.y) / g.cell) - 0.5).ceil().min(g.ny as f64 - 1.0);
        if j1 < 0.0 {
            continue;
        }
        for (j, row) in rows.iter_mut().enumerate().take(j1 as usize + 1).skip(j0) {
            let y = g.o.y + (j as f64 + 0.5) * g.cell;
            if y < lo.y || y >= hi.y {
                continue;
            }
            row.push((lo.x + (hi.x - lo.x) * (y - lo.y) / (hi.y - lo.y), turn));
        }
    }
    for (j, xs) in rows.iter_mut().enumerate() {
        material(xs, |a, b| each(j, a, b));
    }
}

/// The cells whose centres are in the material inside a set of segments.
fn rasterise(g: &Grid, segs: &[(DVec2, DVec2)]) -> Bits {
    let mut m = vec![0u64; (g.nx * g.ny).div_ceil(64)];
    runs(g, segs, |j, a, b| {
        let i0 = (((a - g.o.x) / g.cell) - 0.5).ceil().max(0.0) as usize;
        let i1 = (((b - g.o.x) / g.cell) - 0.5).floor();
        if i1 >= 0.0 {
            (i0..=(i1 as usize).min(g.nx - 1)).for_each(|i| set(&mut m, g.idx(i, j)));
        }
    });
    m
}

/// 1D squared distance transform (Felzenszwalb & Huttenlocher).
fn edt1(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        if f[q] == f64::INFINITY {
            continue;
        }
        loop {
            let p = v[k];
            if f[p] == f64::INFINITY {
                // nothing to the left yet
                v[k] = q;
                z[k] = f64::NEG_INFINITY;
                z[k + 1] = f64::INFINITY;
                break;
            }
            let s = ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2.0 * (q as f64 - p as f64));
            if s <= z[k] {
                if k == 0 {
                    v[0] = q;
                    z[0] = f64::NEG_INFINITY;
                    z[1] = f64::INFINITY;
                    break;
                }
                k -= 1;
                continue;
            }
            k += 1;
            v[k] = q;
            z[k] = s;
            z[k + 1] = f64::INFINITY;
            break;
        }
    }
    if f[v[0]] == f64::INFINITY && k == 0 {
        d.iter_mut().for_each(|x| *x = f64::INFINITY);
        return;
    }
    k = 0;
    for (q, dq) in d.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let p = v[k];
        *dq = (q as f64 - p as f64).powi(2) + f[p];
    }
}

/// Distance (mm) from each cell where `inside` is true to the nearest cell where it is false,
/// less half a cell (so it approximates the distance to the boundary). Cells outside get 0.
fn distance_inside(g: &Grid, m: &Bits, inside: bool) -> Vec<f64> {
    let (nx, ny) = (g.nx, g.ny);
    let mut f = vec![0.0; nx * ny];
    for (i, x) in f.iter_mut().enumerate() {
        *x = if bit(m, i) == inside { f64::INFINITY } else { 0.0 };
    }
    let n = nx.max(ny);
    let (mut v, mut z, mut col, mut out) = (vec![0usize; n], vec![0.0; n + 1], vec![0.0; n], vec![0.0; n]);
    for i in 0..nx {
        for j in 0..ny {
            col[j] = f[j * nx + i];
        }
        edt1(&col[..ny], &mut out[..ny], &mut v, &mut z);
        for j in 0..ny {
            f[j * nx + i] = out[j];
        }
    }
    for j in 0..ny {
        let row = &mut f[j * nx..(j + 1) * nx];
        col[..nx].copy_from_slice(row);
        edt1(&col[..nx], &mut out[..nx], &mut v, &mut z);
        row.copy_from_slice(&out[..nx]);
    }
    f.iter().map(|d| if *d == 0.0 { 0.0 } else { (d.sqrt() - 0.5).max(0.0) * g.cell }).collect()
}

/// Douglas–Peucker simplification of an open polyline to within `tol`.
fn simplify(pts: &[DVec2], tol: f64) -> Vec<DVec2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (pa, pb) = (pts[a], pts[b]);
        let ab = pb - pa;
        let l2 = ab.length_squared();
        let mut best = (0.0, 0usize);
        for (i, p) in pts.iter().enumerate().take(b).skip(a + 1) {
            let d = if l2 < 1e-24 { (*p - pa).length() } else { ((*p - pa).perp_dot(ab)).abs() / l2.sqrt() };
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    pts.iter().zip(keep).filter(|(_, k)| *k).map(|(p, _)| *p).collect()
}

/// A closed loop simplified: split at its farthest point from the start so both halves keep
/// their shape.
fn simplify_closed(pts: &[DVec2], tol: f64) -> Vec<DVec2> {
    if pts.len() < 4 {
        return pts.to_vec();
    }
    let far = (1..pts.len()).max_by(|&i, &j| (pts[i] - pts[0]).length_squared().partial_cmp(&(pts[j] - pts[0]).length_squared()).unwrap()).unwrap();
    let mut a = simplify(&pts[..=far], tol);
    let mut tail: Vec<DVec2> = pts[far..].to_vec();
    tail.push(pts[0]);
    let b = simplify(&tail, tol);
    a.pop();
    a.extend(&b[..b.len() - 1]);
    a
}

/// The part's outline at one height, to measure from.
pub(crate) struct Outline<'a> {
    segs: &'a [(DVec2, DVec2)],
    near: HashMap<(i64, i64), Vec<u32>>,
    /// The pieces that pass each millimetre or so of y.
    rows: HashMap<i64, Vec<u32>>,
    cell: f64,
}

impl Outline<'_> {
    /// For places up to `reach` from the outline.
    pub(crate) fn new(segs: &[(DVec2, DVec2)], reach: f64) -> Outline<'_> {
        let cell = reach.max(1.0);
        let mut near: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let mut rows: HashMap<i64, Vec<u32>> = HashMap::new();
        let at = |v: f64| (v / cell).floor() as i64;
        for (k, (a, b)) in segs.iter().enumerate() {
            let (lo, hi) = (a.min(*b) - DVec2::splat(reach), a.max(*b) + DVec2::splat(reach));
            (at(a.y.min(b.y))..=at(a.y.max(b.y))).for_each(|j| rows.entry(j).or_default().push(k as u32));
            for j in at(lo.y)..=at(hi.y) {
                for i in at(lo.x)..=at(hi.x) {
                    // a long slanted line passes most of its box by
                    let mid = DVec2::new((i as f64 + 0.5) * cell, (j as f64 + 0.5) * cell);
                    if (Self::on(a, b, mid) - mid).length() <= reach + cell * 0.75 {
                        near.entry((i, j)).or_default().push(k as u32);
                    }
                }
            }
        }
        Outline { segs, near, rows, cell }
    }
    /// Whether a place is in the material, by the rule `rasterise` goes by.
    pub(crate) fn holds(&self, p: DVec2) -> bool {
        let row = self.rows.get(&((p.y / self.cell).floor() as i64));
        let mut turns = 0;
        for k in row.into_iter().flatten() {
            let (a, b) = self.segs[*k as usize];
            if (a.y <= p.y) != (b.y <= p.y) && a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) < p.x {
                turns += if a.y <= p.y { 1 } else { -1 };
            }
        }
        turns != 0
    }
    fn on(a: &DVec2, b: &DVec2, p: DVec2) -> DVec2 {
        let d = *b - *a;
        *a + d * ((p - *a).dot(d) / d.length_squared().max(1e-24)).clamp(0.0, 1.0)
    }
    /// The place `level` off the outline on its free side, straight across from `p`. A place taken
    /// from a coarse grid may itself lie a little inside.
    fn beside(&self, p: DVec2, level: f64) -> Option<DVec2> {
        let mut at = self.across(p, level)?;
        // in a corner, right for one side may be too near the other
        for _ in 0..20 {
            let next = self.across(at, level)?;
            let moved = (next - at).length();
            at = next;
            if moved < 1e-4 {
                break;
            }
        }
        // among overlapping bodies a line inside the material may be the nearest
        (!self.holds(at)).then_some(at)
    }
    /// The nearest place on the outline, if it is within reach.
    pub(crate) fn nearest(&self, p: DVec2) -> Option<DVec2> {
        let list = self.near.get(&((p.x / self.cell).floor() as i64, (p.y / self.cell).floor() as i64))?;
        list.iter().map(|k| Self::on(&self.segs[*k as usize].0, &self.segs[*k as usize].1, p)).min_by(|a, b| (*a - p).length_squared().total_cmp(&(*b - p).length_squared()))
    }
    fn across(&self, p: DVec2, level: f64) -> Option<DVec2> {
        let q = self.nearest(p)?;
        let away = (p - q).try_normalize()?;
        Some(q + if self.holds(p) { -away } else { away } * level)
    }
    /// A loop from a grid, put at exactly `level` from the outline, to within `tol`.
    pub(crate) fn exact(&self, rough: &[DVec2], level: f64, tol: f64) -> Vec<DVec2> {
        let put: Vec<DVec2> = rough.iter().map(|p| self.beside(*p, level).unwrap_or(*p)).collect();
        let mut out = Vec::with_capacity(put.len());
        for (k, a) in put.iter().enumerate() {
            out.push(*a);
            self.between(*a, put[(k + 1) % put.len()], level, tol, 24, &mut out);
        }
        simplify_closed(&out, tol / 2.0)
    }
    fn between(&self, a: DVec2, b: DVec2, level: f64, tol: f64, depth: u32, out: &mut Vec<DVec2>) {
        let m = (a + b) / 2.0;
        let Some(q) = self.beside(m, level).filter(|q| depth > 0 && (b - a).length() > tol && (*q - m).length() > tol / 2.0) else { return };
        self.between(a, q, level, tol, depth - 1, out);
        out.push(q);
        self.between(q, b, level, tol, depth - 1, out);
    }
}

/// Runs `f` for 0..n over the CPU's threads, keeping the order.
fn par_map<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 16);
    let mut slots: Vec<Option<T>> = (0..n).map(|_| None).collect();
    std::thread::scope(|sc| {
        let chunk = n.div_ceil(threads).max(1);
        for (c, part) in slots.chunks_mut(chunk).enumerate() {
            let f = &f;
            sc.spawn(move || {
                for (k, slot) in part.iter_mut().enumerate() {
                    *slot = Some(f(c * chunk + k));
                }
            });
        }
    });
    slots.into_iter().map(|x| x.unwrap()).collect()
}

/// Closed iso-lines where `val` crosses zero (positive inside), by marching squares.
fn contours(g: &Grid, val: &[f64]) -> Vec<Vec<DVec2>> {
    contours_whole(g, val).iter().map(|l| simplify_closed(l, g.cell * 0.2)).collect()
}

/// The same with a point for every cell they go through.
fn contours_whole(g: &Grid, val: &[f64]) -> Vec<Vec<DVec2>> {
    let (nx, ny) = (g.nx, g.ny);
    // edge ids: horizontal (i,j)-(i+1,j) = 2*idx, vertical (i,j)-(i,j+1) = 2*idx+1
    let h = |i: usize, j: usize| 2 * (j * nx + i);
    let vt = |i: usize, j: usize| 2 * (j * nx + i) + 1;
    let mut links: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut point: HashMap<usize, DVec2> = HashMap::new();
    let cross = |e: usize, a: (usize, usize), b: (usize, usize), point: &mut HashMap<usize, DVec2>| {
        point.entry(e).or_insert_with(|| {
            let (va, vb) = (val[a.1 * nx + a.0], val[b.1 * nx + b.0]);
            let t = va / (va - vb);
            g.centre(a.0, a.1).lerp(g.centre(b.0, b.1), t)
        });
    };
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            let v = [val[j * nx + i], val[j * nx + i + 1], val[(j + 1) * nx + i + 1], val[(j + 1) * nx + i]];
            let c = (v[0] > 0.0) as u8 | ((v[1] > 0.0) as u8) << 1 | ((v[2] > 0.0) as u8) << 2 | ((v[3] > 0.0) as u8) << 3;
            if c == 0 || c == 15 {
                continue;
            }
            let e = [h(i, j), vt(i + 1, j), h(i, j + 1), vt(i, j)];
            let ends = [((i, j), (i + 1, j)), ((i + 1, j), (i + 1, j + 1)), ((i, j + 1), (i + 1, j + 1)), ((i, j), (i, j + 1))];
            let centre_in = v.iter().sum::<f64>() > 0.0;
            let pairs: &[(usize, usize)] = match c {
                1 | 14 => &[(3, 0)],
                2 | 13 => &[(0, 1)],
                3 | 12 => &[(3, 1)],
                4 | 11 => &[(1, 2)],
                6 | 9 => &[(0, 2)],
                7 | 8 => &[(3, 2)],
                5 => if centre_in { &[(0, 1), (2, 3)] } else { &[(3, 0), (1, 2)] },
                10 => if centre_in { &[(3, 0), (1, 2)] } else { &[(0, 1), (2, 3)] },
                _ => &[],
            };
            for &(a, b) in pairs {
                cross(e[a], ends[a].0, ends[a].1, &mut point);
                cross(e[b], ends[b].0, ends[b].1, &mut point);
                links.entry(e[a]).or_default().push(e[b]);
                links.entry(e[b]).or_default().push(e[a]);
            }
        }
    }
    let mut seen: std::collections::HashSet<usize> = Default::default();
    let mut keys: Vec<usize> = links.keys().copied().collect();
    keys.sort_unstable();
    let mut out = Vec::new();
    for start in keys {
        if seen.contains(&start) {
            continue;
        }
        let mut loop_ = vec![point[&start]];
        seen.insert(start);
        let mut prev = usize::MAX;
        let mut cur = start;
        loop {
            let next = links[&cur].iter().copied().find(|n| *n != prev && !seen.contains(n));
            match next {
                Some(n) => {
                    seen.insert(n);
                    loop_.push(point[&n]);
                    prev = cur;
                    cur = n;
                }
                None => break,
            }
        }
        if loop_.len() >= 3 {
            out.push(loop_);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(sx: f32, sy: f32, sz: f32) -> TriMesh {
        let p = |x: f32, y: f32, z: f32| [x * sx, y * sy, z * sz];
        let positions = vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)];
        let indices = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        TriMesh { positions, indices }
    }

    /// A row that runs exactly through where two pieces of the outline meet has one crossing
    /// there, not none.
    #[test]
    fn no_row_of_the_grid_is_left_empty() {
        let (mut rows, mut bad) = (0, 0);
        for (sy, sz) in [(0.5f32, 2.0f32), (1.5, 2.0), (20.0, 10.0), (12.0, 7.0), (33.0, 21.0), (10.0, 10.0)] {
            let m = cube(20.0, sy, sz);
            // where slice() puts it on the bed
            let pos: Vec<DVec3> = m.positions.iter().map(|p| DVec3::new(p[0] as f64 + 100.0, p[1] as f64 + 110.0 - sy as f64 / 2.0, p[2] as f64)).collect();
            let g = Grid { o: DVec2::new(97.55, 110.0 - sy as f64 / 2.0 - 2.45), cell: 0.05, nx: 500, ny: (sy as f64 / 0.05) as usize + 100 };
            for k in 0..(sz / 0.2).round() as usize {
                let m = rasterise(&g, &section(&pos, &m.indices, k as f64 * 0.2 + 0.1));
                for j in 0..g.ny {
                    let y = g.centre(0, j).y;
                    if (y - 110.0).abs() < sy as f64 / 2.0 - 0.01 {
                        rows += 1;
                        bad += ((0..g.nx).filter(|i| bit(&m, g.idx(*i, j))).count() != 400) as usize;
                    }
                }
            }
        }
        assert_eq!(bad, 0, "of {rows} rows");
    }

    /// The two triangles at an edge are cut in the very same place, to the last digit, whichever
    /// way round each has it.
    #[test]
    fn the_pieces_of_an_outline_meet_exactly() {
        let (mut ends, mut apart) = (0, 0);
        for k in 1..40 {
            let m = cube(3.0 + k as f32 * 0.37, 2.0 + k as f32 * 0.71, 7.3);
            let (s, c) = (k as f64 * 0.1).sin_cos();
            let pos: Vec<DVec3> = m.positions.iter().map(|p| DVec3::new(p[0] as f64 * c - p[1] as f64 * s, p[0] as f64 * s + p[1] as f64 * c, p[2] as f64)).collect();
            let segs = section(&pos, &m.indices, k as f64 * 0.17 + 0.03);
            for (a, _) in &segs {
                ends += 1;
                apart += (segs.iter().filter(|(_, b)| b == a).count() != 1) as usize;
            }
        }
        assert_eq!(apart, 0, "of {ends} ends");
    }

}
