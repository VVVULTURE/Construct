//! 2.5D milling: area clearing (roughing) at step-down levels, a finishing pass along the part's
//! walls, drilling of vertical round holes, and G-code for a 3-axis mill.
//!
//! The tool reaches down from above, so at each depth the part it must avoid is everything that
//! exists at that depth *or above it* (the shadow of all of it, seen from above). Tool-centre paths
//! are iso-lines of the distance from that region: radius + allowance for the first loop, then one
//! stepover further out each time until the stock is covered. The stock is the part's bounding box
//! plus a margin. Coordinates are the model's (mm); Z zero is the model's origin.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub diameter: f64,
    pub flutes: u32,
    /// Usable cutting length.
    pub flute_length: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MillSettings {
    pub tool: Tool,
    /// As a fraction of the tool diameter.
    pub stepover: f64,
    pub stepdown: f64,
    /// Material left on walls by roughing (mm).
    pub allowance: f64,
    pub finish: bool,
    pub spindle_rpm: f64,
    /// mm/min
    pub feed: f64,
    pub plunge_feed: f64,
    /// Rapid height above the stock top.
    pub clearance: f64,
    /// Stock beyond the part on each side (mm), and above its top.
    pub stock_margin: f64,
    pub stock_top: f64,
    /// Lowest cutting depth as a height (defaults to the part's bottom).
    pub bottom: Option<f64>,
    /// Drill vertical round holes of at most this diameter (0 = off).
    pub drill_max_diameter: f64,
    pub cell: f64,
}

