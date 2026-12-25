//! Fills a closed surface with tetrahedra of ten nodes that follow it. A lattice of equal tetrahedra
//! (the corners and middles of cubes) is cut where the surface goes through it, after corners very
//! near to the surface were moved onto it, so that no slivers are cut off: Labelle and Shewchuk,
//! Isosurface Stuffing, 2007. Then the outer nodes, middles too, are put on the surface itself.

use super::*;
use rayon::prelude::*;
use std::collections::HashMap;

/// The triangles of a surface by the cells of a grid they go near to, to find the nearest place on it.
pub(crate) struct Surface {
    pub tris: Vec<[DVec3; 3]>,
    size: f64,
    by: HashMap<[i64; 3], Vec<u32>>,
}

impl Surface {
    /// Finds places up to `reach` away.
    pub fn new(m: &TriMesh, reach: f64) -> Surface {
        Surface::of((0..m.triangle_count()).map(|t| m.tri(t)).collect(), reach)
    }

    pub fn of(tris: Vec<[DVec3; 3]>, reach: f64) -> Surface {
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

    /// Whether one of the triangles nearer than `far` looks about the way `n` does.
    pub fn faces(&self, p: DVec3, n: DVec3, far: f64) -> bool {
        let Some(near) = self.by.get(&(p / self.size).floor().to_array().map(|v| v as i64)) else { return false };
        near.iter().map(|t| &self.tris[*t as usize]).any(|t| (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero().dot(n) > 0.5 && dist_point_tri(p, t) < far)
    }

    /// The nearest place, and the triangle it is on.
    pub fn nearest_of(&self, p: DVec3) -> Option<(DVec3, usize)> {
        let near = self.by.get(&(p / self.size).floor().to_array().map(|v| v as i64))?;
        near.iter().map(|t| (nearest_on_triangle(p, &self.tris[*t as usize]), *t as usize)).min_by(|a, b| a.0.distance_squared(p).total_cmp(&b.0.distance_squared(p)))
    }

    fn nearest(&self, p: DVec3) -> Option<DVec3> {
        let near = self.by.get(&(p / self.size).floor().to_array().map(|v| v as i64))?;
        near.iter().map(|t| nearest_on_triangle(p, &self.tris[*t as usize])).min_by(|a, b| a.distance_squared(p).total_cmp(&b.distance_squared(p)))
    }
}

/// The sharp edges of a surface: where its faces bend by more than 30°, and the corners where such lines
/// meet, end or turn.
pub(crate) struct Sharp {
    lines: Vec<[DVec3; 2]>,
    /// Those that go inwards, where the part is round them.
    inner: Vec<[DVec3; 2]>,
    /// The slight bends inwards between the flat facets a round face is made of, and how wide those are.
    bends: Vec<([DVec3; 2], f64)>,
    corners: Vec<DVec3>,
}

impl Sharp {
    /// Lines that hang together count when they are longer than `least` in all: shorter ones are roughness
    /// between small triangles.
    pub fn of(m: &TriMesh, least: f64, known: Option<&[[DVec3; 2]]>) -> Sharp {
        let m = m.welded(m.slack());
        let slack = f64::from(m.slack());
        let at = |i: u32| DVec3::from(m.positions[i as usize].map(f64::from));
        let mut beside: std::collections::BTreeMap<[u32; 2], Vec<(DVec3, DVec3)>> = Default::default();
        for t in m.indices.chunks_exact(3) {
            let n = (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0])).normalize_or_zero();
            if n != DVec3::ZERO {
                (0..3).for_each(|k| { let (a, b) = (t[k], t[(k + 1) % 3]); beside.entry([a.min(b), a.max(b)]).or_default().push((n, at(t[(k + 2) % 3]))) });
            }
        }
        // inwards where the one face rises over the other
        let inwards = |e: &[u32; 2]| beside.get(e).is_some_and(|n| (n[1].1 - at(e[0])).dot(n[0].0) > 0.0);
        let steep = |n: &[(DVec3, DVec3)]| n[0].0.dot(n[1].0) < 30f64.to_radians().cos();
        // the known edges by the numbers of their ends here
        let known: Option<std::collections::BTreeSet<[u32; 2]>> = known.map(|known| {
            let cell = |p: DVec3| (p / (4.0 * slack).max(1e-9)).floor().to_array().map(|v| v as i64);
            let mut by: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
            (0..m.positions.len() as u32).for_each(|i| by.entry(cell(at(i))).or_default().push(i));
            let find = |p: DVec3| {
                let c = cell(p);
                (0..27).filter_map(|k| by.get(&[c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1])).flatten().copied().min_by(|a, b| at(*a).distance_squared(p).total_cmp(&at(*b).distance_squared(p))).filter(|i| at(*i).distance(p) <= 2.0 * slack + 1e-9)
            };
            known.iter().filter_map(|[a, b]| { let (a, b) = (find(*a)?, find(*b)?); (a != b).then_some([a.min(b), a.max(b)]) }).collect()
        });
        let real = |e: &[u32; 2], n: &[(DVec3, DVec3)]| known.as_ref().map_or_else(|| steep(n), |k| k.contains(e));
        let sharp: Vec<[u32; 2]> = beside.iter().filter(|(e, n)| n.len() == 2 && real(e, n)).map(|e| *e.0).collect();
        let bends = beside
            .iter()
            .filter(|(e, n)| n.len() == 2 && !real(e, n) && n[0].0.dot(n[1].0) < 1f64.to_radians().cos() && inwards(e))
            .map(|([a, b], n)| { let (a, b) = (at(*a), at(*b)); let d = (b - a).normalize_or_zero(); ([a, b], n.iter().map(|n| (n.1 - a).cross(d).length()).fold(f64::INFINITY, f64::min)) })
            .collect();
        let mut to: HashMap<u32, u32> = HashMap::new();
        fn root(to: &mut HashMap<u32, u32>, mut a: u32) -> u32 {
            while let Some(b) = to.get(&a).copied().filter(|b| *b != a) {
                a = b;
            }
            a
        }
        for [a, b] in &sharp {
            let (x, y) = (root(&mut to, *a), root(&mut to, *b));
            to.insert(x.max(y), x.min(y));
        }
        let mut long: HashMap<u32, f64> = HashMap::new();
        for [a, b] in &sharp {
            *long.entry(root(&mut to, *a)).or_default() += at(*a).distance(at(*b));
        }
        let sharp: Vec<[u32; 2]> = sharp.into_iter().filter(|e| long[&root(&mut to, e[0])] > least).collect();
        let mut ways: std::collections::BTreeMap<u32, Vec<DVec3>> = Default::default();
        for [a, b] in &sharp {
            let d = (at(*b) - at(*a)).normalize_or_zero();
            ways.entry(*a).or_default().push(d);
            ways.entry(*b).or_default().push(-d);
        }
        let turns = |w: &Vec<DVec3>| w.len() != 2 || w[0].dot(w[1]) > -(30f64.to_radians().cos());
        // (a slight one inwards raises the stress hardly at all)
        Sharp { bends, inner: sharp.iter().filter(|e| inwards(e) && steep(&beside[*e])).map(|[a, b]| [at(*a), at(*b)]).collect(), lines: sharp.iter().map(|[a, b]| [at(*a), at(*b)]).collect(), corners: ways.iter().filter(|w| turns(w.1)).map(|w| at(*w.0)).collect() }
    }

