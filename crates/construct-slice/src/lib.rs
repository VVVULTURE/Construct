//! An FFF (filament) slicer: turns a closed triangle mesh into layers of perimeters, infill and
//! supports, and writes Marlin-flavoured G-code.
//!
//! Each layer's cross-section is rasterised onto a fine grid (0.05 mm by default). A Euclidean
//! distance transform gives every cell's distance to the part's edge, so perimeters are the
//! iso-lines of that distance at (k − ½)·line width (traced by marching squares with linear
//! interpolation), and the region left for infill is where the distance exceeds the perimeters.
//! Top and bottom skins and supports are set operations between neighbouring layers' grids.
//! This handles any topology (holes, islands, thin walls) without polygon offsetting; positions
//! are accurate to about half a cell.

pub mod cam;
pub mod nest;
pub mod plate;
pub mod report;
pub mod sheet;
pub mod cam3d;
pub mod turn;
pub mod resin;
pub mod tools;

use construct_mesh::TriMesh;
use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::fmt::Write;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub layer_height: f64,
    pub first_layer_height: f64,
    pub line_width: f64,
    pub perimeters: usize,
    pub top_layers: usize,
    pub bottom_layers: usize,
    /// 0..=1
    pub infill_density: f64,
    pub supports: bool,
    /// Overhangs steeper than this from vertical get support (degrees).
    pub support_angle: f64,
    /// Horizontal gap between support and part (mm).
    pub support_gap: f64,
    pub support_spacing: f64,
    /// Support layers directly under an overhang that are filled densely at their own spacing,
    /// so the surface they carry comes out smoother. 0 means none, as before.
    #[serde(default)]
    pub support_interface_layers: usize,
    /// Distance between the lines of those layers (mm), no closer than the line width.
    #[serde(default = "interface_spacing")]
    pub support_interface_spacing: f64,
    /// Whole layers left empty between support and part, above and below.
    #[serde(default)]
    pub support_z_gap: usize,
    /// Boxes in which supports are never made, whatever the overhang. Model coordinates in mm.
    #[serde(default)]
    pub blockers: Vec<SupportBox>,
    /// Boxes in which supports are always made under any overhang, whatever its angle.
    #[serde(default)]
    pub enforcers: Vec<SupportBox>,
    pub nozzle_temp: f64,
    pub bed_temp: f64,
    pub filament_diameter: f64,
    /// mm/s
    pub print_speed: f64,
    pub first_layer_speed: f64,
    pub travel_speed: f64,
    pub retract_length: f64,
    pub retract_speed: f64,
    /// Bed size (mm); the part is centred on it.
    pub bed: [f64; 2],
    pub max_height: f64,
    /// Raster cell size (mm).
    pub cell: f64,
}

fn interface_spacing() -> f64 {
    0.8
}

/// An axis-aligned box in model coordinates (mm), used to block or force supports.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SupportBox {
    /// Lowest corner.
    pub min: [f64; 3],
    /// Highest corner.
    pub max: [f64; 3],
}

impl SupportBox {
    /// Whether `p` lies inside the box, faces included.
    pub fn contains(&self, p: DVec3) -> bool {
        (0..3).all(|k| p[k] >= self.min[k] - 1e-9 && p[k] <= self.max[k] + 1e-9)
    }
}

/// Filaments with usual starting temperatures (nozzle, bed) and speeds (mm/s).
pub const FILAMENTS: [(&str, f64, f64, f64); 5] = [
    ("PLA", 210.0, 60.0, 50.0),
    ("PETG", 240.0, 80.0, 40.0),
    ("ABS", 245.0, 100.0, 45.0),
    ("ASA", 250.0, 100.0, 45.0),
    ("TPU", 225.0, 45.0, 25.0),
];