impl Default for MillSettings {
    fn default() -> Self {
        MillSettings {
            tool: Tool { diameter: 6.0, flutes: 2, flute_length: 20.0 },
            stepover: 0.4,
            stepdown: 2.0,
            allowance: 0.3,
            finish: true,
            spindle_rpm: 12000.0,
            feed: 800.0,
            plunge_feed: 200.0,
            clearance: 5.0,
            stock_margin: 5.0,
            stock_top: 0.0,
            bottom: None,
            drill_max_diameter: 0.0,
            cell: 0.05,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveKind {
    Rough,
    Finish,
    Drill,
}

/// A cutting pass at one depth: the tool centre follows `pts` at height `z`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pass {
    pub kind: MoveKind,
    pub z: f64,
    pub pts: Vec<DVec2>,
    pub closed: bool,
    /// The end of the pass before this one, when the straight way from there to this one's start
    /// was found clear of the part at this depth: only from there may the tool stay down.
    pub from: Option<DVec2>,
}

#[derive(Debug, Clone)]
pub struct Toolpath {
    pub passes: Vec<Pass>,
    pub settings: MillSettings,
    pub stock_min: DVec3,
    pub stock_max: DVec3,
    /// Holes found for drilling: centre, diameter, bottom z.
    pub holes: Vec<(DVec2, f64, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MillStats {
    pub cutting_length: f64,
    pub rapid_length: f64,
    /// minutes at the programmed feeds (no acceleration)
    pub time_min: f64,
    /// The cutting by `MoveKind`, in its order.
    pub ops: [OpStats; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct OpStats {
    pub length: f64,
    pub time_min: f64,
}

impl MillStats {
    fn cut(&mut self, kind: MoveKind, length: f64, time: f64) {
        self.cutting_length += length;
        self.time_min += time;
        self.ops[kind as usize].length += length;
        self.ops[kind as usize].time_min += time;
    }
}

/// Vertical round holes: inner loops of a section that are circles, whose centre and size are
/// the same on the section near the top.
fn find_holes(g: &Grid, low: &Bits, high: &Bits, z_low: f64, max_d: f64) -> Vec<(DVec2, f64, f64)> {
    let d = distance_inside(g, low, true);
    let val: Vec<f64> = d.iter().map(|x| if *x > 0.0 { *x } else { -g.cell }).collect();
    let mut out = Vec::new();
    for lp in contours(g, &val) {
        if lp.len() < 8 {
            continue;
        }
        // signed area: holes run the other way round from outer boundaries
        let area: f64 = lp.iter().zip(lp.iter().cycle().skip(1)).map(|(a, b)| a.perp_dot(*b)).sum::<f64>() / 2.0;
        let c = lp.iter().copied().sum::<DVec2>() / lp.len() as f64;
        let r = lp.iter().map(|p| (*p - c).length()).sum::<f64>() / lp.len() as f64;
        let round = lp.iter().all(|p| ((*p - c).length() - r).abs() < 2.0 * g.cell + r * 0.02);
        // is the loop's centre empty (a hole) rather than material?
        let ci = ((c - g.o) / g.cell - 0.5).round();
        if ci.x < 0.0 || ci.y < 0.0 {
            continue;
        }
        let idx = g.idx(ci.x as usize, ci.y as usize);
        if !round || bit(low, idx) || bit(high, idx) || area.abs() < 1e-6 || 2.0 * r > max_d {
            continue;
        }
        out.push((c, 2.0 * r, z_low));
    }
    out
}

/// Adds to `m` what a convex shape covers, by the rule `rasterise` goes by.
fn cover(g: &Grid, shape: &[DVec2], m: &mut Bits) {
    let (lo, hi) = shape.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.y), b.max(p.y)));
    let row = |y: f64| (y - g.o.y) / g.cell - 0.5;
    let (j0, j1) = (row(lo).ceil().max(0.0), row(hi).floor().min(g.ny as f64 - 1.0));
    if j1 < j0 {
        return;
    }
    for j in j0 as usize..=j1 as usize {
        let y = g.o.y + (j as f64 + 0.5) * g.cell;
        let (mut x0, mut x1) = (f64::INFINITY, f64::NEG_INFINITY);
        for (k, a) in shape.iter().enumerate() {
            let b = shape[(k + 1) % shape.len()];
            let (a, b) = if a.y < b.y { (*a, b) } else { (b, *a) };
            if y >= a.y && y < b.y {
                let x = a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
                (x0, x1) = (x0.min(x), x1.max(x));
            }
        }
        let col = |x: f64| (x - g.o.x) / g.cell - 0.5;
        let (i0, i1) = (col(x0).ceil().max(0.0), col(x1).floor().min(g.nx as f64 - 1.0));
        if i0 <= i1 {
            (i0 as usize..=i1 as usize).for_each(|i| set(m, g.idx(i, j)));
        }
    }
}

/// Adds to `m` the shadow of the part's surface between two heights. With a section somewhere
/// between them that is the shadow of the part there: over any place the part's surface is
/// crossed between the two, or the part is there all the way.
fn shadow(g: &Grid, pos: &[DVec3], idx: &[u32], z0: f64, z1: f64, m: &mut Bits) {
    for t in idx.chunks_exact(3) {
        let mut shape: Vec<DVec3> = t.iter().map(|i| pos[*i as usize]).collect();
        if shape.iter().all(|p| p.z <= z0) || shape.iter().all(|p| p.z > z1) {
            continue;
        }
        for (at, up) in [(z0, 1.0), (z1, -1.0)] {
            let side = |p: &DVec3| (p.z - at) * up;
            let mut cut = Vec::with_capacity(5);
            for (k, a) in shape.iter().enumerate() {
                let b = &shape[(k + 1) % shape.len()];
                if side(a) >= 0.0 {
                    cut.push(*a);
                }
                if (side(a) > 0.0 && side(b) < 0.0) || (side(a) < 0.0 && side(b) > 0.0) {
                    cut.push(a.lerp(*b, (at - a.z) / (b.z - a.z)));
                }
            }
            shape = cut;
        }
        let flat: Vec<DVec2> = shape.iter().map(|p| p.truncate()).collect();
        if flat.len() > 2 {
            cover(g, &flat, m);
        }
    }
}

/// Whether the straight way between two places keeps `need` from the part, by the distances `d`.
fn way_is_clear(g: &Grid, d: &[f64], a: DVec2, b: DVec2, need: f64) -> bool {
    let n = ((b - a).length() / g.cell * 2.0).ceil().max(1.0) as usize;
    (0..=n).all(|k| {
        let c = (a.lerp(b, k as f64 / n as f64) - g.o) / g.cell - DVec2::splat(0.5);
        let (i, j) = (c.x.round(), c.y.round());
        i >= 0.0 && j >= 0.0 && (i as usize) < g.nx && (j as usize) < g.ny && d[g.idx(i as usize, j as usize)] >= need
    })
}

/// Notes for passes that follow each other on one level where the tool may stay down.
fn link(g: &Grid, d: &[f64], passes: &mut [Pass], need: f64, far: f64) {
    for k in 1..passes.len() {
        let (a, b) = (passes[k - 1].pts[0], passes[k].pts[0]);
        if (b - a).length() <= far && way_is_clear(g, d, a, b, need) {
            passes[k].from = Some(a);
        }
    }
}

/// Loops that clear a region from the open towards the part: at `first` from the part, by the
/// distances `d`, and every `so` further out, as far as `limit` is positive.
fn rings(g: &Grid, d: &[f64], limit: &[f64], first: f64, so: f64, r: f64) -> Vec<Vec<DVec2>> {
    let far = d.iter().zip(limit).filter(|(_, q)| **q > 0.0).map(|(x, _)| *x).fold(0.0, f64::max);
    let n = if far >= first { ((far - first) / so) as usize + 2 } else { 1 };
    let level = |k: usize| first + k as f64 * so;
    let at = |lvl: f64| -> Vec<f64> { d.iter().zip(limit).map(|(x, q)| (x - lvl).min(*q)).collect() };
    let mut out: Vec<Vec<Vec<DVec2>>> = (0..n).map(|k| contours(g, &at(level(k)))).collect();
    if so > r {
        // in the middle of a place more than a radius can be left between the last loop and the
        // furthest spot: such spots get a loop of their own, half a step in
        let mut on = vec![0u64; (g.nx * g.ny).div_ceil(64)];
        for c in 0..d.len() {
            let off = (d[c] - first) / so;
            // just past a loop's level, as only then there is a loop
            if limit[c] > 0.0 && off > 0.0 && ((off - off.floor()) * so <= 1.5 * g.cell || limit[c] <= 1.5 * g.cell) {
                set(&mut on, c);
            }
        }
        let away = distance_inside(g, &on, false);
        for (k, loops) in out.iter_mut().enumerate() {
            let val = at(level(k) + so / 2.0);
            let mut todo: Vec<usize> = (0..d.len()).filter(|c| val[*c] > 0.0 && away[*c] > r - 2.0 * g.cell && d[*c] < level(k + 1)).collect();
            if todo.is_empty() {
                continue;
            }
            let mut mine: Vec<f64> = val.iter().map(|v| v.min(-0.1 * g.cell)).collect();
            while let Some(c) = todo.pop() {
                if mine[c] > 0.0 || val[c] <= 0.0 {
                    continue;
                }
                mine[c] = val[c];
                let (i, j) = (c % g.nx, c / g.nx);
                todo.extend([(i > 0).then(|| c - 1), (i + 1 < g.nx).then(|| c + 1), (j > 0).then(|| c - g.nx), (j + 1 < g.ny).then(|| c + g.nx)].into_iter().flatten());
            }
            loops.splice(0..0, contours(g, &mine));
        }
    }
    out.into_iter().rev().flatten().collect()
}

/// Level faces that look up, by height: where each is seen from above, as triangles.
fn floors(pos: &[DVec3], idx: &[u32]) -> Vec<(f64, Vec<[DVec2; 3]>)> {
    let mut all: Vec<(f64, [DVec2; 3])> = idx
        .chunks_exact(3)
        .map(|t| [pos[t[0] as usize], pos[t[1] as usize], pos[t[2] as usize]])
        .filter(|t| (t[0].z - t[1].z).abs().max((t[0].z - t[2].z).abs()) < 1e-6 && (t[1] - t[0]).cross(t[2] - t[0]).z > 0.0)
        .map(|t| (t[0].z, t.map(|p| p.truncate())))
        .collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, Vec<[DVec2; 3]>)> = Vec::new();
    for (z, t) in all {
        match out.last_mut() {
            Some(l) if z - l.0 < 1e-3 => (l.0, _) = (z, l.1.push(t)),
            _ => out.push((z, vec![t])),
        }
    }
    out
}

/// Plans 2.5D toolpaths for a part.
pub fn plan(mesh: &TriMesh, s: &MillSettings) -> Result<Toolpath, String> {
    if mesh.indices.is_empty() {
        return Err("nothing to machine".into());
    }
    let t = &s.tool;
    if !(t.diameter > 0.0 && s.stepdown > 0.0 && s.stepover > 0.0 && s.stepover <= 1.0) {
        return Err("tool diameter and stepdown must be positive and stepover between 0 and 1".into());
    }
    let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = pos.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)));
    let r = t.diameter / 2.0;
    let top = hi.z + s.stock_top;
    let bottom = s.bottom.unwrap_or(lo.z);
    if top - bottom > t.flute_length {
        return Err(format!("the cut is {:.1} mm deep; the tool's flutes are {:.1} mm", top - bottom, t.flute_length));
    }
    let stock_min = DVec3::new(lo.x - s.stock_margin, lo.y - s.stock_margin, bottom);
    let stock_max = DVec3::new(hi.x + s.stock_margin, hi.y + s.stock_margin, top);
    // tool centres may run up to a radius outside the stock so its edges are cleaned
    let reach = DVec2::splat(r + s.cell * 2.0);
    let pad = 4.0 * s.cell + 1.0;
    let size = (stock_max - stock_min).truncate() + 2.0 * (reach + DVec2::splat(pad));
    let cell = s.cell.max((size.x * size.y / 4.0e6).sqrt());
    let g = Grid {
        o: stock_min.truncate() - reach - DVec2::splat(pad),
        cell,
        nx: (size.x / cell).ceil() as usize + 1,
        ny: (size.y / cell).ceil() as usize + 1,
    };
    // depth levels: equal steps no bigger than the stepdown, from just under the top to the bottom
    let n = ((top - bottom) / s.stepdown).ceil().max(1.0) as usize;
    let levels: Vec<f64> = (1..=n).map(|k| top - (top - bottom) * k as f64 / n as f64).collect();
    let section_at = |z: f64| -> Bits {
        let zc = z.clamp(lo.z + 1e-6, hi.z - 1e-6);
        let zc = if pos.iter().any(|p| (p.z - zc).abs() < 1e-9) { zc + 1e-7 } else { zc };
        rasterise(&g, &section(&pos, &mesh.indices, zc))
    };
    // the shadow of what is between each level and the one above, just over the level: the tool may
    // rest on a floor. A section alone misses whatever lies between two levels.
    let slabs: Vec<Bits> = par_map(levels.len(), |k| {
        let mut m = section_at(levels[k] + 1e-4);
        shadow(&g, &pos, &mesh.indices, levels[k] + 1e-4, if k == 0 { f64::INFINITY } else { levels[k - 1] + 1e-4 }, &mut m);
        m
    });
    // what the tool must avoid at each level: everything above it
    let mut keep_out: Vec<Bits> = Vec::with_capacity(levels.len());
    let mut acc = vec![0u64; slabs[0].len()];
    for slab in &slabs {
        for (a, b) in acc.iter_mut().zip(slab) {
            *a |= *b;
        }
        keep_out.push(acc.clone());
    }
    // cells inside the region the tool centre may visit (a rectangle)
    let (cmin, cmax) = (stock_min.truncate() - DVec2::splat(r), stock_max.truncate() + DVec2::splat(r));
    let rect: Vec<f64> = (0..g.nx * g.ny)
        .map(|c| {
            let p = g.centre(c % g.nx, c / g.nx);
            (p.x - cmin.x).min(cmax.x - p.x).min(p.y - cmin.y).min(cmax.y - p.y)
        })
        .collect();
    let so = s.stepover * t.diameter;
    let first = r + s.allowance;
    let floors = floors(&pos, &mesh.indices);
    // what is done at one height: the passes of roughing and finishing
    let work = |z: f64, d: &[f64], limit: &[f64]| -> (Vec<Pass>, Vec<Pass>) {
        let pass = |kind: MoveKind| move |pts: Vec<DVec2>| Pass { kind, z, pts, closed: true, from: None };
        let mut rough: Vec<Pass> = rings(&g, d, limit, first, so, r).into_iter().map(pass(MoveKind::Rough)).collect();
        link(&g, d, &mut rough, first - g.cell, 2.0 * t.diameter);
        let mut walls = Vec::new();
        if s.finish {
            // one finishing loop at the tool radius, at each level, after roughing
            let val: Vec<f64> = d.iter().zip(limit).map(|(x, q)| (x - r).min(*q)).collect();
            walls = contours(&g, &val).into_iter().map(pass(MoveKind::Finish)).collect();
            link(&g, d, &mut walls, r - g.cell, 2.0 * t.diameter);
        }
        (rough, walls)
    };
    let per_level = par_map(levels.len(), |k| {
        let over = if k == 0 { top } else { levels[k - 1] };
        let (mut rough, mut walls) = (Vec::new(), Vec::new());
        // floors between this level and the one above are cut at their own height: the level
        // above leaves them too high and this one goes round them
        for (z, tris) in floors.iter().rev().filter(|f| f.0 > levels[k] + 1e-3 && f.0 < over - 1e-3) {
            let mut floor = vec![0u64; slabs[0].len()];
            tris.iter().for_each(|t| cover(&g, t, &mut floor));
            let mut above = if k == 0 { vec![0u64; floor.len()] } else { keep_out[k - 1].clone() };
            above.iter_mut().zip(section_at(z + 1e-4)).for_each(|(a, b)| *a |= b);
            shadow(&g, &pos, &mesh.indices, z + 1e-4, if k == 0 { f64::INFINITY } else { over + 1e-4 }, &mut above);
            floor.iter_mut().zip(&above).for_each(|(f, a)| *f &= !a);
            if floor.iter().all(|w| *w == 0) {
                continue;
            }
            let to_floor = distance_inside(&g, &floor, false);
            // beside a wall the tool's middle may have to stay a whole radius off a narrow floor
            let limit: Vec<f64> = to_floor.iter().zip(&rect).map(|(f, q)| (r - f).min(*q)).collect();
            let (a, b) = work(*z, &distance_inside(&g, &above, false), &limit);
            rough.extend(a);
            walls.extend(b);
        }
        let (a, b) = work(levels[k], &distance_inside(&g, &keep_out[k], false), &rect);
        rough.extend(a);
        walls.extend(b);
        (rough, walls)
    });
    let (rough, walls): (Vec<_>, Vec<_>) = per_level.into_iter().unzip();
    let mut passes: Vec<Pass> = rough.into_iter().chain(walls).flatten().collect();
    let mut holes = Vec::new();
    if s.drill_max_diameter > 0.0 {
        let low = section_at(lo.z + 1e-3);
        let high = section_at(hi.z - 1e-3);
        holes = find_holes(&g, &low, &high, bottom, s.drill_max_diameter);
        for (c, _, zb) in &holes {
            passes.push(Pass { kind: MoveKind::Drill, z: *zb, pts: vec![*c], closed: false, from: None });
        }
    }
    Ok(Toolpath { passes, settings: s.clone(), stock_min, stock_max, holes })
}

