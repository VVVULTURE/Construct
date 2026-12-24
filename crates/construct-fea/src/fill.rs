//! Fills a closed surface with tetrahedra of ten nodes that follow it. A lattice of equal tetrahedra
//! (the corners and middles of cubes) is cut where the surface goes through it, after corners very
//! near to the surface were moved onto it, so that no slivers are cut off: Labelle and Shewchuk,
//! Isosurface Stuffing, 2007. Then the outer nodes, middles too, are put on the surface itself.

use super::*;
use rayon::prelude::*;
use std::collections::HashMap;

/// The triangles of a surface by the cells of a grid they go near to, to find the nearest place on it.
struct Surface {
    tris: Vec<[DVec3; 3]>,
    size: f64,
    by: HashMap<[i64; 3], Vec<u32>>,
}

impl Surface {
    /// Finds places up to `reach` away.
    fn new(m: &TriMesh, reach: f64) -> Surface {
        let tris: Vec<[DVec3; 3]> = (0..m.triangle_count()).map(|t| m.tri(t)).collect();
        let size = reach;
        let mut by: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        for (i, t) in tris.iter().enumerate() {
            let lo = ((t[0].min(t[1]).min(t[2]) - reach) / size).floor();
            let hi = ((t[0].max(t[1]).max(t[2]) + reach) / size).floor();
            for z in lo.z as i64..=hi.z as i64 { for y in lo.y as i64..=hi.y as i64 { for x in lo.x as i64..=hi.x as i64 {
                let middle = (DVec3::new(x as f64, y as f64, z as f64) + 0.5) * size;
                if dist_point_tri(middle, t) <= reach + size * 0.87 {
                    by.entry([x, y, z]).or_default().push(i as u32);
                }
            } } }
        }
        Surface { tris, size, by }
    }

    fn nearest(&self, p: DVec3) -> Option<DVec3> {
        let near = self.by.get(&(p / self.size).floor().to_array().map(|v| v as i64))?;
        near.iter().map(|t| nearest_on_triangle(p, &self.tris[*t as usize])).min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)))
    }
}

/// Quality of a tetrahedron with straight edges: 1 for an even one, 0 for a flat one, below for one inside out.
fn quality(p: [DVec3; 4]) -> f64 {
    let v = (p[1] - p[0]).cross(p[2] - p[0]).dot(p[3] - p[0]);
    let long: f64 = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)].iter().map(|(a, b)| p[*a].distance_squared(p[*b])).sum::<f64>() / 6.0;
    v * std::f64::consts::SQRT_2 / long.powf(1.5)
}