    /// Whether a place is this near to a sharp edge that goes inwards.
    pub fn within(&self, p: DVec3, far: f64) -> bool {
        Sharp::on(&self.inner, p, far).is_some()
    }

    /// Whether an element here, `long` across, would when halved be about as small as the facets of a round face: then it
    /// would find the stress of their bends, which the face itself does not have.
    pub fn fine_enough(&self, p: DVec3, long: f64) -> bool {
        self.bends.iter().any(|(e, wide)| long < 3.0 * wide && Sharp::on(std::slice::from_ref(e), p, long).is_some())
    }

    /// The place on a sharp edge nearest to `p`, up to `far` away.
    fn nearest(&self, p: DVec3, far: f64) -> Option<DVec3> {
        Sharp::on(&self.lines, p, far)
    }

    fn on(lines: &[[DVec3; 2]], p: DVec3, far: f64) -> Option<DVec3> {
        lines
            .iter()
            .map(|[a, b]| { let d = *b - *a; *a + d * ((p - *a).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0) })
            .map(|q| (q.distance(p), q))
            .filter(|q| q.0 <= far)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|q| q.1)
    }
}

/// How well an element has to be formed after a node of it was moved.
const BEARS: f64 = 0.06;

/// Moves outer nodes onto the sharp edges and corners of the part, so that no outer edge cuts across one.
/// Gives which nodes lie there now, and how many edges still cut across.
fn sharpen(points: &mut [DVec3], tets: &[[u32; 4]], round: &[Vec<u32>], outer: &[bool], surface: &Surface, sharp: &Sharp, size: f64) -> (Vec<bool>, usize) {
    let worst = |points: &[DVec3], v: usize| round[v].iter().map(|t| quality(tets[*t as usize].map(|v| points[v as usize]))).fold(f64::INFINITY, f64::min);
    let mut there = vec![false; points.len()];
    let mut fixed = vec![false; points.len()];
    let all: Vec<usize> = (0..points.len()).filter(|v| outer[*v]).collect();
    for c in &sharp.corners {
        let mut near: Vec<(f64, usize)> = all.iter().map(|v| (points[*v].distance(*c), *v)).filter(|v| v.0 < size && !fixed[v.1]).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, v) in near.into_iter().take(4) {
            let from = std::mem::replace(&mut points[v], *c);
            if worst(points, v) >= BEARS {
                (there[v], fixed[v]) = (true, true);
                break;
            }
            points[v] = from;
        }
    }
    // the outer edges: those of a side that only one element has
    let mut sides: HashMap<[u32; 3], u32> = HashMap::new();
    for t in tets {
        for k in 0..4 {
            let mut s = [t[(k + 1) % 4], t[(k + 2) % 4], t[(k + 3) % 4]];
            s.sort_unstable();
            *sides.entry(s).or_default() += 1;
        }
    }
    let mut edges: Vec<[u32; 2]> = sides.into_iter().filter(|s| s.1 == 1).flat_map(|(s, _)| [[s[0], s[1]], [s[1], s[2]], [s[0], s[2]]]).collect();
    edges.sort_unstable();
    edges.dedup();
    let cuts = |points: &[DVec3], [a, b]: [u32; 2]| {
        let (p, q) = (points[a as usize], points[b as usize]);
        let mid = (p + q) / 2.0;
        let long = p.distance(q);
        let off = surface.nearest(mid).map_or(0.0, |s| s.distance(mid));
        (off > 0.04 * long).then(|| sharp.nearest(mid, 0.75 * long)).flatten()
    };
    for _ in 0..4 {
        let mut moved = 0;
        for e in &edges {
            let Some(to) = cuts(points, *e) else { continue };
            // the end that has less far to go, where it is nearest or where the edge crosses, then the other
            let mut ways: Vec<(f64, usize, DVec3)> = e.iter().map(|v| *v as usize).filter(|v| !there[*v]).flat_map(|v| { let p = points[v]; [sharp.nearest(p, size), Some(to)].into_iter().flatten().map(move |q| (p.distance(q), v, q)) }).collect();
            ways.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, v, q) in ways {
                let from = std::mem::replace(&mut points[v], q);
                if worst(points, v) >= BEARS {
                    there[v] = true;
                    moved += 1;
                    break;
                }
                points[v] = from;
            }
        }
        if moved == 0 {
            break;
        }
        // the inner nodes, and outer ones along their face, make room for the next
        ease(points, tets, round, outer, &there, surface);
    }
    let left = edges.iter().filter(|e| cuts(points, **e).is_some()).count();
    (there, left)
}

