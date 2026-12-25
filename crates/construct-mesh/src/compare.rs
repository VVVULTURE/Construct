//! A scan against the model it was made from: laid onto it, and how far off it is everywhere.

use crate::{TriMesh, groups::in_pieces};
use glam::{DMat3, DQuat, DVec3};
use std::collections::HashMap;

/// The nearest place of a surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Near {
    pub at: DVec3,
    /// The normal of its triangle.
    pub normal: DVec3,
    /// How far off, above 0 outside.
    pub off: f64,
}

/// Fills `out` with what `what` says for each place in it, on several cores where it is long.
fn each<T: Send>(out: &mut [T], what: impl Fn(usize) -> T + Sync) {
    in_pieces(out, 1, |from, piece| piece.iter_mut().enumerate().for_each(|(k, o)| *o = what(from + k)));
}

struct Tri {
    at: [DVec3; 3],
    normal: DVec3,
    /// What tells the sides at its corners and at its edges (0-1, 1-2, 2-0): the normals of all
    /// triangles there, at a corner each by its angle (Bærentzen and Aanæs 2005, "Signed distance
    /// computation using the angle weighted pseudonormal").
    corners: [DVec3; 3],
    edges: [DVec3; 3],
}

struct Node {
    lo: DVec3,
    hi: DVec3,
    /// A leaf's triangles, or where its two children are.
    from: u32,
    count: u32,
}

/// A mesh ready to be asked for its nearest places.
pub struct Surface {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
}

/// The nearest point of a triangle, and where on it that is: 0 to 2 a corner, 3 to 5 the edges 0-1,
/// 1-2 and 2-0, 6 inside (Ericson, "Real-Time Collision Detection", 5.1.5).
fn on_triangle(p: DVec3, [a, b, c]: &[DVec3; 3]) -> (DVec3, usize) {
    let (ab, ac, ap) = (*b - *a, *c - *a, p - *a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (*a, 0);
    }
    let bp = p - *b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (*b, 1);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (*a + ab * (d1 / (d1 - d3)), 3);
    }
    let cp = p - *c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (*c, 2);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (*a + ac * (d2 / (d2 - d6)), 5);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return (*b + (*c - *b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))), 4);
    }
    let k = 1.0 / (va + vb + vc);
    (*a + ab * (vb * k) + ac * (vc * k), 6)
}

impl Surface {
    /// Triangles without an area are left out; none if nothing is left.
    pub fn new(m: &TriMesh) -> Option<Surface> {
        let key = |p: DVec3| p.to_array().map(|v| (v + 0.0).to_bits());
        let mut tris = Vec::with_capacity(m.triangle_count());
        let (mut corner, mut edge): (HashMap<[u64; 3], DVec3>, HashMap<([u64; 3], [u64; 3]), DVec3>) = Default::default();
        let side = |a: DVec3, b: DVec3| {
            let (a, b) = (key(a), key(b));
            if a < b { (a, b) } else { (b, a) }
        };
        for i in 0..m.triangle_count() {
            let at = m.tri(i);
            let normal = (at[1] - at[0]).cross(at[2] - at[0]).normalize_or_zero();
            if normal == DVec3::ZERO || !normal.is_finite() {
                continue;
            }
            for k in 0..3 {
                let (p, q, r) = (at[k], at[(k + 1) % 3], at[(k + 2) % 3]);
                *corner.entry(key(p)).or_default() += normal * (q - p).angle_between(r - p);
                *edge.entry(side(p, q)).or_default() += normal;
            }
            tris.push(Tri { at, normal, corners: [DVec3::ZERO; 3], edges: [DVec3::ZERO; 3] });
        }
        if tris.is_empty() {
            return None;
        }
        for t in &mut tris {
            for k in 0..3 {
                t.corners[k] = corner[&key(t.at[k])];
                t.edges[k] = edge[&side(t.at[k], t.at[(k + 1) % 3])];
            }
        }
        let mut s = Surface { tris, nodes: vec![] };
        let mut order: Vec<(u32, DVec3)> = s.tris.iter().enumerate().map(|(i, t)| (i as u32, (t.at[0] + t.at[1] + t.at[2]) / 3.0)).collect();
        s.nodes.push(Node { lo: DVec3::ZERO, hi: DVec3::ZERO, from: 0, count: order.len() as u32 });
        let mut todo = vec![0usize];
        while let Some(n) = todo.pop() {
            let (from, count) = (s.nodes[n].from as usize, s.nodes[n].count as usize);
            let mine = &mut order[from..from + count];
            let far = (DVec3::INFINITY, DVec3::NEG_INFINITY);
            let (lo, hi) = mine.iter().flat_map(|(i, _)| s.tris[*i as usize].at).fold(far, |b, p| (b.0.min(p), b.1.max(p)));
            (s.nodes[n].lo, s.nodes[n].hi) = (lo, hi);
            if count <= 4 {
                continue;
            }
            let (a, b) = mine.iter().fold(far, |b, (_, p)| (b.0.min(*p), b.1.max(*p)));
            let axis = (0..3).max_by(|i, j| (b - a)[*i].total_cmp(&(b - a)[*j])).unwrap_or(0);
            mine.select_nth_unstable_by(count / 2, |x, y| x.1[axis].total_cmp(&y.1[axis]));
            let first = s.nodes.len();
            s.nodes.push(Node { lo, hi, from: from as u32, count: (count / 2) as u32 });
            s.nodes.push(Node { lo, hi, from: (from + count / 2) as u32, count: (count - count / 2) as u32 });
            (s.nodes[n].from, s.nodes[n].count) = (first as u32, 0);
            todo.extend([first, first + 1]);
        }
        let mut old: Vec<Option<Tri>> = std::mem::take(&mut s.tris).into_iter().map(Some).collect();
        s.tris = order.iter().filter_map(|(i, _)| old[*i as usize].take()).collect();
        Some(s)
    }

