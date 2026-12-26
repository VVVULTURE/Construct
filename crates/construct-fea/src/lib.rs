//! Linear static stress analysis.
//!
//! The solid is meshed as a grid of equal cubes ("voxels") whose centres lie inside the part.
//! Every element is the same cube, so one 24×24 element stiffness serves the whole mesh. The
//! element is the 8-node hexahedron with Wilson's incompatible bending modes (statically
//! condensed), which removes the shear locking that makes plain 8-node bricks far too stiff in
//! bending. The system is solved matrix-free by Jacobi-preconditioned conjugate gradients.
//!
//! Supports and loads are given as patches of the part's surface (its triangles); they act on
//! the faces of the voxel boundary within half a cell of a patch. Forces are spread over those
//! faces by area. Units: mm, N, MPa.
//!
//! Limits, stated plainly: the voxel boundary is a staircase, so stresses at curved or sloped
//! surfaces and at re-entrant corners are approximate; refine the cell size to check them.

use construct_mesh::TriMesh;
use glam::DVec3;
use nalgebra::{SMatrix, SVector};
use serde::{Deserialize, Serialize};

mod grid;
mod tet;
mod fill;
mod surface;
mod multigrid;
mod answer;
mod calculix;
mod large;
mod dynamic;
mod vibration;
pub mod solver;
pub use answer::{Answer, Kind, Moves, Path, Times};
pub use calculix::calculix;
pub use vibration::Swings;
pub use dynamic::{By, Course, Event, Moment, solve_event};
pub use large::{Further, Stage, Way, solve_steps};
pub use fill::tetrahedra;
pub use surface::{CourseResults, Elsewhere, solve_course, solve_swings, SurfaceResults, solve_beyond, solve_finer, solve_on_surface};
pub use tet::{TetMesh, TetResults, push_on, solve_tets};
pub use grid::{GridCase, cells_inside, free_motion, grid_case};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Material {
    /// Young's modulus (MPa).
    pub youngs: f64,
    pub poisson: f64,
    /// Yield strength (MPa), for the safety factor.
    pub yield_strength: f64,
    /// Density (g/cm³), for reporting mass.
    pub density: f64,
    /// Thermal conductivity (W/(m·K)).
    #[serde(default)]
    pub conductivity: f64,
    /// Linear thermal expansion (1/K).
    #[serde(default)]
    pub expansion: f64,
}

impl Material {
    pub const STEEL: Material = Material { youngs: 200_000.0, poisson: 0.3, yield_strength: 250.0, density: 7.85, conductivity: 50.0, expansion: 12e-6 };
    pub const ALUMINIUM_6061: Material = Material { youngs: 68_900.0, poisson: 0.33, yield_strength: 276.0, density: 2.70, conductivity: 167.0, expansion: 23.6e-6 };
    pub const PLA: Material = Material { youngs: 3_500.0, poisson: 0.36, yield_strength: 50.0, density: 1.24, conductivity: 0.13, expansion: 68e-6 };
}

/// A patch of the part's surface: triangles in mm.
pub type Patch = Vec<[DVec3; 3]>;

/// Which directions a support holds: bit 0 is x, bit 1 is y, bit 2 is z.
pub type Hold = u8;

/// Holds all three directions. This is what [`Study::fixed`] patches do.
pub const HOLD_ALL: Hold = 0b111;

/// A support that holds a patch in the directions named and lets it slide in the others.
///
/// Unlike [`Study::fixed`], which clamps every direction, this leaves the part free to move
/// along the directions not held. If what is left still lets the whole part move — translate or
/// spin as one piece — [`solve`] refuses with a message naming the movement that is free, rather
/// than returning a displacement that grows without bound.
#[derive(Debug, Clone, PartialEq)]
pub struct SlidingSupport {
    /// The surface patch to hold.
    pub patch: Patch,
    /// Which of x, y and z to hold here.
    pub hold: Hold,
    /// A closed mesh whose cells are held through and through, beside the patch.
    pub body: Option<TriMesh>,
}

impl SlidingSupport {
    /// A support holding `patch` in the directions named by the flags (x, y, z).
    pub fn new(patch: Patch, x: bool, y: bool, z: bool) -> Self {
        SlidingSupport { patch, hold: (x as u8) | ((y as u8) << 1) | ((z as u8) << 2), body: None }
    }

