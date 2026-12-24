//! Flat places of a mesh made flat again.
//!
//! A file gives the corners of a mesh rounded, so a flat face that is not square to an axis comes
//! in a little bent, each triangle in a plane of its own. A solid needs the corners of a face in
//! one plane by far less than that. So the faces are looked for within the rounding, and every
//! corner is put where the planes of its faces meet.

use glam::DVec3;
use std::collections::HashMap;

/// What [`straighten`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Straightened {
    /// Faces of several triangles whose corners are in one plane now, and were not.
    pub faces: usize,
    /// How far the corner moved that moved the most.
    pub most: f64,
}

/// Corners are taken to be this near to where they were meant, for each unit they are from the
/// middle of the coordinates: six digits, as text files have them.
const ROUNDED: f64 = 1e-6;

struct Region {
    normal: DVec3,
    /// How far along the normal.
    at: f64,
    area: f64,
    corners: Vec<u32>,
}

/// Puts the corners of flat places into their planes. Nothing that lies in its plane already is
/// moved, nor is any corner by more than a small part of its triangles.
pub fn straighten(at: &mut [DVec3], triangles: &[[usize; 3]]) -> Straightened {
    let far = at.iter().map(|p| p.abs().max_element()).fold(0.0, f64::max);
    let near = ROUNDED * far;
    if !far.is_finite() || far == 0.0 || at.len() > u32::MAX as usize {
        return Straightened::default();
    }
    let mut side: HashMap<(u32, u32), u32> = HashMap::with_capacity(3 * triangles.len());
    for (i, t) in triangles.iter().enumerate() {
        if t.iter().any(|c| *c >= at.len()) {
            return Straightened::default();
        }
        for k in 0..3 {
            side.insert((t[k] as u32, t[(k + 1) % 3] as u32), i as u32);
        }
    }
    // twice the area along the normal
    let faces: Vec<DVec3> = triangles.iter().map(|t| (at[t[1]] - at[t[0]]).cross(at[t[2]] - at[t[0]])).collect();
    let mut order: Vec<usize> = (0..triangles.len()).collect();
    order.sort_by(|a, b| faces[*b].length_squared().total_cmp(&faces[*a].length_squared()).then(a.cmp(b)));

    let mut region = vec![usize::MAX; triangles.len()];
    let mut regions: Vec<Region> = vec![];
    for first in order {
        if region[first] != usize::MAX {
            continue;
        }
        let Some(mut normal) = faces[first].try_normalize() else { continue };
        let mut sum = faces[first];
        let me = regions.len();
        let t = triangles[first];
        let mut middle = (at[t[0]] + at[t[1]] + at[t[2]]) / 3.0 * faces[first].length();
        let mut weight = faces[first].length();
        let mut plane = normal.dot(middle / weight);
        let mut all = vec![first];
        region[first] = me;
        // the plane is found anew as the face grows: that of a small piece tells little of far away
        let (mut next, mut renew) = (0, 2);
        while let Some(&i) = all.get(next) {
            next += 1;
            let t = triangles[i];
            for k in 0..3 {
                let Some(&j) = side.get(&(t[(k + 1) % 3] as u32, t[k] as u32)) else { continue };
                let j = j as usize;
                if region[j] != usize::MAX || faces[j].dot(normal) <= 0.0 {
                    continue;
                }
                let u = triangles[j];
                if u.iter().any(|c| (at[*c].dot(normal) - plane).abs() > 3.0 * near) {
                    continue;
                }
                region[j] = me;
                all.push(j);
                sum += faces[j];
                let w = faces[j].length();
                middle += (at[u[0]] + at[u[1]] + at[u[2]]) / 3.0 * w;
                weight += w;
                if all.len() == renew {
                    renew *= 2;
                    normal = sum.normalize_or(normal);
                    plane = normal.dot(middle / weight);
                }
            }
        }
        normal = sum.normalize_or(normal);
        plane = normal.dot(middle / weight);
        let mut corners: Vec<u32> = all.iter().flat_map(|i| triangles[*i].map(|c| c as u32)).collect();
        corners.sort_unstable();
        corners.dedup();
        regions.push(Region { normal, at: plane, area: weight, corners });
    }

    // only what is bent, and flat within the rounding, is made flat; what touches it holds its
    // corners back, so its planes count as well
    let off = |r: &Region, at: &[DVec3]| r.corners.iter().map(|c| (at[*c as usize].dot(r.normal) - r.at).abs()).fold(0.0, f64::max);
    let mut planes: Vec<Vec<u32>> = vec![vec![]; at.len()];
    let mut bent = vec![];
    let mut by_size: Vec<usize> = (0..regions.len()).filter(|r| regions[*r].corners.len() > 3).collect();
    by_size.sort_by(|a, b| regions[*b].area.total_cmp(&regions[*a].area).then(a.cmp(b)));
    for r in by_size {
        let by = off(&regions[r], at);
        if by > 4.0 * near {
            continue;
        }
        if by > 1e-8 {
            bent.push(r);
        }
        regions[r].corners.iter().for_each(|c| planes[*c as usize].push(r as u32));
    }
    if bent.is_empty() {
        return Straightened::default();
    }
    // the shortest edge at each corner: it moves by a small part of that at the most
    let mut short = vec![f64::INFINITY; at.len()];
    for t in triangles {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let l = at[a].distance(at[b]);
            short[a] = short[a].min(l);
            short[b] = short[b].min(l);
        }
    }
    let mut most = 0.0f64;
    let mut moves = vec![false; at.len()];
    bent.iter().flat_map(|r| &regions[*r].corners).for_each(|c| moves[*c as usize] = true);
    for (c, p) in at.iter_mut().enumerate().filter(|(c, _)| moves[*c]) {
        let was = *p;
        let limit = (100.0 * near).min(0.02 * short[c]);
        // one plane after the other, larger faces first, each time along what those before leave free
        let mut held: Vec<DVec3> = vec![];
        for r in &planes[c] {
            let r = &regions[*r as usize];
            let free = held.iter().fold(r.normal, |n, h| n - *h * n.dot(*h));
            let long = free.length();
            if long < 1e-3 {
                continue;
            }
            let to = *p + free / long * ((r.at - p.dot(r.normal)) / long);
            if to.distance(was) > limit {
                continue;
            }
            *p = to;
            held.push(free / long);
            if held.len() == 3 {
                break;
            }
        }
        most = most.max(p.distance(was));
    }
    let faces = bent.iter().filter(|r| off(&regions[**r], at) < 5e-8).count();
    Straightened { faces, most }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cylinder of `sides` flat sides, 20 across and 30 high, its sides cut into `rows`, its ends
    /// round a middle, turned, moved and rounded by `round`.
    fn prism(sides: usize, rows: usize, round: impl Fn(f64) -> f64) -> (Vec<DVec3>, Vec<[usize; 3]>) {
        let turn = glam::DQuat::from_euler(glam::EulerRot::XYZ, 0.4, 1.1, 0.2);
        let mut at = vec![];
        for k in 0..=rows {
            for i in 0..sides {
                let (y, x) = (i as f64 / sides as f64 * std::f64::consts::TAU).sin_cos();
                at.push(DVec3::new(10.0 * x, 10.0 * y, 30.0 * k as f64 / rows as f64));
            }
        }
        at.extend([DVec3::ZERO, DVec3::Z * 30.0]);
        let mut t = vec![];
        for i in 0..sides {
            let j = (i + 1) % sides;
            for k in 0..rows {
                let (a, b) = (k * sides, (k + 1) * sides);
                t.push([a + i, a + j, b + j]);
                t.push([a + i, b + j, b + i]);
            }
            t.push([at.len() - 2, j, i]);
            t.push([at.len() - 1, rows * sides + i, rows * sides + j]);
        }
        at.iter_mut().for_each(|p| *p = (turn * *p + DVec3::new(12.0, -7.0, 33.0)).to_array().map(&round).into());
        (at, t)
    }

    #[test]
    fn a_rounded_prism_is_flat_again() {
        let single = |v: f64| v as f32 as f64;
        let text = |v: f64| format!("{v:.5e}").parse::<f64>().unwrap();
        for (sides, rows) in [(3, 1), (6, 4), (12, 3), (48, 1), (200, 2)] {
            let (meant, t) = prism(sides, rows, |v| v);
            for (name, round, within) in [("single", &single as &dyn Fn(f64) -> f64, 1e-4), ("text", &text, 5e-3)] {
                let (mut at, _) = prism(sides, rows, round);
                let bent = at.clone();
                let done = straighten(&mut at, &t);
                // (now and then the rounding leaves four corners in one plane)
                assert!(done.faces <= sides + 2 && done.faces * 10 > sides * 8, "{name} {sides} {rows}: {done:?}");
                let side = |i: usize| -> Vec<usize> { (0..=rows).flat_map(|k| [k * sides + i, k * sides + (i + 1) % sides]).collect() };
                let end = |k: usize| -> Vec<usize> { (0..sides).map(|i| k * sides + i).chain([at.len() - 2 + k.min(1)]).collect() };
                for face in (0..sides).map(side).chain([end(0), end(rows)]) {
                    let (a, b) = (at[face[0]], at[face[1]]);
                    let n = face.iter().map(|c| (b - a).cross(at[*c] - a)).max_by(|x, y| x.length().total_cmp(&y.length())).unwrap().normalize();
                    let off = face.iter().map(|c| (at[*c] - a).dot(n).abs()).fold(0.0, f64::max);
                    assert!(off < 1e-7, "{name} {sides} {rows}: {off}");
                }
                // nearer to what was meant, or not much further
                let worst = |v: &[DVec3]| v.iter().zip(&meant).map(|(a, b)| a.distance(*b)).fold(0.0, f64::max);
                assert!(worst(&at) < within && worst(&at) < 40.0 * worst(&bent), "{name} {sides}: {} after {}", worst(&at), worst(&bent));
                // and flat it stays as it is
                let again = at.clone();
                assert_eq!(straighten(&mut at, &t), Straightened::default());
                assert_eq!(at, again);
            }
        }
    }

    /// What is square to the axes is not touched, to the last bit.
    #[test]
    fn what_is_flat_is_left_alone() {
        let mut at: Vec<DVec3> = (0..8).map(|i| DVec3::new((i & 1) as f64 * 33.3f32 as f64, (i >> 1 & 1) as f64 * 0.1, (i >> 2) as f64 * 7.7)).collect();
        let was = at.clone();
        let t = [[0, 2, 3], [0, 3, 1], [4, 5, 7], [4, 7, 6], [0, 1, 5], [0, 5, 4], [2, 6, 7], [2, 7, 3], [0, 4, 6], [0, 6, 2], [1, 3, 7], [1, 7, 5]];
        assert_eq!(straighten(&mut at, &t), Straightened::default());
        assert_eq!(at, was);
    }

    /// A ball has no flat places, however fine it is.
    #[test]
    fn a_ball_stays_round() {
        let (n, round) = (120, 240);
        let mut at = vec![DVec3::Z * 50.0, DVec3::NEG_Z * 50.0];
        for i in 1..n {
            let (s, c) = (i as f64 / n as f64 * std::f64::consts::PI).sin_cos();
            at.extend((0..round).map(|k| {
                let (y, x) = (k as f64 / round as f64 * std::f64::consts::TAU).sin_cos();
                (DVec3::new(x * s, y * s, c) * 50.0).as_vec3().as_dvec3()
            }));
        }
        let of = |i: usize, k: usize| 2 + (i - 1) * round + k % round;
        let mut t = vec![];
        for k in 0..round {
            t.push([0, of(1, k), of(1, k + 1)]);
            t.push([1, of(n - 1, k + 1), of(n - 1, k)]);
            for i in 1..n - 1 {
                t.push([of(i, k), of(i + 1, k), of(i + 1, k + 1)]);
                t.push([of(i, k), of(i + 1, k + 1), of(i, k + 1)]);
            }
        }
        let was = at.clone();
        straighten(&mut at, &t);
        let most = at.iter().zip(&was).map(|(a, b)| a.distance(*b)).fold(0.0, f64::max);
        assert!(most < 5e-3, "{most}");
        assert!(at.iter().all(|p| (p.length() - 50.0).abs() < 1e-3));
    }
}
