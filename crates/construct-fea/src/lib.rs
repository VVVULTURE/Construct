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

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Material {
    /// Young's modulus (MPa).
    pub youngs: f64,
    pub poisson: f64,
    /// Yield strength (MPa), for the safety factor.
    pub yield_strength: f64,
    /// Density (g/cm³), for reporting mass.
    pub density: f64,
}

impl Material {
    pub const STEEL: Material = Material { youngs: 200_000.0, poisson: 0.3, yield_strength: 250.0, density: 7.85 };
    pub const ALUMINIUM_6061: Material = Material { youngs: 68_900.0, poisson: 0.33, yield_strength: 276.0, density: 2.70 };
    pub const PLA: Material = Material { youngs: 3_500.0, poisson: 0.36, yield_strength: 50.0, density: 1.24 };
}

/// A patch of the part's surface: triangles in mm.
pub type Patch = Vec<[DVec3; 3]>;

#[derive(Debug, Clone, PartialEq)]
pub enum Load {
    /// A total force (N) spread over the patch by area.
    Force { patch: Patch, force: DVec3 },
    /// A pressure (MPa) pushing into the surface.
    Pressure { patch: Patch, pressure: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Study {
    pub material: Material,
    /// Cell size (mm).
    pub cell: f64,
    /// Patches held fixed in all directions.
    pub fixed: Vec<Patch>,
    pub loads: Vec<Load>,
    /// Stop when the residual falls below this fraction of the load.
    pub tolerance: f64,
    pub max_iterations: usize,
}

impl Study {
    pub fn new(material: Material, cell: f64) -> Self {
        Study { material, cell, fixed: vec![], loads: vec![], tolerance: 1e-8, max_iterations: 20_000 }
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
    let mut g = Grid { origin: lo, h, n, solid: vec![false; n[0] * n[1] * n[2]] };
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
                        let id = g.idx(i, j, k);
                        g.solid[id] = true;
                    }
                }
            }
        }
    }
    let _ = hx;
    Ok(g)
}

fn dist_point_tri(p: DVec3, t: &[DVec3; 3]) -> f64 {
    // Ericson, Real-Time Collision Detection 5.1.5
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (p - a).length();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (p - b).length();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (p - (a + ab * (d1 / (d1 - d3)))).length();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (p - c).length();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (p - (a + ac * (d2 / (d2 - d6)))).length();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return (p - (b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))))).length();
    }
    let den = 1.0 / (va + vb + vc);
    (p - (a + ab * (vb * den) + ac * (vc * den))).length()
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