/// Where the tool's centre has been, and how deep: at such a place nothing is left in its way.
#[derive(Default)]
struct Been(HashMap<(i64, i64), Vec<(DVec2, DVec2, f64)>>);

impl Been {
    /// What the programs' rounding to a thousandth can move a place by, and a little.
    const SAME: f64 = 0.003;

    fn cell(p: DVec2) -> (i64, i64) {
        (p.x.floor() as i64, p.y.floor() as i64)
    }
    fn went(&mut self, a: DVec2, b: DVec2, z: f64) {
        let n = ((b - a).length() * 2.0).ceil().max(1.0) as usize;
        let mut last = None;
        for k in 0..=n {
            let c = Self::cell(a.lerp(b, k as f64 / n as f64));
            if last.replace(c) != Some(c) {
                self.0.entry(c).or_default().push((a, b, z));
            }
        }
    }
    fn depth(&self, p: DVec2) -> Option<f64> {
        let (i, j) = Self::cell(p);
        let near = (-1..=1).flat_map(|a| (-1..=1).map(move |b| (i + a, j + b))).filter_map(|c| self.0.get(&c)).flatten();
        near.filter(|(a, b, _)| {
            let d = *b - *a;
            let t = ((p - *a).dot(d) / d.length_squared().max(1e-18)).clamp(0.0, 1.0);
            (*a + d * t - p).length() <= Self::SAME
        })
        .map(|w| w.2)
        .min_by(f64::total_cmp)
    }
}

