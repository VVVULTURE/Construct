//! Face groups (areas of a mesh bounded by sharp edges) and plane sections turned into lines,
//! arcs and circles.

use crate::TriMesh;
use glam::{DVec2, DVec3};
use std::collections::{BTreeMap, HashMap};

/// Corner ids with vertices at the same place (see `TriMesh::slack`) sharing one.
fn corner_ids(m: &TriMesh) -> Vec<u32> {
    m.welded(m.slack()).indices
}

/// The group of every triangle, numbered from 1 in order of appearance: neighbours whose
/// normals differ by no more than `angle_deg` are in the same group. Slivers without a normal
/// take the group of a neighbour and never connect two groups.
pub fn face_groups(m: &TriMesh, angle_deg: f64) -> Vec<u32> {
    let ids = corner_ids(m);
    let n = m.triangle_count();
    let normals: Vec<DVec3> = (0..n)
        .map(|i| {
            let t = m.tri(i);
            (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()
        })
        .collect();
    let mut by_edge: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for i in 0..n {
        for k in 0..3 {
            let (u, v) = (ids[3 * i + k], ids[3 * i + (k + 1) % 3]);
            if u != v {
                by_edge.entry((u.min(v), u.max(v))).or_default().push(i as u32);
            }
        }
    }
    // every triangle sharing an edge with `i`, by edge
    let around = |i: usize| {
        let (ids, by_edge) = (&ids, &by_edge);
        (0..3).filter_map(move |k| {
            let (u, v) = (ids[3 * i + k], ids[3 * i + (k + 1) % 3]);
            by_edge.get(&(u.min(v), u.max(v)))
        })
    };
    // a surface goes on only where exactly two triangles meet, not counting slivers
    let neighbours = |i: usize| {
        let normals = &normals;
        around(i).filter_map(move |l| {
            let mut real = l.iter().map(|j| *j as usize).filter(|j| normals[*j] != DVec3::ZERO);
            let pair = (real.next()?, real.next()?);
            real.next().is_none().then_some(if pair.0 == i { pair.1 } else { pair.0 })
        })
    };
    let limit = angle_deg.to_radians().cos() - 1e-9;
    let mut group = vec![0u32; n];
    let mut next = 0;
    for s in 0..n {
        if group[s] != 0 || normals[s] == DVec3::ZERO {
            continue;
        }
        next += 1;
        group[s] = next;
        let mut stack = vec![s];
        while let Some(i) = stack.pop() {
            for j in neighbours(i) {
                if group[j] == 0 && normals[i].dot(normals[j]) >= limit {
                    group[j] = next;
                    stack.push(j);
                }
            }
        }
    }
    // slivers last, from whichever neighbour has a group
    let mut left: Vec<usize> = (0..n).filter(|i| group[*i] == 0).collect();
    while !left.is_empty() {
        let before = left.len();
        left.retain(|&i| {
            let g = around(i).flatten().map(|j| group[*j as usize]).find(|g| *g != 0);
            if let Some(g) = g {
                group[i] = g;
            }
            g.is_none()
        });
        if left.len() == before {
            // cut off from everything: a group of its own
            next += 1;
            group[left.remove(0)] = next;
        }
    }
    group
}

/// Fills `out` on several cores where it is long: `work` gets pieces of it, `unit` things or a
/// multiple of them, and where in it each piece begins.
pub fn in_pieces<T: Send>(out: &mut [T], unit: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    if out.len() < 100_000 || cores == 1 {
        return work(0, out);
    }
    let each = out.len().div_ceil(cores).next_multiple_of(unit);
    std::thread::scope(|s| {
        for (i, piece) in out.chunks_mut(each).enumerate() {
            let work = &work;
            s.spawn(move || work(i * each, piece));
        }
    });
}

/// A normal for every triangle corner that is smooth across edges flatter than `angle_deg` and
/// sharp at the others: the area-weighted mean of the triangles round the vertex that face
/// nearly the same way as the corner's own.
pub fn corner_normals(positions: &[[f32; 3]], indices: &[u32], angle_deg: f32) -> Vec<[f32; 3]> {
    use glam::Vec3;
    // each triangle's, as long as it is large, and one long
    let mut faces = vec![(Vec3::ZERO, Vec3::ZERO); indices.len() / 3];
    in_pieces(&mut faces, 1, |from, some| {
        for (f, t) in some.iter_mut().zip(indices[3 * from..].chunks_exact(3)) {
            let p = [0, 1, 2].map(|i| Vec3::from(positions[t[i] as usize]));
            let n = (p[1] - p[0]).cross(p[2] - p[0]);
            *f = (n, n.normalize_or_zero());
        }
    });
    // the triangles round each vertex, one list after another
    let mut start = vec![0u32; positions.len() + 1];
    for i in &indices[..faces.len() * 3] {
        start[*i as usize + 1] += 1;
    }
    for i in 1..start.len() {
        start[i] += start[i - 1];
    }
    let mut fill = start.clone();
    let mut round = vec![0u32; faces.len() * 3];
    for (c, i) in indices[..faces.len() * 3].iter().enumerate() {
        round[fill[*i as usize] as usize] = (c / 3) as u32;
        fill[*i as usize] += 1;
    }
    let limit = angle_deg.to_radians().cos();
    let mut out = vec![[0.0; 3]; faces.len() * 3];
    in_pieces(&mut out, 3, |from, some| {
        for (c, to) in some.iter_mut().enumerate() {
            let c = from + c;
            let n = faces[c / 3].1;
            let v = indices[c] as usize;
            let near = &round[start[v] as usize..start[v + 1] as usize];
            // the hub of a huge fan is left flat: comparing all its triangles would take ages
            let sum: Vec3 = if near.len() > 1024 {
                n
            } else {
                near.iter().map(|j| faces[*j as usize]).filter(|f| n == Vec3::ZERO || f.1.dot(n) >= limit).map(|f| f.0).sum()
            };
            *to = if sum == Vec3::ZERO { n } else { sum.normalize_or_zero() }.to_array();
        }
    });
    out
}

/// A piece of a fitted section, in the plane's coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum Piece {
    Line([f64; 2], [f64; 2]),
    /// Centre, radius and counter-clockwise start and end angles.
    Arc([f64; 2], f64, f64, f64),
    Circle([f64; 2], f64),
}

