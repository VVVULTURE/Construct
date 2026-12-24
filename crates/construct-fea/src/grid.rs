//! A part, its supports and its loads on a plain box of cells, for solvers of their own.

use super::*;

/// One set of supports and loads on the box of cells round a part.
///
/// Cell (i, j, k) is at `(k * dims[1] + j) * dims[0] + i`, node (i, j, k) likewise with one more
/// each way.
#[derive(Debug, Clone)]
pub struct GridCase {
    pub origin: DVec3,
    pub cell: f64,
    pub dims: [usize; 3],
    /// Which cells are in the part.
    pub solid: Vec<bool>,
    /// The directions each node is held in.
    pub hold: Vec<Hold>,
    /// The force on each node (N), without the part's own weight.
    pub force: Vec<DVec3>,
    /// The acceleration that gives the part its weight (mm/s²).
    pub gravity: DVec3,
    /// The stiffness of a full cell by rows (N/mm). Its corners run x first, then y, then z.
    pub stiffness: Box<[[f64; 24]; 24]>,
    /// The stress in the middle of a full cell from its corners' movements, corners as above:
    /// xx, yy, zz, xy, yz, zx (MPa/mm). [`solve`] gives the same stress.
    pub stress: Box<[[f64; 24]; 6]>,
}

/// Puts a part with these supports and loads on its box of cells. What [`solve`] refuses, this
/// refuses too.
pub fn grid_case(mesh: &TriMesh, material: &Material, cell: f64, fixed: &[Patch], sliding: &[SlidingSupport], loads: &[Load]) -> Result<GridCase, String> {
    let sys = System::build(mesh, material, cell, fixed, sliding)?;
    let mut gravity = DVec3::ZERO;
    let mut others = Vec::new();
    for l in loads {
        match l {
            Load::Gravity { acceleration } if !acceleration.is_finite() => return Err("a gravity acceleration must be a finite number".into()),
            Load::Gravity { acceleration } => gravity += *acceleration,
            l => others.push(l.clone()),
        }
    }
    let (f, _) = sys.load_vector(&others, material.density)?;
    if f.iter().any(|v| !v.is_finite()) {
        return Err("the loads must be finite numbers".into());
    }
    let count = sys.nn[0] * sys.nn[1] * sys.nn[2];
    let (mut hold, mut force) = (vec![0; count], vec![DVec3::ZERO; count]);
    for (n, at) in sys.nodes.iter().enumerate() {
        let i = (at[2] * sys.nn[1] + at[1]) * sys.nn[0] + at[0];
        hold[i] = sys.hold[n];
        force[i] = DVec3::new(f[3 * n], f[3 * n + 1], f[3 * n + 2]);
    }
    // the element's corners go round each face
    const ROUND: [usize; 8] = [0, 1, 3, 2, 4, 5, 7, 6];
    let mut stiffness = Box::new([[0.0; 24]; 24]);
    for (r, row) in stiffness.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = sys.ke[(3 * ROUND[r / 3] + r % 3, 3 * ROUND[c / 3] + c % 3)];
        }
    }
    let by = sys.d * sys.b0;
    let mut stress = Box::new([[0.0; 24]; 6]);
    for (r, row) in stress.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = by[(r, 3 * ROUND[c / 3] + c % 3)];
        }
    }
    Ok(GridCase { origin: sys.g.origin, cell: sys.g.h, dims: sys.g.n, solid: sys.g.solid, hold, force, gravity, stiffness, stress })
}

/// Which cells of a box have their centres inside a closed mesh.
pub fn cells_inside(mesh: &TriMesh, origin: DVec3, cell: f64, dims: [usize; 3]) -> Vec<bool> {
    fill(mesh, origin, cell, dims)
}

/// What supports leave a body free to do as a whole, in words; none when it is held. They are
/// places with the direction (0 x, 1 y, 2 z) each is held in.
pub fn free_motion(held: &[(DVec3, usize)]) -> Option<String> {
    if held.is_empty() { Some("move".into()) } else { left_free(held) }
}