/// Fills a closed surface with elements about `size` long.
pub fn tetrahedra(mesh: &TriMesh, size: f64) -> Result<TetMesh, String> {
    if !(size.is_finite() && size > 0.0) {
        return Err("the element size must be positive".into());
    }
    let (lo, hi) = mesh.positions.iter().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| { let p = DVec3::from(p.map(f64::from)); (a.min(p), b.max(p)) });
    if !lo.is_finite() {
        return Err("the mesh is empty".into());
    }
    // off round numbers, so that flat sides do not lie on the lattice
    let o = lo - DVec3::new(1.37, 1.41, 1.33) * size;
    let n = ((hi - o) / size + 2.5).ceil().to_array().map(|v| v as usize);
    if n.iter().map(|v| *v as f64).product::<f64>() > 30e6 {
        return Err("this takes too many elements: take a larger size".into());
    }
    // the corners of the cubes, then their middles: how deep each is inside
    let count = n[0] * n[1] * n[2];
    let depth = |o: DVec3| construct_mesh::lattice::depth(mesh, o, size, n, 1.8 * size);
    let mut deep: Vec<f64> = depth(o).into_iter().chain(depth(o + size / 2.0)).map(f64::from).collect();
    let place = |i: usize| {
        let (e, half) = (i % count, i / count);
        o + (DVec3::new((e % n[0]) as f64, (e / n[0] % n[1]) as f64, (e / n[0] / n[1]) as f64) + 0.5 * half as f64) * size
    };
    // each two neighbouring middles with each edge of the side between their cubes
    let step = [1, n[0], n[0] * n[1]];
    let mut lattice: Vec<[u32; 4]> = vec![];
    for e in 0..count {
        let at = [e % n[0], e / n[0] % n[1], e / n[0] / n[1]];
        for a in 0..3 {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            if at[a] + 2 >= n[a] || at[b] + 1 >= n[b] || at[c] + 1 >= n[c] {
                continue;
            }
            let (m0, m1) = (count + e, count + e + step[a]);
            let k = e + step[a];
            let ring = [k, k + step[b], k + step[b] + step[c], k + step[c]];
            for i in 0..4 {
                let t = [m0, m1, ring[i], ring[(i + 1) % 4]];
                if t.iter().any(|v| deep[*v] > 0.0) {
                    lattice.push(t.map(|v| v as u32));
                }
            }
        }
    }
    let surface = Surface::new(mesh, 1.5 * size);
    let mut at: HashMap<u32, DVec3> = HashMap::new();
    // where the surface cuts an edge, from its first end
    let edges = |t: &[u32; 4]| [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)].map(|(a, b)| (t[a].min(t[b]), t[a].max(t[b])));
    let mut all: Vec<(u32, u32)> = lattice.iter().flat_map(edges).filter(|(a, b)| (deep[*a as usize] > 0.0) != (deep[*b as usize] > 0.0)).collect();
    all.sort_unstable();
    all.dedup();
    let cut = |a: u32, b: u32| {
        let (x, y) = (deep[a as usize], deep[b as usize]);
        x / (x - y)
    };
    // corners nearer to a cut than this part of the edge are moved there: the shares the paper proves good
    let mut pull: HashMap<u32, (f64, DVec3)> = HashMap::new();
    for (a, b) in &all {
        let along = (*a as usize) / count == (*b as usize) / count;
        let share = if along { 0.249_99 } else { 0.411_89 };
        let t = cut(*a, *b);
        let p = place(*a as usize).lerp(place(*b as usize), t);
        for (v, t) in [(*a, t), (*b, 1.0 - t)] {
            if t < share {
                let far = p.distance(place(v as usize));
                pull.entry(v).and_modify(|w| if far < w.0 { *w = (far, p) }).or_insert((far, p));
            }
        }
    }
    for (v, (_, p)) in pull {
        deep[v as usize] = 0.0;
        at.insert(v, p);
    }
    let of = |v: u32| at.get(&v).copied().unwrap_or_else(|| place(v as usize));
    let mut points: Vec<DVec3> = vec![];
    let mut number: HashMap<(u32, u32), u32> = HashMap::new();
    let mut outer: Vec<bool> = vec![];
    let mut tets: Vec<[u32; 4]> = vec![];
    for t in &lattice {
        let sign = t.map(|v| deep[v as usize]);
        if sign.iter().all(|s| *s <= 0.0) {
            continue;
        }
        let mut node = |a: u32, b: u32| {
            *number.entry((a.min(b), a.max(b))).or_insert_with(|| {
                let (x, y) = (deep[a as usize], deep[b as usize]);
                points.push(if a == b { of(a) } else { of(a).lerp(of(b), x / (x - y)) });
                outer.push(a != b || x == 0.0);
                points.len() as u32 - 1
            })
        };
        let plus: Vec<u32> = t.iter().zip(sign).filter(|s| s.1 > 0.0).map(|s| *s.0).collect();
        let zero: Vec<u32> = t.iter().zip(sign).filter(|s| s.1 == 0.0).map(|s| *s.0).collect();
        let minus: Vec<u32> = t.iter().zip(sign).filter(|s| s.1 < 0.0).map(|s| *s.0).collect();
        match (&plus[..], &minus[..]) {
            (_, []) => tets.push(t.map(|v| node(v, v))),
            ([p], _) => {
                let mut v = vec![node(*p, *p)];
                zero.iter().for_each(|z| v.push(node(*z, *z)));
                minus.iter().for_each(|m| v.push(node(*p, *m)));
                tets.push([v[0], v[1], v[2], v[3]]);
            }
            ([p, q], [m]) => {
                // a pyramid over the side that was cut
                let (z, a, b, c, d) = (node(zero[0], zero[0]), node(*p, *p), node(*q, *q), node(*q, *m), node(*p, *m));
                tets.extend(halves([a, b, c, d]).map(|[x, y, w]| [x, y, w, z]));
            }
            ([p, q], [m, r]) => {
                let v = [node(*p, *p), node(*p, *m), node(*p, *r), node(*q, *q), node(*q, *m), node(*q, *r)];
                wedge(v, &mut tets);
            }
            ([p, q, r], [m]) => {
                let v = [node(*p, *p), node(*q, *q), node(*r, *r), node(*p, *m), node(*q, *m), node(*r, *m)];
                wedge(v, &mut tets);
            }
            _ => {}
        }
    }
    if tets.is_empty() {
        return Err("no elements fit in the part: take a smaller size".into());
    }
    // onto the surface itself, as far as the elements round a node bear it
    let mut round: Vec<Vec<u32>> = vec![vec![]; points.len()];
    for (i, t) in tets.iter_mut().enumerate() {
        if quality(t.map(|v| points[v as usize])) < 0.0 {
            t.swap(0, 1);
        }
        t.iter().for_each(|v| round[*v as usize].push(i as u32));
    }
    let worst = |points: &[DVec3], v: usize| round[v].iter().map(|t| quality(tets[*t as usize].map(|v| points[v as usize]))).fold(f64::INFINITY, f64::min);
    for v in 0..points.len() {
        let Some(to) = outer[v].then(|| surface.nearest(points[v])).flatten() else { continue };
        let from = points[v];
        let before = worst(&points, v);
        points[v] = to;
        if worst(&points, v) < 0.1f64.min(before) {
            points[v] = from;
        }
    }
    let mut m = TetMesh::from_corners(points, &tets);
    // the middles of outer edges as well: these bend the elements, back again where one is bent too much
    let mut middles: Vec<u32> = m.sides.iter().flat_map(|s| [s[3], s[4], s[5]]).collect();
    middles.sort_unstable();
    middles.dedup();
    let to: Vec<Option<DVec3>> = middles.par_iter().map(|v| surface.nearest(m.nodes[*v as usize])).collect();
    let straight: HashMap<u32, DVec3> = middles.iter().map(|v| (*v, m.nodes[*v as usize])).collect();
    middles.iter().zip(to).for_each(|(v, p)| if let Some(p) = p { m.nodes[*v as usize] = p });
    for part in [0.5, 0.0] {
        for t in m.bent(0.25) {
            for v in &m.tets[t][4..] {
                if let Some(p) = straight.get(v) {
                    let q = &mut m.nodes[*v as usize];
                    *q = p.lerp(*q, part);
                }
            }
        }
    }
    // (a neighbour may have been bent by the ones put back)
    for _ in 0..20 {
        let bent = m.bent(0.05);
        if bent.is_empty() {
            break;
        }
        for t in bent {
            for v in &m.tets[t][4..] {
                if let Some(p) = straight.get(v) {
                    m.nodes[*v as usize] = *p;
                }
            }
        }
    }
    Ok(m)
}