/// Where the mesh crosses the plane through `o` spanned by the unit vectors `x` and `y`, as
/// polylines in (x, y). Closed outlines end on their first point exactly.
pub fn section(m: &TriMesh, o: DVec3, x: DVec3, y: DVec3) -> Vec<Vec<[f64; 2]>> {
    let n = x.cross(y);
    let ids = corner_ids(m);
    // the crossing on each mesh edge is worked out once, so neighbours share it exactly
    let mut points: BTreeMap<(u32, u32), DVec2> = BTreeMap::new();
    let mut links: BTreeMap<(u32, u32), Vec<(usize, (u32, u32))>> = BTreeMap::new();
    let mut count = 0;
    let side = |p: DVec3| {
        let d = (p - o).dot(n);
        if d.abs() < 1e-7 { 0.0 } else { d }
    };
    for i in 0..m.triangle_count() {
        let t = m.tri(i);
        let d = t.map(side);
        let mut cross = Vec::new();
        for k in 0..3 {
            let l = (k + 1) % 3;
            if (d[k] < 0.0) == (d[l] < 0.0) {
                continue;
            }
            let (u, v) = (ids[3 * i + k], ids[3 * i + l]);
            let key = (u.min(v), u.max(v));
            let (a, b, da, db) = if u < v { (t[k], t[l], d[k], d[l]) } else { (t[l], t[k], d[l], d[k]) };
            points.entry(key).or_insert_with(|| {
                let q = a + (b - a) * (da / (da - db)) - o;
                DVec2::new(q.dot(x), q.dot(y))
            });
            cross.push(key);
        }
        if cross.len() == 2 && cross[0] != cross[1] {
            links.entry(cross[0]).or_default().push((count, cross[1]));
            links.entry(cross[1]).or_default().push((count, cross[0]));
            count += 1;
        }
    }
    let mut used = vec![false; count];
    let mut out = Vec::new();
    // open chains from their ends first, then the loops
    let ends: Vec<_> = links.iter().filter(|(_, l)| l.len() % 2 == 1).map(|(k, _)| *k).collect();
    let all: Vec<_> = links.keys().copied().collect();
    for start in ends.into_iter().chain(all) {
        loop {
            let mut at = start;
            let mut line = vec![points[&at].to_array()];
            while let Some((s, to)) = links[&at].iter().find(|(s, _)| !used[*s]).copied() {
                used[s] = true;
                at = to;
                line.push(points[&at].to_array());
                if at == start {
                    break;
                }
            }
            if line.len() < 2 {
                break;
            }
            out.push(line);
        }
    }
    out
}