    pub fn size(&self) -> f64 {
        (self.nodes[0].hi - self.nodes[0].lo).length()
    }

    /// The nearest place, if one is no farther than `far`.
    pub fn nearest(&self, p: DVec3, far: f64) -> Option<Near> {
        let to = |n: &Node| p.distance_squared(p.clamp(n.lo, n.hi));
        let mut best = far * far;
        let mut found: Option<(usize, DVec3, usize)> = None;
        let mut todo: Vec<(f64, usize)> = Vec::with_capacity(48);
        todo.push((to(&self.nodes[0]), 0));
        while let Some((d, n)) = todo.pop() {
            if d > best {
                continue;
            }
            let n = &self.nodes[n];
            if n.count > 0 {
                for i in n.from as usize..(n.from + n.count) as usize {
                    let (at, place) = on_triangle(p, &self.tris[i].at);
                    let d = p.distance_squared(at);
                    if d < best || (found.is_none() && d <= best) {
                        best = d;
                        found = Some((i, at, place));
                    }
                }
            } else {
                let (a, b) = (n.from as usize, n.from as usize + 1);
                let (da, db) = (to(&self.nodes[a]), to(&self.nodes[b]));
                // (the nearer one is taken up first)
                if da < db { todo.extend([(db, b), (da, a)]) } else { todo.extend([(da, a), (db, b)]) }
            }
        }
        let (i, at, place) = found?;
        let t = &self.tris[i];
        let out = match place {
            0..=2 => t.corners[place],
            3..=5 => t.edges[place - 3],
            _ => t.normal,
        };
        let off = best.sqrt();
        Some(Near { at, normal: t.normal, off: if (p - at).dot(out) < 0.0 { -off } else { off } })
    }
}

/// How a scan is brought to the model: turned, then moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placing {
    pub turn: DQuat,
    pub shift: DVec3,
}

impl Placing {
    pub const NONE: Placing = Placing { turn: DQuat::IDENTITY, shift: DVec3::ZERO };

    pub fn apply(&self, p: DVec3) -> DVec3 {
        self.turn * p + self.shift
    }

    /// This one, then `next`.
    fn then(&self, next: &Placing) -> Placing {
        Placing { turn: (next.turn * self.turn).normalize(), shift: next.turn * self.shift + next.shift }
    }
}

/// Where the scan stands before it is fitted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// Anywhere: all ways round are tried.
    Anywhere,
    /// About where it belongs.
    Near,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    pub placing: Placing,
    /// How far off the scan is after it, as the root of the mean square, without the places that
    /// are much further off than the rest (mm).
    pub rms: f64,
    /// The same for the best way to lay it that is quite another one (turned by more than 10
    /// degrees from this one). When it is hardly larger, the shape does not tell which one is right.
    pub other: Option<f64>,
}