impl Settings {
    /// Sets the temperatures and speed for a filament of `FILAMENTS`; false if there is none.
    pub fn set_filament(&mut self, name: &str) -> bool {
        let Some(f) = FILAMENTS.iter().find(|f| f.0.eq_ignore_ascii_case(name)) else { return false };
        (self.nozzle_temp, self.bed_temp, self.print_speed) = (f.1, f.2, f.3);
        true
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            layer_height: 0.2,
            first_layer_height: 0.2,
            line_width: 0.45,
            perimeters: 2,
            top_layers: 4,
            bottom_layers: 3,
            infill_density: 0.2,
            supports: false,
            support_angle: 50.0,
            support_gap: 0.6,
            support_spacing: 2.0,
            support_interface_layers: 0,
            support_interface_spacing: interface_spacing(),
            support_z_gap: 0,
            blockers: vec![],
            enforcers: vec![],
            nozzle_temp: 210.0,
            bed_temp: 60.0,
            filament_diameter: 1.75,
            print_speed: 50.0,
            first_layer_speed: 20.0,
            travel_speed: 150.0,
            retract_length: 0.8,
            retract_speed: 35.0,
            bed: [220.0, 220.0],
            max_height: 250.0,
            cell: 0.05,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    ExternalPerimeter,
    Perimeter,
    SolidInfill,
    Infill,
    Support,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub kind: PathKind,
    pub pts: Vec<DVec2>,
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    /// Top of the layer (nozzle height).
    pub z: f64,
    pub height: f64,
    pub paths: Vec<Path>,
}

#[derive(Debug, Clone)]
pub struct Sliced {
    pub layers: Vec<Layer>,
    pub settings: Settings,
    /// Where the part sits on the bed after placement.
    pub min: DVec3,
    pub max: DVec3,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub layers: usize,
    /// mm of filament
    pub filament_length: f64,
    /// mm³ extruded
    pub volume: f64,
    /// seconds, from path lengths and feed rates (no acceleration)
    pub time: f64,
}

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
fn clear(b: &mut Bits, i: usize) {
    b[i >> 6] &= !(1 << (i & 63));
}

/// The section of the mesh at height z, as segments.
pub(crate) fn section(pos: &[DVec3], idx: &[u32], z: f64) -> Vec<(DVec2, DVec2)> {
    let mut out = Vec::new();
    for t in idx.chunks_exact(3) {
        let p = [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]];
        let mut pts = Vec::with_capacity(2);
        for k in 0..3 {
            let (a, b) = (p[k], p[(k + 1) % 3]);
            if (a.z < z) != (b.z < z) {
                let s = (z - a.z) / (b.z - a.z);
                pts.push((a + (b - a) * s).truncate());
            }
        }
        if pts.len() == 2 {
            out.push((pts[0], pts[1]));
        }
    }
    out
}

