//! What holds the first layer on the bed and gets the nozzle going: brim and skirt; and infill
//! that is not straight lines.

use super::*;

/// How far the skirt stays from what it goes round (mm).
const SKIRT_AWAY: f64 = 3.0;
/// The lines of a gyroid are 2.43 mm long in a square mm where it repeats every mm: the surface
/// itself has 3.0915 mm² in a cubic mm, and a cut through a surface that faces every way evenly
/// is a quarter of pi of that. (Measured in the test below.)
const GYROID: f64 = 2.43;

/// How far brim and skirt reach out from the part.
pub(crate) fn reach(s: &Settings) -> f64 {
    s.brim.max(0.0) + if s.skirt > 0 { SKIRT_AWAY + s.skirt as f64 * s.line_width } else { 0.0 }
}

/// The cells from which the rim of the grid can be reached without crossing `m`.
fn outside(g: &Grid, m: &Bits) -> Bits {
    let mut out = vec![0u64; m.len()];
    let rim = (0..g.nx).flat_map(|i| [g.idx(i, 0), g.idx(i, g.ny - 1)]).chain((0..g.ny).flat_map(|j| [g.idx(0, j), g.idx(g.nx - 1, j)]));
    let mut todo: Vec<usize> = rim.filter(|c| !bit(m, *c)).collect();
    todo.iter().for_each(|c| set(&mut out, *c));
    while let Some(c) = todo.pop() {
        let (i, j) = (c % g.nx, c / g.nx);
        let near = [(i > 0).then(|| c - 1), (i + 1 < g.nx).then(|| c + 1), (j > 0).then(|| c - g.nx), (j + 1 < g.ny).then(|| c + g.nx)];
        for n in near.into_iter().flatten() {
            if !bit(m, n) && !bit(&out, n) {
                set(&mut out, n);
                todo.push(n);
            }
        }
    }
    out
}

/// The skirt, then the brim from the outside in, round all that is on the first layer. Not in
/// its holes.
pub(crate) fn around(g: &Grid, first: &Bits, s: &Settings) -> Vec<Path> {
    let w = s.line_width;
    let mut levels: Vec<f64> = (0..s.skirt).rev().map(|k| s.brim.max(0.0) + SKIRT_AWAY + (k as f64 + 0.5) * w).collect();
    levels.extend((0..(s.brim / w).round().max(0.0) as usize).rev().map(|k| (k as f64 + 0.5) * w));
    if levels.is_empty() {
        return vec![];
    }
    let open = outside(g, first);
    let d = distance_inside(g, first, false);
    // not over the edge of the bed
    let room = |p: DVec2| p.x.min(p.y).min(s.bed[0] - p.x).min(s.bed[1] - p.y) - w / 2.0;
    let mut out = vec![];
    for level in levels {
        let val: Vec<f64> = (0..g.nx * g.ny).map(|c| if bit(&open, c) { (level - d[c]).min(room(g.centre(c % g.nx, c / g.nx))) } else { w }).collect();
        out.extend(contours(g, &val).into_iter().map(|pts| Path { kind: PathKind::Skirt, pts, closed: true, width: None }));
    }
    out
}