/// G-code (Fanuc/GRBL style, metric, absolute) for a toolpath.
pub fn mill_gcode(tp: &Toolpath) -> (String, MillStats) {
    let s = &tp.settings;
    let mut o = String::new();
    let mut st = MillStats::default();
    let safe = tp.stock_max.z + s.clearance;
    let _ = writeln!(o, "(generated by Construct {})", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(
        o,
        "(tool: {} mm {}-flute end mill; stock {:.2} x {:.2} x {:.2} mm; Z0 = model origin)",
        s.tool.diameter,
        s.tool.flutes,
        tp.stock_max.x - tp.stock_min.x,
        tp.stock_max.y - tp.stock_min.y,
        tp.stock_max.z - tp.stock_min.z
    );
    let _ = writeln!(o, "G21 G90 G17 G94\nG0 Z{safe:.3}\nM3 S{:.0}\nG4 P2", s.spindle_rpm);
    let mut at = DVec3::new(tp.stock_min.x, tp.stock_min.y, safe);
    let mut drilling = false;
    let mut been = Been::default();
    for p in &tp.passes {
        let Some(&first) = p.pts.first() else { continue };
        if p.kind == MoveKind::Drill {
            if !drilling {
                let _ = writeln!(o, "(drilling: peck holes with a {} mm tool)", s.tool.diameter);
                drilling = true;
            }
            let _ = writeln!(o, "G0 Z{safe:.3}\nG0 X{:.3} Y{:.3}", first.x, first.y);
            let _ = writeln!(o, "G83 X{:.3} Y{:.3} Z{:.3} R{:.3} Q{:.3} F{:.0}\nG80", first.x, first.y, p.z, tp.stock_max.z + 1.0, s.stepdown, s.plunge_feed);
            st.rapid_length += (first - at.truncate()).length();
            st.cut(p.kind, tp.stock_max.z - p.z, (tp.stock_max.z - p.z) * 2.0 / s.plunge_feed);
            at = DVec3::new(first.x, first.y, safe);
            continue;
        }
        let start = DVec3::new(first.x, first.y, p.z);
        // stay down only where the plan found the way clear, from the very place it looked from
        let hop = (start - at).truncate().length();
        if (at.z - p.z).abs() < 1e-9 && p.from.is_some_and(|f| (f - at.truncate()).length() < 1e-9) {
            let _ = writeln!(o, "G1 X{:.3} Y{:.3} F{:.0}", start.x, start.y, s.feed);
            st.cut(p.kind, hop, hop / s.feed);
        } else {
            let up = safe - at.z;
            // rapids end above the stock, or above where the tool has been at this very place:
            // from there on there may be material in the way
            let down = been.depth(first).map_or(f64::INFINITY, |z| z.max(p.z) + 1.0).min(tp.stock_max.z + 1.0).min(safe);
            let _ = writeln!(o, "G0 Z{safe:.3}\nG0 X{:.3} Y{:.3}\nG0 Z{down:.3}", start.x, start.y);
            let _ = writeln!(o, "G1 Z{:.3} F{:.0}", p.z, s.plunge_feed);
            st.rapid_length += up.max(0.0) + hop + (safe - down);
            st.cut(p.kind, down - p.z, (down - p.z) / s.plunge_feed);
        }
        at = start;
        let mut pts: Vec<DVec2> = p.pts[1..].to_vec();
        if p.closed {
            pts.push(first);
        }
        let mut f_set = false;
        for q in pts {
            let len = (q - at.truncate()).length();
            if len < 1e-6 {
                continue;
            }
            if f_set {
                let _ = writeln!(o, "G1 X{:.3} Y{:.3}", q.x, q.y);
            } else {
                let _ = writeln!(o, "G1 X{:.3} Y{:.3} F{:.0}", q.x, q.y, s.feed);
                f_set = true;
            }
            st.cut(p.kind, len, len / s.feed);
            been.went(at.truncate(), q, p.z);
            at = DVec3::new(q.x, q.y, p.z);
        }
    }
    let _ = writeln!(o, "G0 Z{safe:.3}\nM5\nM30");
    let _ = writeln!(o, "(cutting {:.0} mm, rapids {:.0} mm, about {:.1} min)", st.cutting_length, st.rapid_length, st.time_min);
    (o, st)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CutSettings {
    pub kerf: f64,
    /// mm/min
    pub feed: f64,
    /// Section height (mm); defaults to just above the part's bottom.
    pub z: Option<f64>,
    /// Power for M3/M4 (S word).
    pub power: f64,
    /// Lead-in pierce dwell (s).
    pub pierce: f64,
    pub cell: f64,
}

impl Default for CutSettings {
    fn default() -> Self {
        CutSettings { kerf: 0.2, feed: 1200.0, z: None, power: 1000.0, pierce: 0.2, cell: 0.02 }
    }
}

/// The part's outline at one height, to measure from.
struct Outline<'a> {
    segs: &'a [(DVec2, DVec2)],
    near: HashMap<(i64, i64), Vec<u32>>,
    /// The pieces that pass each millimetre or so of y.
    rows: HashMap<i64, Vec<u32>>,
    cell: f64,
}

impl Outline<'_> {
    /// For places up to `reach` from the outline.
    fn new(segs: &[(DVec2, DVec2)], reach: f64) -> Outline<'_> {
        let cell = reach.max(1.0);
        let mut near: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let mut rows: HashMap<i64, Vec<u32>> = HashMap::new();
        let at = |v: f64| (v / cell).floor() as i64;
        for (k, (a, b)) in segs.iter().enumerate() {
            let (lo, hi) = (a.min(*b) - DVec2::splat(reach), a.max(*b) + DVec2::splat(reach));
            (at(a.y.min(b.y))..=at(a.y.max(b.y))).for_each(|j| rows.entry(j).or_default().push(k as u32));
            for j in at(lo.y)..=at(hi.y) {
                for i in at(lo.x)..=at(hi.x) {
                    // a long slanted line passes most of its box by
                    let mid = DVec2::new((i as f64 + 0.5) * cell, (j as f64 + 0.5) * cell);
                    if (Self::on(a, b, mid) - mid).length() <= reach + cell * 0.75 {
                        near.entry((i, j)).or_default().push(k as u32);
                    }
                }
            }
        }
        Outline { segs, near, rows, cell }
    }
    /// Whether a place is in the material, by the rule `rasterise` goes by.
    fn holds(&self, p: DVec2) -> bool {
        let row = self.rows.get(&((p.y / self.cell).floor() as i64));
        let left = row.into_iter().flatten().filter(|k| {
            let (a, b) = self.segs[**k as usize];
            (a.y <= p.y) != (b.y <= p.y) && a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) < p.x
        });
        left.count() % 2 == 1
    }
    fn on(a: &DVec2, b: &DVec2, p: DVec2) -> DVec2 {
        let d = *b - *a;
        *a + d * ((p - *a).dot(d) / d.length_squared().max(1e-24)).clamp(0.0, 1.0)
    }
    /// The place `level` off the outline on its free side, straight across from `p`. A place taken
    /// from a coarse grid may itself lie a little inside.
    fn beside(&self, p: DVec2, level: f64) -> Option<DVec2> {
        let mut at = self.across(p, level)?;
        // in a corner, right for one side may be too near the other
        for _ in 0..20 {
            let next = self.across(at, level)?;
            let moved = (next - at).length();
            at = next;
            if moved < 1e-4 {
                break;
            }
        }
        Some(at)
    }
    fn across(&self, p: DVec2, level: f64) -> Option<DVec2> {
        let list = self.near.get(&((p.x / self.cell).floor() as i64, (p.y / self.cell).floor() as i64))?;
        let q = list.iter().map(|k| Self::on(&self.segs[*k as usize].0, &self.segs[*k as usize].1, p)).min_by(|a, b| (*a - p).length_squared().total_cmp(&(*b - p).length_squared()))?;
        let away = (p - q).try_normalize()?;
        Some(q + if self.holds(p) { -away } else { away } * level)
    }
    /// A loop from a grid, put at exactly `level` from the outline, to within `tol`.
    fn exact(&self, rough: &[DVec2], level: f64, tol: f64) -> Vec<DVec2> {
        let put: Vec<DVec2> = rough.iter().map(|p| self.beside(*p, level).unwrap_or(*p)).collect();
        let mut out = Vec::with_capacity(put.len());
        for (k, a) in put.iter().enumerate() {
            out.push(*a);
            self.between(*a, put[(k + 1) % put.len()], level, tol, 24, &mut out);
        }
        simplify_closed(&out, tol / 2.0)
    }
    fn between(&self, a: DVec2, b: DVec2, level: f64, tol: f64, depth: u32, out: &mut Vec<DVec2>) {
        let m = (a + b) / 2.0;
        let Some(q) = self.beside(m, level).filter(|q| depth > 0 && (b - a).length() > tol && (*q - m).length() > tol / 2.0) else { return };
        self.between(a, q, level, tol, depth - 1, out);
        out.push(q);
        self.between(q, b, level, tol, depth - 1, out);
    }
}

