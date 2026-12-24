//! Triangles that lie side by side in one plane, put together before a solid is made of them.
//!
//! The kernel can do this to the finished solid (`unify_same_domain`), but it takes twice as long as
//! making the solid, also when there is nothing to put together, and cannot be stopped. What is
//! made here is the same: the same rule for one plane, faces in the order of their first triangle
//! and in its plane, and an edge for each edge of a triangle on the rim. Where such edges run on
//! straight, `merge_edges` is still to join them.

use super::*;
use ogeom::core::{FastMap, progress::checkpoint};
use ogeom::math::Plane;

pub struct Facets {
    /// Every face's rings of corners, the outer one first.
    pub rings: Vec<Vec<Vec<usize>>>,
    /// The planes of those of several triangles.
    pub planes: Vec<Option<Plane>>,
    /// Whether there may be edges that run on straight in one another.
    pub straight: bool,
}

/// Where a triangle lies: its plane, and the ball round it.
struct Lies {
    normal: DVec3,
    on: DVec3,
    centre: DVec3,
    reach: f64,
}

/// No triangle is in the way of a stop for longer than this many.
const OFTEN: usize = 4096;

/// None where this cannot tell: an edge without a triangle to each side of it.
pub fn together(at: &[DVec3], triangles: &[[usize; 3]]) -> Result<Option<Facets>, ogeom::core::OgeomError> {
    let near = T.confusion();
    let mut side: FastMap<(usize, usize), usize> = FastMap::default();
    side.reserve(3 * triangles.len());
    let mut lies = Vec::with_capacity(triangles.len());
    for (i, t) in triangles.iter().enumerate() {
        if i % OFTEN == 0 {
            checkpoint()?;
        }
        if t.iter().any(|c| *c >= at.len()) {
            return Ok(None);
        }
        for k in 0..3 {
            if side.insert((t[k], t[(k + 1) % 3]), i).is_some() {
                return Ok(None);
            }
        }
        let [a, b, c] = t.map(|c| at[c]);
        lies.push((b - a).cross(c - a).try_normalize().map(|normal| {
            let (low, high) = (a.min(b).min(c), a.max(b).max(c));
            let mid = (low + high) / 2.0;
            let centre = mid - normal * (mid - a).dot(normal);
            // the farthest corner of the box round it
            let far = (centre - low).abs().max((centre - high).abs());
            Lies { normal, on: a, centre, reach: far.length() }
        }));
    }
    let one = |a: &Lies, b: &Lies| {
        let tilt = a.normal.cross(b.normal).length();
        a.normal.dot(b.normal) > 0.0 && (b.centre - a.on).dot(a.normal).abs() + tilt * b.reach <= near && (a.centre - b.on).dot(b.normal).abs() + tilt * a.reach <= near
    };

    // from each triangle to all it can be reached from
    let mut face = vec![usize::MAX; triangles.len()];
    let mut members: Vec<Vec<usize>> = vec![];
    for first in 0..triangles.len() {
        if first % OFTEN == 0 {
            checkpoint()?;
        }
        if face[first] != usize::MAX {
            continue;
        }
        let me = members.len();
        face[first] = me;
        let mut all = vec![first];
        let mut next = 0;
        while let Some(&i) = all.get(next) {
            next += 1;
            let t = &triangles[i];
            for k in 0..3 {
                let Some(&j) = side.get(&(t[(k + 1) % 3], t[k])) else { return Ok(None) };
                if face[j] == usize::MAX && let (Some(a), Some(b)) = (&lies[i], &lies[j]) && one(a, b) {
                    face[j] = me;
                    all.push(j);
                }
            }
        }
        all.sort_unstable();
        members.push(all);
    }

    let mut out: (Vec<Vec<Vec<usize>>>, Vec<Option<Plane>>) = Default::default();
    // (a face that cannot be walked round, or is not level, stays the triangles it is of, each in its own place)
    let mut alone = vec![];
    for (me, all) in members.iter().enumerate() {
        if me % OFTEN == 0 {
            checkpoint()?;
        }
        if let [i] = all[..] {
            alone.push(i);
            continue;
        }
        let own = lies[all[0]].as_ref().expect("only those that lie somewhere are put together");
        let rim = |i: usize| (0..3).map(move |k| (triangles[i][k], triangles[i][(k + 1) % 3])).filter(|(a, b)| face[side[&(*b, *a)]] != me);
        // each pair may lie in one plane and all of them not, by more than an edge may be off its face
        let level = |r: &Vec<Vec<usize>>| r.iter().flatten().all(|c| (at[*c] - own.on).dot(own.normal).abs() <= near * 0.99);
        match rings(at, own.normal, all.iter().flat_map(|i| rim(*i))).filter(level) {
            Some(r) => {
                let t = &triangles[all[0]];
                let dir = |v: DVec3| Direction::new(Vector::new(v.x, v.y, v.z), T);
                let plane = Plane::new(Frame::new(p(at[t[0]]), dir(own.normal)?, dir(at[t[1]] - at[t[0]])?, T)?);
                out.0.push(r);
                out.1.push(Some(plane));
            }
            None => alone.extend(all),
        }
    }
    // each face where its first triangle was
    let mut placed: Vec<(usize, Vec<Vec<usize>>, Option<Plane>)> = alone.into_iter().map(|i| (i, vec![triangles[i].to_vec()], None)).collect();
    let single: std::collections::BTreeSet<usize> = placed.iter().map(|q| q.0).collect();
    let firsts = members.iter().filter(|m| !single.contains(&m[0])).map(|m| m[0]);
    placed.extend(firsts.zip(out.0).zip(out.1).map(|((i, r), q)| (i, r, q)));
    placed.sort_unstable_by_key(|q| q.0);
    let (rings, planes): (Vec<_>, _) = placed.into_iter().map(|(_, r, q)| (r, q)).unzip();
    let straight = straight(at, &rings);
    Ok(Some(Facets { rings, planes, straight }))
}