/// The cut through a gyroid at height `z`, where the region is, as dense as straight lines
/// `spacing` apart.
pub(crate) fn gyroid(g: &Grid, region: &Bits, z: f64, spacing: f64) -> Vec<Path> {
    if region.iter().all(|b| *b == 0) {
        return vec![];
    }
    let k = 2.0 * PI / (GYROID * spacing);
    let waves = |n: usize, o: f64| (0..n).map(|i| ((o + (i as f64 + 0.5) * g.cell) * k).sin_cos()).collect::<Vec<_>>();
    let (x, y, (sz, cz)) = (waves(g.nx, g.o.x), waves(g.ny, g.o.y), (z * k).sin_cos());
    let mut val = Vec::with_capacity(g.nx * g.ny);
    for (j, (sy, cy)) in y.iter().enumerate() {
        for (i, (sx, cx)) in x.iter().enumerate() {
            // (closed along the rim of the grid, where nothing is printed)
            let rim = i == 0 || j == 0 || i + 1 == g.nx || j + 1 == g.ny;
            val.push(if rim { -1.0 } else { sx * cy + sy * cz + sz * cx });
        }
    }
    let within = |p: &DVec2| {
        let q = (*p - g.o) / g.cell;
        bit(region, g.idx((q.x.max(0.0) as usize).min(g.nx - 1), (q.y.max(0.0) as usize).min(g.ny - 1)))
    };
    let mut out: Vec<Path> = vec![];
    for mut whole in contours_whole(g, &val) {
        let Some(at) = whole.iter().position(|p| !within(p)) else {
            out.push(Path { kind: PathKind::Infill, pts: simplify_closed(&whole, g.cell * 0.2), closed: true, width: None });
            continue;
        };
        // from a place outside on, so that no piece is cut where the list begins
        whole.rotate_left(at);
        for piece in whole.split(|p| !within(p)).filter(|p| p.len() > 1) {
            if piece.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() > 2.0 * g.cell {
                out.push(Path { kind: PathKind::Infill, pts: simplify(piece, g.cell * 0.2), closed: false, width: None });
            }
        }
    }
    in_turn(out)
}