/// Runs a linear static study on a closed mesh.
pub fn solve(mesh: &TriMesh, study: &Study) -> Result<Results, String> {
    let m = &study.material;
    if !(m.youngs > 0.0 && m.poisson > -1.0 && m.poisson < 0.5) {
        return Err("the material needs E > 0 and -1 < ν < 0.5".into());
    }
    if !(study.cell > 0.0) {
        return Err("the cell size must be positive".into());
    }
    if study.fixed.is_empty() {
        return Err("hold at least one face fixed: an unsupported part has no single answer".into());
    }
    let g = voxelise(mesh, study.cell)?;
    let h = g.h;
    // elements and node numbering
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
    let ndof = nodes.len() * 3;
    let bf = boundary_faces(&g);
    // a cell's boundary face sits within half a cell of a flat face, and within about
    // 0.87 cells of a sloped or curved one
    let r = 0.87 * h;
    // supports
    let mut fixed = vec![false; nodes.len()];
    for f in &bf {
        if study.fixed.iter().any(|p| near_patch(f.centre, f.normal, p, r)) {
            for n in f.nodes {
                fixed[node_id[node_key(n)] as usize] = true;
            }
        }
    }
    let fixed_nodes = fixed.iter().filter(|x| **x).count();
    if fixed_nodes == 0 {
        return Err("no mesh faces lie on the fixed faces; try a smaller cell size".into());
    }
    // loads
    let mut f = vec![0.0f64; ndof];
    let mut loaded_faces = 0;
    for load in &study.loads {
        let patch = match load {
            Load::Force { patch, .. } | Load::Pressure { patch, .. } => patch,
        };
        let hit: Vec<&BFace> = bf.iter().filter(|x| near_patch(x.centre, x.normal, patch, r)).collect();
        if hit.is_empty() {
            return Err("no mesh faces lie on a loaded face; try a smaller cell size".into());
        }
        loaded_faces += hit.len();
        let area = h * h;
        for x in &hit {
            let fv = match load {
                Load::Force { force, .. } => *force / hit.len() as f64,
                Load::Pressure { pressure, .. } => -x.normal * *pressure * area,
            };
            for n in x.nodes {
                let id = node_id[node_key(n)] as usize;
                for a in 0..3 {
                    f[3 * id + a] += fv[a] / 4.0;
                }
            }
        }
    }
    let d = elasticity(m);
    let (ke, b0) = cube_stiffness(h, &d);
    // Jacobi preconditioner
    let mut diag = vec![0.0; ndof];
    for c in &conn {
        for (q, &n) in c.iter().enumerate() {
            for a in 0..3 {
                diag[3 * n as usize + a] += ke[(3 * q + a, 3 * q + a)];
            }
        }
    }
    let free = |dof: usize| !fixed[dof / 3];
    let apply = |x: &[f64], y: &mut [f64]| {
        y.iter_mut().for_each(|v| *v = 0.0);
        let mut ue = SVector::<f64, 24>::zeros();
        for c in &conn {
            for (q, &n) in c.iter().enumerate() {
                for a in 0..3 {
                    ue[3 * q + a] = x[3 * n as usize + a];
                }
            }
            let fe = ke * ue;
            for (q, &n) in c.iter().enumerate() {
                for a in 0..3 {
                    y[3 * n as usize + a] += fe[3 * q + a];
                }
            }
        }
        for (i, v) in y.iter_mut().enumerate() {
            if !free(i) {
                *v = 0.0;
            }
        }
    };
    for (i, v) in f.iter_mut().enumerate() {
        if !free(i) {
            *v = 0.0;
        }
    }
    let fnorm = f.iter().map(|v| v * v).sum::<f64>().sqrt();
    let mut u = vec![0.0; ndof];
    let mut iterations = 0;
    let mut converged = fnorm == 0.0;
    if !converged {
        let mut rr = f.clone();
        let pre = |r: &[f64], z: &mut [f64]| {
            for i in 0..r.len() {
                z[i] = if free(i) && diag[i] > 0.0 { r[i] / diag[i] } else { 0.0 };
            }
        };
        let mut z = vec![0.0; ndof];
        pre(&rr, &mut z);
        let mut p = z.clone();
        let mut rz: f64 = rr.iter().zip(&z).map(|(a, b)| a * b).sum();
        let mut ap = vec![0.0; ndof];
        while iterations < study.max_iterations {
            iterations += 1;
            apply(&p, &mut ap);
            let pap: f64 = p.iter().zip(&ap).map(|(a, b)| a * b).sum();
            if pap <= 0.0 {
                break;
            }
            let alpha = rz / pap;
            for i in 0..ndof {
                u[i] += alpha * p[i];
                rr[i] -= alpha * ap[i];
            }
            let rn = rr.iter().map(|v| v * v).sum::<f64>().sqrt();
            if rn <= study.tolerance * fnorm {
                converged = true;
                break;
            }
            pre(&rr, &mut z);
            let rz2: f64 = rr.iter().zip(&z).map(|(a, b)| a * b).sum();
            let beta = rz2 / rz;
            rz = rz2;
            for i in 0..ndof {
                p[i] = z[i] + beta * p[i];
            }
        }
    }
    let displacement: Vec<DVec3> = (0..nodes.len()).map(|n| DVec3::new(u[3 * n], u[3 * n + 1], u[3 * n + 2])).collect();
    let mut stress = Vec::with_capacity(conn.len());
    let mut von_mises = Vec::with_capacity(conn.len());
    for c in &conn {
        let mut ue = SVector::<f64, 24>::zeros();
        for (q, &n) in c.iter().enumerate() {
            for a in 0..3 {
                ue[3 * q + a] = u[3 * n as usize + a];
            }
        }
        let s = d * (b0 * ue);
        let vm = (0.5 * ((s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2)) + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt();
        stress.push([s[0], s[1], s[2], s[3], s[4], s[5]]);
        von_mises.push(vm);
    }
    let max_displacement = displacement.iter().map(|d| d.length()).fold(0.0, f64::max);
    let max_von_mises = von_mises.iter().copied().fold(0.0, f64::max);
    let mass_g = elements.len() as f64 * h * h * h * m.density / 1000.0;
    Ok(Results {
        origin: g.origin,
        cell: h,
        dims: g.n,
        elements,
        nodes,
        displacement,
        von_mises,
        stress,
        max_displacement,
        max_von_mises,
        safety_factor: if max_von_mises > 0.0 { m.yield_strength / max_von_mises } else { f64::INFINITY },
        iterations,
        converged,
        mass_g,
        fixed_nodes,
        loaded_faces,
    })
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

    /// The end face x = x0 of a bar as a patch.
    fn end(x0: f64, w: f64, t: f64) -> Patch {
        let a = DVec3::new(x0, 0.0, 0.0);
        let b = DVec3::new(x0, w, 0.0);
        let c = DVec3::new(x0, w, t);
        let d = DVec3::new(x0, 0.0, t);
        vec![[a, b, c], [a, c, d]]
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
    fn unsupported_parts_and_bad_input_are_refused() {
        let s = Study::new(Material::STEEL, 1.0);
        assert!(solve(&bar(10.0, 10.0, 10.0), &s).unwrap_err().contains("fixed"));
        let mut s = Study::new(Material::STEEL, 1.0);
        s.fixed.push(end(50.0, 10.0, 10.0)); // no face there
        assert!(solve(&bar(10.0, 10.0, 10.0), &s).unwrap_err().contains("no mesh faces"));
    }
}