/// 2D profile cutting (laser, waterjet, plasma): the outline of the part's section at `z`,
/// offset outwards by half the kerf (and into holes), holes first, then outer boundaries.
/// Returns the G-code and the cut length.
pub fn profile_cut(mesh: &TriMesh, s: &CutSettings) -> Result<(Vec<Vec<DVec2>>, String, f64), String> {
    if mesh.indices.is_empty() {
        return Err("nothing to cut".into());
    }
    let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = pos.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)));
    let z = s.z.unwrap_or(lo.z + 1e-3).clamp(lo.z + 1e-6, hi.z - 1e-6);
    let pad = s.kerf + 1.0;
    let size = (hi - lo).truncate() + DVec2::splat(2.0 * pad);
    let cell = s.cell.max((size.x * size.y / 4.0e6).sqrt());
    let g = Grid { o: lo.truncate() - DVec2::splat(pad), cell, nx: (size.x / cell).ceil() as usize + 1, ny: (size.y / cell).ceil() as usize + 1 };
    let outline = section(&pos, &mesh.indices, z);
    let m = rasterise(&g, &outline);
    let d = distance_inside(&g, &m, false);
    let level = s.kerf / 2.0;
    // cells inside the part get a negative value so the iso-line wraps the material
    let val: Vec<f64> = (0..d.len()).map(|c| if bit(&m, c) { -level - g.cell } else { d[c] - level }).collect();
    // the grid says which loops there are; where they go is measured from the outline itself, as
    // the cells of a large plate are far coarser than a cut
    let true_line = Outline::new(&outline, level + 3.0 * g.cell);
    let mut loops: Vec<Vec<DVec2>> = contours_whole(&g, &val).iter().map(|l| true_line.exact(l, level, 0.005)).collect();
    // holes first: a loop is a hole when its centre side holds no material... use area order:
    // inner loops are smaller than the loop that encloses them, so cut small to large
    let area = |l: &Vec<DVec2>| l.iter().zip(l.iter().cycle().skip(1)).map(|(a, b)| a.perp_dot(*b)).sum::<f64>().abs() / 2.0;
    loops.sort_by(|a, b| area(a).partial_cmp(&area(b)).unwrap());
    let mut o = String::new();
    let _ = writeln!(o, "(generated by Construct {}: profile cut, kerf {} mm)", env!("CARGO_PKG_VERSION"), s.kerf);
    o += "G21 G90 G17 G94\n";
    let mut len = 0.0;
    for l in &loops {
        let _ = writeln!(o, "G0 X{:.3} Y{:.3}\nM3 S{:.0}\nG4 P{:.2}", l[0].x, l[0].y, s.power, s.pierce);
        for (i, q) in l.iter().chain(std::iter::once(&l[0])).enumerate().skip(1) {
            len += (*q - l[i - 1]).length();
            if i == 1 {
                let _ = writeln!(o, "G1 X{:.3} Y{:.3} F{:.0}", q.x, q.y, s.feed);
            } else {
                let _ = writeln!(o, "G1 X{:.3} Y{:.3}", q.x, q.y);
            }
        }
        o += "M5\n";
    }
    let _ = writeln!(o, "M30\n(cut length {:.0} mm, about {:.1} min)", len, len / s.feed);
    Ok((loops, o, len))
}

/// What cutting the stock along a toolpath leaves, on a height grid seen from above.
#[derive(Debug, Clone)]
pub struct Simulation {
    pub origin: DVec2,
    pub cell: f64,
    pub dims: [usize; 2],
    /// Stock height left in each cell (row-major, x fastest).
    pub stock: Vec<f64>,
    /// The part's top surface in each cell; `NEG_INFINITY` where there is no part.
    pub part: Vec<f64>,
    pub removed_volume: f64,
    /// Deepest cut below the part's surface (mm); 0 when nothing is gouged.
    pub max_gouge: f64,
    pub gouged_cells: usize,
    /// Material left above the part's surface: the most anywhere, and the mean over the part.
    pub max_rest: f64,
    pub mean_rest: f64,
    /// Material left where this cutter could have taken it away: the most anywhere (mm), and all
    /// of it (mm³). Not counted is what no cutter of its size gets at, such as inner corners.
    pub max_uncut: f64,
    pub uncut_volume: f64,
    /// Rapid moves into material.
    pub crashes: Vec<Crash>,
    /// The line that cut deepest into the part, counted from 1.
    pub gouged_by: Option<(usize, String)>,
}

/// A rapid move into material.
#[derive(Debug, Clone, PartialEq)]
pub struct Crash {
    /// The line of the program, counted from 1.
    pub line: usize,
    pub text: String,
    /// How deep into the material.
    pub depth: f64,
}

impl Simulation {
    /// Why this program must not be run, if so.
    pub fn fault(&self) -> Option<String> {
        if let Some(c) = self.crashes.iter().max_by(|a, b| a.depth.total_cmp(&b.depth)) {
            return Some(format!("line {} ({}) is a rapid move {:.2} mm deep into the material", c.line, c.text, c.depth));
        }
        self.gouged_by.as_ref().map(|(n, t)| format!("line {n} ({t}) cuts {:.2} mm into the part", self.max_gouge))
    }
}

/// The highest value within `r` cells of each, or the lowest with `low`; beyond the grid it is `or`.
fn spread(v: &[f64], nx: usize, ny: usize, r: f64, low: bool, or: f64) -> Vec<f64> {
    let sign = if low { -1.0 } else { 1.0 };
    let n = r as isize;
    // row by row: how far a disc reaches sideways that many rows off
    let rows: Vec<(isize, usize)> = (-n..=n).map(|j| (j, (r * r - (j * j) as f64).sqrt() as usize)).collect();
    let line = |j: usize| -> Vec<f64> {
        let mut out = vec![f64::NEG_INFINITY; nx];
        for (dj, w) in &rows {
            let k = j as isize + dj;
            if k < 0 || k >= ny as isize {
                out.iter_mut().for_each(|o| *o = o.max(or * sign));
                continue;
            }
            let row = &v[k as usize * nx..][..nx];
            // the highest in a window that slides along the row
            let mut best: std::collections::VecDeque<usize> = Default::default();
            for i in 0..nx + w {
                if i < nx {
                    while best.back().is_some_and(|b| row[*b] * sign <= row[i] * sign) {
                        best.pop_back();
                    }
                    best.push_back(i);
                }
                if i < *w {
                    continue;
                }
                let at = i - w;
                while best.front().is_some_and(|b| b + w < at) {
                    best.pop_front();
                }
                let mut most = best.front().map_or(f64::NEG_INFINITY, |b| row[*b] * sign);
                if at < *w || at + w >= nx {
                    most = most.max(or * sign);
                }
                out[at] = out[at].max(most);
            }
        }
        out.iter_mut().for_each(|o| *o *= sign);
        out
    };
    par_map(ny, line).concat()
}

/// Simulates a flat end mill (and drills) following the G-code of `tp` through a block of
/// stock; see [`read_back`].
pub fn simulate(mesh: &TriMesh, tp: &Toolpath, cell: f64, side_tolerance: f64) -> Result<Simulation, String> {
    read_back(mesh, tp, &mill_gcode(tp).0, cell, side_tolerance)
}

/// The cells and tolerance a program is checked with before it is written.
pub fn check(mesh: &TriMesh, tp: &Toolpath, code: &str) -> Result<Simulation, String> {
    let s = &tp.settings;
    read_back(mesh, tp, code, (s.tool.diameter / 30.0).max(0.05), 2.0 * s.cell)
}

