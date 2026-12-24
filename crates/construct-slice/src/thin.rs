//! Places that hold one printed line but not two: a line down their middle, as wide as they are.
//! And places for two lines that are not twice as wide as a line: two that share what there is.

use super::*;
use glam::Vec2Swizzles;
use std::collections::BTreeMap;

/// Something too thin to print.
#[derive(Debug, Clone, PartialEq)]
pub struct LeftOut {
    pub layer: usize,
    /// Nozzle height of the layer (mm).
    pub z: f64,
    /// Where on the bed.
    pub at: DVec2,
    pub length: f64,
}

/// A wall this many line widths thick or thicker gets a line along each side.
const TWO: f64 = 1.5;
/// Thinner than this many line widths, nothing is printed.
pub(crate) const NONE: f64 = 0.5;

/// Up to this many line widths, two lines fill a wall; in a thicker one a third fits between them.
/// (A little more than two lines and the thinnest third, so that no wall falls between the two.)
const THREE: f64 = 2.0 + NONE + 0.02;

/// Whether a region that starts `from` deep in the part has places thinner than `most` lines: along the middle of such a place the depth `d` hardly grows in any direction.
fn has_thin(g: &Grid, d: &[f64], from: f64, w: f64, most: f64) -> bool {
    let (nx, ny) = (g.nx, g.ny);
    (1..ny - 1).any(|j| {
        (1..nx - 1).any(|i| {
            let c = j * nx + i;
            let v = d[c];
            v > from && v < from + most / 2.0 * w && [c - 1, c + 1, c - nx, c + nx, c - nx - 1, c - nx + 1, c + nx - 1, c + nx + 1].iter().all(|n| d[*n] - v < 0.5 * g.cell)
        })
    })
}

/// How far each cell is from where the region is wide enough for two lines, and the cells that
/// are out of those lines' reach. None where the whole region is wide enough.
pub(crate) fn split(g: &Grid, d: &[f64], from: f64, w: f64) -> Option<(Vec<f64>, Vec<usize>)> {
    if !has_thin(g, d, from, w, TWO) {
        return None;
    }
    let mut core = vec![0u64; d.len().div_ceil(64)];
    (0..d.len()).filter(|c| d[*c] >= from + TWO / 2.0 * w).for_each(|c| set(&mut core, c));
    let to_core = distance_inside(g, &core, false);
    let mut thin = vec![0u8; d.len()];
    let mut all: Vec<usize> = (0..d.len()).filter(|c| d[*c] > from && to_core[*c] > w).collect();
    all.iter().for_each(|c| thin[*c] = 1);
    // the tip of a plain corner is a little out of reach too: only what goes on for another half
    // line counts
    for k in 0..all.len() {
        if thin[all[k]] != 1 || to_core[all[k]] < 1.5 * w {
            continue;
        }
        let mut todo = vec![all[k]];
        while let Some(c) = todo.pop() {
            if thin[c] == 1 {
                thin[c] = 2;
                todo.extend(around(g, c));
            }
        }
    }
    all.retain(|c| thin[*c] == 2);
    let thin = all;
    (!thin.is_empty()).then_some((to_core, thin))
}

/// Whether two lines may have to share a place in a region that starts `from` deep.
pub(crate) fn has_pairs(g: &Grid, d: &[f64], from: f64, w: f64) -> bool {
    // (the grid may see a wall a cell too thick; what is shared goes by the outline)
    has_thin(g, d, from, w, THREE + 2.0 * g.cell / w)
}

/// The room between two walls in a region that starts `from` deep, if two lines have to
/// share it, and the place on the nearer one.
fn shared(g: &Grid, d: &[f64], outline: &Outline, p: DVec2, from: f64, w: f64) -> Option<(f64, DVec2)> {
    let (mid, apart, wall) = outline.between_walls(p)?;
    let c = ((mid - g.o) / g.cell).floor().max(DVec2::ZERO);
    let depth = d[(c.y as usize).min(g.ny - 1) * g.nx + (c.x as usize).min(g.nx - 1)];
    let room = apart - 2.0 * from;
    (room >= TWO * w && room < THREE * w && (depth - apart / 2.0).abs() <= g.cell).then_some((room, wall))
}

/// The cells two lines share, which are full with that.
pub(crate) fn full(g: &Grid, d: &[f64], outline: &Outline, from: f64, w: f64) -> Vec<bool> {
    let mut wide = vec![0u64; d.len().div_ceil(64)];
    (0..d.len()).filter(|c| d[*c] >= from + THREE / 2.0 * w + g.cell).for_each(|c| set(&mut wide, c));
    let far = distance_inside(g, &wide, false);
    (0..d.len()).map(|c| d[c] > from && far[c] > w && shared(g, d, outline, g.centre(c % g.nx, c / g.nx), from, w).is_some()).collect()
}