/// Lines in the order of the shortest ways between them, turned round where that is nearer.
fn in_turn(mut left: Vec<Path>) -> Vec<Path> {
    let mut out: Vec<Path> = Vec::with_capacity(left.len());
    let end = |p: &Path| if p.closed { p.pts.first() } else { p.pts.last() }.copied().unwrap_or(DVec2::ZERO);
    while !left.is_empty() {
        let at = out.last().map_or(DVec2::ZERO, &end);
        let near = |p: &Path| p.pts.first().map_or(f64::INFINITY, |q| q.distance_squared(at)).min(end(p).distance_squared(at));
        let k = (0..left.len()).min_by(|a, b| near(&left[*a]).total_cmp(&near(&left[*b]))).unwrap_or(0);
        let mut p = left.swap_remove(k);
        if !p.closed && p.pts.first().is_some_and(|q| q.distance_squared(at) > end(&p).distance_squared(at)) {
            p.pts.reverse();
        }
        out.push(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(p: &Path) -> f64 {
        p.pts.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() + if p.closed { p.pts[0].distance(p.pts[p.pts.len() - 1]) } else { 0.0 }
    }

    /// A round disc or tube, 64 sides.
    fn tube(outer: f32, inner: f32, high: f32) -> TriMesh {
        let n = 64u32;
        let mut m = TriMesh { positions: vec![], indices: vec![] };
        for (r, z) in [(outer, 0.0), (outer, high), (inner, high), (inner, 0.0)] {
            m.positions.extend((0..n).map(|k| [r * (std::f32::consts::TAU * k as f32 / n as f32).cos(), r * (std::f32::consts::TAU * k as f32 / n as f32).sin(), z]));
        }
        for i in 0..4 {
            for k in 0..n {
                let (a, b, c, d) = (i * n + k, i * n + (k + 1) % n, (i + 1) % 4 * n + (k + 1) % n, (i + 1) % 4 * n + k);
                m.indices.extend([a, b, c, a, c, d]);
            }
        }
        m
    }

    #[test]
    fn a_brim_and_a_skirt_go_round_the_outside_only() {
        let s = Settings { brim: 3.6, skirt: 2, ..Settings::default() };
        let sl = slice(&tube(12.0, 7.0, 2.0), &s).unwrap();
        let mine: Vec<&Path> = sl.layers[0].paths.iter().filter(|p| p.kind == PathKind::Skirt).collect();
        // 8 lines of 0.45 mm, and the 2 of the skirt before them
        assert_eq!(mine.len(), 10);
        assert!(sl.layers[1..].iter().all(|l| l.paths.iter().all(|p| p.kind != PathKind::Skirt)));
        assert!(sl.layers[0].paths[..10].iter().all(|p| p.kind == PathKind::Skirt));
        let c = DVec2::new(110.0, 110.0);
        let r: Vec<f64> = mine.iter().map(|p| p.pts.iter().map(|q| q.distance(c)).sum::<f64>() / p.pts.len() as f64).collect();
        let want = [12.0 + 3.6 + 3.0 + 0.675, 12.0 + 3.6 + 3.0 + 0.225].into_iter().chain((0..8).rev().map(|k| 12.0 + 0.225 + 0.45 * k as f64));
        for (r, w) in r.iter().zip(want) {
            assert!((r - w).abs() < 0.08, "{r} for {w}");
        }
        // none asked for: as before
        let bare = slice(&tube(12.0, 7.0, 2.0), &Settings::default()).unwrap();
        assert!(bare.layers[0].paths.iter().all(|p| p.kind != PathKind::Skirt));
        // near the edge of the bed the lines stay on it; a part that has no room is still printed
        let tight = slice(&tube(12.0, 7.0, 1.0), &Settings { bed: [26.0, 26.0], ..s }).unwrap();
        assert!(tight.layers[0].paths.iter().flat_map(|p| &p.pts).all(|p| p.x.min(p.y) > 0.2 && p.x.max(p.y) < 25.8));
    }

    #[test]
    fn infill_of_every_pattern_is_as_dense_as_asked() {
        let block = tube(30.0, 0.001, 12.0);
        for pattern in [Pattern::Lines, Pattern::Grid, Pattern::Gyroid] {
            for density in [0.1, 0.25] {
                let s = Settings { pattern, infill_density: density, ..Settings::default() };
                let sl = slice(&block, &s).unwrap();
                // layers with infill only, and the room inside the walls
                let inner: Vec<&Layer> = sl.layers.iter().filter(|l| l.paths.iter().all(|p| p.kind != PathKind::SolidInfill)).collect();
                assert!(inner.len() > 40);
                let len: f64 = inner.iter().flat_map(|l| &l.paths).filter(|p| p.kind == PathKind::Infill).map(long).sum();
                let r = 30.0 - 1.75 * s.line_width;
                let got = len * s.line_width / (PI * r * r * inner.len() as f64);
                println!("{pattern:?} {density}: {got:.4}");
                assert!((got / density - 1.0).abs() < 0.06, "{pattern:?}: {got} for {density}");
                let out = inner.iter().flat_map(|l| &l.paths).filter(|p| p.kind == PathKind::Infill).flat_map(|p| &p.pts).map(|p| p.distance(DVec2::splat(110.0))).fold(0.0, f64::max);
                assert!(out < r + 0.1, "{out}");
            }
        }
    }

    /// Layers of a gyroid lie on those below. Where it is flat they cannot: of a surface that faces
    /// every way evenly, 3 % of the lines move on by more than 0.45 mm in a layer of 0.2 mm
    /// (those within 24 degrees of flat).
    #[test]
    fn a_gyroid_grows_from_layer_to_layer() {
        let g = Grid { o: DVec2::ZERO, cell: 0.1, nx: 400, ny: 400 };
        let all = vec![u64::MAX; (g.nx * g.ny).div_ceil(64)];
        let at = |z: f64| gyroid(&g, &all, z, 0.45 / 0.2).into_iter().flat_map(|p| p.pts).filter(|p| p.min_element() > 2.0 && p.max_element() < 38.0).collect::<Vec<_>>();
        let mut all_bad = vec![];
        for i in 0..28 {
            let (low, high) = (at(i as f64 * 0.2), at((i + 1) as f64 * 0.2));
            let far: Vec<f64> = high.iter().map(|p| low.iter().map(|q| q.distance(*p)).fold(f64::INFINITY, f64::min)).collect();
            let bad = far.iter().filter(|d| **d > 0.45).count() as f64 / far.len() as f64;
            all_bad.push(bad);
        }
        let mean = all_bad.iter().sum::<f64>() / all_bad.len() as f64;
        println!("on average {:.1} % of a layer moves on by more than a line", mean * 100.0);
        assert!(mean < 0.05, "{mean} {all_bad:?}");
    }
}