/// Follows a program as the machine would, rapid moves and all, with a flat end mill (and
/// drills) through the stock of `tp`, and compares what is left with the part. 3-axis, top-down:
/// undercuts are out of reach anyway.
/// Cuts within `side_tolerance` of a wall (the planner's own accuracy, about two of its cells)
/// are not counted as gouges; cuts into floors and tops are, at any depth.
pub fn read_back(mesh: &TriMesh, tp: &Toolpath, code: &str, cell: f64, side_tolerance: f64) -> Result<Simulation, String> {
    if !(cell > 0.0) {
        return Err("the simulation cell must be positive".into());
    }
    let lo = DVec2::new(tp.stock_min.x, tp.stock_min.y);
    let size = DVec2::new(tp.stock_max.x, tp.stock_max.y) - lo;
    let nx = (size.x / cell).ceil() as usize;
    let ny = (size.y / cell).ceil() as usize;
    if nx * ny > 40_000_000 {
        return Err("the stock is too large for this cell size; use a coarser cell".into());
    }
    let top = tp.stock_max.z;
    let mut stock = vec![top; nx * ny];
    let centre = |i: usize, j: usize| lo + DVec2::new((i as f64 + 0.5) * cell, (j as f64 + 0.5) * cell);
    // the part's top surface: highest triangle over each cell centre
    let mut part = vec![f64::NEG_INFINITY; nx * ny];
    for t in mesh.indices.chunks_exact(3) {
        let v = |k: usize| {
            let p = mesh.positions[t[k] as usize];
            DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
        };
        let (a, b, c) = (v(0), v(1), v(2));
        let (a2, b2, c2) = (a.truncate(), b.truncate(), c.truncate());
        let den = (b2 - a2).perp_dot(c2 - a2);
        if den.abs() < 1e-12 {
            continue; // vertical triangles add nothing seen from above
        }
        let mn = a2.min(b2).min(c2);
        let mx = a2.max(b2).max(c2);
        let i0 = (((mn.x - lo.x) / cell - 0.5).floor().max(0.0)) as usize;
        let i1 = ((((mx.x - lo.x) / cell - 0.5).ceil()).max(0.0) as usize).min(nx.saturating_sub(1));
        let j0 = (((mn.y - lo.y) / cell - 0.5).floor().max(0.0)) as usize;
        let j1 = ((((mx.y - lo.y) / cell - 0.5).ceil()).max(0.0) as usize).min(ny.saturating_sub(1));
        for j in j0..=j1 {
            for i in i0..=i1 {
                let q = centre(i, j);
                let w1 = (q - a2).perp_dot(c2 - a2) / den;
                let w2 = (b2 - a2).perp_dot(q - a2) / den;
                let w0 = 1.0 - w1 - w2;
                if w0 >= -1e-9 && w1 >= -1e-9 && w2 >= -1e-9 {
                    let z = w0 * a.z + w1 * b.z + w2 * c.z;
                    let k = j * nx + i;
                    if z > part[k] {
                        part[k] = z;
                    }
                }
            }
        }
    }
    // every cell within the cutter's radius of the way goes down to the cutter's end; the line
    // that did it is kept. Gives how much stood in the way at most.
    let mut by = vec![0u32; nx * ny];
    let mut cut = |p: DVec3, q: DVec3, r: f64, line: u32| -> f64 {
        let (a, d) = (p.truncate(), (q - p).truncate());
        let mn = a.min(a + d) - DVec2::splat(r);
        let mx = a.max(a + d) + DVec2::splat(r);
        if p.z.min(q.z) >= top || mx.x < lo.x || mx.y < lo.y {
            return 0.0;
        }
        let i0 = (((mn.x - lo.x) / cell - 0.5).floor().max(0.0)) as usize;
        let i1 = ((((mx.x - lo.x) / cell - 0.5).ceil()).max(0.0) as usize).min(nx.saturating_sub(1));
        let j0 = (((mn.y - lo.y) / cell - 0.5).floor().max(0.0)) as usize;
        let j1 = ((((mx.y - lo.y) / cell - 0.5).ceil()).max(0.0) as usize).min(ny.saturating_sub(1));
        let l2 = d.length_squared();
        let mut most = 0.0f64;
        for j in j0..=j1 {
            for i in i0..=i1 {
                let c = centre(i, j);
                let t = if l2 > 0.0 { ((c - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                if (a + d * t - c).length_squared() <= r * r {
                    // straight down or up it is the lower end that counts
                    let z = if l2 > 0.0 { p.z + (q.z - p.z) * t } else { p.z.min(q.z) };
                    let k = j * nx + i;
                    if z < stock[k] {
                        most = most.max(stock[k] - z);
                        (stock[k], by[k]) = (z, line);
                    }
                }
            }
        }
        most
    };
    let r_tool = tp.settings.tool.diameter / 2.0;
    let mut crashes = Vec::new();
    let mut at = DVec3::new(tp.stock_min.x, tp.stock_min.y, f64::INFINITY);
    let mut rapid = true;
    for (n, text) in code.lines().enumerate() {
        let line = n as u32 + 1;
        let mut words = String::new();
        let mut depth = 0;
        for c in text.chars() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                ';' if depth == 0 => break,
                _ if depth == 0 => words.push(c),
                _ => {}
            }
        }
        let (mut to, mut moves, mut peck, mut from) = (at, false, false, None);
        for w in words.split_whitespace() {
            let Some(letter) = w.chars().next().filter(|c| c.is_ascii_uppercase() && *c != 'O') else { continue };
            let v: f64 = w[1..].parse().map_err(|_| format!("line {line} ({text}) cannot be read"))?;
            match letter {
                'G' if v == 0.0 || v == 1.0 => rapid = v == 0.0,
                'G' if v == 83.0 => peck = true,
                // what changes nothing about the way: units, absolute, plane, feed, dwell, path
                // blending, tool length, end of a cycle
                'G' if [21.0, 90.0, 17.0, 94.0, 4.0, 64.0, 43.0, 80.0].contains(&v) => {}
                'G' => return Err(format!("line {line} ({text}): G{v} is not known here, so the program cannot be checked")),
                'X' => (to.x, moves) = (v, true),
                'Y' => (to.y, moves) = (v, true),
                'Z' => (to.z, moves) = (v, true),
                'R' if peck => from = Some(v),
                _ => {}
            }
        }
        if !moves {
            continue;
        }
        let mut quick = |p: DVec3, q: DVec3| {
            // rounding to a thousandth is no crash
            let deep = cut(p, q, r_tool - 0.005, line);
            if deep > 0.003 {
                crashes.push(Crash { line: line as usize, text: text.trim().into(), depth: deep });
            }
        };
        if peck {
            let start = DVec3::new(to.x, to.y, from.unwrap_or(at.z));
            quick(at, to.with_z(at.z));
            quick(to.with_z(at.z), start);
            // a hole is taken to be drilled with a drill of its size
            let r = tp.holes.iter().find(|h| (h.0 - to.truncate()).length() < 2e-3).map_or(r_tool, |h| h.1 / 2.0);
            cut(start, to, r, line);
            at = start;
            continue;
        }
        if rapid {
            quick(at, to);
        } else {
            cut(at, to, r_tool, line);
        }
        at = to;
    }
    // the part as checked for gouges: shrunk sideways by the tolerance (each cell takes the
    // lowest part height around it)
    let reach = (side_tolerance.max(0.0) / cell).ceil() as isize;
    let mut checked = part.clone();
    if reach > 0 {
        let mut tmp = part.clone();
        for j in 0..ny {
            for i in 0..nx {
                let mut m = f64::INFINITY;
                for di in -reach..=reach {
                    let ii = i as isize + di;
                    m = m.min(if ii < 0 || ii >= nx as isize { f64::NEG_INFINITY } else { part[j * nx + ii as usize] });
                }
                tmp[j * nx + i] = m;
            }
        }
        for j in 0..ny {
            for i in 0..nx {
                let mut m = f64::INFINITY;
                for dj in -reach..=reach {
                    let jj = j as isize + dj;
                    m = m.min(if jj < 0 || jj >= ny as isize { f64::NEG_INFINITY } else { tmp[jj as usize * nx + i] });
                }
                checked[j * nx + i] = m;
            }
        }
    }
    let area = cell * cell;
    let removed_volume = stock.iter().map(|h| (top - h) * area).sum();
    let tol = 1e-6;
    let mut worst = None;
    let (mut max_gouge, mut gouged_cells, mut max_rest, mut sum_rest, mut part_cells) = (0.0f64, 0usize, 0.0f64, 0.0, 0usize);
    for k in 0..stock.len() {
        // gouges against the part shrunk by the side tolerance; material left against the part
        // as it is
        if checked[k] > f64::NEG_INFINITY && stock[k] - checked[k] < -tol {
            gouged_cells += 1;
            if checked[k] - stock[k] > max_gouge {
                (max_gouge, worst) = (checked[k] - stock[k], Some(by[k] as usize));
            }
        }
        if part[k] > f64::NEG_INFINITY {
            part_cells += 1;
            let d = (stock[k] - part[k]).max(0.0);
            max_rest = max_rest.max(d);
            sum_rest += d;
        }
    }
    // the lowest this cutter can stand over each place, in gaps it fits with a little to spare,
    // against what is left; walls are as good as the planner's own accuracy
    let floor = tp.stock_min.z;
    let solid: Vec<f64> = part.iter().map(|p| p.max(floor)).collect();
    let spare = side_tolerance.max(0.0) / cell + 1.5;
    let stand = spread(&solid, nx, ny, r_tool / cell + spare, false, floor);
    let best = spread(&spread(&stand, nx, ny, r_tool / cell, true, floor), nx, ny, spare + 1.0, false, floor);
    let over = stock.iter().zip(&best).map(|(s, b)| s - b).filter(|d| *d > 0.01);
    let (max_uncut, uncut_volume) = over.fold((0.0f64, 0.0), |(m, v), d| (m.max(d), v + d * area));
    Ok(Simulation {
        origin: lo,
        cell,
        dims: [nx, ny],
        stock,
        part,
        removed_volume,
        max_gouge,
        gouged_cells,
        max_rest,
        mean_rest: if part_cells > 0 { sum_rest / part_cells as f64 } else { 0.0 },
        max_uncut,
        uncut_volume,
        crashes,
        gouged_by: worst.and_then(|n| Some((n, code.lines().nth(n.checked_sub(1)?)?.trim().to_string()))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxm(lo: [f32; 3], hi: [f32; 3]) -> TriMesh {
        let p = |x: usize, y: usize, z: usize| [if x == 0 { lo[0] } else { hi[0] }, if y == 0 { lo[1] } else { hi[1] }, if z == 0 { lo[2] } else { hi[2] }];
        let positions = vec![p(0, 0, 0), p(1, 0, 0), p(1, 1, 0), p(0, 1, 0), p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)];
        let indices = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        TriMesh { positions, indices }
    }

    fn join(mut a: TriMesh, b: TriMesh) -> TriMesh {
        let base = a.positions.len() as u32;
        a.positions.extend(b.positions);
        a.indices.extend(b.indices.iter().map(|i| i + base));
        a
    }

    /// A 40×40 block, 10 tall, with a 20×20 pocket 5 deep in its top: built as a 5 mm floor
    /// slab plus four wall blocks.
    fn pocket_block() -> TriMesh {
        let mut m = boxm([-20., -20., 0.], [20., 20., 5.]);
        for (a, b) in [([-20., -20.], [20., -10.]), ([-20., 10.], [20., 20.]), ([-20., -10.], [-10., 10.]), ([10., -10.], [20., 10.])] {
            m = join(m, boxm([a[0], a[1], 5.], [b[0], b[1], 10.]));
        }
        m
    }

    /// Distance from a point to the material of the pocket block at height z.
    fn dist_to_part(p: DVec2, z: f64) -> f64 {
        let outer = {
            let q = DVec2::new(p.x.abs() - 20.0, p.y.abs() - 20.0);
            q.max(DVec2::ZERO).length() + q.x.max(q.y).min(0.0)
        };
        if z < 5.0 {
            return outer.max(0.0);
        }
        // the ring between the 40 and 20 squares
        let inner = 10.0 - p.x.abs().max(p.y.abs());
        if inner > 0.0 { inner } else { outer.max(0.0) }
    }

    /// Every rapid of the G-code as a machine reads it stays above the stock or goes where the tool
    /// has been, with the settings one starts with too, and steps larger than the way left above
    /// a pass.
    #[test]
    fn rapids_meet_no_material() {
        for (stepdown, clearance) in [(2.0, MillSettings::default().clearance), (5.0, 3.0), (0.5, 0.5)] {
            let s = MillSettings { stepdown, clearance, ..MillSettings::default() };
            let tp = plan(&pocket_block(), &s).unwrap();
            let (g, _) = mill_gcode(&tp);
            let sim = check(&pocket_block(), &tp, &g).unwrap();
            assert_eq!((sim.fault(), sim.crashes.len()), (None, 0));
            let (mut z, mut rapids, mut plunges) = (f64::INFINITY, 0, 0);
            for l in g.lines().filter(|l| l.starts_with("G0 ") || l.starts_with("G1 ")) {
                let to = l.split(' ').find_map(|w| w.strip_prefix('Z')).map_or(z, |v| v.parse().unwrap());
                if l.starts_with("G0 ") {
                    assert!(z > tp.stock_min.z - 1e-9, "{l}");
                    rapids += 1;
                    // sideways only once it is up
                    assert!(!l.contains('X') || z > tp.stock_max.z, "{l} at {z}");
                } else if to < z {
                    plunges += 1;
                }
                z = to;
            }
            assert!(rapids > 10 && plunges > 5, "{rapids} {plunges}");
        }
    }

    #[test]
    fn pocket_is_cleared_without_gouging() {
        let s = MillSettings { allowance: 0.0, stepdown: 2.5, ..MillSettings::default() };
        let tp = plan(&pocket_block(), &s).unwrap();
        let r = s.tool.diameter / 2.0;
        let mut levels: Vec<f64> = tp.passes.iter().map(|p| p.z).collect();
        levels.dedup();
        // 10 mm of stock in 2.5 mm steps
        assert!(levels.iter().any(|z| (z - 7.5).abs() < 1e-9) && levels.iter().any(|z| z.abs() < 1e-9));
        for p in &tp.passes {
            for q in &p.pts {
                let d = dist_to_part(*q, p.z + 1e-6);
                assert!(d > r - 0.08, "tool centre {q} at z {} is {d} from the part", p.z);
            }
        }
        // inside the pocket at z = 7.5, every point away from the corners is within reach of a pass
        let at: Vec<&Pass> = tp.passes.iter().filter(|p| (p.z - 7.5).abs() < 1e-9).collect();
        let near = |q: DVec2| {
            at.iter().any(|p| {
                let n = p.pts.len();
                (0..n).any(|i| {
                    let (a, b) = (p.pts[i], p.pts[(i + 1) % n]);
                    let t = ((q - a).dot(b - a) / (b - a).length_squared().max(1e-12)).clamp(0.0, 1.0);
                    (a + (b - a) * t - q).length() <= r + 1e-6
                })
            })
        };
        let mut x: f64 = -9.75;
        while x < 10.0 {
            let mut y: f64 = -9.75;
            while y < 10.0 {
                let corner = x.abs() > 10.0 - r && y.abs() > 10.0 - r;
                if !corner {
                    assert!(near(DVec2::new(x, y)), "({x}, {y}) is left uncut");
                }
                y += 0.5;
            }
            x += 0.5;
        }
        let (g, st) = mill_gcode(&tp);
        assert!(g.contains("M3 S12000") && g.trim_end().lines().rev().nth(1).unwrap().starts_with("M30"));
        assert!(st.cutting_length > 0.0 && st.time_min > 0.0);
    }

    #[test]
    fn simulation_finds_no_gouge_and_catches_a_bad_pass() {
        let s = MillSettings { allowance: 0.0, stepdown: 2.5, ..MillSettings::default() };
        let m = pocket_block();
        let tp = plan(&m, &s).unwrap();
        let strict = simulate(&m, &tp, 0.1, 0.0).unwrap();
        assert_eq!(strict.gouged_cells, 0, "even with no side tolerance: {}", strict.max_gouge);
        let sim = simulate(&m, &tp, 0.1, 0.1).unwrap();
        // the pocket floor (z 5) and the top (z 10): nothing cut below the part
        assert_eq!(sim.gouged_cells, 0, "gouge {}", sim.max_gouge);
        // what is left over the part is the pocket's corners (the round tool cannot reach in)
        // and nothing more than a corner's worth: r(1 − 1/√2)·√2 across, 5 deep
        assert!(sim.max_rest <= 5.0 + 1e-9, "{}", sim.max_rest);
        let r = s.tool.diameter / 2.0;
        let corner_area = 4.0 * (r * r - std::f64::consts::PI * r * r / 4.0);
        let left: f64 = sim.stock.iter().zip(&sim.part).filter(|(h, p)| **p > f64::NEG_INFINITY && **h - **p > 0.05).count() as f64 * 0.01;
        assert!(left < corner_area * 1.3 + 2.0, "uncut area {left} vs corners {corner_area}");
        // a pass dropped 1 mm too deep inside the pocket is caught
        let mut bad = tp.clone();
        let k = bad.passes.iter().position(|p| (p.z - 5.0).abs() < 1e-9 && p.pts.iter().all(|q| q.x.abs() < 10.0 && q.y.abs() < 10.0)).expect("a pocket floor pass");
        bad.passes[k].z = 4.0;
        let sim = simulate(&m, &bad, 0.1, 0.1).unwrap();
        assert!(sim.gouged_cells > 0 && (sim.max_gouge - 1.0).abs() < 1e-9, "{} {}", sim.gouged_cells, sim.max_gouge);
    }

    #[test]
    fn the_setup_sheet_says_what_the_job_does() {
        use crate::sheet::{Job, setup_sheet};
        let mesh = pocket_block();
        let mut tp = plan(&mesh, &MillSettings { stock_top: 1.0, ..MillSettings::default() }).unwrap();
        let (_, st) = mill_gcode(&tp);
        // the steps add up to the whole, which is all roughing and finishing here
        let (l, t) = st.ops.iter().fold((0.0, 0.0), |(l, t), o| (l + o.length, t + o.time_min));
        assert!((l - st.cutting_length).abs() < 1e-6 && (t - st.time_min).abs() < 1e-9);
        assert!(st.ops[0].length > 0.0 && st.ops[1].length > 0.0 && st.ops[2] == OpStats::default());
        let sim = simulate(&mesh, &tp, 0.25, 0.2).unwrap();
        let job = |s| Job { design: "Pocket <1>", cutter: Some((4, "6 mm \"long\"")), post: "GRBL", simulation: s };
        let h = setup_sheet(&tp, &st, &job(Some(&sim)));
        // a 40 mm block about zero, 5 mm of stock on each side and 1 on top
        for want in [
            "<td>50.00 × 50.00 × 11.00 mm</td>",
            "<td>25.00 mm in from the left side of the stock</td>",
            "<td>25.00 mm in from the front of the stock</td>",
            "<td>11.00 mm below the top of the stock</td>",
            "<td>Z 16.00</td>",
            "<td>11.00 mm or more, the depth of the job</td>",
            "T4, 6 mm &quot;long&quot;",
            "Pocket &lt;1&gt;",
            "no gouges",
            "(GRBL G-code)",
        ] {
            assert!(h.contains(want), "{want} not in {h}");
        }
        assert!(h.contains(&format!("<td>Finishing walls</td><td>{}</td><td>0.00</td><td>12000</td><td>800</td><td>{:.0}</td>", tp.passes.iter().filter(|p| p.kind == MoveKind::Finish).count(), st.ops[1].length)));
        assert!(!h.contains("Drilling") && !h.contains("CHECK") && h.matches("<svg").count() == 1);
        // a hole the cutter does not fit, zero off the stock, and no simulation
        tp.holes.push((DVec2::new(1.0, 2.0), 5.0, 0.0));
        tp.passes.push(Pass { kind: MoveKind::Drill, z: 0.0, pts: vec![DVec2::new(1.0, 2.0)], closed: false, from: None });
        (tp.stock_min.x, tp.stock_max.z) = (3.0, -2.0);
        let h = setup_sheet(&tp, &mill_gcode(&tp).1, &job(None));
        for want in ["<td>3.00 mm outside the left side of the stock</td>", "<td>2.00 mm above the top of the stock</td>", "which drills them all: 1.", "<td>1.00, 2.00</td><td>5.00</td><td>0.00</td>", "Not simulated"] {
            assert!(h.contains(want), "{want} not in {h}");
        }
    }

    #[test]
    fn finds_and_drills_through_holes() {
        // a 30×30×6 plate with a 5 mm round hole through it at (5, 0), made as a polygon prism
        let n = 64;
        let mut positions = Vec::new();
        let mut indices = Vec::new();
        // outer square as 4 corners per level + hole ring; triangulate as fans between square
        // and hole (both closed loops sampled to n points)
        let sq = |k: usize| -> [f32; 2] {
            let t = k as f32 / n as f32 * 4.0;
            let (s, f) = (t.floor() as i32, t - t.floor());
            let c = [[15., -15.], [15., 15.], [-15., 15.], [-15., -15.], [15., -15.]];
            let (a, b) = (c[s as usize], c[s as usize + 1]);
            [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]
        };
        let hole = |k: usize| -> [f32; 2] {
            let a = k as f32 / n as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_4;
            [5.0 + 2.5 * a.cos(), 2.5 * a.sin()]
        };
        for z in [0.0f32, 6.0] {
            for k in 0..n {
                let p = sq(k);
                positions.push([p[0], p[1], z]);
            }
            for k in 0..n {
                let p = hole(k);
                positions.push([p[0], p[1], z]);
            }
        }
        let (o0, h0, o1, h1) = (0u32, n as u32, 2 * n as u32, 3 * n as u32);
        let nn = n as u32;
        for k in 0..nn {
            let k1 = (k + 1) % nn;
            indices.extend([o0 + k, h0 + k1, o0 + k1, o0 + k, h0 + k, h0 + k1]); // bottom
            indices.extend([o1 + k, o1 + k1, h1 + k1, o1 + k, h1 + k1, h1 + k]); // top
            indices.extend([o0 + k, o0 + k1, o1 + k1, o0 + k, o1 + k1, o1 + k]); // outside
            indices.extend([h0 + k1, h0 + k, h1 + k, h0 + k1, h1 + k, h1 + k1]); // hole wall
        }
        let m = TriMesh { positions, indices };
        let s = MillSettings { drill_max_diameter: 8.0, tool: Tool { diameter: 5.0, flutes: 2, flute_length: 20.0 }, ..MillSettings::default() };
        let tp = plan(&m, &s).unwrap();
        assert_eq!(tp.holes.len(), 1, "{:?}", tp.holes);
        let (c, d, _) = tp.holes[0];
        assert!((c - DVec2::new(5.0, 0.0)).length() < 0.05 && (d - 5.0).abs() < 0.1, "{c} {d}");
        let (g, _) = mill_gcode(&tp);
        assert!(g.contains("G83 X5.0") || g.contains("G83 X4.9"), "drill cycle");
        // profile cut of the same plate: the hole first (smaller), then the outside, each
        // offset half a kerf into the scrap side
        let cs = CutSettings { kerf: 0.4, ..CutSettings::default() };
        let (loops, g, len) = profile_cut(&m, &cs).unwrap();
        assert_eq!(loops.len(), 2);
        let c = DVec2::new(5.0, 0.0);
        let rh = loops[0].iter().map(|q| (*q - c).length()).sum::<f64>() / loops[0].len() as f64;
        assert!((rh - (2.5 - 0.2)).abs() < 0.03, "hole path radius {rh}");
        let (lo, hi) = loops[1].iter().fold((DVec2::splat(1e9), DVec2::splat(-1e9)), |(a, b), p| (a.min(*p), b.max(*p)));
        assert!(((hi - lo).x - 30.4).abs() < 0.03 && ((hi - lo).y - 30.4).abs() < 0.03, "{lo} {hi}");
        // the outer path has rounded corners of radius kerf/2: 4·30 + 2π·0.2, plus the hole
        let expect = 120.0 + std::f64::consts::TAU * 0.2 + std::f64::consts::TAU * 2.3;
        assert!((len - expect).abs() < 0.5, "cut length {len} vs {expect}");
        assert_eq!(g.matches("M3 S").count(), 2);
    }
}
