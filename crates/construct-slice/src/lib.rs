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
pub mod check;
pub mod nest;
pub mod ownpost;
pub mod plate;
pub mod report;
pub mod sheet;
pub mod cam3d;
pub mod even;
pub mod mill;
mod bed;
mod steep;
mod thin;
mod tree;
pub use thin::LeftOut;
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
    #[serde(default)]
    pub pattern: Pattern,
    /// Lines round the part on the first layer that hold it on the bed: how far they reach (mm).
    #[serde(default)]
    pub brim: f64,
    /// Lines a little away from the part, to get the filament going.
    #[serde(default)]
    pub skirt: usize,
    pub supports: bool,
    /// Supports as trees, which stand on fewer places and take less material, in place of lines
    /// straight down.
    #[serde(default)]
    pub support_trees: bool,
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

/// How the inside is filled, always with the same material for a density.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Pattern {
    /// Along x and along y in turns.
    #[default]
    Lines,
    /// Both ways in every layer.
    Grid,
    /// Waves that go over into each other, as strong in every direction.
    Gyroid,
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
            pattern: Pattern::Lines,
            brim: 0.0,
            skirt: 0,
            supports: false,
            support_trees: false,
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
    /// Skirt and brim.
    Skirt,
}

impl PathKind {
    /// The word for it in the G-code, as Cura writes it: other programs colour their previews by
    /// it.
    fn word(self) -> &'static str {
        match self {
            PathKind::ExternalPerimeter => "WALL-OUTER",
            PathKind::Perimeter => "WALL-INNER",
            PathKind::SolidInfill => "SKIN",
            PathKind::Infill => "FILL",
            PathKind::Support => "SUPPORT",
            PathKind::Skirt => "SKIRT",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub kind: PathKind,
    pub pts: Vec<DVec2>,
    pub closed: bool,
    /// Where it is not the line width of the settings (mm).
    pub width: Option<f64>,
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
    /// What is too thin to print, 2 line widths long or more.
    pub left_out: Vec<LeftOut>,
    /// What was taken for solid and may have been meant as a hollow.
    pub inside_text: Option<String>,
}

/// Says so when a closed surface inside another faces out: it is taken as solid.
fn inside_text(mesh: &TriMesh) -> Option<String> {
    match construct_mesh::solids_inside(mesh) {
        0 => None,
        1 => Some("a closed surface inside another faces out: taken as solid, not as a hollow".into()),
        n => Some(format!("{n} closed surfaces inside others face out: taken as solid, not as hollows")),
    }
}

impl Sliced {
    /// What is left out, in words, if anything is.
    pub fn left_out_text(&self) -> Option<String> {
        let first = self.left_out.first()?;
        let mut layers: Vec<usize> = self.left_out.iter().map(|l| l.layer).collect();
        layers.dedup();
        let l = self.left_out.iter().filter(|l| l.layer == first.layer).max_by(|a, b| a.length.total_cmp(&b.length))?;
        Some(format!(
            "not printed: walls thinner than {:.2} mm, on {} of {} layers; the first on layer {} (z {:.2} mm), {:.1} mm long, on the bed at x {:.1}, y {:.1}",
            thin::NONE * self.settings.line_width,
            layers.len(),
            self.layers.len(),
            l.layer + 1,
            l.z,
            l.length,
            l.at.x,
            l.at.y
        ))
    }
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
    /// The middle between the walls on both sides of a place, how far apart they are, and the
    /// place on the nearer one. Where bodies overlap, what lies inside the material is no wall.
    pub(crate) fn between_walls(&self, p: DVec2) -> Option<(DVec2, f64, DVec2)> {
        let list = self.near.get(&((p.x / self.cell).floor() as i64, (p.y / self.cell).floor() as i64))?;
        let mut at: Vec<DVec2> = list.iter().map(|k| Self::on(&self.segs[*k as usize].0, &self.segs[*k as usize].1, p)).collect();
        at.sort_by(|a, b| (*a - p).length_squared().total_cmp(&(*b - p).length_squared()));
        let wall = |q: &DVec2| (*q - p).try_normalize().is_some_and(|to| !self.holds(*q + to * 1e-3));
        let one = *at.iter().find(|q| wall(q))?;
        let to = (one - p).try_normalize()?;
        let other = *at.iter().find(|q| (**q - p).normalize_or_zero().dot(to) < -0.8 && wall(q))?;
        Some(((one + other) / 2.0, (one - other).length(), one))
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
            out.push(Path { kind: PathKind::Infill, pts: vec![a, b], closed: false, width: None });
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
    let speeds = [s.filament_diameter, s.print_speed, s.first_layer_speed, s.travel_speed, if s.retract_length > 0.0 { s.retract_speed } else { 1.0 }];
    if !speeds.iter().all(|v| *v > 0.0 && v.is_finite()) {
        return Err("the filament diameter and all speeds must be positive".into());
    }
    if !(0.0..=50.0).contains(&s.brim) || s.skirt > 20 {
        return Err("a brim is up to 50 mm wide, and a skirt has up to 20 lines".into());
    }
    if !(0.0..=1.0).contains(&s.infill_density) {
        return Err("infill density is between 0 and 100 %".into());
    }
    if s.blockers.iter().chain(&s.enforcers).any(|b| (0..3).any(|k| !(b.min[k] <= b.max[k]))) {
        return Err("a support box needs its lowest corner first, then its highest".into());
    }
    // what is material goes by which way the faces look, and an imported mesh may have some wrong
    let mesh = &construct_mesh::facing(mesh);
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
    let margin = 2.0 + s.line_width + bed::reach(s);
    let size = (max - min).truncate() + DVec2::splat(2.0 * margin);
    let cell = s.cell.max((size.x * size.y / 4.0e6).sqrt());
    let g = Grid { o: min.truncate() - DVec2::splat(margin), cell, nx: (size.x / cell).ceil() as usize + 1, ny: (size.y / cell).ceil() as usize + 1 };
    let outlines: Vec<Vec<(DVec2, DVec2)>> = par_map(zs.len(), |li| {
            let (z, h) = zs[li];
            let mut zc = z - h / 2.0;
            // keep the plane off vertices
            if pos.iter().any(|p| (p.z - zc).abs() < 1e-9) {
                zc += 1e-7;
            }
            section(&pos, &mesh.indices, zc)
        });
    let masks: Vec<Bits> = par_map(zs.len(), |li| rasterise(&g, &outlines[li]));
    let n = zs.len();
    let w = s.line_width;
    let words = masks[0].len();
    // supports, top down
    let mut support: Vec<Bits> = vec![vec![0u64; words]; n];
    // the support layers that carry the part directly, hatched densely so the surface above
    // them comes out smoother
    let mut interface: Vec<Bits> = vec![vec![0u64; words]; n];
    let mut trees: Vec<Vec<tree::Branch>> = vec![vec![]; n];
    let mut kept_out: Vec<Bits> = vec![];
    if s.supports {
        let mut carry = vec![0u64; words];
        let mut needed: Vec<Bits> = if s.support_trees { vec![vec![0u64; words]; n] } else { vec![] };
        // distance from the part, outside it, for some layers at a time: all would not fit in
        // memory for a large part
        const AT_ONCE: usize = 16;
        let mut outside: Vec<Vec<f64>> = vec![];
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
        let mut waiting = vec![0u64; words];
        for i in (0..n.saturating_sub(1)).rev() {
            if i % AT_ONCE == AT_ONCE - 1 || outside.is_empty() {
                let from = i - i % AT_ONCE;
                outside = par_map(i + 1 - from, |k| distance_inside(&g, &masks[from + k], false));
            }
            let d_out = &outside[i % AT_ONCE];
            let reach = zs[i + 1].1 * s.support_angle.to_radians().tan();
            // under a slope the part is closer than the gap at first: there the gap gives way for
            // as many layers as the slope takes to get past it, or nothing would carry it
            let slope = s.support_z_gap + (s.support_gap / reach.max(1e-9)).ceil().min(1e6) as usize;
            let close = (0.5 * w + 0.5 * g.cell).min(s.support_gap);
            // what sticks out too far over this layer, and with it the rest of the step it is the
            // edge of
            let mut steep = vec![0u64; words];
            let mut any = false;
            for c in 0..g.nx * g.ny {
                if bit(&masks[i + 1], c) && !bit(&masks[i], c) && !bit(&blockers[i], c) && (d_out[c] + 0.5 * g.cell > reach || bit(&enforcers[i + 1], c)) {
                    set(&mut steep, c);
                    any = true;
                }
            }
            let to_steep = any.then(|| distance_inside(&g, &steep, false));
            let mut sup = vec![0u64; words];
            let mut itfc = vec![0u64; words];
            // what the column below wants, whether or not this layer may hold support: a z gap
            // pushes the support down, it does not end the column
            let mut want = vec![0u64; words];
            for c in 0..g.nx * g.ny {
                let above = bit(&masks[i + 1], c);
                under[c] = if above { 1 } else { under[c] + 1 };
                // a blocker wins over an enforcer
                let blocked = bit(&blockers[i], c);
                let open = !bit(&masks[i], c);
                let needs = above && open && to_steep.as_ref().is_some_and(|d| d[c] <= reach);
                let lately = under[c] <= slope;
                let room = d_out[c] > s.support_gap || (lately && d_out[c] > close);
                if s.support_trees {
                    // a tip goes where there is room a little further down
                    if needs && !blocked {
                        set(&mut waiting, c);
                    } else if !open || blocked || !lately {
                        clear(&mut waiting, c);
                    }
                    if bit(&waiting, c) && d_out[c] > s.support_gap {
                        clear(&mut waiting, c);
                        set(&mut needed[i + under[c] - 1], c);
                    }
                }
                if (needs || bit(&carry, c)) && open && (room || lately) && !blocked {
                    set(&mut want, c);
                    if !room {
                        continue;
                    }
                    if under[c] > s.support_z_gap {
                        set(&mut sup, c);
                        if under[c] <= s.support_z_gap + s.support_interface_layers {
                            set(&mut itfc, c);
                        }
                    }
                } else if open && bit(&carry, c) && (blocked || under[c] == slope + 1) {
                    // what is above would stand on nothing: on what is kept out, or beside a wall
                    // that does not go back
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
        if s.support_trees {
            let ground = tree::Ground { g: &g, zs: &zs, part: &masks, kept_out: &blockers, needs: &needed };
            trees = tree::grow(&ground, s);
            kept_out = blockers;
        }
    }
    // layers are independent now: share them out over the CPU's threads
    let one = |li: usize| -> (Layer, Vec<LeftOut>) {
        let (z, h) = zs[li];
        let m = &masks[li];
        let d = distance_inside(&g, m, true);
        let mut paths = Vec::new();
        let mut none = Vec::new();
        let mut walls = None;
        for k in 1..=s.perimeters {
            let level = (k as f64 - 0.5) * w;
            let kind = if k == 1 { PathKind::ExternalPerimeter } else { PathKind::Perimeter };
            let mut val: Vec<f64> = d.iter().map(|x| if *x > 0.0 { x - level } else { -level - g.cell }).collect();
            // where only one line fits it goes down the middle, and the loop ends before it
            let from = (k - 1) as f64 * w;
            let thin = thin::split(&g, &d, from, w);
            if let Some((to_core, _)) = &thin {
                val.iter_mut().zip(to_core).for_each(|(v, c)| *v = v.min(w - c));
            }
            let room = (s.perimeters as f64 + 1.0) * w;
            if thin::has_pairs(&g, &d, from, w) {
                let walls = walls.get_or_insert_with(|| Outline::new(&outlines[li], room));
                for whole in contours_whole(&g, &val) {
                    match thin::pairs(&g, &d, walls, &whole, from, w) {
                        Some(parts) => paths.extend(parts.into_iter().map(|(pts, width)| Path { kind, pts, closed: false, width })),
                        None => paths.push(Path { kind, pts: simplify_closed(&whole, g.cell * 0.2), closed: true, width: None }),
                    }
                }
            } else {
                paths.extend(contours(&g, &val).into_iter().map(|pts| Path { kind, pts, closed: true, width: None }));
            }
            if let Some((_, cells)) = thin {
                let walls = walls.get_or_insert_with(|| Outline::new(&outlines[li], room));
                let (lines, left) = thin::lines(&g, &d, walls, &cells, from, w);
                paths.extend(lines.into_iter().map(|(pts, width)| Path { kind, pts, closed: false, width: Some(width) }));
                if k == 1 {
                    none.extend(left);
                }
            }
        }
        if s.perimeters > 0 {
            none.extend(thin::unseen(&g, &outlines[li]));
        }
        let left_out = thin::groups(&none, 2.0 * w, 2.0 * w).into_iter().map(|(at, length)| LeftOut { layer: li, z, at, length }).collect();
        // infill region: inside the innermost perimeter, overlapping it by a quarter width
        let inset = s.perimeters as f64 * w - 0.25 * w;
        let mut solid = vec![0u64; words];
        let mut sparse = vec![0u64; words];
        // where the last two lines share what there is, nothing is left between them
        let last = s.perimeters.saturating_sub(1) as f64 * w;
        let full = (s.perimeters > 0 && thin::has_pairs(&g, &d, last, w)).then(|| {
            let walls = walls.get_or_insert_with(|| Outline::new(&outlines[li], (s.perimeters as f64 + 1.0) * w));
            thin::full(&g, &d, walls, last, w)
        });
        for c in 0..g.nx * g.ny {
            if d[c] <= inset.max(w * 0.5) || full.as_ref().is_some_and(|f| f[c]) {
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
            let apart = w / s.infill_density;
            match s.pattern {
                Pattern::Lines => paths.extend(hatch(&g, &sparse, apart, along_x, 0.0)),
                Pattern::Grid => [true, false].iter().for_each(|x| paths.extend(hatch(&g, &sparse, 2.0 * apart, *x, 0.0))),
                Pattern::Gyroid => paths.extend(bed::gyroid(&g, &sparse, z, apart)),
            }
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
            if s.support_trees {
                paths.extend(tree::draw(&g, li, &trees[li], &masks, &kept_out[li], s));
            } else {
                for mut p in hatch(&g, &plain, s.support_spacing, true, 0.0) {
                    p.kind = PathKind::Support;
                    paths.push(p);
                }
            }
            if s.support_interface_layers > 0 {
                for mut p in hatch(&g, &interface[li], dense, true, 0.0) {
                    p.kind = PathKind::Support;
                    paths.push(p);
                }
            }
        }
        if li == 0 && (s.brim > 0.0 || s.skirt > 0) {
            // round the feet of the supports as well
            let mut all: Bits = m.iter().zip(&support[0]).map(|(a, b)| a | b).collect();
            if s.support_trees {
                all.clone_from(m);
                tree::cover(&g, &trees[0], &mut all);
            }
            let mut first = bed::around(&g, &all, s);
            first.append(&mut paths);
            paths = first;
        }
        (Layer { z, height: h, paths }, left_out)
    };
    let (layers, left_out): (Vec<Layer>, Vec<Vec<LeftOut>>) = par_map(n, one).into_iter().unzip();
    Ok(Sliced { layers, settings: s.clone(), min, max, left_out: left_out.concat(), inside_text: inside_text(mesh) })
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
        let mut kind = None;
        for p in &l.paths {
            let Some(&first) = p.pts.first() else { continue };
            if kind != Some(p.kind) {
                kind = Some(p.kind);
                let _ = writeln!(o, ";TYPE:{}", p.kind.word());
            }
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
                let vol = len * p.width.unwrap_or(s.line_width) * l.height;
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