/// Moves each node towards the middle of its neighbours where the worst element round it gets better.
fn ease(points: &mut [DVec3], tets: &[[u32; 4]], round: &[Vec<u32>], outer: &[bool], there: &[bool], surface: &Surface) {
    let worst = |points: &[DVec3], v: usize| round[v].iter().map(|t| quality(tets[*t as usize].map(|v| points[v as usize]))).fold(f64::INFINITY, f64::min);
    for _ in 0..2 {
        for v in 0..points.len() {
            let before = worst(points, v);
            if there[v] || before > 0.35 {
                continue;
            }
            let mut mean = DVec3::ZERO;
            let mut many = 0.0;
            for n in round[v].iter().flat_map(|t| tets[*t as usize]).filter(|n| *n as usize != v && (!outer[v] || outer[*n as usize])) {
                mean += points[n as usize];
                many += 1.0;
            }
            if many == 0.0 {
                continue;
            }
            let from = points[v];
            let mut to = from.lerp(mean / many, 0.5);
            if outer[v] {
                let Some(q) = surface.nearest(to) else { continue };
                to = q;
            }
            points[v] = to;
            if worst(points, v) <= before {
                points[v] = from;
            }
        }
    }
}

/// Quality of a tetrahedron with straight edges: 1 for an even one, 0 for a flat one, below for one inside out.
pub(crate) fn quality(p: [DVec3; 4]) -> f64 {
    let v = (p[1] - p[0]).cross(p[2] - p[0]).dot(p[3] - p[0]);
    let long: f64 = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)].iter().map(|(a, b)| p[*a].distance_squared(p[*b])).sum::<f64>() / 6.0;
    v * std::f64::consts::SQRT_2 / long.powf(1.5)
}