/// Points spread evenly over a mesh, `many` at most, with the area each one stands for.
fn spread(m: &TriMesh, many: usize) -> (Vec<DVec3>, f64) {
    let area = |t: &[DVec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0;
    let total: f64 = (0..m.triangle_count()).map(|i| area(&m.tri(i))).filter(|a| a.is_finite()).sum();
    let each = total / many.max(1) as f64;
    let mut out = Vec::with_capacity(many);
    if !(each > 0.0) {
        return (out, 0.0);
    }
    let (mut sum, mut k) = (0.0, 0u32);
    for i in 0..m.triangle_count() {
        let t = m.tri(i);
        let a = area(&t);
        if !a.is_finite() {
            continue;
        }
        sum += a;
        while (out.len() as f64 + 0.5) * each < sum && out.len() < many {
            // (Roberts' sequence, folded into the triangle)
            k += 1;
            let (mut u, mut v) = ((0.5 + 0.754_877_666_246_692_8 * k as f64).fract(), (0.5 + 0.569_840_290_998_053_2 * k as f64).fract());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            out.push(t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v);
        }
    }
    (out, each)
}

/// Solves six equations; a direction in which nothing changes stays at 0.
fn solve6(mut a: [[f64; 6]; 6], mut b: [f64; 6]) -> [f64; 6] {
    let most = (0..6).map(|i| a[i][i]).fold(0.0, f64::max);
    if !(most > 0.0) {
        return [0.0; 6];
    }
    for (i, row) in a.iter_mut().enumerate() {
        row[i] += most * 1e-9;
    }
    for i in 0..6 {
        let p = (i..6).max_by(|x, y| a[*x][i].abs().total_cmp(&a[*y][i].abs())).unwrap_or(i);
        a.swap(i, p);
        b.swap(i, p);
        for r in i + 1..6 {
            let f = a[r][i] / a[i][i];
            for c in i..6 {
                a[r][c] -= f * a[i][c];
            }
            b[r] -= f * b[i];
        }
    }
    for i in (0..6).rev() {
        let known: f64 = (i + 1..6).map(|c| a[i][c] * b[c]).sum();
        b[i] = (b[i] - known) / a[i][i];
    }
    b
}

/// One fit from a start: iterated closest points against the planes of the triangles (Chen and
/// Medioni 1992), what is much further off than the rest counting less and less.
fn settle(points: &[DVec3], onto: &Surface, from: Placing, steps: usize) -> (Placing, f64) {
    let size = onto.size();
    let mut at = from;
    let mut rms = f64::INFINITY;
    let mut near: Vec<Option<(DVec3, Near)>> = vec![None; points.len()];
    for step in 0..=steps {
        each(&mut near, |i| {
            let p = at.apply(points[i]);
            onto.nearest(p, f64::INFINITY).map(|n| (p, n))
        });
        let mut off: Vec<f64> = near.iter().flatten().map(|(_, n)| n.off.abs()).collect();
        if off.is_empty() {
            return (at, f64::INFINITY);
        }
        let mid = off.len() / 2;
        let middle = *off.select_nth_unstable_by(mid, f64::total_cmp).1;
        // Tukey's weight; 1.4826 middles are one standard deviation of a normal spread
        let reach = (4.685 * 1.4826 * middle).max(size * 1e-7);
        let weight = |o: f64| if o.abs() < reach { (1.0 - (o / reach).powi(2)).powi(2) } else { 0.0 };
        let (mut a, mut b, mut sum, mut all) = ([[0.0; 6]; 6], [0.0; 6], 0.0, 0.0);
        let centre = near.iter().flatten().map(|(p, _)| *p).sum::<DVec3>() / off.len() as f64;
        for (p, n) in near.iter().flatten() {
            let w = weight(n.off);
            sum += w * n.off * n.off;
            all += w;
            // (turning counted in lengths, so that all six are alike)
            let arm = (*p - centre).cross(n.normal) / size;
            let row = [arm.x, arm.y, arm.z, n.normal.x, n.normal.y, n.normal.z];
            let miss = (n.at - *p).dot(n.normal);
            for i in 0..6 {
                for j in 0..6 {
                    a[i][j] += w * row[i] * row[j];
                }
                b[i] += w * row[i] * miss;
            }
        }
        rms = (sum / all.max(1e-300)).sqrt();
        if step == steps {
            break;
        }
        let x = solve6(a, b);
        let turn = DVec3::new(x[0], x[1], x[2]) / size;
        let shift = DVec3::new(x[3], x[4], x[5]);
        // no more than a third of a turn at once
        let turn = turn * (0.35 / turn.length().max(0.35));
        let q = DQuat::from_scaled_axis(turn);
        at = at.then(&Placing { turn: q, shift: centre + shift - q * centre });
        if turn.length() * size + shift.length() < size * 1e-9 {
            break;
        }
    }
    (at, rms)
}

/// The middle and the three main directions of what lies spread over a mesh.
fn axes(points: &[DVec3]) -> (DVec3, DMat3) {
    let c = points.iter().sum::<DVec3>() / points.len() as f64;
    let mut m = [[0.0f64; 3]; 3];
    for p in points {
        let d = (*p - c).to_array();
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += d[i] * d[j];
            }
        }
    }
    // Jacobi's rotations
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0f64]];
    for _ in 0..30 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if m[p][q].abs() <= 1e-15 * (m[p][p] + m[q][q]) {
                continue;
            }
            let t = (m[q][q] - m[p][p]) / (2.0 * m[p][q]);
            let t = if t >= 0.0 { 1.0 } else { -1.0 } / (t.abs() + (t * t + 1.0).sqrt());
            let (co, si) = (1.0 / (t * t + 1.0).sqrt(), t / (t * t + 1.0).sqrt());
            for k in 0..3 {
                (m[k][p], m[k][q]) = (co * m[k][p] - si * m[k][q], si * m[k][p] + co * m[k][q]);
            }
            for k in 0..3 {
                (m[p][k], m[q][k]) = (co * m[p][k] - si * m[q][k], si * m[p][k] + co * m[q][k]);
                (v[k][p], v[k][q]) = (co * v[k][p] - si * v[k][q], si * v[k][p] + co * v[k][q]);
            }
        }
    }
    let mut order = [0, 1, 2];
    order.sort_by(|a, b| m[*b][*b].total_cmp(&m[*a][*a]));
    let col = |k: usize| DVec3::new(v[0][order[k]], v[1][order[k]], v[2][order[k]]).normalize();
    let (x, y) = (col(0), col(1));
    (c, DMat3::from_cols(x, y, x.cross(y)))
}