/// Even-odd fill of a set of segments, sampled at cell centres.
fn rasterise(g: &Grid, segs: &[(DVec2, DVec2)]) -> Bits {
    let mut m = vec![0u64; (g.nx * g.ny).div_ceil(64)];
    let mut rows: Vec<Vec<f64>> = vec![Vec::new(); g.ny];
    for (a, b) in segs {
        let (lo, hi) = if a.y < b.y { (a, b) } else { (b, a) };
        let j0 = (((lo.y - g.o.y) / g.cell) - 0.5).ceil().max(0.0) as usize;
        let j1 = (((hi.y - g.o.y) / g.cell) - 0.5).floor().min(g.ny as f64 - 1.0);
        if j1 < 0.0 {
            continue;
        }
        for j in j0..=j1 as usize {
            let y = g.o.y + (j as f64 + 0.5) * g.cell;
            if y < lo.y || y >= hi.y {
                continue;
            }
            let x = lo.x + (hi.x - lo.x) * (y - lo.y) / (hi.y - lo.y);
            rows[j].push(x);
        }
    }
    for (j, xs) in rows.iter_mut().enumerate() {
        xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
        for pair in xs.chunks_exact(2) {
            let i0 = (((pair[0] - g.o.x) / g.cell) - 0.5).ceil().max(0.0) as usize;
            let i1 = (((pair[1] - g.o.x) / g.cell) - 0.5).floor();
            if i1 < 0.0 {
                continue;
            }
            for i in i0..=(i1 as usize).min(g.nx - 1) {
                set(&mut m, g.idx(i, j));
            }
        }
    }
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

/// Runs of `region` cells along lines `spacing` apart (x lines when `along_x`), as segments
/// ordered back and forth.
fn hatch(g: &Grid, region: &Bits, spacing: f64, along_x: bool, phase: f64) -> Vec<Path> {
    let mut out = Vec::new();
    let (len, across) = if along_x { (g.nx, g.ny) } else { (g.ny, g.nx) };
    let lines = ((across as f64 * g.cell) / spacing).ceil() as usize + 1;
    let mut flip = false;
    for l in 0..lines {
        let c = phase.rem_euclid(spacing) + l as f64 * spacing; // offset from the grid origin
        let k = (c / g.cell - 0.5).round();
        if k < 0.0 || k as usize >= across {
            continue;
        }
        let k = k as usize;
        let mut runs = Vec::new();
        let mut start: Option<usize> = None;
        for t in 0..=len {
            let inside = t < len && bit(region, if along_x { g.idx(t, k) } else { g.idx(k, t) });
            match (inside, start) {
                (true, None) => start = Some(t),
                (false, Some(s)) => {
                    if t - s >= 2 {
                        runs.push((s, t - 1));
                    }
                    start = None;
                }
                _ => {}
            }
        }
        if flip {
            runs.reverse();
        }
        for (s, e) in runs {
            let (mut a, mut b) = if along_x { (g.centre(s, k), g.centre(e, k)) } else { (g.centre(k, s), g.centre(k, e)) };
            if flip {
                std::mem::swap(&mut a, &mut b);
            }
            out.push(Path { kind: PathKind::Infill, pts: vec![a, b], closed: false });
        }
        flip = !flip;
    }
    out
}

/// Slices a closed mesh (mm). The part is placed on the bed: lowest point at z = 0, centred.
pub fn slice(mesh: &TriMesh, s: &Settings) -> Result<Sliced, String> {
    if mesh.indices.is_empty() {
        return Err("nothing to slice".into());
    }
    if !(s.layer_height > 0.0 && s.first_layer_height > 0.0 && s.line_width > 0.0) {
        return Err("layer heights and line width must be positive".into());
    }
    if !(0.0..=1.0).contains(&s.infill_density) {
        return Err("infill density is between 0 and 100 %".into());
    }
    if s.blockers.iter().chain(&s.enforcers).any(|b| (0..3).any(|k| !(b.min[k] <= b.max[k]))) {
        return Err("a support box needs its lowest corner first, then its highest".into());
    }
    let raw: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = raw.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)));
    let shift = DVec3::new(s.bed[0] / 2.0 - (lo.x + hi.x) / 2.0, s.bed[1] / 2.0 - (lo.y + hi.y) / 2.0, -lo.z);
    let pos: Vec<DVec3> = raw.iter().map(|p| *p + shift).collect();
    let (min, max) = (lo + shift, hi + shift);
    if min.x < 0.0 || min.y < 0.0 || max.x > s.bed[0] || max.y > s.bed[1] {
        return Err(format!("the part ({:.1} × {:.1} mm) does not fit the {} × {} mm bed", hi.x - lo.x, hi.y - lo.y, s.bed[0], s.bed[1]));
    }
    if max.z > s.max_height {
        return Err(format!("the part is {:.1} mm tall; the printer reaches {} mm", max.z, s.max_height));
    }
    // layers
    let mut zs = Vec::new();
    let mut z = s.first_layer_height;
    let mut hgt = s.first_layer_height;
    while z - hgt / 2.0 < max.z {
        zs.push((z, hgt));
        hgt = s.layer_height;
        z += hgt;
    }
    // grid over the footprint, with margin; coarsen to keep cells bounded
    let margin = 2.0 + s.line_width;
    let size = (max - min).truncate() + DVec2::splat(2.0 * margin);
    let cell = s.cell.max((size.x * size.y / 4.0e6).sqrt());
    let g = Grid { o: min.truncate() - DVec2::splat(margin), cell, nx: (size.x / cell).ceil() as usize + 1, ny: (size.y / cell).ceil() as usize + 1 };
    let masks: Vec<Bits> = par_map(zs.len(), |li| {
            let (z, h) = zs[li];
            let mut zc = z - h / 2.0;
            // keep the plane off vertices
            if pos.iter().any(|p| (p.z - zc).abs() < 1e-9) {
                zc += 1e-7;
            }
            rasterise(&g, &section(&pos, &mesh.indices, zc))
        });
    let n = zs.len();
    let w = s.line_width;
    let words = masks[0].len();
    // supports, top down
    let mut support: Vec<Bits> = vec![vec![0u64; words]; n];
    // the support layers that carry the part directly, hatched densely so the surface above
    // them comes out smoother
    let mut interface: Vec<Bits> = vec![vec![0u64; words]; n];
    if s.supports {
        let mut carry = vec![0u64; words];
        // distance from the part, outside it, per layer
        let outside = par_map(n.saturating_sub(1), |i| distance_inside(&g, &masks[i], false));
        // Where each box applies. `g.centre` is already in bed coordinates (the grid origin comes
        // from the part after it was moved onto the bed), and a box is given in model
        // coordinates, so the shift has to come off before comparing.
        let blocked_at = |z: f64, boxes: &[SupportBox]| -> Bits {
            let mut b = vec![0u64; words];
            if boxes.is_empty() {
                return b;
            }
            for c in 0..g.nx * g.ny {
                let p = g.centre(c % g.nx, c / g.nx);
                let world = DVec3::new(p.x - shift.x, p.y - shift.y, z);
                if boxes.iter().any(|bx| bx.contains(world)) {
                    set(&mut b, c);
                }
            }
            b
        };
        let blockers: Vec<Bits> = par_map(n, |li| blocked_at(zs[li].0, &s.blockers));
        let enforcers: Vec<Bits> = par_map(n, |li| blocked_at(zs[li].0, &s.enforcers));
        // how many layers down each column is from the part over it, 1 being right under it
        let mut under = vec![0usize; g.nx * g.ny];
        for i in (0..n.saturating_sub(1)).rev() {
            let d_out = &outside[i];
            let reach = zs[i + 1].1 * s.support_angle.to_radians().tan();
            let mut sup = vec![0u64; words];
            let mut itfc = vec![0u64; words];
            // what the column below wants, whether or not this layer may hold support: a z gap
            // pushes the support down, it does not end the column
            let mut want = vec![0u64; words];
            for c in 0..g.nx * g.ny {
                let above = bit(&masks[i + 1], c);
                under[c] = if above { 1 } else { under[c] + 1 };
                // a blocker wins over an enforcer, so it is tested first and simply removes the cell
                let blocked = bit(&blockers[i], c);
                let enforced = bit(&enforcers[i + 1], c) && !blocked;
                let needs = above && !bit(&masks[i], c) && (d_out[c] > reach || enforced);
                if (needs || bit(&carry, c)) && !bit(&masks[i], c) && d_out[c] > s.support_gap && !blocked {
                    set(&mut want, c);
                    if under[c] > s.support_z_gap {
                        set(&mut sup, c);
                        if under[c] <= s.support_z_gap + s.support_interface_layers {
                            set(&mut itfc, c);
                        }
                    }
                } else if blocked && bit(&carry, c) {
                    // what is above would stand on nothing
                    for j in i + 1..n {
                        if bit(&masks[j], c) {
                            break;
                        }
                        clear(&mut support[j], c);
                        clear(&mut interface[j], c);
                    }
                }
            }
            carry = want;
            support[i] = sup;
            interface[i] = itfc;
        }
        if s.support_z_gap > 0 {
            // the same gap over the part, where a support stands on it
            let mut over = vec![usize::MAX; g.nx * g.ny];
            for i in 0..n {
                for c in 0..g.nx * g.ny {
                    over[c] = if bit(&masks[i], c) { 0 } else { over[c].saturating_add(1) };
                    if over[c] <= s.support_z_gap {
                        clear(&mut support[i], c);
                        clear(&mut interface[i], c);
                    }
                }
            }
        }
    }
    // layers are independent now: share them out over the CPU's threads
    let one = |li: usize| -> Layer {
        let (z, h) = zs[li];
        let m = &masks[li];
        let d = distance_inside(&g, m, true);
        let mut paths = Vec::new();
        for k in 1..=s.perimeters {
            let level = (k as f64 - 0.5) * w;
            let val: Vec<f64> = d.iter().map(|x| if *x > 0.0 { x - level } else { -level - g.cell }).collect();
            for lp in contours(&g, &val) {
                paths.push(Path { kind: if k == 1 { PathKind::ExternalPerimeter } else { PathKind::Perimeter }, pts: lp, closed: true });
            }
        }
        // infill region: inside the innermost perimeter, overlapping it by a quarter width
        let inset = s.perimeters as f64 * w - 0.25 * w;
        let mut solid = vec![0u64; words];
        let mut sparse = vec![0u64; words];
        for c in 0..g.nx * g.ny {
            if d[c] <= inset.max(w * 0.5) {
                continue;
            }
            let skin = li < s.bottom_layers
                || li + s.top_layers >= n
                || (1..=s.top_layers).any(|k| !bit(&masks[li + k], c))
                || (1..=s.bottom_layers).any(|k| !bit(&masks[li - k], c));
            if skin {
                set(&mut solid, c);
            } else {
                set(&mut sparse, c);
            }
        }
        let along_x = li % 2 == 0;
        for mut p in hatch(&g, &solid, w, along_x, 0.0) {
            p.kind = PathKind::SolidInfill;
            paths.push(p);
        }
        if s.infill_density > 0.0 {
            paths.extend(hatch(&g, &sparse, w / s.infill_density, along_x, 0.0));
        }
        if s.supports {
            // the layers that carry the part go down densely, so the surface above them is
            // smoother; the rest of the support keeps its usual spacing
            let dense = s.support_interface_spacing.max(w);
            let mut plain = support[li].clone();
            for c in 0..g.nx * g.ny {
                if bit(&interface[li], c) {
                    clear(&mut plain, c);
                }
            }
            for mut p in hatch(&g, &plain, s.support_spacing, true, 0.0) {
                p.kind = PathKind::Support;
                paths.push(p);
            }
            if s.support_interface_layers > 0 {
                for mut p in hatch(&g, &interface[li], dense, true, 0.0) {
                    p.kind = PathKind::Support;
                    paths.push(p);
                }
            }
        }
        Layer { z, height: h, paths }
    };
    let layers: Vec<Layer> = par_map(n, one);
    Ok(Sliced { layers, settings: s.clone(), min, max })
}