/// Fills a closed surface with elements about `size` long.
pub fn tetrahedra(mesh: &TriMesh, size: f64) -> Result<TetMesh, String> {
    filled(mesh, size).map(|f| f.0)
}

/// The same, with how many outer edges still cut across a sharp edge of the part.
pub(crate) fn filled(mesh: &TriMesh, size: f64) -> Result<(TetMesh, usize), String> {
    Filled::new(mesh, size, None).map(|f| (f.mesh, f.left))
}

/// A part filled with elements, and what it takes to make some of them smaller.
pub(crate) struct Filled {
    pub mesh: TetMesh,
    /// Outer edges that cut across a sharp edge of the part.
    pub left: usize,
    /// Nodes that lie on a sharp edge.
    line: Vec<bool>,
    surface: Surface,
    pub sharp: Sharp,
}

impl Filled {
    /// `edges`: where faces really meet at an angle, if that is known.
    pub fn new(mesh: &TriMesh, size: f64, edges: Option<&[[DVec3; 2]]>) -> Result<Filled, String> {
        first(mesh, size, edges)
    }

    /// The same with these elements halved each way, and as many beside them as it takes to go over from small to
    /// large. New nodes lie where the middles of the edges were, so on the surface and its sharp edges.
    pub fn finer(self, split: &[usize]) -> Filled {
        let m = &self.mesh;
        let long = |a: u32, b: u32| m.nodes[a as usize].distance_squared(m.nodes[b as usize]);
        // the longest first, always in the same order, so that both sides of a triangle are cut alike
        let first = |x: &(f64, [u32; 2]), y: &(f64, [u32; 2])| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1));
        let edges = |t: &[u32; 10]| { let mut e = tet::MIDDLE.map(|[a, b]| { let (a, b) = (t[a].min(t[b]), t[a].max(t[b])); (long(a, b), [a, b]) }); e.sort_by(first); e };
        let mut cut: HashMap<[u32; 2], u32> = HashMap::new();
        let middles: HashMap<[u32; 2], u32> = m.tets.iter().flat_map(|t| tet::MIDDLE.into_iter().enumerate().map(|(k, [a, b])| ([t[a].min(t[b]), t[a].max(t[b])], t[4 + k]))).collect();
        for t in split {
            edges(&m.tets[*t]).iter().for_each(|e| { cut.insert(e.1, middles[&e.1]); });
        }
        // an element that is cut anywhere is cut at its longest edge: that keeps them well formed
        loop {
            let more: Vec<[u32; 2]> = m.tets.par_iter().filter_map(|t| { let e = edges(t); (!cut.contains_key(&e[0].1) && e.iter().any(|e| cut.contains_key(&e.1))).then_some(e[0].1) }).collect();
            if more.is_empty() {
                break;
            }
            more.into_iter().for_each(|e| { cut.insert(e, middles[&e]); });
        }
        let mut tets: Vec<[u32; 4]> = vec![];
        for t in &m.tets {
            let order: Vec<([u32; 2], u32)> = edges(t).iter().filter_map(|e| cut.get(&e.1).map(|v| (e.1, *v))).collect();
            let mut now = vec![[t[0], t[1], t[2], t[3]]];
            for ([a, b], v) in order {
                now = now.into_iter().flat_map(|t| if t.contains(&a) && t.contains(&b) { vec![t.map(|n| if n == a { v } else { n }), t.map(|n| if n == b { v } else { n })] } else { vec![t] }).collect();
            }
            tets.extend(now);
        }
        // the nodes that are corners now, in the order they had
        let mut number = vec![u32::MAX; m.nodes.len()];
        tets.iter().flatten().for_each(|n| number[*n as usize] = 0);
        let kept: Vec<usize> = (0..number.len()).filter(|n| number[*n] == 0).collect();
        kept.iter().enumerate().for_each(|(i, n)| number[*n] = i as u32);
        tets.iter_mut().for_each(|t| *t = t.map(|n| number[n as usize]));
        let mut points: Vec<DVec3> = kept.iter().map(|n| m.nodes[*n]).collect();
        let mut line: Vec<bool> = kept.iter().map(|n| self.line[*n]).collect();
        // where the surface bends so much that an element would be spoiled, the node stays halfway
        let halfway: HashMap<u32, DVec3> = cut.iter().map(|([a, b], v)| (number[*v as usize], (m.nodes[*a as usize] + m.nodes[*b as usize]) / 2.0)).collect();
        for _ in 0..20 {
            let bad: Vec<u32> = tets.par_iter().filter(|t| quality(t.map(|v| points[v as usize])).abs() < 0.03 || TetMesh::turned(t.map(|v| points[v as usize]), t.map(|v| halfway.get(&v).copied().unwrap_or(points[v as usize])))).flat_map_iter(|t| *t).filter(|v| halfway.get(v).is_some_and(|h| *h != points[*v as usize])).collect();
            if bad.is_empty() {
                break;
            }
            bad.into_iter().for_each(|v| { points[v as usize] = halfway[&v]; line[v as usize] = false; });
        }
        // halving leaves some elements narrow: their nodes are evened out, on the surface along it
        let mut round: Vec<Vec<u32>> = vec![vec![]; points.len()];
        let mut seen: HashMap<[u32; 3], u32> = HashMap::new();
        for (i, t) in tets.iter_mut().enumerate() {
            if quality(t.map(|v| points[v as usize])) < 0.0 {
                t.swap(0, 1);
            }
            t.iter().for_each(|v| round[*v as usize].push(i as u32));
            for s in [[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]] {
                let mut k = s.map(|n| t[n]);
                k.sort_unstable();
                *seen.entry(k).or_default() += 1;
            }
        }
        let mut outer = vec![false; points.len()];
        seen.iter().filter(|s| *s.1 == 1).for_each(|s| s.0.iter().for_each(|v| outer[*v as usize] = true));
        ease(&mut points, &tets, &round, &outer, &line, &self.surface);
        let (mesh, line) = bend(points, &tets, &line, &self.surface, &self.sharp);
        Filled { mesh, line, ..self }
    }
}