    /// One that holds all of the part that lies in `body`, a closed mesh, as in a clamp.
    pub fn within(body: TriMesh, hold: Hold) -> Self {
        SlidingSupport { patch: vec![], hold, body: Some(body) }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Load {
    /// A total force (N) spread over the patch by area.
    Force { patch: Patch, force: DVec3 },
    /// A pressure (MPa) pushing into the surface.
    Pressure { patch: Patch, pressure: f64 },
    /// Gravity or any other uniform body acceleration, in mm/s² (9810 downwards on Earth).
    ///
    /// Every element carries its own share of ρ·a, with ρ the material's density; this is a
    /// body force, so it needs no patch. The weight of the part comes out of it: for steel at
    /// 9810 mm/s² a 200 × 10 × 10 bar weighs 1.54017 N.
    Gravity { acceleration: DVec3 },
    /// A total force (N) applied at the point `at`, spread over the patch so that both the
    /// resultant force and the moment about any point are the ones a force at `at` would give.
    ///
    /// This is how a load hung off the part rather than on it is put on: the patch sees the same
    /// push and the same twist, without a singular stress under one node.
    Remote { patch: Patch, force: DVec3, at: DVec3 },
    /// A total force (N) at the point `at` and a moment (N·mm), spread over all of the part that
    /// lies in `body`, a closed mesh, with the same resultants.
    Within { body: TriMesh, force: DVec3, at: DVec3, moment: DVec3 },
    /// A moment (N·mm) spread over the patch, with no force.
    Moment { patch: Patch, moment: DVec3 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Study {
    pub material: Material,
    /// Cell size (mm).
    pub cell: f64,
    /// Patches held fixed in all directions.
    pub fixed: Vec<Patch>,
    /// Patches held in some directions only, free to slide in the rest.
    pub sliding: Vec<SlidingSupport>,
    pub loads: Vec<Load>,
    /// Temperature change from the stress-free state, for thermal expansion.
    pub temperature: Option<TemperatureField>,
    /// The edges where the part's faces really meet at an angle, piece by piece, if that is known. Without, they are
    /// told by the angles between the mesh's triangles, which mistakes slight edges for round and coarse rounds for edges.
    pub edges: Option<Vec<[DVec3; 2]>>,
    /// Of a study on the surface: so much of it (mm²) may be left out at one place where the part runs out thinner than the elements
    /// are. What is left out carries nothing in the study. At 0 it is no more than a quarter of an element's square.
    pub feather: f64,
    /// Stop when the residual falls below this fraction of the load.
    pub tolerance: f64,
    pub max_iterations: usize,
}

/// A temperature rise over the stress-free temperature (K).
#[derive(Debug, Clone, PartialEq)]
pub enum TemperatureField {
    Uniform(f64),
    /// Per node of a thermal result on the same mesh (same part and cell size), with the
    /// stress-free reference temperature.
    Nodes { nodes: Vec<[usize; 3]>, temperature: Vec<f64>, reference: f64 },
}

impl Study {
    pub fn new(material: Material, cell: f64) -> Self {
        Study { material, cell, fixed: vec![], sliding: vec![], loads: vec![], temperature: None, edges: None, feather: 0.0, tolerance: 1e-8, max_iterations: 20_000 }
    }
}

#[derive(Debug, Clone)]
pub struct Results {
    pub origin: DVec3,
    pub cell: f64,
    pub dims: [usize; 3],
    /// Element (i, j, k) of each element.
    pub elements: Vec<[usize; 3]>,
    /// Node grid indices of the nodes in use, and their displacements (mm).
    pub nodes: Vec<[usize; 3]>,
    pub displacement: Vec<DVec3>,
    /// Von Mises stress at each element's centre (MPa).
    pub von_mises: Vec<f64>,
    /// Stress tensor at each element's centre: xx, yy, zz, xy, yz, zx (MPa).
    pub stress: Vec<[f64; 6]>,
    pub max_displacement: f64,
    pub max_von_mises: f64,
    pub safety_factor: f64,
    pub iterations: usize,
    pub converged: bool,
    pub mass_g: f64,
    pub fixed_nodes: usize,
    pub loaded_faces: usize,
}

impl Results {
    pub fn element_centre(&self, e: usize) -> DVec3 {
        let [i, j, k] = self.elements[e];
        self.origin + DVec3::new(i as f64 + 0.5, j as f64 + 0.5, k as f64 + 0.5) * self.cell
    }
    pub fn node_position(&self, n: usize) -> DVec3 {
        let [i, j, k] = self.nodes[n];
        self.origin + DVec3::new(i as f64, j as f64, k as f64) * self.cell
    }
}

/// Values at the corners of a solver's cells, to read anywhere on the part.
#[derive(Clone)]
pub struct Field {
    pub origin: DVec3,
    pub cell: f64,
    pub values: std::collections::HashMap<[i64; 3], f64>,
    pub low: f64,
    pub high: f64,
    /// Values at the nodes of elements that follow the surface, in the place of those above.
    pub on: Option<std::sync::Arc<answer::OnTets>>,
}

impl Field {
    /// Each corner takes the mean stress of the cells round it.
    pub fn stress(r: &Results) -> Field {
        let mut sums: std::collections::HashMap<[i64; 3], (f64, f64)> = Default::default();
        for (e, v) in r.elements.iter().zip(&r.von_mises) {
            for d in 0..8usize {
                let k = [e[0] + (d & 1), e[1] + ((d >> 1) & 1), e[2] + ((d >> 2) & 1)].map(|x| x as i64);
                let s = sums.entry(k).or_default();
                *s = (s.0 + v, s.1 + 1.0);
            }
        }
        Field { origin: r.origin, cell: r.cell, values: sums.into_iter().map(|(k, (s, n))| (k, s / n)).collect(), low: 0.0, high: r.max_von_mises, on: None }
    }

    /// How far each point moves (mm).
    pub fn movement(r: &Results) -> Field {
        Field { origin: r.origin, cell: r.cell, values: r.nodes.iter().zip(&r.displacement).map(|(n, d)| (n.map(|x| x as i64), d.length())).collect(), low: 0.0, high: r.max_displacement, on: None }
    }

    pub fn heat(r: &ThermalResults) -> Field {
        Field { origin: r.origin, cell: r.cell, values: r.nodes.iter().zip(&r.temperature).map(|(n, t)| (n.map(|x| x as i64), *t)).collect(), low: r.min, high: r.max, on: None }
    }

    /// The value at a point: blended from the corners round it that belong to the part, else
    /// the nearest corner's (the surface of a curved part is not quite on the cells).
    pub fn at(&self, p: DVec3) -> Option<f64> {
        if let Some(t) = &self.on {
            return t.at(p);
        }
        blend(&self.values, self.origin, self.cell, p)
    }
}

/// The value at a point between the corners of cells, see [`Field::at`].
pub(crate) fn blend<T: Copy + Default + std::ops::Add<Output = T> + std::ops::Mul<f64, Output = T>>(values: &std::collections::HashMap<[i64; 3], T>, origin: DVec3, cell: f64, p: DVec3) -> Option<T> {
    let q = (p - origin) / cell;
    let b = q.floor();
    let f = q - b;
    let base = b.to_array().map(|x| x as i64);
    let (mut sum, mut weight) = (T::default(), 0.0);
    for d in 0..8i64 {
        let c = [d & 1, (d >> 1) & 1, (d >> 2) & 1];
        if let Some(v) = values.get(&[base[0] + c[0], base[1] + c[1], base[2] + c[2]]) {
            let w: f64 = (0..3).map(|i| if c[i] == 1 { f[i] } else { 1.0 - f[i] }).product();
            sum = sum + *v * w;
            weight += w;
        }
    }
    if weight > 1e-6 {
        return Some(sum * (1.0 / weight));
    }
    let mut best: Option<(f64, T)> = None;
    for i in -2..=3 {
        for j in -2..=3 {
            for k in -2..=3 {
                let c = [base[0] + i, base[1] + j, base[2] + k];
                if let Some(v) = values.get(&c) {
                    let far = (DVec3::from_array(c.map(|x| x as f64)) - q).length_squared();
                    if best.is_none_or(|x| far < x.0) {
                        best = Some((far, *v));
                    }
                }
            }
        }
    }
    best.map(|b| b.1)
}

// --------------------------------------------------------------------- element

/// Corner signs of the 8 nodes in (ξ, η, ζ).
const CORNERS: [[f64; 3]; 8] = [[-1., -1., -1.], [1., -1., -1.], [1., 1., -1.], [-1., 1., -1.], [-1., -1., 1.], [1., -1., 1.], [1., 1., 1.], [-1., 1., 1.]];

type M6 = SMatrix<f64, 6, 6>;

fn elasticity(m: &Material) -> M6 {
    let (e, v) = (m.youngs, m.poisson);
    let c = e / ((1.0 + v) * (1.0 - 2.0 * v));
    let mut d = M6::zeros();
    for i in 0..3 {
        for j in 0..3 {
            d[(i, j)] = c * if i == j { 1.0 - v } else { v };
        }
        d[(i + 3, i + 3)] = c * (1.0 - 2.0 * v) / 2.0;
    }
    d
}

/// Strain rows for one shape-function gradient g (in x, y, z) acting on (u, v, w).
fn b_block(g: [f64; 3]) -> SMatrix<f64, 6, 3> {
    let [x, y, z] = g;
    SMatrix::<f64, 6, 3>::from_row_slice(&[x, 0., 0., 0., y, 0., 0., 0., z, y, x, 0., 0., z, y, z, 0., x])
}

/// The condensed 24×24 stiffness of a cube of side h, and the 6×24 strain operator at its centre.
fn cube_stiffness(h: f64, d: &M6) -> (SMatrix<f64, 24, 24>, SMatrix<f64, 6, 24>) {
    let gp = 1.0 / 3f64.sqrt();
    let s = 2.0 / h; // dξ/dx
    let det = (h / 2.0).powi(3);
    let mut kuu = SMatrix::<f64, 24, 24>::zeros();
    let mut kua = SMatrix::<f64, 24, 9>::zeros();
    let mut kaa = SMatrix::<f64, 9, 9>::zeros();
    for a in [-gp, gp] {
        for b in [-gp, gp] {
            for c in [-gp, gp] {
                let q = [a, b, c];
                let mut bu = SMatrix::<f64, 6, 24>::zeros();
                for (n, cn) in CORNERS.iter().enumerate() {
                    let f = |k: usize| 1.0 + cn[k] * q[k];
                    let g = [cn[0] * f(1) * f(2) / 8.0 * s, cn[1] * f(0) * f(2) / 8.0 * s, cn[2] * f(0) * f(1) / 8.0 * s];
                    bu.fixed_view_mut::<6, 3>(0, 3 * n).copy_from(&b_block(g));
                }
                // incompatible modes P_k = 1 - ξ_k², each for u, v and w
                let mut ba = SMatrix::<f64, 6, 9>::zeros();
                for k in 0..3 {
                    let mut g = [0.0; 3];
                    g[k] = -2.0 * q[k] * s;
                    ba.fixed_view_mut::<6, 3>(0, 3 * k).copy_from(&b_block(g));
                }
                kuu += bu.transpose() * d * bu * det;
                kua += bu.transpose() * d * ba * det;
                kaa += ba.transpose() * d * ba * det;
            }
        }
    }
    let inv = kaa.try_inverse().expect("incompatible-mode block is invertible");
    let k = kuu - kua * inv * kua.transpose();
    let mut b0 = SMatrix::<f64, 6, 24>::zeros();
    for (n, cn) in CORNERS.iter().enumerate() {
        let g = [cn[0] / 8.0 * s, cn[1] / 8.0 * s, cn[2] / 8.0 * s];
        b0.fixed_view_mut::<6, 3>(0, 3 * n).copy_from(&b_block(g));
    }
    (k, b0)
}

// --------------------------------------------------------------------- meshing

struct Grid {
    origin: DVec3,
    h: f64,
    n: [usize; 3],
    solid: Vec<bool>,
}

impl Grid {
    fn idx(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.n[1] + j) * self.n[0] + i
    }
    fn at(&self, i: isize, j: isize, k: isize) -> bool {
        if i < 0 || j < 0 || k < 0 || i as usize >= self.n[0] || j as usize >= self.n[1] || k as usize >= self.n[2] {
            return false;
        }
        self.solid[self.idx(i as usize, j as usize, k as usize)]
    }
}

/// The error a solver gives when it was stopped through [`with_stop`].
pub const STOPPED: &str = "stopped";

thread_local! {
    static STOP: std::cell::RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>> = const { std::cell::RefCell::new(None) };
}

/// What a solver is doing, in a few words, for who waits for it.
pub type Doing = std::sync::Arc<std::sync::Mutex<String>>;

thread_local! {
    static DOING: std::cell::RefCell<Option<Doing>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` (which calls any of the solvers here) and lets them write what they are doing into `to`.
pub fn with_progress<T>(to: Doing, f: impl FnOnce() -> T) -> T {
    DOING.with(|d| *d.borrow_mut() = Some(to));
    let r = f();
    DOING.with(|d| *d.borrow_mut() = None);
    r
}

fn doing(what: impl FnOnce() -> String) {
    DOING.with(|d| if let Some(d) = &*d.borrow() && let Ok(mut d) = d.lock() { *d = what() });
}

/// An error if the solver was told to stop, to be asked between its parts.
fn go_on() -> Result<(), String> {
    if stopped() { Err(STOPPED.into()) } else { Ok(()) }
}

/// Runs `f` (which calls any of the solvers here) so that setting `stop` from another thread
/// ends it early, with [`STOPPED`] as its error.
pub fn with_stop<T>(stop: std::sync::Arc<std::sync::atomic::AtomicBool>, f: impl FnOnce() -> T) -> T {
    STOP.with(|s| *s.borrow_mut() = Some(stop));
    let out = f();
    STOP.with(|s| *s.borrow_mut() = None);
    out
}

fn stopped() -> bool {
    STOP.with(|s| s.borrow().as_ref().is_some_and(|s| s.load(std::sync::atomic::Ordering::Relaxed)))
}

/// Voxels whose centres are inside the closed mesh (parity along +z rays).
fn voxelise(mesh: &TriMesh, h: f64) -> Result<Grid, String> {
    let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = pos.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)));
    let size = hi - lo;
    let n = [(size.x / h).round().max(1.0) as usize, (size.y / h).round().max(1.0) as usize, (size.z / h).round().max(1.0) as usize];
    let cells = n[0] * n[1] * n[2];
    if cells > 4_000_000 {
        return Err(format!("{cells} cells is too many; use a larger cell size"));
    }
    // a cell size that does not divide the part exactly is stretched to fit, per axis
    let hx = DVec3::new(size.x / n[0] as f64, size.y / n[1] as f64, size.z / n[2] as f64);
    if (hx.x - hx.y).abs() > 1e-9 * h || (hx.x - hx.z).abs() > 1e-9 * h {
        // keep cubes: use the given size and let the grid run past the part
    }
    let n = [(size.x / h).ceil().max(1.0) as usize, (size.y / h).ceil().max(1.0) as usize, (size.z / h).ceil().max(1.0) as usize];
    let n = [n[0].min(((size.x / h) + 0.5) as usize).max(1), n[1].min(((size.y / h) + 0.5) as usize).max(1), n[2].min(((size.z / h) + 0.5) as usize).max(1)];
    let _ = hx;
    Ok(Grid { origin: lo, h, n, solid: fill(mesh, lo, h, n) })
}

/// The cells of a box whose centres are inside a closed mesh.
fn fill(mesh: &TriMesh, lo: DVec3, h: f64, n: [usize; 3]) -> Vec<bool> {
    let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let mut solid = vec![false; n[0] * n[1] * n[2]];
    let tris: Vec<[DVec3; 3]> = mesh.indices.chunks_exact(3).map(|t| [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]]).collect();
    // bin triangles by xy cell for speed
    let mut bins: Vec<Vec<usize>> = vec![Vec::new(); n[0] * n[1]];
    for (ti, t) in tris.iter().enumerate() {
        let tl = t[0].min(t[1]).min(t[2]);
        let th = t[0].max(t[1]).max(t[2]);
        let i0 = (((tl.x - lo.x) / h) - 0.5).floor().max(0.0) as usize;
        let i1 = ((((th.x - lo.x) / h) - 0.5).ceil().max(0.0) as usize).min(n[0] - 1);
        let j0 = (((tl.y - lo.y) / h) - 0.5).floor().max(0.0) as usize;
        let j1 = ((((th.y - lo.y) / h) - 0.5).ceil().max(0.0) as usize).min(n[1] - 1);
        for j in j0..=j1 {
            for i in i0..=i1 {
                bins[j * n[0] + i].push(ti);
            }
        }
    }
    for j in 0..n[1] {
        for i in 0..n[0] {
            // a slightly irrational nudge keeps rays off edges and vertices
            let x = lo.x + (i as f64 + 0.5) * h + 1.234567e-7 * h;
            let y = lo.y + (j as f64 + 0.5) * h + 2.345678e-7 * h;
            let mut zs = Vec::new();
            for &ti in &bins[j * n[0] + i] {
                let [a, b, c] = tris[ti];
                let d = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
                if d.abs() < 1e-18 {
                    continue;
                }
                let u = ((b.x - x) * (c.y - y) - (c.x - x) * (b.y - y)) / d;
                let v = ((c.x - x) * (a.y - y) - (a.x - x) * (c.y - y)) / d;
                let w = 1.0 - u - v;
                if u >= 0.0 && v >= 0.0 && w >= 0.0 {
                    zs.push(u * a.z + v * b.z + w * c.z);
                }
            }
            zs.sort_by(|p, q| p.partial_cmp(q).unwrap());
            for pair in zs.chunks_exact(2) {
                for k in 0..n[2] {
                    let z = lo.z + (k as f64 + 0.5) * h;
                    if z > pair[0] && z < pair[1] {
                        solid[(k * n[1] + j) * n[0] + i] = true;
                    }
                }
            }
        }
    }
    solid
}

fn dist_point_tri(p: DVec3, t: &[DVec3; 3]) -> f64 {
    (p - nearest_on_triangle(p, t)).length()
}

/// The point of a triangle nearest to `p`.
pub fn nearest_on_triangle(p: DVec3, t: &[DVec3; 3]) -> DVec3 {
    // Ericson, Real-Time Collision Detection 5.1.5
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let den = 1.0 / (va + vb + vc);
    a + ab * (vb * den) + ac * (vc * den)
}

/// Whether a voxel boundary face (centre `p`, outward `normal`) lies on the patch: within `r`
/// of one of its triangles and facing the same way (within about 70°), so that the sides of
/// the cells next to a face are not mistaken for it.
fn near_patch(p: DVec3, normal: DVec3, patch: &Patch, r: f64) -> bool {
    patch.iter().any(|t| {
        let lo = t[0].min(t[1]).min(t[2]) - DVec3::splat(r);
        let hi = t[0].max(t[1]).max(t[2]) + DVec3::splat(r);
        if !(p.cmpge(lo).all() && p.cmple(hi).all()) {
            return false;
        }
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let facing = n.length() > 0.0 && n.normalize().dot(normal).abs() > 0.35;
        facing && dist_point_tri(p, t) <= r
    })
}

/// A boundary face of the voxel solid: the element, its outward axis and side, centre, the
/// four node grid indices.
struct BFace {
    centre: DVec3,
    normal: DVec3,
    nodes: [[usize; 3]; 4],
}

fn boundary_faces(g: &Grid) -> Vec<BFace> {
    let mut out = Vec::new();
    let h = g.h;
    for k in 0..g.n[2] {
        for j in 0..g.n[1] {
            for i in 0..g.n[0] {
                if !g.solid[g.idx(i, j, k)] {
                    continue;
                }
                for axis in 0..3 {
                    for side in [-1isize, 1] {
                        let mut nb = [i as isize, j as isize, k as isize];
                        nb[axis] += side;
                        if g.at(nb[0], nb[1], nb[2]) {
                            continue;
                        }
                        let mut normal = DVec3::ZERO;
                        normal[axis] = side as f64;
                        let centre = g.origin + DVec3::new(i as f64 + 0.5, j as f64 + 0.5, k as f64 + 0.5) * h + normal * (h / 2.0);
                        // the face's four corner nodes
                        let base = [i, j, k];
                        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                        let off = if side > 0 { 1 } else { 0 };
                        let mut nodes = [[0usize; 3]; 4];
                        for (q, (du, dv)) in [(0, 0), (1, 0), (1, 1), (0, 1)].iter().enumerate() {
                            let mut n = base;
                            n[axis] += off;
                            n[u] += du;
                            n[v] += dv;
                            nodes[q] = n;
                        }
                        out.push(BFace { centre, normal, nodes });
                    }
                }
            }
        }
    }
    out
}

// --------------------------------------------------------------------- solve

/// A meshed, supported part: everything both static and modal analyses need.
struct System {
    g: Grid,
    nodes: Vec<[usize; 3]>,
    elements: Vec<[usize; 3]>,
    conn: Vec<[u32; 8]>,
    /// Which directions each node is held in: bit 0 x, bit 1 y, bit 2 z. A node from a
    /// [`Study::fixed`] patch has all three; a sliding support has only the ones it names.
    hold: Vec<Hold>,
    fixed_nodes: usize,
    node_id: Vec<u32>,
    nn: [usize; 3],
    bf: Vec<BFace>,
    d: M6,
    ke: SMatrix<f64, 24, 24>,
    b0: SMatrix<f64, 6, 24>,
    diag: Vec<f64>,
    /// Stiffness factor of each element (1 for solid; topology optimisation varies it).
    scale: Vec<f64>,
    /// The solver for its box of cells, made when it is first needed and new whenever `scale` changes.
    /// With it the nodes of pieces that nothing holds.
    boxed: std::sync::Mutex<Option<(solver::Solver, Vec<bool>)>>,
}

/// The voxel mesh of a part: grid, elements and the nodes they use.
struct VoxMesh {
    g: Grid,
    nodes: Vec<[usize; 3]>,
    elements: Vec<[usize; 3]>,
    conn: Vec<[u32; 8]>,
    node_id: Vec<u32>,
    nn: [usize; 3],
}

impl VoxMesh {
    fn build(mesh: &TriMesh, cell: f64) -> Result<VoxMesh, String> {
        if !(cell > 0.0) {
            return Err("the cell size must be positive".into());
        }
        let g = voxelise(mesh, cell)?;
        let nn = [g.n[0] + 1, g.n[1] + 1, g.n[2] + 1];
        let node_key = |n: [usize; 3]| (n[2] * nn[1] + n[1]) * nn[0] + n[0];
        let mut node_id = vec![u32::MAX; nn[0] * nn[1] * nn[2]];
        let mut nodes: Vec<[usize; 3]> = Vec::new();
        let mut elements: Vec<[usize; 3]> = Vec::new();
        let mut conn: Vec<[u32; 8]> = Vec::new();
        for k in 0..g.n[2] {
            for j in 0..g.n[1] {
                for i in 0..g.n[0] {
                    if !g.solid[g.idx(i, j, k)] {
                        continue;
                    }
                    let mut c = [0u32; 8];
                    for (q, cn) in CORNERS.iter().enumerate() {
                        let n = [i + (cn[0] > 0.0) as usize, j + (cn[1] > 0.0) as usize, k + (cn[2] > 0.0) as usize];
                        let key = node_key(n);
                        if node_id[key] == u32::MAX {
                            node_id[key] = nodes.len() as u32;
                            nodes.push(n);
                        }
                        c[q] = node_id[key];
                    }
                    elements.push([i, j, k]);
                    conn.push(c);
                }
            }
        }
        if elements.is_empty() {
            return Err("the part is thinner than one cell; use a smaller cell size".into());
        }
        Ok(VoxMesh { g, nodes, elements, conn, node_id, nn })
    }
    fn node_of(&self, n: [usize; 3]) -> usize {
        self.node_id[(n[2] * self.nn[1] + n[1]) * self.nn[0] + n[0]] as usize
    }
}

/// What the supports leave the part free to do as a whole, in words; None when it is held.
///
/// A held direction `e` at a place `r` stops every motion that moves that place along it: of a
/// slide `t` and a turn `w`, t·e + w·(r × e). The part is held when six of these are independent,
/// so a turn about a corner no support stands on is found as well as one about an axis.
fn left_free(held: &[(DVec3, usize)]) -> Option<String> {
    type V6 = SVector<f64, 6>;
    let n = held.len() as f64;
    let mid = held.iter().map(|h| h.0).sum::<DVec3>() / n;
    let size = (held.iter().map(|h| h.0.distance_squared(mid)).sum::<f64>() / n).sqrt().max(1e-12);
    let mut rows: Vec<V6> = held
        .iter()
        .map(|(p, a)| {
            let m = ((*p - mid) / size).cross(DVec3::AXES[*a]);
            V6::from_fn(|i, _| if i < 3 { (i == *a) as u8 as f64 } else { m[i - 3] })
        })
        .collect();
    let mut stopped: Vec<V6> = Vec::new();
    while let Some(far) = rows.iter().copied().max_by(|a, b| a.norm_squared().total_cmp(&b.norm_squared())).filter(|r| r.norm() > 1e-6) {
        let q = far.normalize();
        rows.iter_mut().for_each(|r| *r -= q * q.dot(r));
        stopped.push(q);
    }
    // the motions at right angles to all of those
    let mut free: Vec<V6> = Vec::new();
    while stopped.len() + free.len() < 6 {
        let rest = |i: usize| stopped.iter().chain(&free).fold(V6::from_fn(|k, _| (k == i) as u8 as f64), |v, q| v - q * q.dot(&v));
        free.push((0..6).map(rest).max_by(|a, b| a.norm().total_cmp(&b.norm()))?.normalize());
    }
    if free.is_empty() {
        return None;
    }
    let slides: Vec<&str> = (0..3).filter(|i| free.iter().map(|f| f[*i] * f[*i]).sum::<f64>() > 1.0 - 1e-6).map(|i| ["x", "y", "z"][i]).collect();
    let turns = free.len() - slides.len();
    let mut said = Vec::new();
    if !slides.is_empty() {
        said.push(format!("slide along {}", slides.join(" and ")));
    }
    if turns > 0 {
        // about x, y or z where one of the motions left is such a turn
        let w = nalgebra::DMatrix::from_fn(3, free.len(), |i, k| free[k][i + 3]);
        let u = w.svd(true, false);
        let about: Vec<&str> = (0..3)
            .filter(|i| u.u.as_ref().is_some_and(|m| (0..m.ncols()).filter(|k| u.singular_values[*k] > 1e-6).map(|k| m[(*i, k)].powi(2)).sum::<f64>() > 1.0 - 1e-6))
            .map(|i| ["x", "y", "z"][i])
            .collect();
        said.push(if about.is_empty() { "turn".into() } else { format!("turn about {}", about.join(" and ")) });
    }
    Some(said.join(" and "))
}

/// The solid cells of a grid whose centres are inside a closed mesh.
fn cells_of(g: &Grid, body: &TriMesh) -> Vec<[usize; 3]> {
    let inside = fill(body, g.origin, g.h, g.n);
    (0..g.solid.len()).filter(|e| g.solid[*e] && inside[*e]).map(|e| [e % g.n[0], e / g.n[0] % g.n[1], e / g.n[0] / g.n[1]]).collect()
}

/// The eight nodes of a cell.
fn corners_of([i, j, k]: [usize; 3]) -> [[usize; 3]; 8] {
    std::array::from_fn(|q| [i + (q & 1), j + (q >> 1 & 1), k + (q >> 2)])
}

/// Studies of so many cells and more are solved on their box of cells, in at most so many steps.
const BOX_FROM: usize = 2000;
const BOX_STEPS: usize = 1000;
/// Where each corner of a cell, x first, then y, then z, is in an element, whose corners go round each face.
pub(crate) const ROUND: [usize; 8] = [0, 1, 3, 2, 4, 5, 7, 6];

impl System {
    fn build(mesh: &TriMesh, m: &Material, cell: f64, fixed_patches: &[Patch], sliding: &[SlidingSupport]) -> Result<System, String> {
        if !(m.youngs > 0.0 && m.poisson > -1.0 && m.poisson < 0.5) {
            return Err("the material needs E > 0 and -1 < ν < 0.5".into());
        }
        if fixed_patches.is_empty() && sliding.is_empty() {
            return Err("hold at least one face fixed: an unsupported part has no single answer".into());
        }
        for s in sliding {
            if s.hold & !HOLD_ALL != 0 {
                return Err("a sliding support holds only x, y and z".into());
            }
            if s.hold == 0 {
                return Err("a sliding support that holds nothing is not a support".into());
            }
        }
        let VoxMesh { g, nodes, elements, conn, node_id, nn } = VoxMesh::build(mesh, cell)?;
        let node_key = |n: [usize; 3]| (n[2] * nn[1] + n[1]) * nn[0] + n[0];
        let bf = boundary_faces(&g);
        let r = 0.87 * g.h;
        let mut hold = vec![0u8; nodes.len()];
        for f in &bf {
            if fixed_patches.iter().any(|p| near_patch(f.centre, f.normal, p, r)) {
                for n in f.nodes {
                    hold[node_id[node_key(n)] as usize] |= HOLD_ALL;
                }
            }
            for s in sliding {
                if near_patch(f.centre, f.normal, &s.patch, r) {
                    for n in f.nodes {
                        hold[node_id[node_key(n)] as usize] |= s.hold;
                    }
                }
            }
        }
        for s in sliding {
            let Some(body) = &s.body else { continue };
            let inside = cells_of(&g, body);
            if inside.is_empty() {
                return Err("no cells lie in a body that is held; try a smaller cell size".into());
            }
            for n in inside.into_iter().flat_map(corners_of) {
                hold[node_id[node_key(n)] as usize] |= s.hold;
            }
        }
        let fixed_nodes = hold.iter().filter(|x| **x != 0).count();
        if fixed_nodes == 0 {
            return Err("no mesh faces lie on the supported faces; try a smaller cell size".into());
        }
        // A part whose supports still let it move as a whole has no single answer: say which
        // movement is free rather than solving for a displacement that grows without bound.
        let held: Vec<(DVec3, usize)> = nodes
            .iter()
            .zip(&hold)
            .flat_map(|(n, h)| (0..3).filter(move |a| h >> a & 1 != 0).map(move |a| (DVec3::new(n[0] as f64, n[1] as f64, n[2] as f64), a)))
            .collect();
        if let Some(free) = left_free(&held) {
            return Err(format!("the supports still let the whole part {free}, so there is no single answer; hold it in those directions as well"));
        }
        let d = elasticity(m);
        let (ke, b0) = cube_stiffness(g.h, &d);
        let mut diag = vec![0.0; nodes.len() * 3];
        for c in &conn {
            for (q, &n) in c.iter().enumerate() {
                for a in 0..3 {
                    diag[3 * n as usize + a] += ke[(3 * q + a, 3 * q + a)];
                }
            }
        }
        let scale = vec![1.0; conn.len()];
        Ok(System { g, nodes, elements, conn, hold, fixed_nodes, node_id, nn, bf, d, ke, b0, diag, scale, boxed: Default::default() })
    }

    fn ndof(&self) -> usize {
        self.nodes.len() * 3
    }

    /// Whether dof `i` is held.
    fn held(&self, i: usize) -> bool {
        self.hold[i / 3] >> (i % 3) & 1 != 0
    }

    /// Sets each element's stiffness factor and rebuilds the preconditioner.
    fn set_scale(&mut self, scale: Vec<f64>) {
        self.diag.iter_mut().for_each(|v| *v = 0.0);
        for (c, sc) in self.conn.iter().zip(&scale) {
            for (q, &n) in c.iter().enumerate() {
                for a in 0..3 {
                    self.diag[3 * n as usize + a] += sc * self.ke[(3 * q + a, 3 * q + a)];
                }
            }
        }
        self.scale = scale;
        *self.boxed.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The stiffness of a full cell by rows, its corners x first, then y, then z.
    fn stiffness(&self) -> Box<[[f64; 24]; 24]> {
        // the element's corners go round each face
        let mut k = Box::new([[0.0; 24]; 24]);
        for (r, row) in k.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = self.ke[(3 * ROUND[r / 3] + r % 3, 3 * ROUND[c / 3] + c % 3)];
            }
        }
        k
    }

    /// Solves K u = f on the whole box of cells, with coarser and coarser grids: the same equations to the same
    /// tolerance as [`System::jacobi`], in some ten steps instead of thousands, on all cores. None where it does not get
    /// there, or where a load is on a piece that nothing holds. Such a piece without a load stays where it is.
    fn on_boxes(&self, f: &[f64], u: &mut [f64], tol: f64) -> Option<usize> {
        let shape = solver::Shape { cells: self.g.n };
        let mut kept = self.boxed.lock().unwrap_or_else(|e| e.into_inner());
        let (s, loose) = kept.get_or_insert_with(|| {
            let loose = self.loose();
            let mut free = vec![0.0; shape.len()];
            for (n, at) in self.nodes.iter().enumerate().filter(|n| !loose[n.0]) {
                (0..3).filter(|a| self.free(3 * n + a)).for_each(|a| free[shape.at(a, *at)] = 1.0);
            }
            let mut scale = vec![0.0; shape.count()];
            self.elements.iter().zip(&self.conn).zip(&self.scale).filter(|e| !loose[e.0.1[0] as usize]).for_each(|((e, _), s)| scale[self.g.idx(e[0], e[1], e[2])] = *s);
            let mut s = solver::Solver::new(shape, &self.stiffness(), free);
            s.set(&scale);
            (s, loose)
        });
        if (0..f.len()).any(|i| loose[i / 3] && f[i] != 0.0) {
            return None;
        }
        let (mut b, mut x) = (vec![0.0; shape.len()], vec![0.0; shape.len()]);
        for (n, at) in self.nodes.iter().enumerate() {
            (0..3).for_each(|a| (b[shape.at(a, *at)], x[shape.at(a, *at)]) = (f[3 * n + a], u[3 * n + a]));
        }
        let stop = STOP.with(|s| s.borrow().clone()).unwrap_or_default();
        let (steps, there) = s.solve(&b, &mut x, tol, BOX_STEPS, &stop);
        if !there {
            return None;
        }
        for (n, at) in self.nodes.iter().enumerate().filter(|n| !loose[n.0]) {
            (0..3).for_each(|a| u[3 * n + a] = x[shape.at(a, *at)]);
        }
        Some(steps)
    }

    /// Of each node, whether it is of a piece that is held nowhere. What shares a corner is one piece.
    fn loose(&self) -> Vec<bool> {
        let mut to: Vec<u32> = (0..self.nodes.len() as u32).collect();
        fn root(to: &mut [u32], mut a: u32) -> u32 {
            while to[a as usize] != a {
                to[a as usize] = to[to[a as usize] as usize];
                a = to[a as usize];
            }
            a
        }
        for c in &self.conn {
            for b in &c[1..] {
                let (x, y) = (root(&mut to, c[0]), root(&mut to, *b));
                to[x.max(y) as usize] = x.min(y);
            }
        }
        let mut held = vec![false; to.len()];
        for n in (0..to.len()).filter(|n| self.hold[*n] != 0) {
            held[root(&mut to, n as u32) as usize] = true;
        }
        (0..to.len() as u32).map(|n| !held[root(&mut to, n) as usize]).collect()
    }

    /// Solves K u = f from `u` as the first guess: large ones on the box of cells, small ones, and those that does not
    /// get to the end of, the plain way.
    fn pcg(&self, f: &[f64], u: &mut [f64], tol: f64, max_it: usize) -> (usize, bool) {
        if self.elements.len() >= BOX_FROM && f.iter().all(|v| v.is_finite()) && let Some(steps) = self.on_boxes(f, u, tol) {
            return (steps, true);
        }
        self.jacobi(f, u, tol, max_it)
    }

    /// The load vector for these loads, and how many mesh faces carry them.
    fn load_vector(&self, loads: &[Load], density_g_cm3: f64) -> Result<(Vec<f64>, usize), String> {
        let h = self.g.h;
        let r = 0.87 * h;
        let mut f = vec![0.0f64; self.ndof()];
        let mut loaded_faces = 0;
        for load in loads {
            match load {
                // Gravity is a body force: every element carries its own share of ρ·a, and the
                // shape functions of a hex integrate to V/8 each, so a lumped split is also the
                // consistent one. Units: t/mm³ × mm/s² = N/mm³, times h³ per element.
                Load::Gravity { acceleration } => {
                    if !acceleration.is_finite() {
                        return Err("a gravity acceleration must be a finite number".into());
                    }
                    let rho = density_g_cm3 * 1e-9; // t/mm³, the unit that goes with N, mm and s
                    let per_element = rho * h.powi(3) / 8.0;
                    for c in &self.conn {
                        for &n in c {
                            let id = 3 * n as usize;
                            f[id] += per_element * acceleration.x;
                            f[id + 1] += per_element * acceleration.y;
                            f[id + 2] += per_element * acceleration.z;
                        }
                    }
                }
                Load::Force { patch, .. } | Load::Pressure { patch, .. } => {
                    let hit = self.faces_on(patch, r)?;
                    loaded_faces += hit.len();
                    for x in &hit {
                        let fv = match load {
                            Load::Pressure { pressure, .. } => -x.normal * *pressure * h * h,
                            Load::Force { force, .. } => *force / hit.len() as f64,
                            _ => continue,
                        };
                        for n in x.nodes {
                            let id = self.node_of(n);
                            for a in 0..3 {
                                f[3 * id + a] += fv[a] / 4.0;
                            }
                        }
                    }
                }
                Load::Remote { patch, force, at } => {
                    if !force.is_finite() || !at.is_finite() {
                        return Err("a remote force and its point must be finite numbers".into());
                    }
                    let hit = self.faces_on(patch, r)?;
                    loaded_faces += hit.len();
                    self.spread_remote(&hit, *force, *at, &mut f)?;
                }
                Load::Moment { patch, moment } => {
                    if !moment.is_finite() {
                        return Err("a moment must be a finite number".into());
                    }
                    let hit = self.faces_on(patch, r)?;
                    loaded_faces += hit.len();
                    let corners: Vec<usize> = hit.iter().flat_map(|x| x.nodes).map(|n| self.node_of(n)).collect();
                    self.spread(&corners, DVec3::ZERO, None, *moment, &mut f)?;
                }
                Load::Within { body, force, at, moment } => {
                    if !force.is_finite() || !at.is_finite() || !moment.is_finite() {
                        return Err("a force, its point and its moment must be finite numbers".into());
                    }
                    let inside = cells_of(&self.g, body);
                    if inside.is_empty() {
                        return Err("no cells lie in a loaded body; try a smaller cell size".into());
                    }
                    loaded_faces += inside.len();
                    let corners: Vec<usize> = inside.into_iter().flat_map(corners_of).map(|n| self.node_of(n)).collect();
                    self.spread(&corners, *force, Some(*at), *moment, &mut f)?;
                }
            }
        }
        Ok((f, loaded_faces))
    }

    /// The mesh's faces that lie on a patch.
    fn faces_on(&self, patch: &Patch, r: f64) -> Result<Vec<&BFace>, String> {
        let hit: Vec<&BFace> = self.bf.iter().filter(|x| near_patch(x.centre, x.normal, patch, r)).collect();
        if hit.is_empty() {
            return Err("no mesh faces lie on a loaded face; try a smaller cell size".into());
        }
        Ok(hit)
    }

    /// Spreads a force applied at `at` over the patch's faces so that the total force and the
    /// moment about any point are both the ones the force at `at` gives. Of all the ways to do
    /// that it is the most even one: a force through the middle of the patch is spread just as
    /// [`Load::Force`] spreads it.
    fn spread_remote(&self, hit: &[&BFace], force: DVec3, at: DVec3, f: &mut [f64]) -> Result<(), String> {
        // a corner counts once for each face it is on, so a corner between four carries four shares
        let corners: Vec<usize> = hit.iter().flat_map(|x| x.nodes).map(|n| self.node_of(n)).collect();
        self.spread(&corners, force, Some(at), DVec3::ZERO, f)
    }

    /// The same over these nodes, each as often as it is named, with a moment beside the force.
    /// Without a point the force goes through their middle.
    fn spread(&self, corners: &[usize], force: DVec3, at: Option<DVec3>, moment: DVec3, f: &mut [f64]) -> Result<(), String> {
        let n = corners.len() as f64;
        let mid = corners.iter().map(|c| self.node_position(*c)).sum::<DVec3>() / n;
        // each corner carries F/n + w × r, with w from Σ r × (w × r) = the moment about the middle
        let mut inertia = nalgebra::Matrix3::<f64>::zeros();
        for c in corners {
            let r = self.node_position(*c) - mid;
            inertia += nalgebra::Matrix3::from_fn(|i, j| (i == j) as u8 as f64 * r.length_squared() - r[i] * r[j]);
        }
        let moment = moment + at.map_or(DVec3::ZERO, |at| (at - mid).cross(force));
        let w = inertia.try_inverse().ok_or("the remote force's faces are too small for this cell size")? * nalgebra::Vector3::new(moment.x, moment.y, moment.z);
        let w = DVec3::new(w.x, w.y, w.z);
        for c in corners {
            let v = force / n + w.cross(self.node_position(*c) - mid);
            for a in 0..3 {
                f[3 * c + a] += v[a];
            }
        }
        Ok(())
    }

    /// The position of a node in mm.
    fn node_position(&self, n: usize) -> DVec3 {
        let [i, j, k] = self.nodes[n];
        self.g.origin + DVec3::new(i as f64, j as f64, k as f64) * self.g.h
    }
    fn free(&self, dof: usize) -> bool {
        !self.held(dof)
    }
    fn node_of(&self, n: [usize; 3]) -> usize {
        self.node_id[(n[2] * self.nn[1] + n[1]) * self.nn[0] + n[0]] as usize
    }

    /// y = K x on the free dofs (held rows and columns act as identity-free zeros).
    fn apply(&self, x: &[f64], y: &mut [f64]) {
        y.iter_mut().for_each(|v| *v = 0.0);
        let mut ue = SVector::<f64, 24>::zeros();
        for (c, sc) in self.conn.iter().zip(&self.scale) {
            for (q, &n) in c.iter().enumerate() {
                for a in 0..3 {
                    let i = 3 * n as usize + a;
                    ue[3 * q + a] = if self.hold[n as usize] >> a & 1 != 0 { 0.0 } else { x[i] };
                }
            }
            let fe = self.ke * ue * *sc;
            for (q, &n) in c.iter().enumerate() {
                for a in 0..3 {
                    y[3 * n as usize + a] += fe[3 * q + a];
                }
            }
        }
        for (i, v) in y.iter_mut().enumerate() {
            if !self.free(i) {
                *v = 0.0;
            }
        }
    }

    /// Solves K u = f by Jacobi-preconditioned CG from `u` as the first guess.
    fn jacobi(&self, f: &[f64], u: &mut [f64], tol: f64, max_it: usize) -> (usize, bool) {
        let n = self.ndof();
        let fnorm = f.iter().enumerate().filter(|(i, _)| self.free(*i)).map(|(_, v)| v * v).sum::<f64>().sqrt();
        if fnorm == 0.0 {
            u.iter_mut().for_each(|v| *v = 0.0);
            return (0, true);
        }
        let mut ap = vec![0.0; n];
        self.apply(u, &mut ap);
        let mut rr: Vec<f64> = (0..n).map(|i| if self.free(i) { f[i] - ap[i] } else { 0.0 }).collect();
        let pre = |r: &[f64], z: &mut [f64]| {
            for i in 0..r.len() {
                z[i] = if self.free(i) && self.diag[i] > 0.0 { r[i] / self.diag[i] } else { 0.0 };
            }
        };
        let mut z = vec![0.0; n];
        pre(&rr, &mut z);
        let mut p = z.clone();
        let mut rz: f64 = rr.iter().zip(&z).map(|(a, b)| a * b).sum();
        let mut it = 0;
        if rr.iter().map(|v| v * v).sum::<f64>().sqrt() <= tol * fnorm {
            return (0, true);
        }
        while it < max_it {
            if stopped() {
                break;
            }
            it += 1;
            self.apply(&p, &mut ap);
            let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
            if pap <= 0.0 {
                break;
            }
            let alpha = rz / pap;
            for i in 0..n {
                u[i] += alpha * p[i];
                rr[i] -= alpha * ap[i];
            }
            if rr.iter().map(|v| v * v).sum::<f64>().sqrt() <= tol * fnorm {
                for i in 0..n {
                    if !self.free(i) {
                        u[i] = 0.0;
                    }
                }
                return (it, true);
            }
            pre(&rr, &mut z);
            let rz2: f64 = rr.iter().zip(&z).map(|(a, b)| a * b).sum();
            let beta = rz2 / rz;
            rz = rz2;
            for i in 0..n {
                p[i] = z[i] + beta * p[i];
            }
        }
        (it, false)
    }

    /// Lumped mass per dof (tonnes, the unit that goes with N, mm and s): each element's mass
    /// shared equally by its 8 nodes.
    fn lumped_mass(&self, density_g_cm3: f64) -> Vec<f64> {
        let rho = density_g_cm3 * 1e-9; // t/mm³
        let me = rho * self.g.h.powi(3) / 8.0;
        let mut m = vec![0.0; self.ndof()];
        for c in &self.conn {
            for &n in c {
                for a in 0..3 {
                    m[3 * n as usize + a] += me;
                }
            }
        }
        m
    }
}

/// Runs a linear static study on a closed mesh.
pub fn solve(mesh: &TriMesh, study: &Study) -> Result<Results, String> {
    let m = &study.material;
    let sys = System::build(mesh, m, study.cell, &study.fixed, &study.sliding)?;
    let h = sys.g.h;
    let ndof = sys.ndof();
    let (mut f, loaded_faces) = sys.load_vector(&study.loads, study.material.density)?;
    // thermal strain α·ΔT in every direction, as an equivalent load h³·B0ᵀ·D·ε (the
    // incompatible modes integrate to zero, so they take none of it)
    let alpha = m.expansion;
    let lookup: Option<std::collections::HashMap<[usize; 3], f64>> = match &study.temperature {
        Some(TemperatureField::Nodes { nodes, temperature, reference }) => {
            if nodes.len() != temperature.len() {
                return Err("the temperature field does not match its nodes".into());
            }
            Some(nodes.iter().copied().zip(temperature.iter().map(|t| t - reference)).collect())
        }
        _ => None,
    };
    let elem_dt: Vec<f64> = match (&study.temperature, &lookup) {
        (None, _) => vec![0.0; sys.conn.len()],
        (Some(TemperatureField::Uniform(dt)), _) => vec![*dt; sys.conn.len()],
        (Some(TemperatureField::Nodes { .. }), Some(map)) => {
            let mut v = Vec::with_capacity(sys.conn.len());
            for c in &sys.conn {
                let mut sum = 0.0;
                for &n in c {
                    sum += *map.get(&sys.nodes[n as usize]).ok_or("the temperature field is from a different mesh: use the same part and cell size")?;
                }
                v.push(sum / 8.0);
            }
            v
        }
        _ => unreachable!(),
    };
    if alpha != 0.0 && elem_dt.iter().any(|t| *t != 0.0) {
        let vol = h * h * h;
        let bd = sys.b0.transpose() * sys.d;
        for (c, dt) in sys.conn.iter().zip(&elem_dt) {
            if *dt == 0.0 {
                continue;
            }
            let e = alpha * dt;
            let eps = nalgebra::Vector6::new(e, e, e, 0.0, 0.0, 0.0);
            let fe = bd * eps * vol;
            for (q, &n) in c.iter().enumerate() {
                for a in 0..3 {
                    f[3 * n as usize + a] += fe[3 * q + a];
                }
            }
        }
    }
    let mut u = vec![0.0; ndof];
    let (iterations, converged) = sys.pcg(&f, &mut u, study.tolerance, study.max_iterations);
    if stopped() {
        return Err(STOPPED.into());
    }
    let displacement: Vec<DVec3> = (0..sys.nodes.len()).map(|n| DVec3::new(u[3 * n], u[3 * n + 1], u[3 * n + 2])).collect();
    let mut stress = Vec::with_capacity(sys.conn.len());
    let mut von_mises = Vec::with_capacity(sys.conn.len());
    for (c, dt) in sys.conn.iter().zip(&elem_dt) {
        let mut ue = SVector::<f64, 24>::zeros();
        for (q, &n) in c.iter().enumerate() {
            for a in 0..3 {
                ue[3 * q + a] = u[3 * n as usize + a];
            }
        }
        let e = alpha * dt;
        let s = sys.d * (sys.b0 * ue - nalgebra::Vector6::new(e, e, e, 0.0, 0.0, 0.0));
        let vm = (0.5 * ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2)) + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt();
        stress.push([s[0], s[1], s[2], s[3], s[4], s[5]]);
        von_mises.push(vm);
    }
    let max_displacement = displacement.iter().map(|d| d.length()).fold(0.0, f64::max);
    let max_von_mises = von_mises.iter().copied().fold(0.0, f64::max);
    let mass_g = sys.elements.len() as f64 * h * h * h * m.density / 1000.0;
    Ok(Results {
        origin: sys.g.origin,
        cell: h,
        dims: sys.g.n,
        elements: sys.elements,
        nodes: sys.nodes,
        displacement,
        von_mises,
        stress,
        max_displacement,
        max_von_mises,
        safety_factor: if max_von_mises > 0.0 { m.yield_strength / max_von_mises } else { f64::INFINITY },
        iterations,
        converged,
        mass_g,
        fixed_nodes: sys.fixed_nodes,
        loaded_faces,
    })
}

// ---------------------------------------------------------- topology optimisation

/// Settings for minimum-compliance topology optimisation (SIMP).
#[derive(Debug, Clone, PartialEq)]
pub struct Topology {
    /// Fraction of the design space's volume to keep (0..1].
    pub volume_fraction: f64,
    /// SIMP penalty.
    pub penalty: f64,
    /// Sensitivity filter radius in cells (≥ 1).
    pub filter_radius: f64,
    pub max_iterations: usize,
    /// Stop when no element's density changes by more than this.
    pub change_tolerance: f64,
    /// Keep the elements on the fixed and loaded faces solid.
    pub keep_supports: bool,
}

impl Default for Topology {
    fn default() -> Self {
        Topology { volume_fraction: 0.4, penalty: 3.0, filter_radius: 1.5, max_iterations: 60, change_tolerance: 0.01, keep_supports: true }
    }
}

#[derive(Debug, Clone)]
pub struct TopologyResult {
    pub origin: DVec3,
    pub cell: f64,
    pub dims: [usize; 3],
    pub elements: Vec<[usize; 3]>,
    /// Density of each element in [0, 1].
    pub density: Vec<f64>,
    /// Compliance (N·mm) after each iteration, with the starting design first.
    pub compliance: Vec<f64>,
    /// Compliance of the design with every element above half density solid and the rest
    /// empty (N·mm).
    pub solid_compliance: f64,
    /// Volume fraction of that solid design.
    pub solid_fraction: f64,
    pub iterations: usize,
    pub converged: bool,
}

impl TopologyResult {
    /// The boundary of the elements at or above `threshold`, as a closed triangle mesh.
    pub fn shape(&self, threshold: f64) -> TriMesh {
        let [nx, ny, nz] = self.dims;
        let mut solid = vec![false; nx * ny * nz];
        let idx = |i: usize, j: usize, k: usize| (k * ny + j) * nx + i;
        for (e, d) in self.elements.iter().zip(&self.density) {
            if *d >= threshold {
                solid[idx(e[0], e[1], e[2])] = true;
            }
        }
        let at = |i: i64, j: i64, k: i64| i >= 0 && j >= 0 && k >= 0 && (i as usize) < nx && (j as usize) < ny && (k as usize) < nz && solid[idx(i as usize, j as usize, k as usize)];
        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut map = std::collections::HashMap::new();
        let mut vert = |p: [usize; 3]| -> u32 {
            *map.entry(p).or_insert_with(|| {
                let q = self.origin + DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64) * self.cell;
                positions.push([q.x as f32, q.y as f32, q.z as f32]);
                (positions.len() - 1) as u32
            })
        };
        let mut indices = Vec::new();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    if !solid[idx(i, j, k)] {
                        continue;
                    }
                    let (a, b, c) = (i as i64, j as i64, k as i64);
                    // each open side: its 4 corners, counter-clockwise seen from outside
                    let sides: [([i64; 3], [[usize; 3]; 4]); 6] = [
                        ([-1, 0, 0], [[i, j, k], [i, j, k + 1], [i, j + 1, k + 1], [i, j + 1, k]]),
                        ([1, 0, 0], [[i + 1, j, k], [i + 1, j + 1, k], [i + 1, j + 1, k + 1], [i + 1, j, k + 1]]),
                        ([0, -1, 0], [[i, j, k], [i + 1, j, k], [i + 1, j, k + 1], [i, j, k + 1]]),
                        ([0, 1, 0], [[i, j + 1, k], [i, j + 1, k + 1], [i + 1, j + 1, k + 1], [i + 1, j + 1, k]]),
                        ([0, 0, -1], [[i, j, k], [i, j + 1, k], [i + 1, j + 1, k], [i + 1, j, k]]),
                        ([0, 0, 1], [[i, j, k + 1], [i + 1, j, k + 1], [i + 1, j + 1, k + 1], [i, j + 1, k + 1]]),
                    ];
                    for (d, q) in sides {
                        if at(a + d[0], b + d[1], c + d[2]) {
                            continue;
                        }
                        let v: Vec<u32> = q.iter().map(|p| vert(*p)).collect();
                        indices.extend([v[0], v[1], v[2], v[0], v[2], v[3]]);
                    }
                }
            }
        }
        TriMesh { positions, indices }
    }
}

/// Minimum-compliance topology optimisation of a part under a static study: the part is the
/// design space; material is taken away until `volume_fraction` of it is left, keeping the
/// part as stiff as it can be under the loads. SIMP with a sensitivity filter and the
/// optimality-criteria update (after Sigmund's 99-line method, in 3D).
pub fn topology(mesh: &TriMesh, study: &Study, t: &Topology) -> Result<TopologyResult, String> {
    if !(t.volume_fraction > 0.0 && t.volume_fraction <= 1.0) {
        return Err("the volume fraction must be in (0, 1]".into());
    }
    if !(t.penalty >= 1.0) || !(t.filter_radius >= 1.0) {
        return Err("the penalty and the filter radius must be at least 1".into());
    }
    if study.loads.is_empty() {
        return Err("give at least one load".into());
    }
    // it would be the weight of the whole block, and not get less as material goes
    if study.loads.iter().any(|l| matches!(l, Load::Gravity { .. })) {
        return Err("the part's own weight cannot be a load here: leave gravity out".into());
    }
    // (it was left out without a word)
    if study.temperature.is_some() {
        return Err("heat cannot be a load here: leave the temperature out".into());
    }
    let mut sys = System::build(mesh, &study.material, study.cell, &study.fixed, &study.sliding)?;
    let (f, _) = sys.load_vector(&study.loads, study.material.density)?;
    let ne = sys.conn.len();
    let h = sys.g.h;
    // elements on the supports and the loads stay solid
    let mut keep = vec![false; ne];
    if t.keep_supports {
        for (e, c) in sys.conn.iter().enumerate() {
            keep[e] = c.iter().any(|&n| sys.hold[n as usize] != 0 || (0..3).any(|a| f[3 * n as usize + a] != 0.0));
        }
    }
    let design: Vec<usize> = (0..ne).filter(|e| !keep[*e]).collect();
    let n_keep = ne - design.len();
    // the design elements share what is left after the kept ones
    let target = (t.volume_fraction * ne as f64 - n_keep as f64).max(0.0);
    if design.is_empty() {
        return Err("every element is on a support or a load: nothing to optimise".into());
    }
    let vf_design = (target / design.len() as f64).clamp(0.001, 1.0);
    let mut x = vec![1.0; ne];
    for &e in &design {
        x[e] = vf_design;
    }
    // filter neighbours (by element grid position)
    let rmin = t.filter_radius;
    let reach = rmin.ceil() as i64;
    let mut pos = std::collections::HashMap::new();
    for (e, el) in sys.elements.iter().enumerate() {
        pos.insert(*el, e);
    }
    let neigh: Vec<Vec<(usize, f64)>> = sys
        .elements
        .iter()
        .map(|el| {
            let mut v = Vec::new();
            for dk in -reach..=reach {
                for dj in -reach..=reach {
                    for di in -reach..=reach {
                        let d = ((di * di + dj * dj + dk * dk) as f64).sqrt();
                        if d >= rmin {
                            continue;
                        }
                        let q = [el[0] as i64 + di, el[1] as i64 + dj, el[2] as i64 + dk];
                        if q.iter().any(|v| *v < 0) {
                            continue;
                        }
                        if let Some(&o) = pos.get(&[q[0] as usize, q[1] as usize, q[2] as usize]) {
                            v.push((o, rmin - d));
                        }
                    }
                }
            }
            v
        })
        .collect();
    let emin = 1e-4;
    let p = t.penalty;
    let ndof = sys.ndof();
    let mut u = vec![0.0; ndof];
    let mut compliance = Vec::new();
    let elem_ce = |sys: &System, u: &[f64]| -> Vec<f64> {
        sys.conn
            .iter()
            .map(|c| {
                let mut ue = SVector::<f64, 24>::zeros();
                for (q, &n) in c.iter().enumerate() {
                    for a in 0..3 {
                        ue[3 * q + a] = u[3 * n as usize + a];
                    }
                }
                (ue.transpose() * sys.ke * ue)[0]
            })
            .collect()
    };
    let mut converged = false;
    let mut iterations = 0;
    for it in 0..=t.max_iterations {
        sys.set_scale(x.iter().map(|v| emin + v.powf(p) * (1.0 - emin)).collect());
        let (_, ok) = sys.pcg(&f, &mut u, 1e-6, study.max_iterations);
        if stopped() {
            return Err(STOPPED.into());
        }
        if !ok {
            return Err("the solver did not converge; try a larger cell size".into());
        }
        let ce = elem_ce(&sys, &u);
        let c: f64 = ce.iter().zip(&sys.scale).map(|(a, b)| a * b).sum();
        compliance.push(c);
        if it == t.max_iterations || converged {
            break;
        }
        iterations = it + 1;
        // sensitivities and the filter
        let dc: Vec<f64> = (0..ne).map(|e| -p * x[e].powf(p - 1.0) * (1.0 - emin) * ce[e]).collect();
        let dcf: Vec<f64> = (0..ne)
            .map(|e| {
                let (mut num, mut den) = (0.0, 0.0);
                for &(o, w) in &neigh[e] {
                    num += w * x[o] * dc[o];
                    den += w;
                }
                num / (x[e].max(1e-3) * den)
            })
            .collect();
        // optimality criteria with bisection on the volume multiplier
        let (mut l1, mut l2) = (0.0, 1e9);
        let mv = 0.2;
        let mut xn = x.clone();
        while (l2 - l1) / (l1 + l2) > 1e-4 {
            let lm = 0.5 * (l1 + l2);
            for &e in &design {
                let b = (-dcf[e] / lm).max(0.0).sqrt();
                xn[e] = (x[e] * b).clamp((x[e] - mv).max(0.001), (x[e] + mv).min(1.0));
            }
            let vol: f64 = design.iter().map(|&e| xn[e]).sum();
            if vol > target {
                l1 = lm;
            } else {
                l2 = lm;
            }
        }
        let change = design.iter().map(|&e| (xn[e] - x[e]).abs()).fold(0.0, f64::max);
        x = xn;
        if change < t.change_tolerance {
            converged = true;
        }
    }
    // the thresholded design
    let solid: Vec<bool> = x.iter().map(|v| *v >= 0.5).collect();
    sys.set_scale(solid.iter().map(|s| if *s { 1.0 } else { 1e-6 }).collect());
    let mut us = u.clone();
    sys.pcg(&f, &mut us, 1e-8, study.max_iterations.max(20_000));
    let solid_compliance: f64 = f.iter().zip(&us).map(|(a, b)| a * b).sum();
    let solid_fraction = solid.iter().filter(|s| **s).count() as f64 / ne as f64;
    let _ = h;
    Ok(TopologyResult { origin: sys.g.origin, cell: sys.g.h, dims: sys.g.n, elements: sys.elements, density: x, compliance, solid_compliance, solid_fraction, iterations, converged })
}

#[derive(Debug, Clone)]
pub struct Modes {
    /// Natural frequencies (Hz), lowest first.
    pub frequencies: Vec<f64>,
    /// Mode shapes per node (unit largest displacement), aligned with `nodes`.
    pub shapes: Vec<Vec<DVec3>>,
    pub nodes: Vec<[usize; 3]>,
    pub origin: DVec3,
    pub cell: f64,
    /// Subspace iterations used, and whether the frequencies settled.
    pub iterations: usize,
    pub converged: bool,
}

/// The lowest `count` natural frequencies and mode shapes of a supported part, by subspace
/// iteration (K X = M Y solved with warm-started CG) with Rayleigh–Ritz on each step.
pub fn modes(mesh: &TriMesh, material: &Material, cell: f64, fixed: &[Patch], sliding: &[SlidingSupport], count: usize) -> Result<Modes, String> {
    use nalgebra::{DMatrix, SymmetricEigen};
    if count == 0 {
        return Err("ask for at least one mode".into());
    }
    if !(material.density > 0.0) {
        return Err("the material needs a density".into());
    }
    let sys = System::build(mesh, material, cell, fixed, sliding)?;
    let n = sys.ndof();
    let mass = sys.lumped_mass(material.density);
    let p = (2 * count).max(count + 8).min(n);
    // starting vectors: smooth shapes over the part, plus a little variety
    let mut x: Vec<Vec<f64>> = (0..p)
        .map(|j| {
            (0..n)
                .map(|i| {
                    if !sys.free(i) {
                        return 0.0;
                    }
                    let nd = sys.nodes[i / 3];
                    let t = (nd[0] as f64 * 0.37 + nd[1] as f64 * 0.61 + nd[2] as f64 * 0.83) * (j + 1) as f64 * 0.1 + (i % 3) as f64 * (j as f64 + 0.5);
                    t.sin() + if i % 3 == j % 3 { 1.0 } else { 0.0 }
                })
                .collect()
        })
        .collect();
    let mut y: Vec<Vec<f64>> = vec![vec![0.0; n]; p];
    let mut last: Vec<f64> = vec![0.0; count];
    let mut lambdas = vec![0.0; p];
    let mut converged = false;
    let mut it = 0;
    while it < 60 {
        it += 1;
        // Y = K⁻¹ M X (warm start from the previous Y)
        for j in 0..p {
            let rhs: Vec<f64> = (0..n).map(|i| mass[i] * x[j][i]).collect();
            sys.pcg(&rhs, &mut y[j], 1e-10, 50_000);
            if stopped() {
                return Err(STOPPED.into());
            }
        }
        // Rayleigh–Ritz: Kr = Yᵀ K Y, Mr = Yᵀ M Y
        let mut ky = vec![vec![0.0; n]; p];
        for j in 0..p {
            sys.apply(&y[j], &mut ky[j]);
        }
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(u, v)| u * v).sum::<f64>();
        let kr = DMatrix::from_fn(p, p, |a, b| dot(&y[a], &ky[b]));
        let mr = DMatrix::from_fn(p, p, |a, b| y[a].iter().zip(&y[b]).zip(&mass).map(|((u, v), m)| u * v * m).sum::<f64>());
        let kr = (&kr + kr.transpose()) * 0.5;
        let mr = (&mr + mr.transpose()) * 0.5;
        let l = mr.clone().cholesky().ok_or("the trial vectors became dependent; try another cell size")?;
        let li = l.l().try_inverse().ok_or("singular mass projection")?;
        let a = &li * &kr * li.transpose();
        let eig = SymmetricEigen::new((&a + a.transpose()) * 0.5);
        let mut order: Vec<usize> = (0..p).collect();
        order.sort_by(|&u, &v| eig.eigenvalues[u].partial_cmp(&eig.eigenvalues[v]).unwrap());
        // Ritz vectors: X = Y · Lᵀ⁻¹ · Q
        let q = li.transpose() * &eig.eigenvectors;
        let mut xn = vec![vec![0.0; n]; p];
        for (jj, &col) in order.iter().enumerate() {
            lambdas[jj] = eig.eigenvalues[col];
            for (k, yk) in y.iter().enumerate() {
                let c = q[(k, col)];
                if c != 0.0 {
                    for i in 0..n {
                        xn[jj][i] += c * yk[i];
                    }
                }
            }
        }
        x = xn;
        let now: Vec<f64> = lambdas[..count].to_vec();
        let settled = now.iter().zip(&last).all(|(a, b)| (a - b).abs() <= 1e-8 * a.abs());
        last = now;
        if settled && it > 2 {
            converged = true;
            break;
        }
    }
    let frequencies: Vec<f64> = lambdas[..count].iter().map(|l| l.max(0.0).sqrt() / (2.0 * std::f64::consts::PI)).collect();
    let shapes: Vec<Vec<DVec3>> = x[..count]
        .iter()
        .map(|v| {
            let s: Vec<DVec3> = (0..sys.nodes.len()).map(|k| DVec3::new(v[3 * k], v[3 * k + 1], v[3 * k + 2])).collect();
            let top = s.iter().map(|d| d.length()).fold(0.0, f64::max).max(1e-300);
            s.into_iter().map(|d| d / top).collect()
        })
        .collect();
    Ok(Modes { frequencies, shapes, nodes: sys.nodes, origin: sys.g.origin, cell: sys.g.h, iterations: it, converged })
}

/// Linear buckling: load factors at which the study's loads make the part buckle.
#[derive(Debug, Clone)]
pub struct Buckling {
    /// Buckling load factors, smallest first: the applied loads times a factor is the load
    /// at which that mode buckles. Below 1 means the part buckles under the loads as given.
    pub factors: Vec<f64>,
    /// Mode shapes per node (unit largest displacement), aligned with `nodes`.
    pub shapes: Vec<Vec<DVec3>>,
    pub nodes: Vec<[usize; 3]>,
    pub origin: DVec3,
    pub cell: f64,
    pub iterations: usize,
    pub converged: bool,
    /// The static solution the stresses came from.
    pub max_von_mises: f64,
}

/// The 9 constant 8×8 matrices P_kl(a, b) = ∫ ∂N_a/∂x_k ∂N_b/∂x_l dV of a cube of side h
/// (2×2×2 Gauss), so an element's geometric stiffness block is Σ σ_kl P_kl.
fn cube_geometric(h: f64) -> [[SMatrix<f64, 8, 8>; 3]; 3] {
    let gp = 1.0 / 3f64.sqrt();
    let s = 2.0 / h;
    let det = (h / 2.0).powi(3);
    let mut p = [[SMatrix::<f64, 8, 8>::zeros(); 3]; 3];
    for a in [-gp, gp] {
        for b in [-gp, gp] {
            for c in [-gp, gp] {
                let q = [a, b, c];
                let g: Vec<[f64; 3]> = CORNERS
                    .iter()
                    .map(|cn| {
                        let f = |k: usize| 1.0 + cn[k] * q[k];
                        [cn[0] * f(1) * f(2) / 8.0 * s, cn[1] * f(0) * f(2) / 8.0 * s, cn[2] * f(0) * f(1) / 8.0 * s]
                    })
                    .collect();
                for k in 0..3 {
                    for l in 0..3 {
                        for x in 0..8 {
                            for y in 0..8 {
                                p[k][l][(x, y)] += g[x][k] * g[y][l] * det;
                            }
                        }
                    }
                }
            }
        }
    }
    p
}

/// The lowest `count` linear buckling modes of a supported, loaded part: the static stresses
/// give the geometric stiffness K_σ, and K φ = −λ K_σ φ is solved by subspace iteration on
/// K_σ φ = μ K φ (μ = −1/λ) with Rayleigh–Ritz on each step.
pub fn buckling(mesh: &TriMesh, study: &Study, count: usize) -> Result<Buckling, String> {
    use nalgebra::{DMatrix, SymmetricEigen};
    if count == 0 {
        return Err("ask for at least one mode".into());
    }
    if study.loads.is_empty() && study.temperature.is_none() {
        return Err("buckling needs loads".into());
    }
    let stat = solve(mesh, study)?;
    if !stat.converged {
        return Err("the static solution did not converge".into());
    }
    let sys = System::build(mesh, &study.material, study.cell, &study.fixed, &study.sliding)?;
    let n = sys.ndof();
    let pk = cube_geometric(sys.g.h);
    // each element's 8×8 block Σ σ_kl P_kl
    let blocks: Vec<SMatrix<f64, 8, 8>> = stat
        .stress
        .iter()
        .map(|t| {
            let sg = [[t[0], t[3], t[5]], [t[3], t[1], t[4]], [t[5], t[4], t[2]]];
            let mut b = SMatrix::<f64, 8, 8>::zeros();
            for k in 0..3 {
                for l in 0..3 {
                    if sg[k][l] != 0.0 {
                        b += pk[k][l] * sg[k][l];
                    }
                }
            }
            b
        })
        .collect();
    /// y = K_σ x, assembled from each element's 8×8 stress block.
    fn geo_stiffness_apply(
        conn: &[[u32; 8]],
        hold: &[Hold],
        blocks: &[SMatrix<f64, 8, 8>],
        x: &[f64],
        y: &mut [f64],
    ) {
        y.iter_mut().for_each(|v| *v = 0.0);
        for (c, b) in conn.iter().zip(blocks) {
            for (qa, &na) in c.iter().enumerate() {
                if hold[na as usize] == HOLD_ALL {
                    continue;
                }
                for (qb, &nb) in c.iter().enumerate() {
                    if hold[nb as usize] == HOLD_ALL {
                        continue;
                    }
                    let v = b[(qa, qb)];
                    for a in 0..3 {
                        y[3 * na as usize + a] += v * x[3 * nb as usize + a];
                    }
                }
            }
        }
    }
    let p = (2 * count).max(count + 8).min(n);
    let mut x: Vec<Vec<f64>> = (0..p)
        .map(|j| {
            (0..n)
                .map(|i| {
                    if !sys.free(i) {
                        return 0.0;
                    }
                    let nd = sys.nodes[i / 3];
                    let t = (nd[0] as f64 * 0.37 + nd[1] as f64 * 0.61 + nd[2] as f64 * 0.83) * (j + 1) as f64 * 0.1 + (i % 3) as f64 * (j as f64 + 0.5);
                    t.sin() + if i % 3 == j % 3 { 1.0 } else { 0.0 }
                })
                .collect()
        })
        .collect();
    let mut y: Vec<Vec<f64>> = vec![vec![0.0; n]; p];
    let mut last: Vec<f64> = vec![0.0; count];
    let mut mus = vec![0.0; p];
    let mut converged = false;
    let mut it = 0;
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(u, v)| u * v).sum::<f64>();
    // Nearly all of the time goes into the solves, and those of a round do not need each other:
    // they run side by side, each watching the caller's stop flag.
    let stop_flag = STOP.with(|s| s.borrow().as_ref().map(|a| a.clone()));
    let conn: &[[u32; 8]] = &sys.conn;
    let hold: &[Hold] = &sys.hold;
    let blocks_ref: &Vec<SMatrix<f64, 8, 8>> = &blocks;
    let sys_ref: &System = &sys;
    let mut gx: Vec<Vec<f64>> = vec![vec![0.0; n]; p];
    while it < 80 {
        it += 1;
        // Y = K⁻¹ K_σ X, the p vectors at once
        std::thread::scope(|sc| {
            let mut handles = Vec::with_capacity(p);
            for ((input, gx), sol) in x.iter().zip(&mut gx).zip(&mut y) {
                let stop_flag = stop_flag.clone();
                handles.push(sc.spawn(move || {
                    STOP.with(|s| *s.borrow_mut() = stop_flag);
                    geo_stiffness_apply(conn, hold, blocks_ref, input, gx);
                    sys_ref.pcg(gx, sol, 1e-10, 50_000);
                    STOP.with(|s| *s.borrow_mut() = None);
                }));
            }
            for h in handles {
                h.join().map_err(|_| "a buckling worker thread failed")?;
            }
            Ok::<(), String>(())
        })?;
        if stopped() {
            return Err(STOPPED.into());
        }
        let mut ky = vec![vec![0.0; n]; p];
        let mut gy = vec![vec![0.0; n]; p];
        for j in 0..p {
            sys.apply(&y[j], &mut ky[j]);
            geo_stiffness_apply(conn, hold, blocks_ref, &y[j], &mut gy[j]);
        }
        let kr = DMatrix::from_fn(p, p, |a, b| dot(&y[a], &ky[b]));
        let gr = DMatrix::from_fn(p, p, |a, b| dot(&y[a], &gy[b]));
        let kr = (&kr + kr.transpose()) * 0.5;
        let gr = (&gr + gr.transpose()) * 0.5;
        let l = kr.clone().cholesky().ok_or("the trial vectors became dependent; try another cell size")?;
        let li = l.l().try_inverse().ok_or("singular stiffness projection")?;
        let a = &li * &gr * li.transpose();
        let eig = SymmetricEigen::new((&a + a.transpose()) * 0.5);
        // most negative μ first (compression); those are the positive load factors
        let mut order: Vec<usize> = (0..p).collect();
        order.sort_by(|&u, &v| eig.eigenvalues[u].partial_cmp(&eig.eigenvalues[v]).unwrap());
        let q = li.transpose() * &eig.eigenvectors;
        let mut xn = vec![vec![0.0; n]; p];
        for (jj, &col) in order.iter().enumerate() {
            mus[jj] = eig.eigenvalues[col];
            for (k, yk) in y.iter().enumerate() {
                let c = q[(k, col)];
                if c != 0.0 {
                    for i in 0..n {
                        xn[jj][i] += c * yk[i];
                    }
                }
            }
        }
        // keep the iterates a sensible size
        for v in xn.iter_mut() {
            let m = v.iter().fold(0.0f64, |a, b| a.max(b.abs()));
            if m > 0.0 {
                v.iter_mut().for_each(|z| *z /= m);
            }
        }
        x = xn;
        // Start the next solves from what they come to once settled: K⁻¹K_σ φ = μ φ.
        for j in 0..p {
            let m = mus[j];
            for i in 0..n {
                y[j][i] = if sys.free(i) { m * x[j][i] } else { 0.0 };
            }
        }
        let now: Vec<f64> = mus[..count].to_vec();
        let settled = now.iter().zip(&last).all(|(a, b)| (a - b).abs() <= 1e-8 * a.abs());
        last = now;
        if settled && it > 2 {
            converged = true;
            break;
        }
    }
    if mus[0] >= 0.0 {
        return Err("these loads do not compress the part anywhere enough to buckle it".into());
    }
    let k = mus.iter().take(count).take_while(|m| **m < 0.0).count();
    let factors: Vec<f64> = mus[..k].iter().map(|m| -1.0 / m).collect();
    let shapes: Vec<Vec<DVec3>> = x[..k]
        .iter()
        .map(|v| {
            let s: Vec<DVec3> = (0..sys.nodes.len()).map(|q| DVec3::new(v[3 * q], v[3 * q + 1], v[3 * q + 2])).collect();
            let top = s.iter().map(|d| d.length()).fold(0.0, f64::max).max(1e-300);
            s.into_iter().map(|d| d / top).collect()
        })
        .collect();
    Ok(Buckling { factors, shapes, nodes: sys.nodes, origin: sys.g.origin, cell: sys.g.h, iterations: it, converged, max_von_mises: stat.max_von_mises })
}

// --------------------------------------------------------------------- thermal

#[derive(Debug, Clone, PartialEq)]
pub enum ThermalLoad {
    /// The patch held at a temperature (°C).
    Temperature { patch: Patch, celsius: f64 },
    /// A total heat flow (W) into the part through the patch, spread by area.
    HeatFlow { patch: Patch, watts: f64 },
    /// Convection from the patch to surroundings: coefficient in W/(m²·K), ambient in °C.
    Convection { patch: Patch, coefficient: f64, ambient: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThermalStudy {
    pub material: Material,
    pub cell: f64,
    pub loads: Vec<ThermalLoad>,
    pub tolerance: f64,
    pub max_iterations: usize,
}

impl ThermalStudy {
    pub fn new(material: Material, cell: f64) -> Self {
        ThermalStudy { material, cell, loads: vec![], tolerance: 1e-10, max_iterations: 50_000 }
    }
}

#[derive(Debug, Clone)]
pub struct ThermalResults {
    pub origin: DVec3,
    pub cell: f64,
    pub elements: Vec<[usize; 3]>,
    pub nodes: Vec<[usize; 3]>,
    /// °C at each node.
    pub temperature: Vec<f64>,
    pub min: f64,
    pub max: f64,
    pub iterations: usize,
    pub converged: bool,
}

impl ThermalResults {
    pub fn node_position(&self, n: usize) -> DVec3 {
        let [i, j, k] = self.nodes[n];
        self.origin + DVec3::new(i as f64, j as f64, k as f64) * self.cell
    }
    /// The temperature rise over `reference`, for a thermal-stress study on the same mesh.
    pub fn field(&self, reference: f64) -> TemperatureField {
        TemperatureField::Nodes { nodes: self.nodes.clone(), temperature: self.temperature.clone(), reference }
    }
}

/// The 8×8 conduction matrix of a cube of side `h` for conductivity `k` (2×2×2 Gauss).
fn cube_conduction(h: f64, k: f64) -> SMatrix<f64, 8, 8> {
    let gp = 1.0 / 3f64.sqrt();
    let s = 2.0 / h;
    let det = (h / 2.0).powi(3);
    let mut ke = SMatrix::<f64, 8, 8>::zeros();
    for &a in &[-gp, gp] {
        for &b in &[-gp, gp] {
            for &c in &[-gp, gp] {
                let mut dn = [[0.0; 3]; 8];
                for (q, cn) in CORNERS.iter().enumerate() {
                    dn[q] = [
                        cn[0] * (1.0 + cn[1] * b) * (1.0 + cn[2] * c) / 8.0 * s,
                        cn[1] * (1.0 + cn[0] * a) * (1.0 + cn[2] * c) / 8.0 * s,
                        cn[2] * (1.0 + cn[0] * a) * (1.0 + cn[1] * b) / 8.0 * s,
                    ];
                }
                for i in 0..8 {
                    for j in 0..8 {
                        ke[(i, j)] += k * (dn[i][0] * dn[j][0] + dn[i][1] * dn[j][1] + dn[i][2] * dn[j][2]) * det;
                    }
                }
            }
        }
    }
    ke
}

/// Steady-state heat conduction: temperatures held on some faces, heat flowing in through
/// others, convection to the surroundings. Units: mm, W, °C.
pub fn thermal(mesh: &TriMesh, study: &ThermalStudy) -> Result<ThermalResults, String> {
    let k = study.material.conductivity / 1000.0; // W/(mm·K)
    if !(k > 0.0) {
        return Err("the material needs a thermal conductivity".into());
    }
    let vm = VoxMesh::build(mesh, study.cell)?;
    let h = vm.g.h;
    let n = vm.nodes.len();
    let bf = boundary_faces(&vm.g);
    let r = 0.87 * h;
    let area = h * h;
    let mut fixed: Vec<Option<f64>> = vec![None; n];
    let mut rhs = vec![0.0; n];
    let mut conv = vec![0.0; n]; // lumped convection conductance per node (W/K)
    let mut anchored = false;
    for load in &study.loads {
        let patch = match load {
            ThermalLoad::Temperature { patch, .. } | ThermalLoad::HeatFlow { patch, .. } | ThermalLoad::Convection { patch, .. } => patch,
        };
        let hit: Vec<&BFace> = bf.iter().filter(|x| near_patch(x.centre, x.normal, patch, r)).collect();
        if hit.is_empty() {
            return Err("no mesh faces lie on a loaded face; try a smaller cell size".into());
        }
        for x in &hit {
            for nd in x.nodes {
                let id = vm.node_of(nd);
                match load {
                    ThermalLoad::Temperature { celsius, .. } => {
                        fixed[id] = Some(*celsius);
                        anchored = true;
                    }
                    ThermalLoad::HeatFlow { watts, .. } => rhs[id] += watts / hit.len() as f64 / 4.0,
                    ThermalLoad::Convection { coefficient, ambient, .. } => {
                        let hc = coefficient / 1e6 * area / 4.0; // W/K per node
                        conv[id] += hc;
                        rhs[id] += hc * ambient;
                        anchored = true;
                    }
                }
            }
        }
    }
    if !anchored {
        return Err("hold a face at a temperature or give it convection: otherwise the temperature has no level".into());
    }
    let ke = cube_conduction(h, k);
    let mut diag = conv.clone();
    for c in &vm.conn {
        for (q, &a) in c.iter().enumerate() {
            diag[a as usize] += ke[(q, q)];
        }
    }
    let apply = |x: &[f64], y: &mut [f64]| {
        y.iter_mut().for_each(|v| *v = 0.0);
        let mut xe = SVector::<f64, 8>::zeros();
        for c in &vm.conn {
            for (q, &a) in c.iter().enumerate() {
                xe[q] = x[a as usize];
            }
            let ye = ke * xe;
            for (q, &a) in c.iter().enumerate() {
                y[a as usize] += ye[q];
            }
        }
        for i in 0..x.len() {
            y[i] += conv[i] * x[i];
        }
    };
    // unknowns: the free nodes; fixed ones carry their temperature into the right-hand side
    let mut t: Vec<f64> = fixed.iter().map(|f| f.unwrap_or(0.0)).collect();
    let mut kt = vec![0.0; n];
    apply(&t, &mut kt);
    let free = |i: usize| fixed[i].is_none();
    let mut res: Vec<f64> = (0..n).map(|i| if free(i) { rhs[i] - kt[i] } else { 0.0 }).collect();
    let bnorm = res.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
    let mut z: Vec<f64> = (0..n).map(|i| if free(i) { res[i] / diag[i] } else { 0.0 }).collect();
    let mut p = z.clone();
    let mut rz: f64 = res.iter().zip(&z).map(|(a, b)| a * b).sum();
    let mut ap = vec![0.0; n];
    let mut iterations = 0;
    let mut converged = res.iter().map(|v| v * v).sum::<f64>().sqrt() <= study.tolerance * bnorm;
    while !converged && iterations < study.max_iterations {
        if stopped() {
            return Err(STOPPED.into());
        }
        iterations += 1;
        apply(&p, &mut ap);
        for i in 0..n {
            if !free(i) {
                ap[i] = 0.0;
            }
        }
        let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
        if pap <= 0.0 {
            break;
        }
        let alpha = rz / pap;
        for i in 0..n {
            t[i] += alpha * p[i];
            res[i] -= alpha * ap[i];
        }
        if res.iter().map(|v| v * v).sum::<f64>().sqrt() <= study.tolerance * bnorm {
            converged = true;
            break;
        }
        for i in 0..n {
            z[i] = if free(i) { res[i] / diag[i] } else { 0.0 };
        }
        let rz2: f64 = res.iter().zip(&z).map(|(a, b)| a * b).sum();
        let beta = rz2 / rz;
        rz = rz2;
        for i in 0..n {
            p[i] = z[i] + beta * p[i];
        }
    }
    let min = t.iter().copied().fold(f64::INFINITY, f64::min);
    let max = t.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Ok(ThermalResults { origin: vm.g.origin, cell: h, elements: vm.elements, nodes: vm.nodes, temperature: t, min, max, iterations, converged })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(l: f32, w: f32, t: f32) -> TriMesh {
        let p = |x: f32, y: f32, z: f32| [x * l, y * w, z * t];
        let positions = vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)];
        let indices = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        TriMesh { positions, indices }
    }

    /// A solver that is told to stop says so, and a later run on the same thread is not affected.
    #[test]
    fn a_stopped_solver_ends_with_its_own_error() {
        let steel = Material { youngs: 200_000.0, poisson: 0.29, yield_strength: 250.0, density: 7.85, conductivity: 50.0, expansion: 12e-6 };
        let mut s = Study::new(steel, 2.0);
        s.fixed.push(end(0.0, 6.0, 6.0));
        s.loads.push(Load::Force { patch: end(30.0, 6.0, 6.0), force: DVec3::new(0.0, 0.0, -10.0) });
        let m = bar(30.0, 6.0, 6.0);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        assert_eq!(with_stop(stop.clone(), || solve(&m, &s)).unwrap_err(), STOPPED);
        assert_eq!(with_stop(stop, || modes(&m, &steel, 2.0, &s.fixed, &[], 1)).unwrap_err(), STOPPED);
        assert!(solve(&m, &s).unwrap().converged);
    }

    /// Buckling now solves its trial vectors on worker threads, so stopping it has to reach
    /// those too: a flag set before the call must end the run at once, not after the round.
    #[test]
    fn a_stopped_buckling_run_ends_with_its_own_error() {
        let steel = Material::STEEL;
        let m = bar(200.0, 10.0, 10.0);
        let mut s = Study::new(steel, 2.5);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads.push(Load::Force { patch: end(200.0, 10.0, 10.0), force: DVec3::new(-1000.0, 0.0, 0.0) });
        // set from another thread a moment after the run starts, so the workers are already
        // going when it arrives: this is what proves the flag reaches them
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let later = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            later.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let t = std::time::Instant::now();
        assert_eq!(with_stop(stop, || buckling(&m, &s, 3)).unwrap_err(), STOPPED);
        // the whole run is about a second and a half; stopping must not wait for a round
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        // and a later run on the same thread is unaffected
        assert!(buckling(&m, &s, 1).is_ok());
    }

    /// Timing for the buckling solver on the two cases TASKS.md names. Ignored by default:
    /// run it with `cargo test -p construct-fea --release -- --ignored --nocapture`.
    ///
    /// The 200 x 10 x 10 column at cell 2.5 is the case the existing Euler test uses; the
    /// 20 x 20 x 40 block at cell 2 is the chunky one. Prints the wall time, the subspace
    /// iterations and how long each part took.
    #[test]
    #[ignore]
    fn buckling_timing() {
        let steel = Material::STEEL;
        // (name, bar length x width x thickness, cell size, axial force)
        let cases: [(&str, f32, f32, f32, f64, f64); 2] = [
            ("column 200x10x10 cell 2.5", 200.0, 10.0, 10.0, 2.5, 1000.0),
            ("block 20x20x40 cell 2", 40.0, 20.0, 20.0, 2.0, 1000.0),
        ];
        for (name, l, w, t, cell, force) in cases {
            let m = bar(l, w, t);
            let mut s = Study::new(steel, cell);
            s.fixed.push(end(0.0, w as f64, t as f64));
            s.loads.push(Load::Force { patch: end(l as f64, w as f64, t as f64), force: DVec3::new(-force, 0.0, 0.0) });
            let t = std::time::Instant::now();
            let r = buckling(&m, &s, 3).unwrap();
            let el = t.elapsed();
            eprintln!("{name}: {:.3} s, {} iterations, factors {:?}", el.as_secs_f64(), r.iterations, r.factors);
        }
    }

    /// The end face x = x0 of a bar as a patch.
    fn end(x0: f64, w: f64, t: f64) -> Patch {
        let a = DVec3::new(x0, 0.0, 0.0);
        let b = DVec3::new(x0, w, 0.0);
        let c = DVec3::new(x0, w, t);
        let d = DVec3::new(x0, 0.0, t);
        vec![[a, b, c], [a, c, d]]
    }

    #[test]
    fn topology_optimisation_beats_a_plain_beam_of_the_same_mass() {
        // a 60 × 2 × 20 cantilever (x long, z tall), fixed at x = 0, 100 N down on x = 60
        let (l, w, t) = (60.0, 2.0, 20.0);
        let mut s = Study::new(Material::STEEL, 1.0);
        s.fixed.push(end(0.0, w, t));
        s.loads.push(Load::Force { patch: end(l, w, t), force: DVec3::new(0.0, 0.0, -100.0) });
        let topo = Topology { volume_fraction: 0.5, max_iterations: 80, ..Default::default() };
        let r = topology(&bar(l as f32, w as f32, t as f32), &s, &topo).unwrap();
        let ne = r.elements.len();
        assert_eq!(ne, 60 * 2 * 20);
        // the volume is held
        let vol: f64 = r.density.iter().sum::<f64>() / ne as f64;
        assert!((vol - 0.5).abs() < 0.01, "{vol}");
        // compliance falls from the uniform start, and the result is nearly black and white
        let (c0, c1) = (r.compliance[0], *r.compliance.last().unwrap());
        eprintln!("topology: {} iterations, compliance {c0:.4} -> {c1:.4}, solid {:.4} at fraction {:.3}", r.iterations, r.solid_compliance, r.solid_fraction);
        assert!(c1 < 0.5 * c0, "{c0} -> {c1}");
        let grey = r.density.iter().filter(|d| **d > 0.2 && **d < 0.8).count() as f64 / ne as f64;
        assert!(grey < 0.25, "grey fraction {grey}");
        // the same mass as a plain beam (half the height, on the same supports and load) is
        // much less stiff than the optimised layout
        let hb = 10.0;
        let mut sb = Study::new(Material::STEEL, 1.0);
        sb.fixed.push(end(0.0, w, hb));
        sb.loads.push(Load::Force { patch: end(l, w, hb), force: DVec3::new(0.0, 0.0, -100.0) });
        let full = topology(&bar(l as f32, w as f32, hb as f32), &sb, &Topology { volume_fraction: 1.0, max_iterations: 0, ..Default::default() }).unwrap();
        let beam = full.compliance[0];
        eprintln!("half-height beam compliance {beam:.4}");
        assert!((r.solid_fraction - 0.5).abs() < 0.05, "{}", r.solid_fraction);
        assert!(r.solid_compliance < 0.6 * beam, "optimised {} vs beam {beam}", r.solid_compliance);
        // its shape is a closed mesh with the solid elements' volume
        let m = r.shape(0.5);
        let solid = r.density.iter().filter(|d| **d >= 0.5).count() as f64;
        let mut v = 0.0;
        for tri in m.indices.chunks_exact(3) {
            let q = |i: u32| DVec3::from_array(m.positions[i as usize].map(|x| x as f64));
            v += q(tri[0]).dot(q(tri[1]).cross(q(tri[2]))) / 6.0;
        }
        assert!((v - solid).abs() < 1e-3, "{v} vs {solid}");
    }

    #[test]
    fn axial_bar_matches_fl_over_ea() {
        // 100×10×10 steel bar, one end fixed, 1 kN pull on the other
        let mut s = Study::new(Material::STEEL, 1.0);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads.push(Load::Force { patch: end(100.0, 10.0, 10.0), force: DVec3::new(1000.0, 0.0, 0.0) });
        let r = solve(&bar(100.0, 10.0, 10.0), &s).unwrap();
        assert!(r.converged);
        assert_eq!(r.elements.len(), 10_000);
        // mean x displacement of the loaded end vs FL/EA = 0.005 mm (the fully fixed end
        // stiffens it a little by holding Poisson contraction)
        let tip: Vec<f64> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] == 100).map(|(_, d)| d.x).collect();
        let mean = tip.iter().sum::<f64>() / tip.len() as f64;
        eprintln!("axial: tip {mean:.7} iterations {}", r.iterations);
        assert!((mean - 0.005).abs() / 0.005 < 0.02, "tip {mean}");
        // uniform stress F/A = 10 MPa away from the ends
        let mid: Vec<f64> = (0..r.elements.len()).filter(|&e| r.elements[e][0] == 50).map(|e| r.stress[e][0]).collect();
        for sx in mid {
            assert!((sx - 10.0).abs() < 0.05, "{sx}");
        }
    }

    #[test]
    fn cantilever_matches_beam_theory() {
        // 100×10×10 steel cantilever, 100 N down at the tip.
        // Euler–Bernoulli: FL³/3EI = 0.2 mm; Timoshenko shear adds FL/(κGA) ≈ 0.0016 mm.
        let mut s = Study::new(Material::STEEL, 1.0);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads.push(Load::Force { patch: end(100.0, 10.0, 10.0), force: DVec3::new(0.0, 0.0, -100.0) });
        let r = solve(&bar(100.0, 10.0, 10.0), &s).unwrap();
        assert!(r.converged);
        let i = 10.0f64.powi(4) / 12.0;
        let g = 200_000.0 / (2.0 * 1.3);
        let expect = 100.0 * 100f64.powi(3) / (3.0 * 200_000.0 * i) + 100.0 * 100.0 / (5.0 / 6.0 * g * 100.0);
        let tip: Vec<f64> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] == 100).map(|(_, d)| d.z).collect();
        let mean = -tip.iter().sum::<f64>() / tip.len() as f64;
        eprintln!("cantilever: tip {mean:.6} expect {expect:.6} iterations {} elements {} vm max {:.2} fixed {} loaded {}", r.iterations, r.elements.len(), r.max_von_mises, r.fixed_nodes, r.loaded_faces);
        assert_eq!(r.loaded_faces, 100, "only the end face is loaded");
        assert!((mean - expect).abs() / expect < 0.02, "tip {mean} vs {expect}");
        // bending stress at mid-span, at each element centre: σx = M z / I
        for e in 0..r.elements.len() {
            if r.elements[e][0] != 50 {
                continue;
            }
            let c = r.element_centre(e);
            let m = 100.0 * (100.0 - c.x);
            let sx = m * (c.z - 5.0) / i;
            assert!((r.stress[e][0] - sx).abs() < 0.03 * 30.0, "σx {} vs {sx} at z {}", r.stress[e][0], c.z);
        }
        assert!(r.safety_factor > 3.0 && r.safety_factor < 6.0, "{}", r.safety_factor);
    }

    #[test]
    fn element_passes_rigid_body_and_patch_checks() {
        let d = elasticity(&Material::STEEL);
        let (k, _) = cube_stiffness(2.0, &d);
        // symmetric, and rigid translations and a rotation make no force
        assert!((k - k.transpose()).abs().max() < 1e-6 * k.abs().max());
        let mut t = SVector::<f64, 24>::zeros();
        for n in 0..8 {
            t[3 * n] = 1.0;
        }
        assert!((k * t).abs().max() < 1e-6 * k.abs().max());
        let mut rot = SVector::<f64, 24>::zeros();
        for (n, c) in CORNERS.iter().enumerate() {
            // small rotation about z: u = -y, v = x
            rot[3 * n] = -c[1];
            rot[3 * n + 1] = c[0];
        }
        assert!((k * rot).abs().max() < 1e-6 * k.abs().max());
    }

    #[test]
    fn euler_column_buckles_at_the_critical_load() {
        // 200×10×10 steel column fixed at x = 0, 1 kN pushing on the free end.
        // Euler (fixed–free): P = π²EI/(4L²) = 10 281 N, so the first factor is about 10.28;
        // the square section buckles the same in y and z, so the first two match.
        let m = Material::STEEL;
        let mut s = Study::new(m, 2.5);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads.push(Load::Force { patch: end(200.0, 10.0, 10.0), force: DVec3::new(-1000.0, 0.0, 0.0) });
        let r = buckling(&bar(200.0, 10.0, 10.0), &s, 3).unwrap();
        let euler = std::f64::consts::PI.powi(2) * m.youngs * (1e4 / 12.0) / (4.0 * 200.0f64.powi(2)) / 1000.0;
        eprintln!("buckling {:?} vs {euler:.3}, its {}", r.factors, r.iterations);
        assert!(r.converged);
        assert!((r.factors[0] - euler).abs() / euler < 0.04, "{:?} vs {euler}", r.factors);
        assert!((r.factors[1] - r.factors[0]).abs() / r.factors[0] < 0.01);
        // the second pair: fixed–free mode 2 is 9× the first
        assert!(r.factors[2] > 5.0 * r.factors[0], "{:?}", r.factors);
        // the free end swings sideways
        let tip = r.nodes.iter().position(|n| n[0] == 80 && n[1] == 2 && n[2] == 2).unwrap();
        assert!(r.shapes[0][tip].length() > 0.9 && r.shapes[0][tip].x.abs() < 0.1);
        // a pull does not buckle
        let mut t = s.clone();
        t.loads[0] = Load::Force { patch: end(200.0, 10.0, 10.0), force: DVec3::new(1000.0, 0.0, 0.0) };
        assert!(buckling(&bar(200.0, 10.0, 10.0), &t, 1).is_err());
    }

    #[test]
    fn cantilever_natural_frequencies() {
        // 100×10×10 steel cantilever. Euler–Bernoulli: f = (βL)²/(2π) √(EI/(ρAL⁴)), βL = 1.8751
        // for the first bending mode and 4.6941 for the second; the square section bends the same
        // way in y and z, so the modes come in pairs.
        let m = Material::STEEL;
        let r = modes(&bar(100.0, 10.0, 10.0), &m, 2.0, &[end(0.0, 10.0, 10.0)], &[], 4).unwrap();
        assert!(r.converged, "{} iterations", r.iterations);
        let i = 1e4 / 12.0;
        let k = (m.youngs * i / (m.density * 1e-9 * 100.0 * 1e8)).sqrt() / (2.0 * std::f64::consts::PI);
        let f1 = 1.8751f64.powi(2) * k;
        eprintln!("modes {:?} vs f1 {f1:.1}, its {}", r.frequencies, r.iterations);
        assert!((r.frequencies[0] - f1).abs() / f1 < 0.03, "{:?} vs {f1}", r.frequencies);
        assert!((r.frequencies[1] - f1).abs() / f1 < 0.03, "{:?}", r.frequencies);
        // the first shape moves the free end most, and sideways (y or z), not along x
        let tip = r.nodes.iter().position(|n| n[0] == 50 && n[1] == 5 && n[2] == 5).unwrap();
        let d = r.shapes[0][tip];
        assert!(d.length() > 0.9 && d.x.abs() < 0.1, "{d}");
    }

    #[test]
    fn conduction_and_fin_match_one_dimensional_theory() {
        // 100 × 10 × 10 steel bar, 100 °C at x = 0, 10 W into x = 100: ΔT = QL/(kA) = 200 K
        let m = Material::STEEL;
        let bar_mesh = bar(100.0, 10.0, 10.0);
        let mut st = ThermalStudy::new(m, 2.0);
        st.loads.push(ThermalLoad::Temperature { patch: end(0.0, 10.0, 10.0), celsius: 100.0 });
        st.loads.push(ThermalLoad::HeatFlow { patch: end(100.0, 10.0, 10.0), watts: 10.0 });
        let r = thermal(&bar_mesh, &st).unwrap();
        assert!(r.converged);
        for (nd, t) in r.nodes.iter().zip(&r.temperature) {
            let x = nd[0] as f64 * 2.0;
            assert!((t - (100.0 + 2.0 * x)).abs() < 1e-6, "x {x}: {t}");
        }
        // the same bar as a fin: base 100 °C, sides cooled at h = 50 W/(m²·K) into 20 °C, tip
        // insulated. θ_tip/θ_base = 1/cosh(mL), m = √(hP/(kA))
        let sides: Patch = bar_mesh
            .indices
            .chunks_exact(3)
            .map(|t| [t[0], t[1], t[2]].map(|i| { let p = bar_mesh.positions[i as usize]; DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64) }))
            .filter(|t| { let n = (t[1] - t[0]).cross(t[2] - t[0]); n.x.abs() < 1e-9 })
            .collect();
        let mut st = ThermalStudy::new(m, 1.0);
        st.loads.push(ThermalLoad::Temperature { patch: end(0.0, 10.0, 10.0), celsius: 100.0 });
        st.loads.push(ThermalLoad::Convection { patch: sides, coefficient: 50.0, ambient: 20.0 });
        let r = thermal(&bar_mesh, &st).unwrap();
        assert!(r.converged);
        let mm = (50e-6 * 40.0 / (0.05 * 100.0) as f64).sqrt();
        let tip = 20.0 + 80.0 / (mm * 100.0).cosh();
        let got: Vec<f64> = r.nodes.iter().zip(&r.temperature).filter(|(n, _)| n[0] == 100).map(|(_, t)| *t).collect();
        let mean = got.iter().sum::<f64>() / got.len() as f64;
        eprintln!("fin tip {mean:.3} vs {tip:.3}");
        assert!((mean - tip).abs() < 0.02 * (tip - 20.0), "{mean} vs {tip}");
    }

    #[test]
    fn thermal_expansion_free_and_restrained() {
        // free to grow from one fixed end: the bar lengthens by α·ΔT·L with little stress away
        // from the support; held at both ends it carries σ = −E·α·ΔT
        let m = Material::STEEL;
        let mut st = Study::new(m, 2.0);
        st.fixed.push(end(0.0, 10.0, 10.0));
        st.temperature = Some(TemperatureField::Uniform(100.0));
        let r = solve(&bar(100.0, 10.0, 10.0), &st).unwrap();
        assert!(r.converged);
        // stretch between x = 40 and x = 100, clear of the clamp (where the held face, unable
        // to swell sideways, adds a little extra growth along the bar)
        let at = |i: usize| {
            let v: Vec<f64> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] == i).map(|(_, d)| d.x).collect();
            v.iter().sum::<f64>() / v.len() as f64
        };
        let stretch = at(50) - at(20);
        let want = 12e-6 * 100.0 * 60.0;
        assert!((stretch - want).abs() / want < 0.005, "{stretch} vs {want}");
        let far = r.elements.iter().zip(&r.von_mises).filter(|(e, _)| e[0] > 15).map(|(_, v)| *v).fold(0.0, f64::max);
        assert!(far < 1.0, "stress away from the support {far}");
        // held at both ends: the clamped ends cannot swell sideways either, which adds stress
        // there in proportion to (width / length); so check the trend toward −E·α·ΔT as the
        // bar gets longer
        let want = -m.youngs * 12e-6 * 100.0;
        let mut errs = Vec::new();
        let mut r = None;
        for len in [100.0f32, 300.0] {
            let mut st2 = Study::new(m, 2.0);
            st2.fixed.push(end(0.0, 10.0, 10.0));
            st2.fixed.push(end(len as f64, 10.0, 10.0));
            st2.temperature = Some(TemperatureField::Uniform(100.0));
            let res = solve(&bar(len, 10.0, 10.0), &st2).unwrap();
            let mid_i = (len / 4.0) as usize;
            let mid: Vec<f64> = res.elements.iter().zip(&res.stress).filter(|(e, _)| e[0] == mid_i).map(|(_, s)| s[0]).collect();
            let mean = mid.iter().sum::<f64>() / mid.len() as f64;
            eprintln!("restrained L {len}: σx {mean:.2} vs {want:.2}");
            errs.push((mean - want).abs() / want.abs());
            if len == 100.0 {
                r = Some(res);
            }
        }
        assert!(errs[0] < 0.04 && errs[1] < errs[0] / 2.5, "{errs:?}");
        let r = r.unwrap();
        st.fixed.push(end(100.0, 10.0, 10.0));
        // a thermal result drives the same: a uniform 120 °C field over a 20 °C reference
        let mut ts = ThermalStudy::new(m, 2.0);
        ts.loads.push(ThermalLoad::Temperature { patch: end(0.0, 10.0, 10.0), celsius: 120.0 });
        let tr = thermal(&bar(100.0, 10.0, 10.0), &ts).unwrap();
        assert!((tr.min - 120.0).abs() < 1e-9 && (tr.max - 120.0).abs() < 1e-9);
        st.temperature = Some(tr.field(20.0));
        let r2 = solve(&bar(100.0, 10.0, 10.0), &st).unwrap();
        assert!((r2.max_von_mises - r.max_von_mises).abs() < 1e-6 * r.max_von_mises);
    }

    /// Readings at points against the theory for a pulled bar and a wall with two temperatures.
    #[test]
    fn fields_read_the_result_at_a_point() {
        let m = Material::STEEL;
        let mut st = Study::new(m, 2.0);
        st.fixed.push(end(0.0, 10.0, 10.0));
        st.loads.push(Load::Force { patch: end(100.0, 10.0, 10.0), force: DVec3::new(1000.0, 0.0, 0.0) });
        let r = solve(&bar(100.0, 10.0, 10.0), &st).unwrap();
        // F/A = 10 MPa away from the ends, on the surface and inside, on and between corners
        let (s, d) = (Field::stress(&r), Field::movement(&r));
        for p in [DVec3::new(50.0, 5.0, 10.0), DVec3::new(51.3, 4.1, 3.7)] {
            assert!((s.at(p).unwrap() - 10.0).abs() < 0.05, "{:?}", s.at(p));
        }
        // the stretch between two points is σ/E times their distance
        let stretch = d.at(DVec3::new(81.0, 5.0, 5.0)).unwrap() - d.at(DVec3::new(41.0, 5.0, 5.0)).unwrap();
        let want = 10.0 / m.youngs * 40.0;
        assert!((stretch - want).abs() / want < 0.01, "{stretch} vs {want}");
        assert_eq!(d.high, r.max_displacement);
        // far from the part there is nothing to read
        assert!(s.at(DVec3::new(50.0, 5.0, 60.0)).is_none());

        let mut ts = ThermalStudy::new(m, 2.0);
        ts.loads.push(ThermalLoad::Temperature { patch: end(0.0, 10.0, 10.0), celsius: 20.0 });
        ts.loads.push(ThermalLoad::Temperature { patch: end(100.0, 10.0, 10.0), celsius: 120.0 });
        let h = Field::heat(&thermal(&bar(100.0, 10.0, 10.0), &ts).unwrap());
        assert!((h.at(DVec3::new(33.0, 2.5, 10.0)).unwrap() - 53.0).abs() < 1e-3);
    }

    #[test]
    fn unsupported_parts_and_bad_input_are_refused() {
        let s = Study::new(Material::STEEL, 1.0);
        assert!(solve(&bar(10.0, 10.0, 10.0), &s).unwrap_err().contains("fixed"));
        let mut s = Study::new(Material::STEEL, 1.0);
        s.fixed.push(end(50.0, 10.0, 10.0)); // no face there
        assert!(solve(&bar(10.0, 10.0, 10.0), &s).unwrap_err().contains("no mesh faces"));
    }

    /// How far the end of a bar moves, as the mean over its nodes.
    fn end_moves(r: &Results, i: usize) -> DVec3 {
        let d: Vec<DVec3> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] == i).map(|(_, d)| *d).collect();
        d.iter().sum::<DVec3>() / d.len() as f64
    }

    /// A bar 200 × 10 × 10 hanging from one end. A cut through it carries exactly the weight
    /// beyond the cut; the stretch is ρgL²/2E, but for the end held from getting thinner.
    #[test]
    fn a_hanging_bar_carries_its_own_weight() {
        let m = Material::STEEL;
        let rho = m.density * 1e-9;
        let (g, l, a) = (9810.0, 200.0, 100.0);
        let mut s = Study::new(m, 2.5);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads.push(Load::Gravity { acceleration: DVec3::new(g, 0.0, 0.0) });
        let mesh = bar(200.0, 10.0, 10.0);
        let r = solve(&mesh, &s).unwrap();
        assert!(r.converged);
        for i in 0..80 {
            let cut: Vec<f64> = r.elements.iter().zip(&r.stress).filter(|(e, _)| e[0] == i).map(|(_, t)| t[0]).collect();
            let want = rho * g * (l - (i as f64 + 0.5) * 2.5);
            assert!((cut.iter().sum::<f64>() / cut.len() as f64 / want - 1.0).abs() < 1e-5, "{i}");
        }
        let stretch = end_moves(&r, 80).x;
        assert!((stretch / (rho * g * l * l / (2.0 * m.youngs)) - 1.0).abs() < 0.01, "{stretch}");
        // the supports push back with the whole weight: K u on the held corners
        let mut sys = System::build(&mesh, &m, 2.5, &s.fixed, &[]).unwrap();
        let (f, _) = sys.load_vector(&s.loads, m.density).unwrap();
        let held: Vec<usize> = (0..sys.ndof()).filter(|i| sys.held(*i)).collect();
        sys.hold.iter_mut().for_each(|h| *h = 0);
        let u: Vec<f64> = r.displacement.iter().flat_map(|d| d.to_array()).collect();
        let mut k = vec![0.0; u.len()];
        sys.apply(&u, &mut k);
        let back = held.iter().fold(DVec3::ZERO, |mut b, i| {
            b[i % 3] += k[*i] - f[*i];
            b
        });
        let weight = rho * a * l * g;
        assert!((back.x / weight + 1.0).abs() < 1e-6 && back.y.abs() < 1e-6 * weight && back.z.abs() < 1e-6 * weight, "{back} {weight}");
    }

    /// Under its own weight the tip of a cantilever sinks qL⁴/8EI, and shear adds qL²/2κGA.
    #[test]
    fn a_cantilever_sags_under_its_own_weight() {
        let m = Material::STEEL;
        let q = m.density * 1e-9 * 100.0 * 9810.0;
        let mut s = Study::new(m, 1.25);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads.push(Load::Gravity { acceleration: DVec3::new(0.0, 0.0, -9810.0) });
        let r = solve(&bar(100.0, 10.0, 10.0), &s).unwrap();
        let shear = m.youngs / (2.0 * (1.0 + m.poisson));
        let want = q * 1e8 / (8.0 * m.youngs * 1e4 / 12.0) + q * 1e4 / (2.0 * 5.0 / 6.0 * shear * 100.0);
        let sag = -end_moves(&r, 80).z;
        assert!((sag / want - 1.0).abs() < 0.02, "{sag} {want}");
    }

    /// Columns by their known loads: one end clamped and the other held sideways only, with
    /// 20.19 EI/L², and one standing under its own weight, with qL = 7.837 EI/L².
    #[test]
    fn columns_buckle_on_sliding_supports_and_under_their_weight() {
        let m = Material::STEEL;
        let ei = m.youngs * 1e4 / 12.0;
        let mut s = Study::new(m, 2.5);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.sliding.push(SlidingSupport::new(end(200.0, 10.0, 10.0), false, true, true));
        s.loads.push(Load::Force { patch: end(200.0, 10.0, 10.0), force: DVec3::new(-1000.0, 0.0, 0.0) });
        let r = buckling(&bar(200.0, 10.0, 10.0), &s, 1).unwrap();
        assert!((r.factors[0] * 1000.0 / (20.1907 * ei / 4e4) - 1.0).abs() < 0.04, "{:?}", r.factors);
        s.sliding.clear();
        s.loads = vec![Load::Gravity { acceleration: DVec3::new(-9810.0, 0.0, 0.0) }];
        let r = buckling(&bar(200.0, 10.0, 10.0), &s, 1).unwrap();
        let weight = m.density * 1e-9 * 100.0 * 200.0 * 9810.0;
        assert!((r.factors[0] * weight / (7.8373 * ei / 4e4) - 1.0).abs() < 0.04, "{:?}", r.factors);
    }

    /// A bar pulled along x with sliding supports on three faces that meet: x = 0 held in x,
    /// y = 0 in y, z = 0 in z. The stress is exactly F/A everywhere and the sideways shrinkage
    /// is −ν·F/(A·E), because nothing stops the bar from contracting freely in y and z.
    #[test]
    fn sliding_supports_let_the_bar_shrink_freely() {
        let m = Material::STEEL;
        let f = 1000.0;
        let a = 100.0;
        let mut s = Study::new(m, 2.5);
        // hold the x = 0 end in x only; it may slide in y and z
        s.sliding.push(SlidingSupport::new(end(0.0, 10.0, 10.0), true, false, false));
        // hold y = 0 in y and z = 0 in z, each in one direction only
        s.sliding.push(SlidingSupport::new(patch_plane_y(0.0, 200.0, 10.0), false, true, false));
        s.sliding.push(SlidingSupport::new(patch_plane_z(0.0, 200.0, 10.0), false, false, true));
        s.loads.push(Load::Force { patch: end(200.0, 10.0, 10.0), force: DVec3::new(f, 0.0, 0.0) });
        let r = solve(&bar(200.0, 10.0, 10.0), &s).unwrap();
        assert!(r.converged, "{} iterations", r.iterations);
        // stress exactly F/A along x, everywhere
        let expect = f / a;
        for (e, t) in r.elements.iter().zip(&r.stress) {
            if e[0] == 0 || e[0] == 79 {
                continue; // the loaded and supported ends carry local effects
            }
            assert!((t[0] - expect).abs() / expect < 1e-6, "sigma x {} vs {} at element {:?}", t[0], expect, e);
        }
        // Sideways shrinkage. The strain is −ν·F/(A·E) = −1.5e-5 everywhere; the y = 0 plane is
        // held in y, so the displacement grows from it: u_y = ε_y · y. Checking the strain rather
        // than a uniform displacement is what "shrinkage everywhere" means here.
        let expect_strain = -m.poisson * f / (a * m.youngs);
        let mid: Vec<([usize; 3], DVec3)> = r.nodes.iter().zip(&r.displacement).filter(|(n, _)| n[0] > 5 && n[0] < 75).map(|(n, d)| (*n, *d)).collect();
        assert!(!mid.is_empty());
        for (n, d) in &mid {
            let y = n[1] as f64 * s.cell;
            if y == 0.0 {
                continue; // the held plane does not move
            }
            let strain = d.y / y;
            assert!((strain - expect_strain).abs() / expect_strain.abs() < 1e-6, "node {n:?}: strain {strain} vs {expect_strain}");
        }
    }

    /// A remote force spreads over its patch so that the resultant force and the moment about
    /// any point are both the ones a force at the given point gives. Checked here by summing the
    /// nodal forces the solver ends up with: they must add to F and to (at − origin) × F.
    #[test]
    fn a_remote_force_has_the_right_resultant_and_moment() {
        let m = Material::STEEL;
        let mut s = Study::new(m, 1.0);
        s.fixed.push(end(0.0, 10.0, 10.0));
        let at = DVec3::new(130.0, 5.0, 5.0);
        let force = DVec3::new(0.0, 0.0, -100.0);
        s.loads.push(Load::Remote { patch: end(100.0, 10.0, 10.0), force, at });
        // Rebuild the same system and read the load vector it produces directly.
        let sys = System::build(&bar(100.0, 10.0, 10.0), &m, 1.0, &s.fixed, &s.sliding).unwrap();
        let (f, _) = sys.load_vector(&s.loads, m.density).unwrap();

        // the nodal forces as vectors, one per dof
        let fv: Vec<(DVec3, DVec3)> = f
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let axis = match i % 3 {
                    0 => DVec3::X,
                    1 => DVec3::Y,
                    _ => DVec3::Z,
                };
                (sys.node_position(i / 3), axis * *v)
            })
            .collect();

        // resultant: the nodal forces add to F
        let sum: DVec3 = fv.iter().map(|(_, v)| *v).sum();
        assert!((sum - force).length() < 1e-9, "resultant {sum:?} vs {force:?}");

        // moment about the origin: Σ x × f must equal at × F
        let mom: DVec3 = fv.iter().map(|(p, v)| p.cross(*v)).sum();
        let expect = at.cross(force);
        assert!((mom - expect).length() < 1e-9, "moment {mom:?} vs {expect:?}");

        // and about a point far away, which tests the same thing from another origin
        let other = DVec3::new(-50.0, 20.0, 7.0);
        let mom2: DVec3 = fv.iter().map(|(p, v)| (p - other).cross(*v)).sum();
        let expect2 = (at - other).cross(force);
        assert!((mom2 - expect2).length() < 1e-9, "moment about {other:?}: {mom2:?} vs {expect2:?}");
    }

    /// Through the middle of the faces it is the plain force, share for share; far away it bends
    /// the bar by its moment, M L²/2EI.
    #[test]
    fn a_remote_force_bends_by_its_moment() {
        let m = Material::STEEL;
        let force = DVec3::new(0.0, 20.0, -100.0);
        let mut s = Study::new(m, 2.0);
        s.fixed.push(end(0.0, 10.0, 10.0));
        let face = end(60.0, 10.0, 10.0);
        let mesh = bar(60.0, 10.0, 10.0);
        let sys = System::build(&mesh, &m, 2.0, &s.fixed, &[]).unwrap();
        let spread = |l: Load| sys.load_vector(&[l], m.density).unwrap().0;
        let plain = spread(Load::Force { patch: face.clone(), force });
        let through = spread(Load::Remote { patch: face.clone(), force, at: DVec3::new(60.0, 5.0, 5.0) });
        assert!(plain.iter().zip(&through).all(|(a, b)| (a - b).abs() < 1e-12));
        for away in [1e3, 1e6] {
            s.loads = vec![Load::Remote { patch: face.clone(), force: DVec3::new(0.0, 0.0, -100.0), at: DVec3::new(60.0 + away, 5.0, 5.0) }];
            let r = solve(&mesh, &s).unwrap();
            let want = 100.0 * away * 3600.0 / (2.0 * m.youngs * 1e4 / 12.0) + 100.0 * 216e3 / (3.0 * m.youngs * 1e4 / 12.0);
            let sunk = -end_moves(&r, 30).z;
            assert!((sunk / want - 1.0).abs() < 0.02, "{away}: {sunk} {want}");
        }
    }

    /// The bar of [`bar`] moved along x.
    fn bar_from(x: f32, l: f32, w: f32, t: f32) -> TriMesh {
        let mut m = bar(l, w, t);
        m.positions.iter_mut().for_each(|p| p[0] += x);
        m
    }

    /// A body load gives the force, the moment of its point and its own moment, wherever it is.
    #[test]
    fn a_load_on_a_body_has_the_right_resultant_and_moment() {
        let m = Material::STEEL;
        let sys = System::build(&bar(60.0, 10.0, 8.0), &m, 2.0, &[end(0.0, 10.0, 8.0)], &[]).unwrap();
        let (force, at, moment) = (DVec3::new(3.0, -20.0, 100.0), DVec3::new(90.0, 1.0, -7.0), DVec3::new(500.0, -40.0, 7.0));
        let (f, _) = sys.load_vector(&[Load::Within { body: bar_from(44.0, 10.0, 10.0, 8.0), force, at, moment }], m.density).unwrap();
        let v = |n: usize| DVec3::new(f[3 * n], f[3 * n + 1], f[3 * n + 2]);
        let nodes = 0..sys.nodes.len();
        assert!((nodes.clone().map(v).sum::<DVec3>() - force).length() < 1e-9);
        assert!((nodes.clone().map(|n| sys.node_position(n).cross(v(n))).sum::<DVec3>() - at.cross(force) - moment).length() < 1e-7);
        // and only there: 44 to 54 mm
        assert!(nodes.filter(|n| v(*n) != DVec3::ZERO).all(|n| (44.0..=54.0).contains(&sys.node_position(n).x)));
        let e = sys.load_vector(&[Load::Within { body: bar_from(80.0, 5.0, 10.0, 8.0), force, at, moment }], m.density).unwrap_err();
        assert!(e.contains("no cells"), "{e}");
    }

    /// Held in its first 10 mm a bar of 50 moves as one of 40 held at its end.
    #[test]
    fn a_bar_held_in_a_body_is_a_shorter_bar() {
        let m = Material::STEEL;
        let pull = |l: f64| vec![Load::Force { patch: end(l, 10.0, 8.0), force: DVec3::new(50.0, 7.0, -100.0) }];
        let mut long = Study::new(m, 2.0);
        long.sliding = vec![SlidingSupport::within(bar(10.0, 10.0, 8.0), HOLD_ALL)];
        long.loads = pull(50.0);
        let mut short = Study::new(m, 2.0);
        short.fixed = vec![end(0.0, 10.0, 8.0)];
        short.loads = pull(40.0);
        let (a, b) = (solve(&bar(50.0, 10.0, 8.0), &long).unwrap(), solve(&bar(40.0, 10.0, 8.0), &short).unwrap());
        assert!((a.max_displacement / b.max_displacement - 1.0).abs() < 1e-6, "{} {}", a.max_displacement, b.max_displacement);
        assert!(a.nodes.iter().zip(&a.displacement).all(|(n, d)| n[0] > 5 || *d == DVec3::ZERO));
        long.sliding = vec![SlidingSupport::within(bar_from(70.0, 5.0, 10.0, 8.0), HOLD_ALL)];
        assert!(solve(&bar(50.0, 10.0, 8.0), &long).unwrap_err().contains("no cells"));
    }

    /// A moment alone bends a bar by M L²/2EI.
    #[test]
    fn a_moment_bends_a_bar() {
        let m = Material::STEEL;
        let mut s = Study::new(m, 2.0);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads = vec![Load::Moment { patch: end(60.0, 10.0, 10.0), moment: DVec3::new(0.0, 1e5, 0.0) }];
        let r = solve(&bar(60.0, 10.0, 10.0), &s).unwrap();
        let want = 1e5 * 3600.0 / (2.0 * m.youngs * 1e4 / 12.0);
        let sunk = -end_moves(&r, 30).z;
        assert!((sunk / want - 1.0).abs() < 0.02, "{sunk} {want}");
    }

    /// Supports that leave the part a movement are refused, in words that say which.
    #[test]
    fn supports_that_leave_the_part_free_are_refused() {
        let mesh = bar(20.0, 20.0, 4.0);
        let side = end(0.0, 20.0, 4.0);
        let say = |sliding: Vec<SlidingSupport>| {
            let mut s = Study::new(Material::STEEL, 2.0);
            s.sliding = sliding;
            s.loads.push(Load::Force { patch: end(20.0, 20.0, 4.0), force: DVec3::new(-1.0, 100.0, 0.0) });
            solve(&mesh, &s).map(|r| r.max_displacement)
        };
        let free = |v: Vec<SlidingSupport>, words: &str| {
            let e = say(v).unwrap_err();
            assert!(e.contains(&format!("the whole part {words}, so")), "{e}");
        };
        let floor = SlidingSupport::new(patch_plane_z(0.0, 20.0, 20.0), false, false, true);
        let front = patch_plane_y(0.0, 20.0, 4.0);
        // held along x at one end: it slides in y and z, and turns about x
        free(vec![SlidingSupport::new(side.clone(), true, false, false)], "slide along y and z and turn about x");
        // everything but the slide along y
        free(vec![floor.clone(), SlidingSupport::new(side.clone(), true, false, true)], "slide along y");
        // each support lets it turn about the corner they meet in, though about no axis through
        // its middle
        free(vec![floor.clone(), SlidingSupport::new(side.clone(), false, true, false), SlidingSupport::new(front.clone(), true, false, false)], "turn about z");
        // held across both faces instead, it is held
        assert!(say(vec![floor, SlidingSupport::new(side.clone(), true, false, false), SlidingSupport::new(front, false, true, false)]).unwrap() < 1e-2);
        assert!(say(vec![SlidingSupport::new(side, false, false, false)]).unwrap_err().contains("holds nothing"));
        assert!(say(vec![]).unwrap_err().contains("fixed"));
    }

    /// The weight of a block is no load to take material away under.
    #[test]
    fn optimising_under_gravity_is_refused() {
        let mut s = Study::new(Material::STEEL, 2.0);
        s.fixed.push(end(0.0, 10.0, 10.0));
        s.loads.push(Load::Gravity { acceleration: DVec3::new(0.0, 0.0, -9810.0) });
        assert!(topology(&bar(60.0, 10.0, 10.0), &s, &Topology::default()).unwrap_err().contains("gravity"));
        // nor is a temperature left out without a word
        s.loads = vec![Load::Force { patch: end(60.0, 10.0, 10.0), force: DVec3::new(0.0, 0.0, -10.0) }];
        s.temperature = Some(TemperatureField::Uniform(40.0));
        assert!(topology(&bar(60.0, 10.0, 10.0), &s, &Topology::default()).unwrap_err().contains("temperature"));
    }

    /// The box of cells gives what the plain way gives, for a thin bracket, with weight and a support that slides, with
    /// a piece beside it that nothing holds or pulls, and for cells of very different stiffness.
    #[test]
    fn both_ways_of_solving_agree() {
        let all = |b: &[[f32; 6]]| {
            let mut m = TriMesh::default();
            for [x, y, z, l, w, t] in b {
                let (from, one) = (m.positions.len() as u32, bar(*l, *w, *t));
                m.positions.extend(one.positions.iter().map(|p| [p[0] + x, p[1] + y, p[2] + z]));
                m.indices.extend(one.indices.iter().map(|i| i + from));
            }
            m
        };
        let steel = Material::STEEL;
        let m = all(&[[0.0, 0.0, 0.0, 60.0, 12.0, 3.0], [57.0, 0.0, 3.0, 3.0, 12.0, 30.0], [20.0, 3.0, 12.0, 6.0, 6.0, 6.0]]);
        let flat = |axis: usize, at: f64| -> Patch { (0..m.triangle_count()).map(|t| m.tri(t)).filter(|t| t.iter().all(|p| (p[axis] - at).abs() < 1e-4)).collect() };
        let (clamp, top) = (flat(0, 0.0), flat(2, 33.0));
        let slide = SlidingSupport::new(top.clone(), false, true, false);
        let mut sys = System::build(&m, &steel, 1.0, &[clamp], &[slide]).unwrap();
        assert!(sys.elements.len() > BOX_FROM);
        // (the loose piece has no weight here: it would fall for ever)
        let (f, _) = sys.load_vector(&[Load::Force { patch: top, force: DVec3::new(30.0, 0.0, -100.0) }], steel.density).unwrap();
        for varied in [false, true] {
            if varied {
                sys.set_scale((0..sys.elements.len()).map(|e| [1.0, 0.2, 1e-3][e % 3]).collect());
            }
            let (mut a, mut b) = (vec![0.0; sys.ndof()], vec![0.0; sys.ndof()]);
            let steps = sys.on_boxes(&f, &mut a, 1e-10).expect("it gets there");
            let (plain, ok) = sys.jacobi(&f, &mut b, 1e-10, 100_000);
            assert!(ok);
            let most = b.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let off = a.iter().zip(&b).fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
            println!("{steps} steps for {plain}, moves {most:.5} mm, {:.1e} apart", off / most);
            assert!(most > 1e-3 && off < 1e-6 * most && steps * 4 < plain);
        }
    }

    /// Sideways supports take part in the natural frequencies: clamped and pinned, the first is
    /// (3.9266/1.8751)² times that of the cantilever.
    #[test]
    fn sliding_supports_raise_the_natural_frequency() {
        let (m, b, held) = (Material::STEEL, bar(200.0, 10.0, 10.0), [end(0.0, 10.0, 10.0)]);
        let tip = SlidingSupport::new(end(200.0, 10.0, 10.0), false, true, true);
        let free = modes(&b, &m, 2.5, &held, &[], 1).unwrap().frequencies[0];
        let pinned = modes(&b, &m, 2.5, &held, &[tip], 1).unwrap().frequencies[0];
        assert!((pinned / free / (3.9266f64 / 1.8751).powi(2) - 1.0).abs() < 0.03, "{free} {pinned}");
    }

    /// The end face y = y0 of a bar as a patch.
    fn patch_plane_y(y0: f64, l: f64, t: f64) -> Patch {
        let a = DVec3::new(0.0, y0, 0.0);
        let b = DVec3::new(l, y0, 0.0);
        let c = DVec3::new(l, y0, t);
        let d = DVec3::new(0.0, y0, t);
        vec![[a, b, c], [a, c, d]]
    }

    /// The end face z = z0 of a bar as a patch.
    fn patch_plane_z(z0: f64, l: f64, t: f64) -> Patch {
        let a = DVec3::new(0.0, 0.0, z0);
        let b = DVec3::new(l, 0.0, z0);
        let c = DVec3::new(l, t, z0);
        let d = DVec3::new(0.0, t, z0);
        vec![[a, b, c], [a, c, d]]
    }
}