/// No facet of a circle spans more than this (a 12-sided ring), so polygons stay polygons.
const MAX_FACET: f64 = 31.0 * std::f64::consts::PI / 180.0;

/// The arc from the first to the last point that passes closest to the ones between, as centre,
/// radius, start angle and signed sweep; None when some point is farther than `tol` from it or
/// the points are not spaced like the facets of an arc.
fn arc_through(p: &[DVec2], tol: f64) -> Option<(DVec2, f64, f64, f64)> {
    let (a, b) = (p[0], *p.last()?);
    if p.len() < 4 {
        return None;
    }
    let half = (b - a).length() / 2.0;
    if half < 1e-9 {
        return None;
    }
    let mut lens: Vec<f64> = p.windows(2).map(|w| (w[1] - w[0]).length()).collect();
    lens.sort_by(f64::total_cmp);
    if lens[lens.len() - 1] > 2.2 * lens[(lens.len() - 1) / 2] {
        return None;
    }
    // the centre is mid + t * across; every point gives q² - half² = 2 t (q · across)
    let mid = (a + b) / 2.0;
    let across = (b - a).perp() / (2.0 * half);
    let (mut top, mut bottom) = (0.0, 0.0);
    for q in &p[1..p.len() - 1] {
        let q = *q - mid;
        let k = 2.0 * q.dot(across);
        top += (q.length_squared() - half * half) * k;
        bottom += k * k;
    }
    if bottom < 1e-18 {
        return None;
    }
    let c = mid + across * (top / bottom);
    let r = (a - c).length();
    if p.iter().any(|q| ((*q - c).length() - r).abs() > tol) {
        return None;
    }
    let mut sweep = 0.0;
    for w in p.windows(2) {
        let s = (w[0] - c).angle_to(w[1] - c);
        if s.abs() > MAX_FACET || s * sweep < 0.0 {
            return None;
        }
        sweep += s;
    }
    (sweep.abs() < 300f64.to_radians()).then(|| (c, r, (a - c).to_angle(), sweep))
}

/// A whole circle through a closed run of points (the last repeats the first).
fn circle_through(p: &[DVec2], tol: f64) -> Option<(DVec2, f64)> {
    let q = &p[..p.len() - 1];
    if q.len() < 8 {
        return None;
    }
    // least squares of x² + y² = 2 c · p + k about the mean
    let mean = q.iter().sum::<DVec2>() / q.len() as f64;
    let (mut xx, mut xy, mut yy, mut bx, mut by) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mean_sq = q.iter().map(|v| (*v - mean).length_squared()).sum::<f64>() / q.len() as f64;
    for v in q {
        let v = *v - mean;
        let s = v.length_squared() - mean_sq;
        xx += v.x * v.x;
        xy += v.x * v.y;
        yy += v.y * v.y;
        bx += v.x * s / 2.0;
        by += v.y * s / 2.0;
    }
    let det = xx * yy - xy * xy;
    if det <= 1e-12 * (xx + yy) * (xx + yy) {
        return None;
    }
    let off = DVec2::new((bx * yy - by * xy) / det, (by * xx - bx * xy) / det);
    let c = mean + off;
    let r = (mean_sq + off.length_squared()).sqrt();
    let mut turned = 0.0;
    for w in p.windows(2) {
        let s = (w[0] - c).angle_to(w[1] - c);
        if ((w[0] - c).length() - r).abs() > tol || s.abs() > MAX_FACET {
            return None;
        }
        turned += s;
    }
    ((turned.abs() - std::f64::consts::TAU).abs() < 1e-6).then_some((c, r))
}