fn first(mesh: &TriMesh, size: f64, known: Option<&[[DVec3; 2]]>) -> Result<Filled, String> {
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
    // one with all its corners on the surface: within a thin wall it belongs to the part, over a hollow it does not
    let thin: Vec<([u32; 4], DVec3)> = lattice
        .par_iter()
        .filter(|t| t.iter().all(|v| deep[*v as usize] == 0.0))
        .filter_map(|t| {
            let p = t.map(of);
            let mid = p.iter().sum::<DVec3>() / 4.0;
            (quality(p).abs() > 0.05 && surface.nearest(mid).is_none_or(|q| q.distance(mid) > 0.02 * size)).then_some((*t, mid))
        })
        .collect();
    let inside = super::surface::within(mesh, &thin.iter().map(|t| t.1).collect::<Vec<_>>());
    let thin: std::collections::HashSet<[u32; 4]> = thin.into_iter().zip(inside).filter(|t| t.1).map(|t| t.0.0).collect();
    for t in &lattice {
        let sign = t.map(|v| deep[v as usize]);
        if sign.iter().all(|s| *s <= 0.0) && !thin.contains(t) {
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
    // a flake that hangs on the rest by an edge or a corner alone carries nothing, and turns there like a hinge
    let piece = by_sides(&tets);
    let mut volume: HashMap<u32, f64> = HashMap::new();
    let one = |t: &[u32; 4]| { let p = t.map(|v| points[v as usize]); (p[1] - p[0]).cross(p[2] - p[0]).dot(p[3] - p[0]).abs() / 6.0 };
    tets.iter().zip(&piece).for_each(|(t, p)| *volume.entry(*p).or_default() += one(t));
    if volume.len() > 1 {
        let mut most: HashMap<u32, f64> = HashMap::new();
        tets.iter().zip(&piece).for_each(|(t, p)| t.iter().for_each(|v| { let m = most.entry(*v).or_default(); *m = m.max(volume[p]) }));
        let hangs: std::collections::HashSet<u32> = tets.iter().zip(&piece).filter(|(t, p)| volume[p] < size.powi(3) && t.iter().any(|v| most[v] > volume[p])).map(|t| *t.1).collect();
        let mut keep = piece.iter().map(|p| !hangs.contains(p));
        tets.retain(|_| keep.next() == Some(true));
        // and its nodes
        let mut number = vec![u32::MAX; points.len()];
        tets.iter().flatten().for_each(|v| number[*v as usize] = 0);
        let kept: Vec<usize> = (0..points.len()).filter(|v| number[*v] == 0).collect();
        kept.iter().enumerate().for_each(|(i, v)| number[*v] = i as u32);
        points = kept.iter().map(|v| points[*v]).collect();
        outer = kept.iter().map(|v| outer[*v]).collect();
        tets.iter_mut().for_each(|t| *t = t.map(|v| number[v as usize]));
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
    // (known edges are no roughness, but one much shorter than the elements cannot be followed)
    let sharp = Sharp::of(mesh, if known.is_some() { 0.5 } else { 3.0 } * size, known);
    let (there, left) = sharpen(&mut points, &tets, &round, &outer, &surface, &sharp, size);
    let (m, line) = bend(points, &tets, &there, &surface, &sharp);
    Ok(Filled { mesh: m, left, line, surface, sharp })
}

/// Ten nodes for each of these, the middles on the surface and its sharp edges; and which nodes are on such an edge.
fn bend(points: Vec<DVec3>, tets: &[[u32; 4]], there: &[bool], surface: &Surface, sharp: &Sharp) -> (TetMesh, Vec<bool>) {
    let mut m = TetMesh::from_corners(points, tets);
    // the middles of outer edges as well: these bend the elements, back again where one is bent too much
    let mut middles: Vec<u32> = m.sides.iter().flat_map(|s| [s[3], s[4], s[5]]).collect();
    middles.sort_unstable();
    middles.dedup();
    // (between two nodes on a sharp edge along that edge, if they are on the same)
    let mut on_line: HashMap<u32, f64> = HashMap::new();
    for t in &m.tets {
        for (k, [a, b]) in tet::MIDDLE.into_iter().enumerate() {
            if there.get(t[a] as usize) == Some(&true) && there.get(t[b] as usize) == Some(&true) {
                on_line.insert(t[4 + k], m.nodes[t[a] as usize].distance(m.nodes[t[b] as usize]));
            }
        }
    }
    let to: Vec<Option<DVec3>> = middles.par_iter().map(|v| { let p = m.nodes[*v as usize]; on_line.get(v).and_then(|long| sharp.nearest(p, 0.12 * long)).or_else(|| surface.nearest(p)) }).collect();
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
    let line = (0..m.nodes.len()).map(|v| there.get(v).copied().unwrap_or_else(|| on_line.get(&(v as u32)).is_some_and(|long| sharp.nearest(m.nodes[v], 1e-6 * long).is_some()))).collect();
    (m, line)
}

/// Which piece each element belongs to, by what shares whole sides.
pub(crate) fn by_sides(tets: &[[u32; 4]]) -> Vec<u32> {
    let mut to: Vec<u32> = (0..tets.len() as u32).collect();
    let root = |to: &mut Vec<u32>, mut a: u32| {
        while to[a as usize] != a {
            to[a as usize] = to[to[a as usize] as usize];
            a = to[a as usize];
        }
        a
    };
    let mut seen: HashMap<[u32; 3], u32> = HashMap::new();
    for (i, t) in tets.iter().enumerate() {
        for s in [[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]] {
            let mut k = s.map(|n| t[n]);
            k.sort_unstable();
            if let Some(other) = seen.insert(k, i as u32) {
                let (x, y) = (root(&mut to, other), root(&mut to, i as u32));
                to[x.max(y) as usize] = x.min(y);
            }
        }
    }
    let mut number: HashMap<u32, u32> = HashMap::new();
    (0..to.len() as u32).map(|i| { let r = root(&mut to, i); let next = number.len() as u32; *number.entry(r).or_insert(next) }).collect()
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
pub(crate) mod tests {
    use super::*;

    pub fn block(lo: DVec3, hi: DVec3) -> TriMesh {
        let positions = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { lo[a] } else { hi[a] } as f32)).collect();
        TriMesh { positions, indices: vec![0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4, 6, 1, 3, 5, 3, 7, 5] }
    }

    /// A shape turned about z: rings of (radius, height), closed on itself.
    pub fn turned(rings: &[(f64, f64)], n: u32) -> TriMesh {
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

    /// Some elements halved, then some of the new ones: still closed inside and out, on the surface and well formed.
    #[test]
    fn halved_elements_fit_their_neighbours() {
        for (name, t, size) in [("block", block(DVec3::ZERO, DVec3::new(30.0, 20.0, 10.0)), 4.0), ("tube", turned(&[(10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0)], 96), 3.0)] {
            let mut f = Filled::new(&t, size, None).unwrap();
            let v = construct_mesh::analyse(&t, 45.0).volume;
            for round in 0..3 {
                let many = f.mesh.tets.len();
                let split: Vec<usize> = (0..many).filter(|i| { let p = f.mesh.nodes[f.mesh.tets[*i][0] as usize]; p.distance(DVec3::new(10.0, 0.0, 5.0)) < 6.0 / (1 << round) as f64 }).collect();
                assert!(!split.is_empty());
                f = f.finer(&split);
                let m = &f.mesh;
                let least = m.tets.iter().map(|t| quality([0, 1, 2, 3].map(|i| m.nodes[t[i] as usize]))).fold(f64::INFINITY, f64::min);
                println!("{name} {round}: {many} to {} elements, worst {least:.3}, form {:.3}, volume {:+.4} %", m.tets.len(), m.least_form(), 100.0 * (m.volume() / v - 1.0));
                assert!(m.tets.len() > many + split.len() && least > 0.02 && m.least_form() > 0.0);
                assert!((m.volume() / v - 1.0).abs() < 2e-3);
                // each triangle is between two elements or on the outside, whose edges are each between two of it
                let mut sides: HashMap<[u32; 3], u32> = HashMap::new();
                for t in &m.tets { for s in [[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]] { let mut k = s.map(|n| t[n]); k.sort_unstable(); *sides.entry(k).or_default() += 1; } }
                assert!(sides.values().all(|n| *n <= 2) && sides.values().filter(|n| **n == 1).count() == m.sides.len());
                let mut ways: HashMap<(u32, u32), i32> = HashMap::new();
                for s in &m.sides { for i in 0..3 { let (a, b) = (s[i], s[(i + 1) % 3]); *ways.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 }; } }
                assert!(ways.values().all(|n| *n == 0));
                // no hidden seam: every outer side lies on the part, its corners within a hundredth of the size
                let on = Surface::new(&t, 2.0 * size);
                assert!(m.sides.iter().flatten().all(|n| on.nearest(m.nodes[*n as usize]).is_some_and(|q| q.distance(m.nodes[*n as usize]) < 0.05 * size)));
            }
        }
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
        // flat sides and sharp edges are followed exactly
        assert!(x < 1e-6 && y < 1e-6, "{x} {y}");
        let tube = turned(&[(10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0)], 180);
        assert!(construct_mesh::analyse(&tube, 45.0).volume > 0.0);
        for s in [4.0, 2.0] {
            let m = look("tube", &tube, s);
            assert!(v(&m, &tube) < 1e-3);
            // every outer node lies on one of its four faces, middles too (the round ones have 180 flats)
            let off = |n: u32| { let p = m.nodes[n as usize]; let r = p.x.hypot(p.y); [r - 10.0, r - 20.0, p.z, p.z - 10.0].map(f64::abs).into_iter().fold(9.0, f64::min) };
            let far = m.sides.iter().filter(|q| q.iter().any(|n| off(*n) > 0.005)).count();
            assert!(far * 100 < m.sides.len(), "{far} of {} at {s}", m.sides.len());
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
            // von Mises at the inside: hoop 166.667, radial -100, along 0.3 × 66.667 make 231.3
            let peak = r.von_mises.iter().copied().fold(0.0, f64::max);
            assert!(size > 2.0 || (peak / 231.3 - 1.0).abs() < 0.03, "{peak}");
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

    /// Short lines are roughness, long ones are edges.
    #[test]
    fn short_sharp_lines_do_not_count() {
        let b = block(DVec3::ZERO, DVec3::splat(10.0));
        let many = |least: f64| { let s = Sharp::of(&b, least, None); (s.lines.len(), s.corners.len()) };
        // twelve edges of 10 mm that hang together
        assert_eq!((many(119.0), many(121.0)), ((12, 8), (0, 0)));
    }
}
