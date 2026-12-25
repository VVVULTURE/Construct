//! Finished shapes cut level by level along z, independent of how the program measures them itself.

use construct_mesh::TriMesh;
use glam::DVec2;
use std::collections::HashMap;

/// Of every closed outline at height `z` the area and the middle.
fn outlines(mesh: &TriMesh, z: f64) -> Vec<(f64, DVec2)> {
    let key = |p: DVec2| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64);
    let mut on: Vec<[DVec2; 2]> = vec![];
    for t in 0..mesh.triangle_count() {
        let t = mesh.tri(t);
        let ends: Vec<DVec2> = (0..3)
            .filter_map(|k| {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                ((a.z < z) != (b.z < z)).then(|| {
                    // the same from both sides of an edge
                    let (a, b) = if (a.x, a.y, a.z) > (b.x, b.y, b.z) { (b, a) } else { (a, b) };
                    a.lerp(b, (z - a.z) / (b.z - a.z)).truncate()
                })
            })
            .collect();
        if ends.len() == 2 && key(ends[0]) != key(ends[1]) {
            on.push([ends[0], ends[1]]);
        }
    }
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    on.iter().enumerate().for_each(|(i, s)| s.iter().for_each(|p| at.entry(key(*p)).or_default().push(i)));
    let mut used = vec![false; on.len()];
    let mut out = vec![];
    for i in 0..on.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut way = on[i].to_vec();
        while let Some(n) = at[&key(way[way.len() - 1])].iter().copied().find(|n| !used[*n]) {
            used[n] = true;
            let end = key(way[way.len() - 1]);
            way.push(if key(on[n][0]) == end { on[n][1] } else { on[n][0] });
        }
        let area: f64 = (0..way.len()).map(|k| way[k].perp_dot(way[(k + 1) % way.len()])).sum::<f64>() / 2.0;
        out.push((area.abs(), way.iter().sum::<DVec2>() / way.len() as f64));
    }
    out
}

/// The thinnest leg: how thick a round one of its area is where it is thickest, of all that go on for `long` in height with nothing
/// thicker on their way. Shorter ones are tips. Looked at from `from` to `to`.
pub fn thinnest_leg(mesh: &TriMesh, from: f64, to: f64, long: f64) -> Option<(f64, glam::DVec3)> {
    let step = 0.5;
    let cuts: Vec<Vec<(f64, DVec2)>> = (0..=((to - from) / step) as usize).map(|k| outlines(mesh, from + k as f64 * step + 1.234e-4)).collect();
    let round = |area: f64| 2.0 * (area / std::f64::consts::PI).sqrt();
    let mut best: Option<(f64, glam::DVec3)> = None;
    for k in 0..cuts.len().saturating_sub((long / step) as usize) {
        for first in &cuts[k] {
            let (mut most, mut at) = (first.0, first.1);
            // a wall at 30° goes 0.9 mm sideways on such a step
            let whole = (1..=(long / step) as usize).all(|s| match cuts[k + s].iter().filter(|c| c.1.distance(at) < 1.0).min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at))) {
                Some(c) => {
                    (most, at) = (most.max(c.0), c.1);
                    true
                }
                None => false,
            });
            if whole && best.is_none_or(|b| round(most) < b.0) {
                best = Some((round(most), first.1.extend(from + k as f64 * step)));
            }
        }
    }
    best
}