/// Lays a scan onto a model. None if one of them has no surface.
pub fn fit(scan: &TriMesh, model: &TriMesh, onto: &Surface, start: Start) -> Option<Fitted> {
    let fine = spread(scan, 6000).0;
    if fine.is_empty() {
        return None;
    }
    if start == Start::Near {
        let (placing, rms) = settle(&fine, onto, Placing::NONE, 100);
        return Some(Fitted { placing, rms, other: None });
    }
    let few = spread(scan, 500).0;
    let ((a, from), (b, to)) = (axes(&fine), axes(&spread(model, 6000).0));
    // every way to lay three square directions onto three others
    let mut ways = vec![];
    for x in 0..3 {
        for y in (0..3).filter(|y| *y != x) {
            for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let (cx, cy) = (DVec3::AXES[x] * sx, DVec3::AXES[y] * sy);
                let turn = DQuat::from_mat3(&(to * DMat3::from_cols(cx, cy, cx.cross(cy)) * from.transpose())).normalize();
                ways.push(Placing { turn, shift: b - turn * a });
            }
        }
    }
    // how far off all is, not only what fits: that is what tells a wrong way round
    let whole = |p: &Placing, points: &[DVec3]| {
        let mut off = vec![0.0; points.len()];
        each(&mut off, |i| onto.nearest(p.apply(points[i]), f64::INFINITY).map_or(f64::INFINITY, |n| n.off * n.off));
        (off.iter().sum::<f64>() / off.len() as f64).sqrt()
    };
    let mut tried: Vec<(f64, Placing)> = ways
        .into_iter()
        .map(|w| {
            let at = settle(&few, onto, w, 25).0;
            (whole(&at, &few), at)
        })
        .collect();
    tried.sort_by(|a, b| a.0.total_cmp(&b.0));
    let apart = |a: &Placing, b: &Placing| a.turn.angle_between(b.turn) > 10f64.to_radians();
    let mut best: Vec<(f64, f64, Placing)> = vec![];
    for (_, w) in tried {
        if best.len() == 4 {
            break;
        }
        if best.iter().all(|b| apart(&b.2, &w)) {
            let (at, rms) = settle(&fine, onto, w, 100);
            best.push((whole(&at, &fine), rms, at));
        }
    }
    best.sort_by(|a, b| a.0.total_cmp(&b.0));
    let first = best.first()?;
    let other = best[1..].iter().find(|b| apart(&b.2, &first.2)).map(|b| b.0);
    // (both measured alike, all places counted)
    Some(Fitted { placing: first.2, rms: if other.is_some() { first.0 } else { first.1 }, other })
}

