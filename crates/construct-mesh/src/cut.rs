//! Cutting a mesh with a plane, and closing the cut with a flat face.

use crate::TriMesh;
use glam::DVec3;
use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
use std::collections::{BTreeMap, HashMap, VecDeque};

/// One side of a cut mesh.
#[derive(Debug, Clone, Default)]
pub struct Side {
    pub mesh: TriMesh,
    /// The triangle of the uncut mesh each triangle came from; none on the cut face.
    pub from: Vec<Option<u32>>,
    /// The cut could not be closed: the mesh is open there, or crosses itself.
    pub open: bool,
}

/// Cuts `m` with the plane through `o` with normal `n`: the side `n` points to, then the other.
/// `cap` closes both with a flat face.
pub fn plane_cut(m: &TriMesh, o: DVec3, n: DVec3, cap: bool) -> [Side; 2] {
    let n = n.normalize();
    let w = m.welded(m.slack());
    let mut pos = w.positions;
    let at = |p: [f32; 3]| DVec3::from(p.map(|v| v as f64));
    let size = pos.iter().map(|p| (at(*p) - o).abs().max_element()).fold(0.0, f64::max);
    // what the stored coordinates cannot tell from the plane is on it
    let snap = (size * 3e-7).max(1e-6);
    let dist: Vec<f64> = pos.iter().map(|p| (at(*p) - o).dot(n)).map(|d| if d.abs() <= snap { 0.0 } else { d }).collect();
    let corners = pos.len();
    let on = |i: u32| i as usize >= corners || dist[i as usize] == 0.0;
    // each cut edge gets one point, so the triangles either side of it share it exactly
    let mut made: HashMap<(u32, u32), u32> = HashMap::new();
    let mut tris: [Vec<([u32; 3], Option<u32>)>; 2] = Default::default();
    for (i, t) in w.indices.chunks_exact(3).enumerate() {
        if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
            continue;
        }
        let d = [0, 1, 2].map(|k| dist[t[k] as usize]);
        if d == [0.0; 3] {
            // lying in the plane: the surface of whichever side it faces away from
            let p = [0, 1, 2].map(|k| at(pos[t[k] as usize]));
            let up = (p[1] - p[0]).cross(p[2] - p[0]).dot(n) > 0.0;
            tris[usize::from(up)].push(([t[0], t[1], t[2]], Some(i as u32)));
            continue;
        }
        for (s, out) in tris.iter_mut().enumerate() {
            let sign = if s == 0 { 1.0 } else { -1.0 };
            let mut poly: Vec<u32> = Vec::with_capacity(4);
            for k in 0..3 {
                let l = (k + 1) % 3;
                if d[k] * sign >= 0.0 {
                    poly.push(t[k]);
                }
                if d[k] * d[l] < 0.0 {
                    let (a, b) = (t[k].min(t[l]), t[k].max(t[l]));
                    poly.push(*made.entry((a, b)).or_insert_with(|| {
                        let (da, db) = (dist[a as usize], dist[b as usize]);
                        let (pa, pb) = (at(pos[a as usize]), at(pos[b as usize]));
                        pos.push((pa + (pb - pa) * (da / (da - db))).as_vec3().to_array());
                        (pos.len() - 1) as u32
                    }));
                }
            }
            // a triangle that only touches the plane from the other side leaves nothing here
            if poly.len() >= 3 && poly.iter().any(|i| !on(*i)) {
                for k in 1..poly.len() - 1 {
                    out.push(([poly[0], poly[k], poly[k + 1]], Some(i as u32)));
                }
            }
        }
    }
    let x = n.any_orthonormal_vector();
    let y = n.cross(x);
    let flat = |i: u32| {
        let p = at(pos[i as usize]) - o;
        Point2::new(p.dot(x), p.dot(y))
    };
    let mut first = true;
    tris.map(|mut list| {
        let above = std::mem::take(&mut first);
        let mut open = false;
        if cap {
            let edges = rim(&list, &on);
            match edges.and_then(|e| fill(&e, &flat)) {
                // the fill faces along n, out of the lower side
                Some(f) => list.extend(f.into_iter().map(|t| (if above { [t[0], t[2], t[1]] } else { t }, None))),
                None => open = true,
            }
        }
        // only the corners this side uses
        let mut to: HashMap<u32, u32> = HashMap::new();
        let mut side = Side { open, ..Default::default() };
        for (t, from) in list {
            for i in t {
                let j = *to.entry(i).or_insert_with(|| {
                    side.mesh.positions.push(pos[i as usize]);
                    (side.mesh.positions.len() - 1) as u32
                });
                side.mesh.indices.push(j);
            }
            side.from.push(from);
        }
        side
    })
}

/// The edges in the plane that only one triangle uses; none when they do not make closed loops.
fn rim(tris: &[([u32; 3], Option<u32>)], on: &dyn Fn(u32) -> bool) -> Option<Vec<(u32, u32)>> {
    let mut net: BTreeMap<(u32, u32), i32> = BTreeMap::new();
    for (t, _) in tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if on(a) && on(b) {
                *net.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
            }
        }
    }
    let mut flow: HashMap<u32, i32> = HashMap::new();
    for ((a, b), c) in &net {
        *flow.entry(*a).or_default() += c;
        *flow.entry(*b).or_default() -= c;
    }
    flow.values().all(|f| *f == 0).then(|| net.into_iter().filter(|(_, c)| c % 2 != 0).map(|(e, _)| e).collect())
}