/// A loop round a region that starts `from` deep, in stretches: where it and the one coming back
/// have to share a wall, each lies in the middle of its half and is as wide as that. The others
/// have no width of their own. None where the loop shares nothing.
pub(crate) fn pairs(g: &Grid, d: &[f64], outline: &Outline, whole: &[DVec2], from: f64, w: f64) -> Option<Vec<(Vec<DVec2>, Option<f64>)>> {
    let put: Vec<(DVec2, Option<f64>)> = whole
        .iter()
        .map(|p| {
            let half = || {
                let (room, wall) = shared(g, d, outline, *p, from, w)?;
                Some((wall + (*p - wall).try_normalize()? * (from + room / 4.0), Some(room / 2.0)))
            };
            half().unwrap_or((*p, None))
        })
        .collect();
    let n = put.len();
    // stretches of about one width
    let like = |a: Option<f64>, b: Option<f64>| match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() < 0.05 * w,
        (None, None) => true,
        _ => false,
    };
    let start = (0..n).find(|k| !like(put[*k].1, put[(*k + n - 1) % n].1)).unwrap_or(0);
    put.iter().find(|p| p.1.is_some())?;
    let mut out = Vec::new();
    let mut k = 0;
    while k < n {
        let first = put[(start + k) % n];
        let mut line = vec![first.0];
        let (mut sum, mut e) = (first.1.unwrap_or(0.0), k + 1);
        while e < n && like(first.1, put[(start + e) % n].1) {
            line.push(put[(start + e) % n].0);
            sum += put[(start + e) % n].1.unwrap_or(0.0);
            e += 1;
        }
        // on to where the next begins, and at last round to the first
        line.push(put[(start + e) % n].0);
        out.push((simplify(&line, g.cell * 0.2), first.1.map(|_| sum / (e - k) as f64)));
        k = e;
    }
    Some(out)
}

/// Thins cells down to lines one cell wide, taking them away from the outside in and never the
/// last link between two others, nor an end.
fn skeleton(g: &Grid, d: &[f64], cells: &[usize]) -> Vec<bool> {
    let mut on = vec![false; g.nx * g.ny];
    cells.iter().for_each(|c| on[*c] = true);
    let mut order = cells.to_vec();
    order.sort_by(|a, b| d[*a].total_cmp(&d[*b]).then(a.cmp(b)));
    loop {
        let mut gone = false;
        for &c in &order {
            if !on[c] {
                continue;
            }
            let a = around(g, c).map(|n| on[n]);
            let count = a.iter().filter(|x| **x).count();
            // groups the neighbours fall into without this cell, corners joining (even places
            // of the ring are beside the cell, odd ones diagonal)
            let links = (0..4).filter(|k| !a[2 * k] && (a[2 * k + 1] || a[(2 * k + 2) % 8])).count();
            let edge = (0..4).any(|k| !a[2 * k]);
            if count >= 2 && links == 1 && edge {
                on[c] = false;
                gone = true;
            }
        }
        if !gone {
            return on;
        }
    }
}

/// The eight cells round one, in a ring that starts beside it.
fn around(g: &Grid, c: usize) -> [usize; 8] {
    let nx = g.nx;
    [c + 1, c + nx + 1, c + nx, c + nx - 1, c - 1, c - nx - 1, c - nx, c - nx + 1]
}

/// Cell lines between ends and forks; closed ones start and end at the same cell.
fn trace(g: &Grid, on: &[bool], cells: &[usize]) -> Vec<Vec<usize>> {
    let next = |c: usize| -> Vec<usize> { around(g, c).into_iter().filter(|n| on[*n]).collect() };
    let all: Vec<usize> = cells.iter().copied().filter(|c| on[*c]).collect();
    let mut used: std::collections::HashSet<(usize, usize)> = Default::default();
    let mut seen: std::collections::HashSet<usize> = Default::default();
    let mut out = Vec::new();
    // from ends and forks first, then what is left is closed
    for closed in [false, true] {
        for &c in &all {
            let ns = next(c);
            if closed == (ns.len() != 2) || (closed && seen.contains(&c)) {
                continue;
            }
            seen.insert(c);
            if ns.is_empty() {
                out.push(vec![c]);
            }
            for n in ns {
                if !used.insert((c, n)) {
                    continue;
                }
                used.insert((n, c));
                let mut line = vec![c, n];
                let (mut prev, mut cur) = (c, n);
                loop {
                    seen.insert(cur);
                    let ahead = next(cur);
                    let Some(to) = (ahead.len() == 2 && cur != c).then(|| ahead.into_iter().find(|x| *x != prev)).flatten() else { break };
                    if !used.insert((cur, to)) {
                        break;
                    }
                    used.insert((to, cur));
                    line.push(to);
                    (prev, cur) = (cur, to);
                }
                out.push(line);
            }
        }
    }
    out
}