/// How far a scan is off its model.
#[derive(Debug, Clone, PartialEq)]
pub struct Compared {
    /// The scan as it was laid, cut finer where its triangles are large.
    pub mesh: TriMesh,
    /// For each corner of it, above 0 where there is too much; NaN where the model is further
    /// away than was looked.
    pub off: Vec<f32>,
    /// Over the area of the scan (mm): the middle of all, of their sizes, and the root of the mean square.
    pub mean: f64,
    pub mean_size: f64,
    pub rms: f64,
    /// 95 % of the area is no further off than this.
    pub most: f64,
    /// The furthest out and the furthest in, and where.
    pub out: (f64, DVec3),
    pub inside: (f64, DVec3),
    /// The share of the area that is within the tolerance, that has too much, too little, and that has
    /// nothing of the model near it.
    pub within: f64,
    pub over: f64,
    pub under: f64,
    pub nothing: f64,
}

/// Measures the scan, laid by `placing`, against the model. Places further than `far` from it count
/// as having nothing near.
pub fn compare(scan: &TriMesh, onto: &Surface, placing: &Placing, tolerance: f64, far: f64) -> Compared {
    // as fine as a hundredth of the model, but not more than two million triangles
    let mut step = onto.size() / 100.0;
    let parts = |t: &[DVec3; 3], step: f64| ((0..3).map(|k| t[k].distance(t[(k + 1) % 3])).fold(0.0, f64::max) / step).ceil().clamp(1.0, 400.0) as usize;
    let count = |step: f64| (0..scan.triangle_count()).map(|i| parts(&scan.tri(i), step).pow(2)).sum::<usize>();
    while count(step) > 2_000_000.max(scan.triangle_count()) {
        step *= 1.5;
    }
    let mut mesh = TriMesh { positions: vec![], indices: vec![] };
    let mut areas: Vec<f64> = vec![];
    for i in 0..scan.triangle_count() {
        let t = scan.tri(i).map(|p| placing.apply(p));
        let n = parts(&t, step);
        let first = mesh.positions.len() as u32;
        let id = |a: usize, b: usize| first + (a * (a + 1) / 2 + b) as u32;
        for a in 0..=n {
            for b in 0..=a {
                let (u, v) = ((a - b) as f64 / n as f64, b as f64 / n as f64);
                mesh.positions.push((t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v).as_vec3().to_array());
            }
        }
        let area = (t[1] - t[0]).cross(t[2] - t[0]).length() / 2.0 / (n * n) as f64;
        for a in 0..n {
            for b in 0..=a {
                mesh.indices.extend([id(a, b), id(a + 1, b), id(a + 1, b + 1)]);
                areas.push(area);
                if b < a {
                    mesh.indices.extend([id(a, b), id(a + 1, b + 1), id(a, b + 1)]);
                    areas.push(area);
                }
            }
        }
    }
    let look = |p: DVec3| onto.nearest(p, far).map_or(f32::NAN, |n| n.off as f32);
    let mut off = vec![0f32; mesh.positions.len()];
    each(&mut off, |i| look(DVec3::from(mesh.positions[i].map(f64::from))));
    // the figures from the middles of the small triangles, each by its area
    let mut mid = vec![0f32; areas.len()];
    let middle = |i: usize| {
        let t = mesh.tri(i);
        (t[0] + t[1] + t[2]) / 3.0
    };
    each(&mut mid, |i| look(middle(i)));
    let all: f64 = areas.iter().sum::<f64>().max(1e-300);
    let mut r = Compared { mesh: TriMesh { positions: vec![], indices: vec![] }, off: vec![], mean: 0.0, mean_size: 0.0, rms: 0.0, most: 0.0, out: (0.0, DVec3::ZERO), inside: (0.0, DVec3::ZERO), within: 0.0, over: 0.0, under: 0.0, nothing: 0.0 };
    let mut seen: Vec<(f64, f64)> = Vec::with_capacity(mid.len());
    for (d, a) in mid.iter().zip(&areas) {
        let d = *d as f64;
        if d.is_nan() {
            r.nothing += a / all;
            continue;
        }
        r.mean += d * a;
        r.mean_size += d.abs() * a;
        r.rms += d * d * a;
        *(if d.abs() <= tolerance { &mut r.within } else if d > 0.0 { &mut r.over } else { &mut r.under }) += a / all;
        seen.push((d.abs(), *a));
    }
    let known: f64 = seen.iter().map(|s| s.1).sum::<f64>().max(1e-300);
    (r.mean, r.mean_size, r.rms) = (r.mean / known, r.mean_size / known, (r.rms / known).sqrt());
    seen.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut sum = 0.0;
    for (d, a) in &seen {
        sum += a;
        r.most = *d;
        if sum >= 0.95 * known {
            break;
        }
    }
    for (d, p) in off.iter().zip(&mesh.positions).filter(|(d, _)| !d.is_nan()) {
        let (d, p) = (*d as f64, DVec3::from(p.map(f64::from)));
        if d > r.out.0 {
            r.out = (d, p);
        }
        if d < r.inside.0 {
            r.inside = (d, p);
        }
    }
    (r.mesh, r.off) = (mesh, off);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(lo: [f32; 3], hi: [f32; 3]) -> TriMesh {
        let p = |i: usize| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
        TriMesh {
            positions: (0..8).map(p).collect(),
            indices: vec![0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 1, 5, 0, 5, 4, 2, 6, 7, 2, 7, 3, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5],
        }
    }

    fn both(mut a: TriMesh, b: TriMesh) -> TriMesh {
        let n = a.positions.len() as u32;
        a.positions.extend(b.positions);
        a.indices.extend(b.indices.iter().map(|i| i + n));
        a
    }

    fn moved(m: &TriMesh, p: &Placing) -> TriMesh {
        TriMesh { positions: m.positions.iter().map(|q| p.apply(DVec3::from(q.map(f64::from))).as_vec3().to_array()).collect(), indices: m.indices.clone() }
    }

    /// Against looking at every triangle, on blocks and thin wedges; the side against whether the
    /// point is in the block.
    #[test]
    fn the_nearest_place_and_its_side_are_right() {
        let (lo, hi) = (DVec3::new(0.0, 0.0, 0.0), DVec3::new(30.0, 20.0, 10.0));
        let s = Surface::new(&block([0.0; 3], [30.0, 20.0, 10.0])).unwrap();
        for k in 1..4000 {
            let f = |g: f64| (0.5 + g * k as f64).fract();
            let p = DVec3::new(f(0.8191725) * 50.0 - 10.0, f(0.6710436) * 40.0 - 10.0, f(0.5497004) * 30.0 - 10.0);
            let inside = p.cmpgt(lo).all() && p.cmplt(hi).all();
            let want = if inside { -(p - lo).min(hi - p).min_element() } else { p.distance(p.clamp(lo, hi)) };
            let n = s.nearest(p, f64::INFINITY).unwrap();
            assert!((n.off - want).abs() < 1e-9, "{p}: {} for {want}", n.off);
            assert_eq!(s.nearest(p, want.abs() * 0.99).is_some(), false);
        }
        assert!(Surface::new(&TriMesh { positions: vec![[0.0; 3]; 3], indices: vec![0, 1, 2] }).is_none());
    }

    /// An L of two blocks, which looks the same no other way round, turned anyhow and moved far away.
    #[test]
    fn a_scan_finds_its_way_onto_the_model() {
        let model = both(block([0.0; 3], [40.0, 12.0, 8.0]), block([0.0, 12.0, 0.0], [10.0, 30.0, 14.0]));
        let onto = Surface::new(&model).unwrap();
        for k in 0..12 {
            let f = |g: f64| (0.3 + g * k as f64).fract() * 2.0 - 1.0;
            let there = Placing { turn: DQuat::from_scaled_axis(DVec3::new(f(0.819), f(0.671), f(0.549)) * 3.0), shift: DVec3::new(f(0.3), f(0.7), f(0.9)) * 500.0 };
            let found = fit(&moved(&model, &there), &model, &onto, Start::Anywhere).unwrap();
            let back = there.then(&found.placing);
            let miss = model.positions.iter().map(|p| DVec3::from(p.map(f64::from))).map(|p| back.apply(p).distance(p)).fold(0.0, f64::max);
            assert!(miss < 1e-3, "{k}: {miss} rms {} other {:?}", found.rms, found.other);
            assert!(found.other.unwrap() > 100.0 * found.rms + 0.3, "{found:?}");
        }
        // a block is the same after half a turn: it says that another way fits as well
        let b = block([0.0; 3], [40.0, 20.0, 10.0]);
        let found = fit(&b, &b, &Surface::new(&b).unwrap(), Start::Anywhere).unwrap();
        assert!(found.other.unwrap() < 1e-3, "{found:?}");
    }

    /// A boss that is missing in the model does not pull the rest away.
    #[test]
    fn what_is_much_further_off_does_not_pull() {
        let model = both(block([0.0; 3], [40.0, 12.0, 8.0]), block([0.0, 12.0, 0.0], [10.0, 30.0, 14.0]));
        let onto = Surface::new(&model).unwrap();
        let there = Placing { turn: DQuat::from_scaled_axis(DVec3::new(0.02, -0.03, 0.04)), shift: DVec3::new(0.6, -0.4, 0.5) };
        let scan = moved(&both(model.clone(), block([20.0, 3.0, 8.0], [26.0, 9.0, 16.0])), &there);
        for start in [Start::Near, Start::Anywhere] {
            let back = there.then(&fit(&scan, &model, &onto, start).unwrap().placing);
            let miss = model.positions.iter().map(|p| DVec3::from(p.map(f64::from))).map(|p| back.apply(p).distance(p)).fold(0.0, f64::max);
            assert!(miss < 2e-3, "{start:?} {miss}");
        }
    }

    /// A block a little too long, too narrow and with one side far away, by hand.
    #[test]
    fn the_figures_are_those_by_hand() {
        let model = Surface::new(&block([0.0; 3], [40.0, 20.0, 10.0])).unwrap();
        let scan = block([0.0, 0.0, 0.0], [40.3, 20.0, 9.9]);
        let c = compare(&scan, &model, &Placing::NONE, 0.05, 5.0);
        // the end 0.3 out, the top 0.1 in, the others on the model but for the strip beyond the end
        let (end, top) = (20.0 * 9.9, 40.3 * 20.0);
        let all = 2.0 * (40.3 * 20.0 + 40.3 * 9.9 + 20.0 * 9.9);
        assert!((c.out.0 - 0.3).abs() < 1e-5 && (c.inside.0 + 0.1).abs() < 1e-5, "{:?} {:?}", c.out, c.inside);
        assert!((c.out.1.x - 40.3).abs() < 1e-4 && (c.inside.1.z - 9.9).abs() < 1e-4);
        assert!((c.under - top / all).abs() < 0.01 && (c.over - end / all).abs() < 0.01, "{} {}", c.under, c.over);
        assert!((c.within + c.under + c.over - 1.0).abs() < 1e-9 && c.nothing == 0.0);
        assert!((c.mean - (0.3 * end - 0.1 * top) / all).abs() < 0.002, "{}", c.mean);
        assert!((c.most - 0.1).abs() < 0.2);
        // a far away piece has nothing of the model near it
        let two = both(block([0.0; 3], [40.0, 20.0, 10.0]), block([100.0, 0.0, 0.0], [140.0, 20.0, 10.0]));
        let c = compare(&two, &model, &Placing::NONE, 0.05, 5.0);
        assert!((c.nothing - 0.5).abs() < 1e-9 && c.rms < 1e-6 && c.off.iter().any(|d| d.is_nan()));
    }
}