/// Whether two edges alone meet somewhere, about in one line.
fn straight(at: &[DVec3], rings: &[Vec<Vec<usize>>]) -> bool {
    let mut meet = vec![0u32; at.len()];
    rings.iter().flatten().flatten().for_each(|c| meet[*c] += 1);
    rings.iter().flatten().any(|r| {
        (0..r.len()).any(|i| {
            let (b, a, c) = (r[i], r[(i + r.len() - 1) % r.len()], r[(i + 1) % r.len()]);
            meet[b] == 2 && {
                let (u, v) = ((at[b] - at[a]).normalize_or_zero(), (at[c] - at[b]).normalize_or_zero());
                u.dot(v) > 0.0 && u.cross(v).length() < 1e-3
            }
        })
    })
}

/// The rings that `rim` makes, end to end, the outer one first; none where a corner is passed twice
/// or they are not one ring with others inside it.
fn rings(at: &[DVec3], normal: DVec3, rim: impl Iterator<Item = (usize, usize)>) -> Option<Vec<Vec<usize>>> {
    let rim: Vec<(usize, usize)> = rim.collect();
    let mut from: FastMap<usize, usize> = FastMap::default();
    for (k, (a, _)) in rim.iter().enumerate() {
        if from.insert(*a, k).is_some() {
            return None;
        }
    }
    let mut placed = vec![false; rim.len()];
    let mut rings: Vec<Vec<usize>> = vec![];
    for first in 0..rim.len() {
        if placed[first] {
            continue;
        }
        let (mut ring, mut k) = (vec![], first);
        loop {
            placed[k] = true;
            ring.push(rim[k].0);
            let next = *from.get(&rim[k].1)?;
            if next == first {
                break;
            }
            if placed[next] {
                return None;
            }
            k = next;
        }
        rings.push(ring);
    }
    let turn = |r: &Vec<usize>| -> f64 { (1..r.len() - 1).map(|k| (at[r[k]] - at[r[0]]).cross(at[r[k + 1]] - at[r[0]]).dot(normal)).sum() };
    let turns: Vec<f64> = rings.iter().map(turn).collect();
    let least = T.confusion() * T.confusion();
    let mut outer = (0..rings.len()).filter(|i| turns[*i] > least);
    let (Some(i), None) = (outer.next(), outer.next()) else { return None };
    if turns.iter().filter(|t| **t < -least).count() != rings.len() - 1 {
        return None;
    }
    rings.swap(0, i);
    Some(rings)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kernel's own way.
    fn joined_afterwards(k: &mut OgeomSession, at: &[DVec3], t: &[[usize; 3]]) -> BodyH {
        let at: Vec<Point> = at.iter().map(|q| p(*q)).collect();
        let t: Vec<Vec<usize>> = t.iter().map(|t| t.to_vec()).collect();
        let one = ogeom::algo::make_faceted_solid(&mut k.model, &at, &t, &[], T).unwrap().0.shape;
        let joined = ogeom::heal::unify_same_domain(&mut k.model, &one, T).unwrap().0.shape;
        k.intern_body(&joined).unwrap()
    }

    /// A block whose top is `n` by `n` cells with the corners at the heights `z` gives them.
    fn ground(n: usize, z: impl Fn(usize, usize) -> f64) -> (Vec<DVec3>, Vec<[usize; 3]>) {
        let m = n + 1;
        let of = |i: usize, j: usize, top: usize| top * m * m + j * m + i;
        let mut at = vec![];
        for top in 0..2 {
            for j in 0..m {
                for i in 0..m {
                    at.push(DVec3::new(i as f64, j as f64, if top == 1 { z(i, j) } else { -5.0 }));
                }
            }
        }
        let mut t = vec![];
        for j in 0..n {
            for i in 0..n {
                let q = |top| [of(i, j, top), of(i + 1, j, top), of(i + 1, j + 1, top), of(i, j + 1, top)];
                let (a, b) = (q(1), q(0));
                t.extend([[a[0], a[1], a[2]], [a[0], a[2], a[3]], [b[0], b[2], b[1]], [b[0], b[3], b[2]]]);
            }
        }
        for k in 0..n {
            for [(a, b), (c, d)] in [[(k, 0), (k + 1, 0)], [(n, k), (n, k + 1)], [(n - k, n), (n - k - 1, n)], [(0, n - k), (0, n - k - 1)]] {
                t.push([of(a, b, 0), of(c, d, 0), of(c, d, 1)]);
                t.push([of(a, b, 0), of(c, d, 1), of(a, b, 1)]);
            }
        }
        (at, t)
    }

    /// What can be told of a solid's faces and edges, in their order.
    fn told(k: &mut OgeomSession, body: BodyH) -> Vec<[f64; 8]> {
        let mut out = vec![];
        for f in k.faces(body).unwrap() {
            let i = k.face_info(f).unwrap();
            out.push([i.centroid.x, i.centroid.y, i.centroid.z, i.normal.x, i.normal.y, i.normal.z, i.area, 0.0]);
            let (at, n) = k.face_sample(f).unwrap();
            out.push([at.x, at.y, at.z, n.x, n.y, n.z, 0.0, 2.0]);
        }
        for e in k.edges(body).unwrap() {
            let i = k.edge_info(e).unwrap();
            out.push([i.start.x, i.start.y, i.start.z, i.end.x, i.end.y, i.end.z, i.length, 1.0]);
        }
        out
    }

    /// Triangles put together beforehand make the solid the kernel makes when it joins them afterwards:
    /// on ground with peaks, holes round them, flats that touch in one corner, turned and rounded as
    /// in a file.
    #[test]
    fn flat_places_come_out_as_when_joined_afterwards() {
        let (mut same, mut joined, mut held, mut pinched) = (0, 0, 0, 0);
        for seed in 0..60u64 {
            let mut r = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
            let mut next = || {
                r ^= r << 13;
                r ^= r >> 7;
                r ^= r << 17;
                r
            };
            let n = 3 + (seed % 8) as usize;
            let few = 2 + next() % 6;
            let heights: Vec<f64> = (0..(n + 1) * (n + 1)).map(|_| if next() % few == 0 { 1.0 + (next() % 2) as f64 } else { 0.0 }).collect();
            let (mut at, mut t) = ground(n, |i, j| heights[j * (n + 1) + i]);
            if seed % 3 == 1 {
                let turn = glam::DQuat::from_euler(glam::EulerRot::XYZ, 0.3 + seed as f64, 1.1, 0.2);
                at.iter_mut().for_each(|q| *q = turn * *q * 7.3);
            }
            if seed % 6 == 4 {
                at.iter_mut().for_each(|q| *q = q.as_vec3().as_dvec3());
            }
            // in no order
            for i in (1..t.len()).rev() {
                t.swap(i, next() as usize % (i + 1));
            }
            // (each in a session of its own: an edge keeps the way round it was first seen in)
            let (mut k, mut old) = (OgeomSession::new(), OgeomSession::new());
            let before = k.mesh_to_brep(&at, &t, true).unwrap().body;
            let after = joined_afterwards(&mut old, &at, &t);
            let (a, b) = (told(&mut old, after), told(&mut k, before));
            if a.len() == b.len() {
                for (a, b) in a.iter().zip(&b) {
                    assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-6), "seed {seed}: {a:?} {b:?}");
                }
                same += 1;
            } else {
                // the kernel leaves some apart that lie in one plane, now and then
                assert!(k.faces(before).unwrap().len() < old.faces(after).unwrap().len(), "seed {seed}");
            }
            assert_eq!(k.check(before).unwrap(), Vec::<String>::new(), "seed {seed}");
            let (va, vb) = (old.mass(after).unwrap(), k.mass(before).unwrap());
            assert!((va.volume - vb.volume).abs() < 1e-9 * va.volume && (va.area - vb.area).abs() < 1e-9 * va.area, "seed {seed}");
            let faces = k.faces(before).unwrap();
            joined += t.len() - faces.len();
            held += faces.iter().filter(|f| k.face_info(**f).unwrap().area > 20.0).count();
            // (level triangles left as they were, though they have a level neighbour)
            pinched += usize::from(faces.iter().filter(|f| k.face_info(**f).unwrap().normal.z > 0.999_999).count() > 3);
        }
        println!("{same} of 60 the same, {joined} joined, {held} large, {pinched} left apart");
        assert!(same >= 50 && joined > 5000 && held > 100 && pinched > 0, "{same} {joined} {held} {pinched}");
    }
}