/// Lines down the middle of the thin cells of a region that starts `from` deep, each with its
/// width, and the places too thin for one.
pub(crate) fn lines(g: &Grid, d: &[f64], outline: &Outline, thin: &[usize], from: f64, w: f64) -> (Vec<(Vec<DVec2>, f64)>, Vec<DVec2>) {
    // between two lines that did not have to share, there is that much
    let least = if from > 0.0 { THREE - 2.0 - 1e-6 } else { NONE } * w;
    let on = skeleton(g, d, thin);
    let at = |c: usize| g.centre(c % g.nx, c / g.nx);
    let (mut out, mut none) = (Vec::new(), Vec::new());
    let all = trace(g, &on, thin);
    let forks = |c: usize| around(g, c).into_iter().filter(|n| on[*n]).count() > 2;
    for l in &all {
        // between the walls exactly, as cells are coarse
        let mut pts: Vec<(DVec2, Option<f64>)> = l.iter().map(|c| outline.between_walls(at(*c)).map_or((at(*c), None), |(p, t, _)| (p, Some(t - 2.0 * from)))).collect();
        // where there are no two walls (at an end) it is as wide as beside it
        let known: Vec<usize> = (0..pts.len()).filter(|k| pts[*k].1.is_some()).collect();
        for k in 0..pts.len() {
            if pts[k].1.is_none() {
                let near = known.iter().min_by_key(|n| n.abs_diff(k)).map(|n| pts[*n].1.unwrap());
                pts[k].1 = Some(near.unwrap_or(2.0 * (d[l[k]] - from)));
            }
        }
        let long: f64 = pts.windows(2).map(|p| (p[1].0 - p[0].0).length()).sum();
        let wide = pts.iter().map(|p| p.1.unwrap()).fold(0.0, f64::max);
        let (fork0, fork1) = (forks(l[0]), forks(l[l.len() - 1]));
        if (fork0 || fork1) && long < if fork0 && fork1 { g.cell * 3.0 } else { wide.max(w * 0.5) } {
            // a twig of the thinning, into a corner
            continue;
        }
        if long < wide && !fork0 && !fork1 {
            // a pin: a short line with what the pin holds
            if wide < least {
                none.extend(pts.iter().map(|p| p.0));
                continue;
            }
            let mid = pts.iter().map(|p| p.0).sum::<DVec2>() / pts.len() as f64;
            let along = (pts[pts.len() - 1].0 - pts[0].0).try_normalize().unwrap_or(DVec2::X);
            let half = (long + wide * PI / 4.0) / 2.0;
            out.push((vec![mid - along * half, mid + along * half], wide));
            continue;
        }
        // stretches of about one width
        let mut k = 0;
        while k + 1 < pts.len() {
            let first = pts[k].1.unwrap();
            let fits = |t: f64| (t < least) == (first < least) && (t - first).abs() < 0.1 * w;
            let mut e = k + 1;
            while e + 1 < pts.len() && fits(pts[e].1.unwrap()) {
                e += 1;
            }
            let part = &pts[k..=e];
            let width = part.iter().map(|p| p.1.unwrap()).sum::<f64>() / part.len() as f64;
            let line: Vec<DVec2> = part.iter().map(|p| p.0).collect();
            if width < least {
                none.extend(line);
            } else {
                out.push((simplify(&line, g.cell * 0.2), width.min(TWO * w)));
            }
            k = e;
        }
    }
    (out, none)
}

/// Runs of material too thin for the grid to see, by rows and by columns.
pub(crate) fn unseen(g: &Grid, segs: &[(DVec2, DVec2)]) -> Vec<DVec2> {
    let turned = Grid { o: DVec2::new(g.o.y, g.o.x), cell: g.cell, nx: g.ny, ny: g.nx };
    let flip: Vec<(DVec2, DVec2)> = segs.iter().map(|(a, b)| (a.yx(), b.yx())).collect();
    let mut out = Vec::new();
    for (g, segs, back) in [(g, segs, false), (&turned, &flip[..], true)] {
        runs(g, segs, |j, a, b| {
            if ((a - g.o.x) / g.cell - 0.5).ceil() > ((b - g.o.x) / g.cell - 0.5).floor() {
                let p = DVec2::new((a + b) / 2.0, g.o.y + (j as f64 + 0.5) * g.cell);
                out.push(if back { p.yx() } else { p });
            }
        });
    }
    out
}

/// Places near each other taken together: the middle and the length of each group that is at
/// least `least` long.
pub(crate) fn groups(places: &[DVec2], near: f64, least: f64) -> Vec<(DVec2, f64)> {
    let mut bins: BTreeMap<(i64, i64), (DVec2, DVec2)> = BTreeMap::new();
    for p in places {
        let b = bins.entry(((p.x / near).floor() as i64, (p.y / near).floor() as i64)).or_insert((*p, *p));
        *b = (b.0.min(*p), b.1.max(*p));
    }
    let mut out = Vec::new();
    while let Some((k, first)) = bins.pop_first() {
        let (mut lo, mut hi) = first;
        let mut todo = vec![k];
        while let Some((i, j)) = todo.pop() {
            for n in (-1..=1).flat_map(|a| (-1..=1).map(move |b| (i + a, j + b))) {
                if let Some((a, b)) = bins.remove(&n) {
                    (lo, hi) = (lo.min(a), hi.max(b));
                    todo.push(n);
                }
            }
        }
        if (hi - lo).length() >= least {
            out.push(((lo + hi) / 2.0, (hi - lo).length()));
        }
    }
    out
}