/// Triangles filling the area inside the edges (holes left out), anticlockwise; none when the
/// edges cross each other.
fn fill(edges: &[(u32, u32)], flat: &dyn Fn(u32) -> Point2<f64>) -> Option<Vec<[u32; 3]>> {
    if edges.is_empty() {
        return Some(vec![]);
    }
    let mut cdt = ConstrainedDelaunayTriangulation::<Point2<f64>>::new();
    let mut handles = HashMap::new();
    let mut corner: HashMap<usize, u32> = HashMap::new();
    for i in edges.iter().flat_map(|e| [e.0, e.1]) {
        if let std::collections::hash_map::Entry::Vacant(e) = handles.entry(i) {
            let h = cdt.insert(flat(i)).ok()?;
            corner.entry(h.index()).or_insert(i);
            e.insert(h);
        }
    }
    for (a, b) in edges {
        let (a, b) = (handles[a], handles[b]);
        if a == b {
            continue;
        }
        if !cdt.can_add_constraint(a, b) {
            return None;
        }
        cdt.add_constraint(a, b);
    }
    // from the outside in, every edge of the outline crossed switches between out and in
    let mut inside: HashMap<usize, bool> = HashMap::new();
    let mut next = VecDeque::new();
    for f in cdt.inner_faces() {
        for e in f.adjacent_edges() {
            if e.rev().face().as_inner().is_none() && !inside.contains_key(&f.index()) {
                inside.insert(f.index(), e.is_constraint_edge());
                next.push_back(f.fix());
            }
        }
    }
    while let Some(f) = next.pop_front() {
        let f = cdt.face(f);
        let here = inside[&f.index()];
        for e in f.adjacent_edges() {
            if let Some(g) = e.rev().face().as_inner()
                && !inside.contains_key(&g.index())
            {
                inside.insert(g.index(), here != e.is_constraint_edge());
                next.push_back(g.fix());
            }
        }
    }
    Some(cdt.inner_faces().filter(|f| inside.get(&f.index()) == Some(&true)).map(|f| f.vertices().map(|v| corner[&v.index()])).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyse;

    /// A box tube along z: 10 × 10 outside, a 4 × 4 hole, 20 long.
    fn tube() -> TriMesh {
        let mut m = TriMesh::default();
        for z in [0.0, 20.0] {
            for (a, b) in [(0.0, 10.0), (3.0, 7.0)] {
                m.positions.extend([[a, a, z], [b, a, z], [b, b, z], [a, b, z]]);
            }
        }
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            m.indices.extend([i, j, 8 + j, i, 8 + j, 8 + i]);
            m.indices.extend([4 + j, 4 + i, 12 + i, 4 + j, 12 + i, 12 + j]);
            m.indices.extend([j, i, 4 + i, j, 4 + i, 4 + j]);
            m.indices.extend([8 + i, 8 + j, 12 + j, 8 + i, 12 + j, 12 + i]);
        }
        m
    }

    fn volume(m: &TriMesh) -> f64 {
        (0..m.triangle_count()).map(|i| m.tri(i)).map(|t| t[0].dot(t[1].cross(t[2])) / 6.0).sum()
    }

    #[test]
    fn both_sides_are_closed_and_add_up() {
        let m = tube();
        assert!((volume(&m) - 1680.0).abs() < 1e-6 && analyse(&m, 45.0).watertight());
        for (o, n, above) in [
            (DVec3::new(0.0, 0.0, 5.0), DVec3::Z, Some(1260.0)),
            // through corners of the mesh, and across the hole
            (DVec3::new(5.0, 5.0, 10.0), DVec3::X, Some(840.0)),
            (DVec3::new(3.0, 0.0, 0.0), DVec3::X, Some(1080.0)),
            (DVec3::new(5.0, 5.0, 10.0), DVec3::new(0.3, -0.5, 0.7), None),
            (DVec3::new(5.0, 5.0, 10.0), DVec3::new(1.0, 1.0, 0.0), Some(840.0)),
        ] {
            let [a, b] = plane_cut(&m, o, n, true);
            for s in [&a, &b] {
                assert!(!s.open && analyse(&s.mesh, 45.0).watertight(), "{o} {n}");
                assert_eq!(s.from.len(), s.mesh.triangle_count());
            }
            assert!((volume(&a.mesh) + volume(&b.mesh) - 1680.0).abs() < 1e-2, "{o} {n}");
            if let Some(v) = above {
                assert!((volume(&a.mesh) - v).abs() < 1e-2, "{o} {n}: {}", volume(&a.mesh));
            }
        }
        // left open when asked
        let [a, _] = plane_cut(&m, DVec3::new(0.0, 0.0, 5.0), DVec3::Z, false);
        assert!(!analyse(&a.mesh, 45.0).watertight() && a.from.iter().all(|f| f.is_some()));
    }

    #[test]
    fn a_plane_on_the_surface_or_past_it_takes_nothing() {
        let m = tube();
        for z in [20.0, 25.0] {
            let [a, b] = plane_cut(&m, DVec3::new(0.0, 0.0, z), DVec3::Z, true);
            assert!(a.mesh.indices.is_empty() && !b.open);
            assert!((volume(&b.mesh) - 1680.0).abs() < 1e-6 && analyse(&b.mesh, 45.0).watertight());
        }
    }

    #[test]
    fn an_open_mesh_is_cut_but_not_closed() {
        let mut m = tube();
        // without its first outer wall triangles, the outline at the cut has a gap
        m.indices.drain(..6);
        let [a, b] = plane_cut(&m, DVec3::new(0.0, 0.0, 5.0), DVec3::Z, true);
        assert!(a.open && b.open && !a.mesh.indices.is_empty());
    }
}