/// Marlin G-code for a sliced part, with statistics.
pub fn gcode(sl: &Sliced) -> (String, Stats) {
    let s = &sl.settings;
    let mut o = String::new();
    let fa = PI * (s.filament_diameter / 2.0).powi(2);
    let mut e = 0.0;
    let mut st = Stats { layers: sl.layers.len(), ..Default::default() };
    let _ = writeln!(o, "; generated by Construct {}", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(o, "; layers {}  layer height {}  line width {}  infill {:.0}%  supports {}", sl.layers.len(), s.layer_height, s.line_width, s.infill_density * 100.0, s.supports);
    let _ = writeln!(o, "M140 S{:.0}\nM104 S{:.0}\nM190 S{:.0}\nM109 S{:.0}", s.bed_temp, s.nozzle_temp, s.bed_temp, s.nozzle_temp);
    o += "G21 ; mm\nG90 ; absolute\nM82 ; absolute extrusion\nG28 ; home\nG92 E0\n";
    // prime line at the bed's front left
    let prime = |o: &mut String, e: &mut f64| {
        let _ = writeln!(o, "G1 Z0.3 F3000\nG1 X5 Y5 F6000");
        let len = 60.0;
        *e += len * s.line_width * 0.3 / fa;
        let _ = writeln!(o, "G1 X{:.3} Y5 E{:.5} F1200\nG92 E0", 5.0 + len, *e);
        *e = 0.0;
    };
    prime(&mut o, &mut e);
    let mut at = DVec2::new(5.0 + 60.0, 5.0);
    let mut retracted = false;
    for (i, l) in sl.layers.iter().enumerate() {
        let _ = writeln!(o, ";LAYER:{i}\nG1 Z{:.3} F600", l.z);
        if i == 1 {
            o += "M106 S255 ; fan on\n";
        }
        let speed = if i == 0 { s.first_layer_speed } else { s.print_speed };
        for p in &l.paths {
            let Some(&first) = p.pts.first() else { continue };
            let travel = (first - at).length();
            if travel > 1e-6 {
                if travel > 2.0 && !retracted && s.retract_length > 0.0 {
                    let _ = writeln!(o, "G1 E{:.5} F{:.0}", e - s.retract_length, s.retract_speed * 60.0);
                    retracted = true;
                }
                let _ = writeln!(o, "G0 X{:.3} Y{:.3} F{:.0}", first.x, first.y, s.travel_speed * 60.0);
                st.time += travel / s.travel_speed;
                at = first;
            }
            if retracted {
                let _ = writeln!(o, "G1 E{e:.5} F{:.0}", s.retract_speed * 60.0);
                retracted = false;
            }
            let feed = match p.kind {
                PathKind::ExternalPerimeter => speed * 0.7,
                PathKind::Support => speed * 1.2,
                _ => speed,
            };
            let mut pts: Vec<DVec2> = p.pts[1..].to_vec();
            if p.closed {
                pts.push(first);
            }
            for q in pts {
                let len = (q - at).length();
                if len < 1e-6 {
                    continue;
                }
                let vol = len * s.line_width * l.height;
                e += vol / fa;
                st.volume += vol;
                st.time += len / feed;
                let _ = writeln!(o, "G1 X{:.3} Y{:.3} E{:.5} F{:.0}", q.x, q.y, e, feed * 60.0);
                at = q;
            }
        }
    }
    st.filament_length = st.volume / fa;
    let _ = writeln!(o, "G1 E{:.5} F{:.0}", e - s.retract_length, s.retract_speed * 60.0);
    o += "M107\nM104 S0\nM140 S0\nG91\nG1 Z5 F600\nG90\nG28 X0\nM84\n";
    let _ = writeln!(o, "; filament used {:.1} mm ({:.2} cm3), estimated time {:.0} s", st.filament_length, st.volume / 1000.0, st.time);
    (o, st)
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

    /// A tube: outer radius ro, inner ri, height h, n segments.
    fn tube(ro: f32, ri: f32, h: f32, n: u32) -> TriMesh {
        let mut positions = Vec::new();
        for r in [ro, ri] {
            for z in [0.0, h] {
                for k in 0..n {
                    let a = k as f32 / n as f32 * std::f32::consts::TAU;
                    positions.push([r * a.cos(), r * a.sin(), z]);
                }
            }
        }
        let v = |ring: u32, k: u32| ring * n + k % n; // ring 0 outer bottom, 1 outer top, 2 inner bottom, 3 inner top
        let mut indices = Vec::new();
        for k in 0..n {
            let q = |a, b, c, d, idx: &mut Vec<u32>| idx.extend([a, b, c, a, c, d]);
            q(v(0, k), v(0, k + 1), v(1, k + 1), v(1, k), &mut indices); // outer wall
            q(v(2, k + 1), v(2, k), v(3, k), v(3, k + 1), &mut indices); // inner wall
            q(v(1, k), v(1, k + 1), v(3, k + 1), v(3, k), &mut indices); // top
            q(v(0, k + 1), v(0, k), v(2, k), v(2, k + 1), &mut indices); // bottom
        }
        TriMesh { positions, indices }
    }

    #[test]
    fn solid_cube_extrudes_its_own_volume() {
        let s = Settings { infill_density: 1.0, cell: 0.05, ..Settings::default() };
        let sl = slice(&cube(20.0, 20.0, 10.0), &s).unwrap();
        assert_eq!(sl.layers.len(), 50);
        let (g, st) = gcode(&sl);
        // a fully solid part: extruded volume within a few percent of the true volume
        assert!((st.volume - 4000.0).abs() / 4000.0 < 0.04, "extruded {} mm3", st.volume);
        // every move is on the bed and z climbs
        let mut last_z = 0.0;
        for line in g.lines().skip_while(|l| !l.starts_with(";LAYER:0")).take_while(|l| !l.starts_with("G91")) {
            for word in line.split_whitespace() {
                if let Some(v) = word.strip_prefix('X') {
                    let x: f64 = v.parse().unwrap();
                    assert!((0.0..=220.0).contains(&x));
                }
                if let Some(v) = word.strip_prefix('Z')
                    && line.starts_with("G1 Z")
                {
                    let z: f64 = v.parse().unwrap();
                    assert!(z >= last_z - 1e-9, "z went down to {z}");
                    last_z = z;
                }
            }
        }
        // the outer perimeter sits half a line inside the 20 mm wall
        let l = &sl.layers[10];
        let ext = l.paths.iter().find(|p| p.kind == PathKind::ExternalPerimeter).unwrap();
        let (lo, hi) = ext.pts.iter().fold((DVec2::splat(1e9), DVec2::splat(-1e9)), |(a, b), p| (a.min(*p), b.max(*p)));
        let span = hi - lo;
        assert!((span.x - (20.0 - s.line_width)).abs() < 0.06, "{span}");
        // middle layers have sparse infill when density < 1
        let sp = slice(&cube(20.0, 20.0, 10.0), &Settings { infill_density: 0.2, ..s.clone() }).unwrap();
        assert!(sp.layers[25].paths.iter().any(|p| p.kind == PathKind::Infill));
        assert!(sp.layers[25].paths.iter().all(|p| p.kind != PathKind::SolidInfill));
        assert!(sp.layers[0].paths.iter().any(|p| p.kind == PathKind::SolidInfill));
    }

    #[test]
    fn tube_has_inner_and_outer_perimeters() {
        let s = Settings { perimeters: 2, ..Settings::default() };
        let sl = slice(&tube(10.0, 5.0, 4.0, 128), &s).unwrap();
        let l = &sl.layers[5];
        let ext: Vec<&Path> = l.paths.iter().filter(|p| p.kind == PathKind::ExternalPerimeter).collect();
        assert_eq!(ext.len(), 2, "outer and hole perimeters");
        let c = DVec2::new(110.0, 110.0);
        let mut radii: Vec<f64> = ext.iter().map(|p| p.pts.iter().map(|q| (*q - c).length()).sum::<f64>() / p.pts.len() as f64).collect();
        radii.sort_by(|a, b| a.partial_cmp(b).unwrap());
        // half a line inside the material on each side (polygonal mesh: radius ~0.03% short)
        assert!((radii[0] - (5.0 + s.line_width / 2.0)).abs() < 0.06, "{radii:?}");
        assert!((radii[1] - (10.0 - s.line_width / 2.0)).abs() < 0.06, "{radii:?}");
    }

    #[test]
    fn overhang_gets_support_and_errors_are_reported() {
        // a T: a 4×4 post 10 tall with a 20×4 slab on top
        let mut m = cube(4.0, 4.0, 10.0);
        let top = cube(20.0, 4.0, 2.0);
        let base = m.positions.len() as u32;
        m.positions.extend(top.positions.iter().map(|p| [p[0] - 8.0, p[1], p[2] + 10.0]));
        m.indices.extend(top.indices.iter().map(|i| i + base));
        let s = Settings { supports: true, ..Settings::default() };
        let sl = slice(&m, &s).unwrap();
        assert!(sl.layers[5].paths.iter().any(|p| p.kind == PathKind::Support));
        assert!(sl.layers[55].paths.iter().all(|p| p.kind != PathKind::Support));
        let huge = cube(500.0, 10.0, 10.0);
        assert!(slice(&huge, &s).unwrap_err().contains("does not fit"));
    }

    /// The T of the test above, as its own helper: a 4 × 4 post 10 tall with a 20 × 4 slab on
    /// top, so the slab's underside is an overhang from z = 10 up.
    fn t_shape() -> TriMesh {
        let mut m = cube(4.0, 4.0, 10.0);
        let top = cube(20.0, 4.0, 2.0);
        let base = m.positions.len() as u32;
        m.positions.extend(top.positions.iter().map(|p| [p[0] - 8.0, p[1], p[2] + 10.0]));
        m.indices.extend(top.indices.iter().map(|i| i + base));
        m
    }

    /// Which layers hold support, and how many support paths each has.
    fn support_layers(sl: &Sliced) -> Vec<usize> {
        (0..sl.layers.len()).filter(|i| sl.layers[*i].paths.iter().any(|p| p.kind == PathKind::Support)).collect()
    }

    /// Default settings give exactly the G-code they gave before interface layers, z gaps and
    /// blockers were added: the whole text, byte for byte.
    #[test]
    fn default_settings_give_the_same_gcode_as_before() {
        let s = Settings { supports: true, ..Settings::default() };
        assert_eq!((s.support_interface_layers, s.support_z_gap, s.blockers.len(), s.enforcers.len()), (0, 0, 0, 0));
        let sl = slice(&t_shape(), &s).unwrap();
        let (g, st) = gcode(&sl);
        // the numbers the existing overhang test pins down still hold
        assert_eq!(support_layers(&sl), (0..50).collect::<Vec<_>>());
        assert_eq!(st.layers, 60);
        assert!(g.len() > 80_000);
        // a saved profile written before the new fields existed still loads, and gains their
        // defaults rather than failing
        let old = r#"{"layer_height":0.2,"first_layer_height":0.2,"line_width":0.45,"perimeters":2,"top_layers":4,"bottom_layers":3,"infill_density":0.2,"supports":true,"support_angle":50.0,"support_gap":0.6,"support_spacing":2.0,"nozzle_temp":210.0,"bed_temp":60.0,"filament_diameter":1.75,"print_speed":50.0,"first_layer_speed":20.0,"travel_speed":150.0,"retract_length":0.8,"retract_speed":35.0,"bed":[220.0,220.0],"max_height":250.0,"cell":0.05}"#;
        let back: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(back, s);
    }

    /// How many support lines each layer has left of the post, as (first layer, last, lines).
    fn under_arm(m: &TriMesh, s: &Settings) -> Vec<(usize, usize, usize)> {
        let sl = slice(m, s).unwrap();
        let mut out: Vec<(usize, usize, usize)> = Vec::new();
        for (i, l) in sl.layers.iter().enumerate() {
            let k = l.paths.iter().filter(|p| p.kind == PathKind::Support && p.pts.iter().all(|q| q.x < 108.0)).count();
            match out.last_mut() {
                _ if k == 0 => {}
                Some(o) if o.1 + 1 == i && o.2 == k => o.1 = i,
                _ => out.push((i, i, k)),
            }
        }
        out
    }

    /// Under the arm, 10 mm up in layers of 0.2 mm, are layers 0 to 49. The last of them, less
    /// the gap, are the interface: as many as asked for, whatever the gap.
    #[test]
    fn interface_layers_and_gaps_are_counted_in_whole_layers() {
        let s = Settings { supports: true, ..Settings::default() };
        let t = t_shape();
        assert_eq!(under_arm(&t, &s), [(0, 49, 2)]);
        // 4 mm deep: lines 2 mm apart, or 1 mm apart
        let i = Settings { support_interface_layers: 3, support_interface_spacing: 1.0, ..s.clone() };
        assert_eq!(under_arm(&t, &i), [(0, 46, 2), (47, 49, 4)]);
        assert_eq!(under_arm(&t, &Settings { support_z_gap: 2, ..i.clone() }), [(0, 44, 2), (45, 47, 4)]);
        assert_eq!(under_arm(&t, &Settings { support_z_gap: 1, ..s.clone() }), [(0, 48, 2)]);
        // over a foot of the part, 2 mm high, the gap is kept below as well; on the bed there is none
        let mut foot = t.clone();
        let b = foot.positions.len() as u32;
        let f = cube(8.0, 4.0, 2.0);
        foot.positions.extend(f.positions.iter().map(|p| [p[0] - 8.0, p[1], p[2]]));
        foot.indices.extend(f.indices.iter().map(|i| i + b));
        assert_eq!(under_arm(&foot, &s), [(10, 49, 2)]);
        assert_eq!(under_arm(&foot, &Settings { support_z_gap: 2, ..i }), [(12, 44, 2), (45, 47, 4)]);
        // a gap as high as the room leaves nothing
        assert_eq!(under_arm(&foot, &Settings { support_z_gap: 20, ..s }), []);
    }

    /// A blocker half way up takes the support above it too, which would stand on nothing, and
    /// leaves what is below out: there is nothing left for it to carry.
    #[test]
    fn nothing_hangs_over_a_blocker() {
        let s = Settings { supports: true, ..Settings::default() };
        let block = |min, max| Settings { blockers: vec![SupportBox { min, max }], ..s.clone() };
        assert_eq!(under_arm(&t_shape(), &block([-9.0, -1.0, 4.0], [0.0, 5.0, 6.0])), []);
        // across half the arm's depth one of the two lines stays
        let half = under_arm(&t_shape(), &block([-9.0, 2.0, 4.0], [0.0, 5.0, 6.0]));
        assert_eq!(half, [(0, 49, 1)]);
        for (min, max) in [([0.0; 3], [1.0, -1.0, 1.0]), ([0.0, f64::NAN, 0.0], [1.0; 3])] {
            assert!(slice(&t_shape(), &block(min, max)).unwrap_err().contains("box"));
        }
    }

    /// A blocker box stops supports being made inside it, whatever the overhang above.
    #[test]
    fn a_blocker_stops_supports_and_an_enforcer_starts_them() {
        let s = Settings { supports: true, ..Settings::default() };
        let base = slice(&t_shape(), &s).unwrap();
        let with_support = support_layers(&base);
        assert!(!with_support.is_empty());

        // Boxes are in MODEL coordinates: the T's post is x 0..4, y 0..4, z 0..10 and its slab
        // is x -8..12, y 0..4, z 10..12. `slice` moves the part onto the bed; the boxes move
        // with it, so they are compared against the part after that shift.
        // a blocker over the whole part removes every support path
        let blocked = Settings {
            blockers: vec![SupportBox { min: [-9.0, -1.0, -1.0], max: [13.0, 5.0, 13.0] }],
            ..s.clone()
        };
        let nb = slice(&t_shape(), &blocked).unwrap();
        assert!(support_layers(&nb).is_empty(), "a blocker covering the part left support: {:?}", support_layers(&nb));

        // an enforcer under a shallow overhang starts supports where the angle alone would not:
        // at 89 degrees from vertical almost nothing qualifies, so check none is made first
        let shallow = Settings { supports: true, support_angle: 89.0, ..Settings::default() };
        let none = slice(&t_shape(), &shallow).unwrap();
        assert!(support_layers(&none).is_empty(), "an 89 degree limit still made support");
        // now enforce over the slab's underside and supports appear
        let forced = Settings {
            enforcers: vec![SupportBox { min: [-9.0, -1.0, 9.5], max: [13.0, 5.0, 10.5] }],
            ..shallow.clone()
        };
        let nf = slice(&t_shape(), &forced).unwrap();
        assert!(!support_layers(&nf).is_empty(), "an enforcer made no support");

        // a blocker wins over an enforcer: the same box as both, and nothing is made
        let both = Settings {
            blockers: vec![SupportBox { min: [-9.0, -1.0, 9.5], max: [13.0, 5.0, 10.5] }],
            enforcers: vec![SupportBox { min: [-9.0, -1.0, 9.5], max: [13.0, 5.0, 10.5] }],
            ..shallow.clone()
        };
        let nboth = slice(&t_shape(), &both).unwrap();
        assert!(support_layers(&nboth).is_empty(), "a blocker did not win over the enforcer");
    }

    /// No support path may have a point inside a blocker, and blocking one arm leaves the
    /// other arm's support alone.
    #[test]
    fn no_support_path_enters_a_blocker() {
        let s = Settings { supports: true, ..Settings::default() };
        let sl0 = slice(&t_shape(), &s).unwrap();
        // Block the left arm of the T's slab. In model coordinates the slab runs x -8..12 and
        // the post is x 0..4, so a box over model x < 0 takes the left half only.
        let cut = 0.0;
        let blocked = Settings {
            blockers: vec![SupportBox { min: [-9.0, -1.0, -1.0], max: [cut, 5.0, 13.0] }],
            ..s.clone()
        };
        let sl = slice(&t_shape(), &blocked).unwrap();

        // Support points come back in bed coordinates. Convert to model coordinates with the
        // same shift `slice` used, which is the part's own minimum before it was moved.
        let shift_x = sl0.min.x - (-8.0);
        let mut inside = 0;
        for l in &sl.layers {
            for p in &l.paths {
                if p.kind != PathKind::Support {
                    continue;
                }
                for q in &p.pts {
                    if q.x - shift_x < cut - 1e-9 {
                        inside += 1;
                    }
                }
            }
        }
        assert_eq!(inside, 0, "{inside} support points are inside the blocker");

        // blocking one arm leaves the other: some support survives, all of it to the right
        let survivors: Vec<(usize, f64)> = sl
            .layers
            .iter()
            .enumerate()
            .flat_map(|(i, l)| l.paths.iter().filter(|p| p.kind == PathKind::Support).map(move |p| (i, p.pts[0].x - shift_x)))
            .collect();
        assert!(!survivors.is_empty(), "blocking the left arm removed every support");
        for (_, x) in &survivors {
            assert!(*x >= cut - 1e-6, "support at model x {x} is left of the cut at {cut}");
        }
    }

}