/// Lines, arcs and circles that stay within `tol` of every corner of a section polyline, end to
/// end. Straight and round parts of a mesh come back as single curves.
pub fn fit(line: &[[f64; 2]], tol: f64) -> Vec<Piece> {
    let mut p: Vec<DVec2> = Vec::new();
    for q in line {
        let q = DVec2::from(*q);
        if p.last().is_none_or(|l| (*l - q).length() > 1e-7) {
            p.push(q);
        }
    }
    if p.len() < 2 {
        return vec![];
    }
    let closed = p.len() > 3 && line.first() == line.last();
    if closed {
        // a near-duplicate of the first point may have been kept before it
        *p.last_mut().unwrap() = p[0];
    }
    // drop the points the mesh's own diagonals leave along straight stretches
    let flat = tol * 0.05;
    let off = |a: DVec2, b: DVec2, q: DVec2| {
        let d = b - a;
        let l = d.length();
        if l < 1e-12 { (q - a).length() } else if (q - a).dot(d) < 0.0 || (q - b).dot(d) > 0.0 { f64::INFINITY } else { d.perp_dot(q - a).abs() / l }
    };
    let mut kept = vec![p[0]];
    let mut from = 0;
    for j in 2..p.len() {
        if p[from + 1..j].iter().any(|q| off(p[from], p[j], *q) > flat) {
            kept.push(p[j - 1]);
            from = j - 1;
        }
    }
    kept.push(*p.last().unwrap());
    let mut p = kept;
    // the point a loop happens to start on may be such a point too
    if closed && p.len() > 4 && off(p[p.len() - 2], p[1], p[0]) <= flat {
        p.remove(0);
        *p.last_mut().unwrap() = p[0];
    }
    if closed && p.len() > 3 {
        if let Some((c, r)) = circle_through(&p, tol) {
            return vec![Piece::Circle(c.to_array(), r)];
        }
        // begin at the sharpest corner, or without one where the longest straight begins, so no
        // curve is cut in two by an arbitrary start
        p.pop();
        let n = p.len();
        let turn = |i: usize| (p[i] - p[(i + n - 1) % n]).angle_to(p[(i + 1) % n] - p[i]).abs();
        let mut s = (0..n).max_by(|a, b| turn(*a).total_cmp(&turn(*b))).unwrap_or(0);
        if turn(s) <= MAX_FACET {
            let long = |i: usize| (p[(i + 1) % n] - p[i]).length();
            s = (0..n).max_by(|a, b| long(*a).total_cmp(&long(*b))).unwrap_or(0);
        }
        p.rotate_left(s);
        p.push(p[0]);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < p.len() {
        // how far a straight line from here holds
        let mut j = i + 1;
        while j + 1 < p.len() && p[i + 1..=j].iter().all(|q| off(p[i], p[j + 1], *q) <= tol) {
            j += 1;
        }
        // and how far an arc does
        let mut arc = None;
        for k in i + 3..p.len() {
            match arc_through(&p[i..=k], tol) {
                Some(a) => arc = Some((k, a)),
                None => break,
            }
        }
        match arc {
            Some((k, (c, r, a0, sweep))) if k > j => {
                let (s, e) = if sweep > 0.0 { (a0, a0 + sweep) } else { (a0 + sweep, a0) };
                out.push(Piece::Arc(c.to_array(), r, s, e));
                i = k;
            }
            _ => {
                out.push(Piece::Line(p[i].to_array(), p[j].to_array()));
                i = j;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    /// A prism over a counter-clockwise outline from z = 0 to `h`; caps as fans round the origin
    /// (the outline must be star-shaped from there).
    fn prism(outline: &[[f64; 2]], h: f64) -> TriMesh {
        let n = outline.len() as u32;
        let mut positions: Vec<[f32; 3]> = Vec::new();
        for z in [0.0, h] {
            positions.extend(outline.iter().map(|p| [p[0] as f32, p[1] as f32, z as f32]));
        }
        positions.extend([[0.0, 0.0, 0.0], [0.0, 0.0, h as f32]]);
        let mut indices = Vec::new();
        for i in 0..n {
            let j = (i + 1) % n;
            indices.extend([i, j, n + j, i, n + j, n + i, 2 * n, j, i, 2 * n + 1, n + i, n + j]);
        }
        TriMesh { positions, indices }
    }

    fn ring(r: f64, n: usize) -> Vec<[f64; 2]> {
        (0..n).map(|i| (TAU * i as f64 / n as f64).sin_cos()).map(|(s, c)| [r * c, r * s]).collect()
    }

    /// A 40 x 20 rectangle with corners of radius 4, 8 facets each.
    fn rounded() -> Vec<[f64; 2]> {
        let mut v = Vec::new();
        for (k, (cx, cy)) in [(16.0, 6.0), (-16.0, 6.0), (-16.0, -6.0), (16.0, -6.0)].into_iter().enumerate() {
            for i in 0..=8 {
                let a = PI / 2.0 * (k as f64 + i as f64 / 8.0);
                v.push([cx + 4.0 * a.cos(), cy + 4.0 * a.sin()]);
            }
        }
        v
    }

    #[test]
    fn groups_split_at_sharp_edges_only() {
        // a cylinder: its side (7.5 degrees a facet), and two caps
        let m = prism(&ring(5.0, 48), 10.0);
        let g = face_groups(&m, 25.0);
        assert_eq!(*g.iter().max().unwrap(), 3);
        let sizes: Vec<usize> = (1..=3).map(|k| g.iter().filter(|v| **v == k).count()).collect();
        assert_eq!(sizes, [96, 48, 48]);
        // below the facet angle every flat strip is its own
        assert_eq!(*face_groups(&m, 5.0).iter().max().unwrap(), 50);
        // a box: six sides
        let m = prism(&[[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]], 3.0);
        assert_eq!(*face_groups(&m, 25.0).iter().max().unwrap(), 6);
        // a sliver on an edge joins one side and does not bridge the two
        let mut s = m.clone();
        s.indices.extend([0, 1, 1]);
        let g = face_groups(&s, 25.0);
        assert_eq!(g.len(), 17);
        assert!(g.iter().all(|v| (1..=6).contains(v)), "{g:?}");
        // one touching nothing else is a group of its own
        let at = s.positions.len() as u32;
        s.positions.extend([[90.0, 0.0, 0.0], [91.0, 0.0, 0.0]]);
        s.indices.extend([at, at + 1, at + 1]);
        assert_eq!(face_groups(&s, 25.0).last(), Some(&7));
    }

    #[test]
    fn corners_are_smooth_on_round_sides_and_sharp_at_rims() {
        let m = prism(&ring(5.0, 48), 10.0);
        let n = corner_normals(&m.positions, &m.indices, 30.0);
        assert_eq!(n.len(), m.indices.len());
        for (c, i) in m.indices.iter().enumerate() {
            let (p, n) = (m.positions[*i as usize], n[c]);
            if matches!(c / 3 % 4, 0 | 1) {
                // the side: straight out from the axis, within half a facet
                assert!(n[2].abs() < 1e-5 && (n[0] * p[0] + n[1] * p[1]) / 5.0 > 0.998, "{n:?}");
            } else {
                assert!(n[2].abs() > 0.99999, "a flat cap: {n:?}");
            }
        }
    }

    #[test]
    fn a_cylinder_cut_across_is_one_circle() {
        let s = section(&prism(&ring(5.0, 48), 10.0), DVec3::new(0.0, 0.0, 3.0), DVec3::X, DVec3::Y);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].first(), s[0].last());
        let f = fit(&s[0], 0.01);
        let [Piece::Circle(c, r)] = &f[..] else { panic!("{f:?}") };
        assert!((r - 5.0).abs() < 1e-5 && c[0].hypot(c[1]) < 1e-5, "{c:?} {r}");
        // wherever the loop starts, also on a diagonal of the mesh
        let mut open = s[0].clone();
        open.pop();
        for k in 0..open.len() {
            let mut l = open.clone();
            l.rotate_left(k);
            l.push(l[0]);
            let f = fit(&l, 0.02);
            assert!(matches!(&f[..], [Piece::Circle(_, r)] if (r - 5.0).abs() < 1e-5), "{k}: {f:?}");
        }
        // along its axis it is a 10 x 10 rectangle
        let s = section(&prism(&ring(5.0, 48), 10.0), DVec3::ZERO, DVec3::X, DVec3::Z);
        let f = fit(&s[0], 0.01);
        assert!(s.len() == 1 && f.len() == 4 && f.iter().all(|p| matches!(p, Piece::Line(..))), "{f:?}");
    }

    #[test]
    fn rounded_corners_come_back_as_arcs_joined_to_lines() {
        let s = section(&prism(&rounded(), 5.0), DVec3::new(1.0, 2.0, 2.0), DVec3::X, DVec3::Y);
        let f = fit(&s[0], 0.01);
        let arcs: Vec<_> = f.iter().filter_map(|p| if let Piece::Arc(c, r, a, b) = p { Some((c, r, b - a)) } else { None }).collect();
        assert_eq!((f.len(), arcs.len()), (8, 4), "{f:?}");
        for (c, r, sweep) in arcs {
            assert!((r - 4.0).abs() < 1e-3 && (sweep - PI / 2.0).abs() < 1e-3);
            // the plane's origin is at (1, 2)
            assert!(((c[0] + 1.0).abs() - 16.0).abs() < 1e-3 && ((c[1] + 2.0).abs() - 6.0).abs() < 1e-3);
        }
        let len: f64 = f.iter().map(|p| match p { Piece::Line(a, b) => (DVec2::from(*a) - DVec2::from(*b)).length(), Piece::Arc(_, r, a, b) => r * (b - a), Piece::Circle(_, r) => TAU * r }).sum();
        assert!((len - (2.0 * 32.0 + 2.0 * 12.0 + TAU * 4.0)).abs() < 1e-2, "{len}");
    }

    #[test]
    fn polygons_stay_polygons_and_open_meshes_give_open_chains() {
        for n in [4, 6, 8, 11] {
            let s = section(&prism(&ring(5.0, n), 10.0), DVec3::Z, DVec3::X, DVec3::Y);
            let f = fit(&s[0], 0.01);
            assert!(f.len() == n && f.iter().all(|p| matches!(p, Piece::Line(..))), "{n}: {f:?}");
        }
        // one side of a box taken away
        let mut m = prism(&[[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]], 3.0);
        m.indices.drain(0..6);
        let s = section(&m, DVec3::Z, DVec3::X, DVec3::Y);
        assert_eq!(s.len(), 1);
        assert_ne!(s[0].first(), s[0].last());
        assert_eq!(fit(&s[0], 0.01).len(), 3);
        // a plane that misses, and one that only touches the bottom
        assert!(section(&m, DVec3::new(0.0, 0.0, 50.0), DVec3::X, DVec3::Y).is_empty());
        assert!(section(&m, DVec3::ZERO, DVec3::X, DVec3::Y).is_empty());
    }

    /// Large meshes are worked on by several cores: to the last bit the same as one triangle
    /// after another.
    #[test]
    fn corner_normals_are_the_same_on_several_cores() {
        use glam::Vec3;
        let n = 200u32;
        let at = |i: u32, j: u32| [i as f32, j as f32, if (i / 9 + j / 9) % 2 == 0 { 0.0 } else { 4.0 + (i as f32).sin() }];
        let positions: Vec<[f32; 3]> = (0..=n).flat_map(|i| (0..=n).map(move |j| at(i, j))).collect();
        let indices: Vec<u32> = (0..n).flat_map(|i| (0..n).flat_map(move |j| { let a = i * (n + 1) + j; [a, a + n + 1, a + n + 2, a, a + n + 2, a + 1] })).collect();
        let face = |t: &[u32]| { let p = [0, 1, 2].map(|i| Vec3::from(positions[t[i] as usize])); (p[1] - p[0]).cross(p[2] - p[0]) };
        let faces: Vec<Vec3> = indices.chunks_exact(3).map(face).collect();
        let mut round = vec![vec![]; positions.len()];
        indices.iter().enumerate().for_each(|(c, v)| round[*v as usize].push(c / 3));
        let limit = 30f32.to_radians().cos();
        let plain: Vec<[f32; 3]> = indices.iter().enumerate().map(|(c, v)| {
            let own = faces[c / 3].normalize_or_zero();
            let sum: Vec3 = round[*v as usize].iter().map(|j| faces[*j]).filter(|f| f.normalize_or_zero().dot(own) >= limit).sum();
            sum.normalize_or_zero().to_array()
        }).collect();
        assert!(plain.len() > 200_000);
        assert!(corner_normals(&positions, &indices, 30.0) == plain);
        // pieces of any length, begun where they say
        for len in [0, 3, 99_999, 100_002, 300_003] {
            let mut v = vec![0; len];
            in_pieces(&mut v, 3, |from, some| { assert_eq!(from % 3, 0); some.iter_mut().enumerate().for_each(|(i, x)| *x = from + i) });
            assert!(v.iter().enumerate().all(|(i, x)| i == *x));
        }
    }
}