/// A side of four corners as two of three, across from its lowest number: the same from both sides of it.
fn halves(q: [u32; 4]) -> [[u32; 3]; 2] {
    let low = (0..4).min_by_key(|i| q[*i]).unwrap_or(0);
    if low % 2 == 0 { [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] } else { [[q[1], q[2], q[3]], [q[1], q[3], q[0]]] }
}

/// A wedge between two triangles as three tetrahedra: from its lowest number to the sides across from it.
fn wedge(v: [u32; 6], out: &mut Vec<[u32; 4]>) {
    let low = (0..6).min_by_key(|i| v[*i]).unwrap_or(0);
    let a = v[low];
    let (own, far) = (low / 3 * 3, (1 - low / 3) * 3);
    let (i, j) = ((low + 1) % 3, (low + 2) % 3);
    // the triangle across, and the side of four that it does not touch
    out.push([v[far], v[far + 1], v[far + 2], a]);
    out.extend(halves([v[own + i], v[own + j], v[far + j], v[far + i]]).map(|[x, y, z]| [x, y, z, a]));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(lo: DVec3, hi: DVec3) -> TriMesh {
        let positions = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { lo[a] } else { hi[a] } as f32)).collect();
        TriMesh { positions, indices: vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5] }
    }

    /// A shape turned about z: rings of (radius, height), closed on itself.
    fn turned(rings: &[(f64, f64)], n: u32) -> TriMesh {
        let mut m = TriMesh::default();
        for (r, z) in rings { for i in 0..n { let (s, c) = (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos(); m.positions.push([(r * c) as f32, (r * s) as f32, *z as f32]); } }
        let k = rings.len() as u32;
        for q in 0..k { for i in 0..n {
            let id = |q: u32, i: u32| q % k * n + i % n;
            let (a, b, c, d) = (id(q, i), id(q, i + 1), id(q + 1, i + 1), id(q + 1, i));
            m.indices.extend([a, b, c, a, c, d]);
        } }
        m
    }

    fn look(name: &str, t: &TriMesh, size: f64) -> TetMesh {
        let from = std::time::Instant::now();
        let m = tetrahedra(t, size).unwrap();
        let v = construct_mesh::analyse(t, 45.0).volume;
        let q: Vec<f64> = m.tets.iter().map(|t| quality([0, 1, 2, 3].map(|i| m.nodes[t[i] as usize]))).collect();
        let least = q.iter().copied().fold(f64::INFINITY, f64::min);
        println!("{name} at {size}: {} elements, volume {:+.3} %, worst quality {least:.3}, form {:.3}, {:.0?}", m.tets.len(), 100.0 * (m.volume() / v - 1.0), m.least_form(), from.elapsed());
        assert!(least > 0.02 && m.least_form() > 0.0, "{least} {}", m.least_form());
        // closed: every edge of its outside is between two sides that run along it opposite ways
        let mut ways: HashMap<(u32, u32), i32> = HashMap::new();
        for s in &m.sides { for i in 0..3 { *ways.entry((s[i], s[(i + 1) % 3])).or_default() += 1; } }
        assert!(ways.iter().all(|((a, b), n)| *n == ways.get(&(*b, *a)).copied().unwrap_or(0)));
        m
    }

    #[test]
    fn parts_are_filled_to_their_surface() {
        let v = |m: &TetMesh, t: &TriMesh| (m.volume() / construct_mesh::analyse(t, 45.0).volume - 1.0).abs();
        let b = block(DVec3::ZERO, DVec3::new(30.0, 20.0, 10.0));
        let (x, y) = (v(&look("block", &b, 4.0), &b), v(&look("block", &b, 2.0), &b));
        assert!(y < 0.5 * x && y < 0.02, "{x} {y}");
        let tube = turned(&[(10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0)], 180);
        assert!(construct_mesh::analyse(&tube, 45.0).volume > 0.0);
        for s in [4.0, 2.0] {
            assert!(v(&look("tube", &tube, s), &tube) < 0.04);
        }
        // a shaft with a shoulder and a fillet of 1 mm in it
        let mut rings = vec![(0.5, 0.0), (10.0, 0.0), (10.0, 10.0)];
        rings.extend((0..=8).map(|k| { let a = k as f64 / 8.0 * std::f64::consts::FRAC_PI_2; (6.0 - a.sin(), 11.0 - a.cos()) }).map(|(r, z)| (r + 1.0 - 0.0, z)).rev().collect::<Vec<_>>().into_iter().rev());
        rings.extend([(6.0, 25.0), (0.5, 25.0)]);
        let shaft = turned(&rings, 96);
        assert!(construct_mesh::analyse(&shaft, 45.0).volume > 0.0);
        for s in [2.0, 1.0] {
            look("shaft", &shaft, s);
        }
        assert!(tetrahedra(&b, 0.0).is_err() && tetrahedra(&TriMesh::default(), 1.0).is_err());
    }

    /// Lamé's tube again (see tet.rs), filled without help: 166.667 MPa inside and 66.667 outside, beside
    /// what cells of equal cubes make of it.
    #[test]
    fn a_filled_tube_beats_cubes() {
        let long = 8.0;
        let tube = turned(&[(10.0, 0.0), (20.0, 0.0), (20.0, long), (10.0, long)], 360);
        let far = |p: DVec3| p.x.hypot(p.y);
        let hoop = |p: DVec3, s: &[f64; 6]| { let (c, k) = (p.x / far(p), p.y / far(p)); s[0] * k * k + s[1] * c * c - 2.0 * s[3] * c * k };
        // the mean and the worst of what is found at a radius, half way up, in %
        let off = |v: &[f64], expected: f64| (100.0 * (v.iter().sum::<f64>() / v.len() as f64 / expected - 1.0), 100.0 * v.iter().map(|v| (v / expected - 1.0).abs()).fold(0.0, f64::max));
        let mut worst = vec![];
        for size in [4.0, 2.0] {
            let from = std::time::Instant::now();
            let m = tetrahedra(&tube, size).unwrap();
            let mut given: Vec<(u32, usize, f64)> = (0..m.nodes.len()).filter(|n| m.nodes[*n].z < 1e-4 || m.nodes[*n].z > long - 1e-4).map(|n| (n as u32, 2, 0.0)).collect();
            // three nodes against moving as a whole; what pushes is in balance, so they carry nothing
            for (at, a) in [(DVec3::new(15.0, 0.0, 4.0), 1), (DVec3::new(-15.0, 0.0, 4.0), 1), (DVec3::new(0.0, 15.0, 4.0), 0)] {
                let n = (0..m.nodes.len()).min_by(|x, y| m.nodes[*x].distance(at).total_cmp(&m.nodes[*y].distance(at))).unwrap();
                given.push((n as u32, a, 0.0));
            }
            let inner: Vec<_> = m.sides.iter().filter(|s| s[..3].iter().all(|n| far(m.nodes[*n as usize]) < 10.001)).copied().collect();
            let area = |sides: &[[u32; 6]], on: &dyn Fn(DVec3) -> bool| push_on(&m, sides, |p, _| if on(p) { DVec3::X } else { DVec3::ZERO }).iter().map(|f| f.x).sum::<f64>();
            let whole = std::f64::consts::TAU * 10.0 * long;
            // of a side over a rim each place counts to the face it is nearer to
            let own = |p: DVec3| far(p) - 10.0 < p.z.min(long - p.z).max(0.0) && far(p) < 14.0;
            println!("  loaded: {:.1} % by whole sides, {:.1} % by places", 100.0 * area(&inner, &|_| true) / whole, 100.0 * area(&m.sides, &own) / whole);
            let share = whole / area(&m.sides, &own);
            let f = push_on(&m, &m.sides, |p, _| if own(p) { DVec3::new(p.x, p.y, 0.0).normalize() * 100.0 * share } else { DVec3::ZERO });
            let r = solve_tets(&m, &Material::STEEL, &given, &f, 1e-8, 20_000).unwrap();
            assert!(r.converged);
            let at = |radius: f64| -> Vec<f64> { (0..m.nodes.len()).filter(|n| (far(m.nodes[*n]) - radius).abs() < 0.002 && (m.nodes[*n].z - long / 2.0).abs() < 1.5).map(|n| hoop(m.nodes[n], &r.stress[n])).collect() };
            let (i, o) = (off(&at(10.0), 500.0 / 3.0), off(&at(20.0), 200.0 / 3.0));
            let top = |rim: bool| (0..m.nodes.len()).filter(|n| (m.nodes[*n].z.min(long - m.nodes[*n].z) < 0.75 * size) == rim).max_by(|a, b| r.von_mises[*a].total_cmp(&r.von_mises[*b])).map(|n| (r.von_mises[n].round(), far(m.nodes[n]), m.nodes[n].z)).unwrap();
            println!("  highest von Mises of 231 MPa, with its radius and height: near the rims {:.1?}, elsewhere {:.1?}", top(true), top(false));
            println!("elements at {size}: {} nodes, inside {:+.2} % (worst {:.2}), outside {:+.2} % (worst {:.2}), {} steps, {:.0?}", m.nodes.len(), i.0, i.1, o.0, o.1, r.iterations, from.elapsed());
            worst.push(i.1);
        }
        for size in [2.0, 1.0, 0.5] {
            let from = std::time::Instant::now();
            let tris: Vec<[DVec3; 3]> = (0..tube.triangle_count()).map(|t| tube.tri(t)).collect();
            let on = |f: &dyn Fn(DVec3) -> bool| -> Patch { tris.iter().filter(|t| t.iter().all(|p| f(*p))).copied().collect() };
            let mut study = Study::new(Material::STEEL, size);
            study.sliding = vec![
                SlidingSupport::new(on(&|p| p.z < 1e-6), false, false, true),
                SlidingSupport::new(on(&|p| p.z > long - 1e-6), false, false, true),
                SlidingSupport::within(block(DVec3::new(13.5, -1.5, 2.5), DVec3::new(16.5, 1.5, 5.5)), 0b010),
                SlidingSupport::within(block(DVec3::new(-16.5, -1.5, 2.5), DVec3::new(-13.5, 1.5, 5.5)), 0b010),
                SlidingSupport::within(block(DVec3::new(-1.5, 13.5, 2.5), DVec3::new(1.5, 16.5, 5.5)), 0b001),
            ];
            study.loads = vec![Load::Pressure { patch: on(&|p| far(p) < 10.001), pressure: 100.0 }];
            let r = solve(&tube, &study).unwrap();
            // by how far the middles of cells are from the axis, half way up: the mean and the worst
            let mut say = String::new();
            for (a, b) in [(10.0, 10.0 + size), (10.0 + size, 10.0 + 2.0 * size), (14.0, 16.0), (18.0, 20.0)] {
                let v: Vec<f64> = (0..r.elements.len()).map(|e| (r.element_centre(e), r.stress[e])).filter(|(p, _)| (a..b).contains(&far(*p)) && (p.z - long / 2.0).abs() < 1.5).map(|(p, s)| 100.0 * (hoop(p, &s) / (100.0 / 3.0 * (1.0 + 400.0 / far(p).powi(2))) - 1.0)).collect();
                say += &format!("  {a}-{b}: {:+.1} % (worst {:.0})", v.iter().sum::<f64>() / v.len().max(1) as f64, v.iter().map(|v| v.abs()).fold(0.0, f64::max));
            }
            println!("cubes at {size}: {} nodes, highest von Mises {:.0} MPa of 231, {:.0?}\n{say}", r.nodes.len(), r.max_von_mises, from.elapsed());
        }
        assert!(worst[1] < 0.6 * worst[0] && worst[1] < 8.0, "{worst:?}");
    }
}
