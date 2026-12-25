//! 2.5D milling: area clearing (roughing) at step-down levels, a finishing pass along the part's
//! walls, drilling of vertical round holes, and G-code for a 3-axis mill.
//!
//! The tool reaches down from above, so at each depth the part it must avoid is everything that
//! exists at that depth *or above it* (the shadow of all of it, seen from above). Tool-centre paths
//! are iso-lines of the distance from that region: radius + allowance for the first loop, then one
//! stepover further out each time until the stock is covered. The stock is the part's bounding box
//! plus a margin. Coordinates are the model's (mm); Z zero is the model's origin.

use super::*;
use tabs::{Tab, Tabs};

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
    /// Where it starts nothing is in the way from above, down to its own depth.
    pub open: bool,
    /// It goes down in a helix of this radius about its one point, from this height.
    pub helix: Option<(f64, f64)>,
}

#[derive(Debug, Clone)]
pub struct Toolpath {
    pub passes: Vec<Pass>,
    pub settings: MillSettings,
    pub stock_min: DVec3,
    pub stock_max: DVec3,
    /// Holes found for drilling: centre, diameter, bottom z.
    pub holes: Vec<(DVec2, f64, f64)>,
    /// How many more there are that are narrower than the tool, and so are left alone.
    pub narrow: usize,
    /// The top of all there is, clamps and the like too: rapid moves go over it.
    pub over: f64,
    /// Where passes along the walls go up over what holds the part.
    pub tabs: Vec<Tab>,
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

/// Whether a drill of `tool` goes into a hole of `hole` across: a hole of the drill's own size may measure a little less
/// in the mesh.
pub(crate) fn drills(tool: f64, hole: f64) -> bool {
    hole >= tool - 0.02 * tool - 0.1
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
pub(crate) fn floors(pos: &[DVec3], idx: &[u32]) -> Vec<(f64, Vec<[DVec2; 3]>)> {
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

/// Which of the passes are wanted, and in what.
pub(crate) struct Room<'a> {
    pub stock_min: DVec3,
    pub stock_max: DVec3,
    /// What holds the part, if anything does. The cutter stays `CLEAR` away from it.
    pub fixtures: Option<&'a TriMesh>,
    pub rough: bool,
    /// What the walls keep of the stock.
    pub walls: Option<f64>,
    /// Along the walls of the part alone, not round what holds it and the edge of the stock: what is there stays.
    pub alone: bool,
    pub drill: bool,
    /// Roughing keeps the angle of contact below this (rad), in `there`: the material as it is.
    pub even: Option<(f64, &'a Field)>,
    /// Set from elsewhere, it ends the work.
    pub stop: &'a std::sync::atomic::AtomicBool,
}

/// How far the cutter stays away from what holds the part, beside it and over it (mm).
pub(crate) const CLEAR: f64 = 1.0;
/// How far over all there is rapid moves have to go at the least (mm).
pub(crate) const OVER: f64 = 0.5;

/// The passes that clear one height with an even load.
#[allow(clippy::too_many_arguments)]
fn even_load(g: &Grid, d: &[f64], first: f64, limit: &[f64], r: f64, most: f64, there: &Field, z: f64, over: f64, gone: &mut Bits, stop: &std::sync::atomic::AtomicBool) -> Vec<Pass> {
    let mut solid = vec![0u64; (g.nx * g.ny).div_ceil(64)];
    for k in 0..g.nx * g.ny {
        let q = ((g.centre(k % g.nx, k / g.nx) - there.lo) / there.cell).floor();
        if q.x >= 0.0 && q.y >= 0.0 && (q.x as usize) < there.nx && (q.y as usize) < there.ny && there.z[q.y as usize * there.nx + q.x as usize] > z + even::FILM {
            set(&mut solid, k);
        }
    }
    solid.iter_mut().zip(gone.iter()).for_each(|(s, g)| *s &= !g);
    let (ways, took) = even::clear(&even::Area { g, to_part: d, first, limit, r, most, stop }, solid);
    gone.iter_mut().zip(&took).for_each(|(g, t)| *g |= t);
    let pass = |w: even::Stretch| {
        // only what lies on a straight line is left out: the angle is kept by the places as they are
        let line: Vec<DVec3> = w.pts.iter().map(|p| p.extend(z)).collect();
        let pts = if line.len() > 2 { cam3d::simplify(&line, 1e-6) } else { line }.iter().map(|p| p.truncate()).collect();
        Pass { kind: MoveKind::Rough, z, pts, closed: false, from: w.from, open: true, helix: w.helix.map(|h| (h, over)) }
    };
    ways.into_iter().map(pass).collect()
}

/// Plans 2.5D toolpaths for a part, in a box round it.
pub fn plan(mesh: &TriMesh, s: &MillSettings) -> Result<Toolpath, String> {
    if mesh.indices.is_empty() {
        return Err("nothing to machine".into());
    }
    if !(s.stock_margin >= 0.0 && s.stock_top >= 0.0 && s.stock_margin.is_finite() && s.stock_top.is_finite()) {
        return Err("the stock cannot be smaller than the part".into());
    }
    let (lo, hi) = mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(p), b.max(p)));
    let (bottom, m) = (s.bottom.unwrap_or(lo.z), s.stock_margin);
    let room = Room {
        stock_min: DVec3::new(lo.x - m, lo.y - m, bottom),
        stock_max: DVec3::new(hi.x + m, hi.y + m, hi.z + s.stock_top),
        fixtures: None,
        rough: true,
        walls: s.finish.then_some(0.0),
        alone: false,
        drill: s.drill_max_diameter > 0.0,
        even: None,
        stop: &std::sync::atomic::AtomicBool::new(false),
    };
    plan_in(mesh, s, &room)
}

/// Plans what is wanted in a given room; its lower end is how deep to go.
pub(crate) fn plan_in(mesh: &TriMesh, s: &MillSettings, room: &Room) -> Result<Toolpath, String> {
    if mesh.indices.is_empty() {
        return Err("nothing to machine".into());
    }
    let t = &s.tool;
    if !(t.diameter > 0.0 && s.stepdown > 0.0 && s.stepover > 0.0 && s.stepover <= 1.0) {
        return Err("tool diameter and stepdown must be positive and stepover between 0 and 1".into());
    }
    if !(s.clearance >= OVER && s.clearance.is_finite()) {
        return Err(format!("rapid moves have to go at least {OVER} mm over all there is, not {} mm", s.clearance));
    }
    if !(s.spindle_rpm >= 0.5 && s.feed >= 0.5 && s.plunge_feed >= 0.5 && [s.spindle_rpm, s.feed, s.plunge_feed].iter().all(|v| v.is_finite())) {
        return Err("the spindle's speed and the feeds have to be at least 1, or the cutter is driven in standing still".into());
    }
    if !(t.flute_length > 0.0 && s.allowance >= 0.0 && s.allowance.is_finite()) {
        return Err("the length of the flutes has to be positive, and what is left on walls not negative".into());
    }
    let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = pos.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)));
    let r = t.diameter / 2.0;
    let (stock_min, stock_max) = (room.stock_min, room.stock_max);
    let (top, bottom) = (stock_max.z, stock_min.z);
    if top - bottom < 1e-6 {
        return Err("there is nothing over the depth it goes to".into());
    }
    if top - bottom > t.flute_length {
        return Err(format!("the cut is {:.1} mm deep; the tool's flutes are {:.1} mm", top - bottom, t.flute_length));
    }
    // tool centres may run up to a radius outside the stock so its edges are cleaned
    let reach = DVec2::splat(r + s.cell * 2.0);
    // what holds the part may reach in from the sides
    let pad = 4.0 * s.cell + 1.0 + if room.fixtures.is_some() { r + CLEAR } else { 0.0 };
    let size = (stock_max - stock_min).truncate() + 2.0 * (reach + DVec2::splat(pad));
    // an even load is planned on the very cells it is measured on afterwards
    let cell = room.even.map_or(s.cell.max((size.x * size.y / 4.0e6).sqrt()), |e| e.1.cell);
    let o = stock_min.truncate() - reach - DVec2::splat(pad);
    let g = Grid {
        o: room.even.map_or(o, |e| e.1.lo - ((e.1.lo - o) / cell).ceil() * cell),
        cell,
        nx: (size.x / cell).ceil() as usize + 1,
        ny: (size.y / cell).ceil() as usize + 1,
    };
    let faced = construct_mesh::facing(mesh);
    // how high what holds the part comes at each place, grown by how far to stay away
    let held: Option<Vec<f64>> = room.fixtures.map(|f| {
        let high = tops(f, g.o, g.cell, [g.nx, g.ny]);
        let grown = spread(&high, g.nx, g.ny, CLEAR / g.cell + 1.0, false, f64::NEG_INFINITY);
        grown.into_iter().map(|z| z + CLEAR).collect()
    });
    let hold = |z: f64, m: &mut Bits| {
        if let Some(h) = &held {
            h.iter().enumerate().filter(|x| *x.1 > z).for_each(|(c, _)| set(m, c));
        }
    };
    // depth levels: equal steps no bigger than the stepdown, from just under the top to the bottom
    let n = ((top - bottom) / s.stepdown).ceil().max(1.0) as usize;
    let levels: Vec<f64> = (1..=n).map(|k| top - (top - bottom) * k as f64 / n as f64).collect();
    let section_at = |z: f64| -> Bits {
        if z >= hi.z {
            // over the part there is nothing to keep off
            return vec![0u64; (g.nx * g.ny).div_ceil(64)];
        }
        let zc = z.clamp(lo.z + 1e-6, hi.z - 1e-6);
        let zc = if pos.iter().any(|p| (p.z - zc).abs() < 1e-9) { zc + 1e-7 } else { zc };
        rasterise(&g, &section(&pos, &faced.indices, zc))
    };
    // the shadow of what is between each level and the one above, just over the level: the tool may
    // rest on a floor. A section alone misses whatever lies between two levels.
    let stopped = || room.stop.load(std::sync::atomic::Ordering::Relaxed);
    let slabs: Vec<Bits> = par_map(levels.len(), |k| {
        if stopped() {
            return Default::default();
        }
        let mut m = section_at(levels[k] + 1e-4);
        shadow(&g, &pos, &mesh.indices, levels[k] + 1e-4, if k == 0 { f64::INFINITY } else { levels[k - 1] + 1e-4 }, &mut m);
        hold(levels[k], &mut m);
        m
    });
    if stopped() {
        return Err(mill::STOPPED.into());
    }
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
    // (with an even load it begins beside the stock, not at its edge)
    let beside = DVec2::splat(r + if room.even.is_some() { 4.0 * g.cell } else { 0.0 });
    let (cmin, cmax) = (stock_min.truncate() - beside, stock_max.truncate() + beside);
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
    let work = |z: f64, avoid: &Bits, limit: &[f64]| -> (Vec<Pass>, Vec<Pass>) {
        // with nothing to go round, the loops go in from the edge of the stock
        let free = avoid.iter().all(|w| *w == 0);
        let d: &[f64] = &if free { rect.iter().map(|q| q + first).collect() } else { distance_inside(&g, avoid, false) };
        let pass = |kind: MoveKind| move |pts: Vec<DVec2>| Pass { kind, z, pts, closed: true, from: None, open: false, helix: None };
        let mut rough: Vec<Pass> = if room.rough { rings(&g, d, limit, first, so, r).into_iter().map(pass(MoveKind::Rough)).collect() } else { vec![] };
        let mut walls = Vec::new();
        if free {
            rough.reverse();
        } else if let Some(leave) = room.walls {
            // one finishing loop at the tool radius, at each level, after roughing
            let off = r + leave;
            let val: Vec<f64> = d.iter().zip(limit).map(|(x, q)| (x - off).min(*q)).collect();
            let mut ways = contours(&g, &val);
            if room.alone {
                let mut clamps = vec![0u64; avoid.len()];
                hold(z, &mut clamps);
                let clamped = clamps.iter().any(|w| *w != 0).then(|| distance_inside(&g, &clamps, false));
                let at = |v: &[f64], p: DVec2| { let c = ((p - g.o) / g.cell - DVec2::splat(0.5)).round().max(DVec2::ZERO); v[g.idx((c.x as usize).min(g.nx - 1), (c.y as usize).min(g.ny - 1))] };
                let near = off + 3.0 * g.cell;
                ways.retain(|w| w.iter().any(|p| at(d, *p) < near && clamped.as_ref().is_none_or(|c| at(c, *p) > near)));
            }
            walls = ways.into_iter().map(pass(MoveKind::Finish)).collect();
            link(&g, d, &mut walls, off - g.cell, 2.0 * t.diameter);
        }
        link(&g, d, &mut rough, first - g.cell, 2.0 * t.diameter);
        (rough, walls)
    };
    let per_level = par_map(levels.len(), |k| {
        if stopped() {
            return Default::default();
        }
        let over = if k == 0 { top } else { levels[k - 1] };
        let (mut rough, mut walls) = (Vec::new(), Vec::new());
        // with an even load the level goes first: then the floors can be begun from beside them
        let even = room.even.filter(|_| room.rough);
        let mut gone = vec![0u64; if even.is_some() { slabs[0].len() } else { 0 }];
        let mut evenly = |z: f64, avoid: &Bits| {
            let (most, there) = even.expect("asked for");
            let free = avoid.iter().all(|w| *w == 0);
            let d: Vec<f64> = if free { rect.iter().map(|q| q + first).collect() } else { distance_inside(&g, avoid, false) };
            even_load(&g, &d, first, &rect, r, most, there, z, over, &mut gone, room.stop)
        };
        if even.is_some() {
            rough.extend(evenly(levels[k], &keep_out[k]));
        }
        // floors between this level and the one above are cut at their own height: the level
        // above leaves them too high and this one goes round them
        let mut between: Vec<_> = floors.iter().filter(|f| f.0 > levels[k] + 1e-3 && f.0 < over - 1e-3).collect();
        if even.is_none() {
            between.reverse();
        }
        // (with an even load the deeper first: what went there is gone for the higher as well)
        for (z, tris) in between {
            let mut floor = vec![0u64; slabs[0].len()];
            tris.iter().for_each(|t| cover(&g, t, &mut floor));
            let mut above = if k == 0 { vec![0u64; floor.len()] } else { keep_out[k - 1].clone() };
            above.iter_mut().zip(section_at(z + 1e-4)).for_each(|(a, b)| *a |= b);
            shadow(&g, &pos, &mesh.indices, z + 1e-4, if k == 0 { f64::INFINITY } else { over + 1e-4 }, &mut above);
            hold(*z, &mut above);
            floor.iter_mut().zip(&above).for_each(|(f, a)| *f &= !a);
            if floor.iter().all(|w| *w == 0) {
                continue;
            }
            if even.is_some() {
                rough.extend(evenly(*z, &above));
                continue;
            }
            let to_floor = distance_inside(&g, &floor, false);
            // beside a wall the tool's middle may have to stay a whole radius off a narrow floor
            let limit: Vec<f64> = to_floor.iter().zip(&rect).map(|(f, q)| (r - f).min(*q)).collect();
            let (a, b) = work(*z, &above, &limit);
            rough.extend(a);
            walls.extend(b);
        }
        if even.is_some() {
            return (rough, walls);
        }
        let (a, b) = work(levels[k], &keep_out[k], &rect);
        rough.extend(a);
        walls.extend(b);
        (rough, walls)
    });
    if stopped() {
        return Err(mill::STOPPED.into());
    }
    let (rough, walls): (Vec<_>, Vec<_>) = per_level.into_iter().unzip();
    let mut passes: Vec<Pass> = rough.into_iter().chain(walls).flatten().collect();
    let mut holes = Vec::new();
    let mut narrow = 0;
    if room.drill {
        let low = section_at(lo.z + 1e-3);
        let high = section_at(hi.z - 1e-3);
        holes = find_holes(&g, &low, &high, bottom, s.drill_max_diameter);
        let all = holes.len();
        holes.retain(|h| drills(t.diameter, h.1));
        narrow = all - holes.len();
        if let Some(h) = &held {
            // no hole under a clamp, nor so near that the drill's side would touch it
            let n = (r / g.cell).ceil() as isize;
            holes.retain(|(c, _, _)| {
                let at = ((*c - g.o) / g.cell).floor();
                let near = |i: isize, j: isize| g.idx((at.x as isize + i).clamp(0, g.nx as isize - 1) as usize, (at.y as isize + j).clamp(0, g.ny as isize - 1) as usize);
                (-n..=n).all(|j| (-n..=n).filter(|i| i * i + j * j <= n * n).all(|i| h[near(i, j)] < bottom))
            });
        }
        for (c, _, zb) in &holes {
            passes.push(Pass { kind: MoveKind::Drill, z: *zb, pts: vec![*c], closed: false, from: None, open: false, helix: None });
        }
    }
    let over = room.fixtures.iter().flat_map(|f| &f.positions).map(|p| p[2] as f64).fold(top, f64::max);
    Ok(Toolpath { passes, settings: s.clone(), stock_min, stock_max, holes, narrow, over, tabs: vec![] })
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

impl Toolpath {
    /// Leaves tabs where the passes along the walls go all round `mesh`, on what is at `foot` below. Gives how many of the
    /// ways round got fewer than asked for, and how many the least.
    pub(crate) fn hold(&mut self, mesh: &TriMesh, ask: &Tabs, foot: f64) -> Result<Option<u32>, String> {
        let r = self.settings.tool.diameter / 2.0;
        let top = foot + ask.height;
        let faced = construct_mesh::facing(mesh);
        let pos: Vec<DVec3> = faced.positions.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
        let outline = section(&pos, &faced.indices, foot + 1e-3);
        let (lo, hi) = (self.stock_min.truncate(), self.stock_max.truncate());
        let mut least = None;
        for p in self.passes.iter().filter(|p| p.kind == MoveKind::Finish && p.closed && p.z <= foot + 1e-6) {
            let wall = Outline::new(&outline, 4.0 * r + 1.0);
            let Some(off) = p.pts.iter().filter_map(|q| wall.nearest(*q).map(|w| (w - *q).length())).min_by(f64::total_cmp) else { continue };
            let Some(got) = tabs::places(&p.pts, &outline, off, r, ask, top, &|q| q.cmpge(lo).all() && q.cmple(hi).all()) else { continue };
            if got.is_empty() {
                return Err(format!("there is no place for a tab {} mm wide: the wall has to be straight for {:.1} mm there, with as much as the tab is wide both of the part behind it and of the stock beyond the cut", ask.width, ask.width + 2.0 * r));
            }
            if got.len() < ask.count as usize {
                least = Some(least.unwrap_or(ask.count).min(got.len() as u32));
            }
            self.tabs.extend(got);
        }
        // none of the lower passes begins on a tab, nor goes from one way round straight to the next across one
        for p in self.passes.iter_mut().filter(|p| p.kind == MoveKind::Finish && p.closed && p.z < top - 1e-9) {
            p.from = None;
            if let Some(k) = p.pts.iter().position(|q| !self.tabs.iter().any(|t| t.over(*q))) {
                p.pts.rotate_left(k);
            }
        }
        Ok(least)
    }

    /// The way of the cutter's middle along a pass from its first place on, over the tabs that stand in it.
    pub(crate) fn way(&self, p: &Pass) -> Vec<DVec3> {
        let Some(&first) = p.pts.first() else { return vec![] };
        let mut out = vec![first.extend(p.z)];
        let mut at = first;
        let mut z = p.z;
        for q in p.pts[1..].iter().chain(p.closed.then_some(&first)) {
            if self.tabs.is_empty() || p.kind != MoveKind::Finish {
                out.push(q.extend(p.z));
                continue;
            }
            for (end, over) in Tab::pieces(&self.tabs, at, *q, p.z) {
                let now = over.unwrap_or(p.z);
                if now != z {
                    let here = out[out.len() - 1].truncate();
                    out.push(here.extend(now));
                    z = now;
                }
                out.push(at.lerp(*q, end).extend(z));
            }
            at = *q;
        }
        out
    }

    /// What to tell of a job that mills down to the underside of the stock: the part is loose in the end, and nothing in
    /// the job holds it. (A setup knows its clamps, and says itself where its stock ends.)
    pub fn comes_loose(&self) -> Option<String> {
        let through = self.settings.bottom.is_none() && self.passes.iter().any(|p| p.kind != MoveKind::Drill && p.z <= self.stock_min.z + 1e-6);
        through.then(|| format!("it mills down to the underside of the stock at Z{:.3}, so the part comes loose: hold it from below, with tape or vacuum on a board that may be cut into, and not in a vise", self.stock_min.z))
    }
}

/// G-code (Fanuc/GRBL style, metric, absolute) for a toolpath.
pub fn mill_gcode(tp: &Toolpath) -> (String, MillStats) {
    let s = &tp.settings;
    let mut o = String::new();
    let mut st = MillStats::default();
    let safe = tp.over + s.clearance;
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
    if let Some(t) = tp.comes_loose() {
        let _ = writeln!(o, "(CHECK: {t})");
    }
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
        if let Some((wide, over)) = p.helix {
            // a turn goes down a twentieth of its length, about 3 degrees
            let turns = ((over - p.z) / (2.0 * PI * wide / 20.0)).ceil().max(1.0);
            let on = |t: f64| first + DVec2::from_angle(2.0 * PI * t) * wide;
            let (a, top) = (on(0.0), (over + 1.0).min(tp.stock_max.z + 1.0).min(safe));
            let _ = writeln!(o, "(helix down into full material)\nG0 Z{safe:.3}\nG0 X{:.3} Y{:.3}\nG0 Z{top:.3}\nG1 Z{over:.3} F{:.0}", a.x, a.y, s.plunge_feed);
            st.rapid_length += (safe - at.z).max(0.0) + (a - at.truncate()).length() + (safe - top);
            // and once round at the bottom
            let n = 36 * (turns as usize + 1);
            for k in 1..=n {
                let t = k as f64 / 36.0;
                let (q, z) = (on(t), (over + (p.z - over) * t / turns).max(p.z));
                let _ = writeln!(o, "G1 X{:.3} Y{:.3} Z{z:.3}", q.x, q.y);
            }
            let _ = writeln!(o, "G1 X{:.3} Y{:.3}\n(even load from here)", first.x, first.y);
            let long = 2.0 * PI * wide * (turns + 1.0) + (top - over) + wide;
            st.cut(p.kind, long, long / s.plunge_feed);
            at = first.extend(p.z);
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
            let known = if p.open { Some(p.z) } else { been.depth(first) };
            let down = known.map_or(f64::INFINITY, |z| z.max(p.z) + 1.0).min(tp.stock_max.z + 1.0).min(safe);
            let _ = writeln!(o, "G0 Z{safe:.3}\nG0 X{:.3} Y{:.3}\nG0 Z{down:.3}", start.x, start.y);
            let _ = writeln!(o, "G1 Z{:.3} F{:.0}", p.z, s.plunge_feed);
            st.rapid_length += up.max(0.0) + hop + (safe - down);
            st.cut(p.kind, down - p.z, (down - p.z) / s.plunge_feed);
        }
        at = start;
        let mut f_set = false;
        for to in tp.way(p).into_iter().skip(1) {
            let q = to.truncate();
            if to.z != at.z {
                // up beside a tab and over it, and down again behind it
                let up = to.z > at.z;
                let speed = if up { s.feed } else { s.plunge_feed };
                let _ = writeln!(o, "G1 Z{:.3} F{speed:.0}", to.z);
                f_set = up;
                st.cut(p.kind, (to.z - at.z).abs(), (to.z - at.z).abs() / speed);
                at.z = to.z;
                continue;
            }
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
            been.went(at.truncate(), q, at.z);
            at = to;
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
    /// Bridges of uncut material in the outlines, so that parts do not fall or tip up into the way.
    #[serde(default)]
    pub tabs: Tabs,
}

impl Default for CutSettings {
    fn default() -> Self {
        CutSettings { kerf: 0.2, feed: 1200.0, z: None, power: 1000.0, pierce: 0.2, cell: 0.02, tabs: Tabs::default() }
    }
}

/// The part's outline at the height it is cut to.
pub(crate) fn cut_section(mesh: &TriMesh, s: &CutSettings) -> Vec<(DVec2, DVec2)> {
    let mesh = &construct_mesh::facing(mesh);
    let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = pos.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.z), b.max(p.z)));
    section(&pos, &mesh.indices, s.z.unwrap_or(lo + 1e-3).clamp(lo + 1e-6, hi - 1e-6))
}

/// 2D profile cutting (laser, waterjet, plasma): the outline of the part's section at `z`,
/// offset outwards by half the kerf (and into holes), holes first, then outer boundaries.
/// Returns the G-code and the cut length.
pub fn profile_cut(mesh: &TriMesh, s: &CutSettings) -> Result<(Vec<Vec<DVec2>>, String, f64), String> {
    if mesh.indices.is_empty() {
        return Err("nothing to cut".into());
    }
    if !(s.kerf >= 0.0 && s.kerf.is_finite() && s.pierce >= 0.0 && s.pierce.is_finite()) {
        return Err("the cut's width and the time to pierce cannot be negative".into());
    }
    if !(s.feed >= 0.5 && s.power >= 0.5 && s.feed.is_finite() && s.power.is_finite()) {
        return Err("the feed and the power have to be at least 1: without a feed the beam stands still and burns".into());
    }
    let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = pos.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)));
    let pad = s.kerf + 1.0;
    let size = (hi - lo).truncate() + DVec2::splat(2.0 * pad);
    let cell = s.cell.max((size.x * size.y / 4.0e6).sqrt());
    let g = Grid { o: lo.truncate() - DVec2::splat(pad), cell, nx: (size.x / cell).ceil() as usize + 1, ny: (size.y / cell).ceil() as usize + 1 };
    let outline = cut_section(mesh, s);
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
    o += tools::SECONDS;
    o += "G21 G90 G17 G94\n";
    let mut len = 0.0;
    for l in cut_ways(&loops, &cut_tabs(mesh, s, &loops)?) {
        len += cut_along(&mut o, &l, s);
    }
    let _ = writeln!(o, "M30\n(cut length {:.0} mm, about {:.1} min)", len, len / s.feed);
    Ok((loops, o, len))
}

/// Where the outlines among the `loops` of [`profile_cut`] are left uncut. Holes are cut out whole.
pub fn cut_tabs(mesh: &TriMesh, s: &CutSettings, loops: &[Vec<DVec2>]) -> Result<Vec<Vec<Tab>>, String> {
    let t = &s.tabs;
    if t.count == 0 {
        return Ok(vec![vec![]; loops.len()]);
    }
    if !(t.width > 0.0 && t.width.is_finite()) {
        return Err("tabs need a width over 0".into());
    }
    let outline = cut_section(mesh, s);
    loops
        .iter()
        .map(|l| match tabs::places(l, &outline, s.kerf / 2.0, s.kerf / 2.0, t, 1.0, &|_| true) {
            Some(got) if got.is_empty() => Err(format!("there is no place for a tab {} mm wide on one of the outlines: it has to be straight for {:.1} mm there, and the part behind it as wide as the tab", t.width, t.width + s.kerf + 2.0)),
            got => Ok(got.unwrap_or_default()),
        })
        .collect()
}

/// The ways the beam goes along `loops`, broken off at their tabs. One that is whole ends where it begins.
pub(crate) fn cut_ways(loops: &[Vec<DVec2>], tabs: &[Vec<Tab>]) -> Vec<Vec<DVec2>> {
    let mut out = Vec::new();
    for (l, tabs) in loops.iter().zip(tabs) {
        if tabs.is_empty() {
            out.push(l.iter().chain(&l[..1]).copied().collect());
            continue;
        }
        let mut pieces: Vec<Vec<DVec2>> = vec![];
        let mut cutting = false;
        for (a, b) in (0..l.len()).map(|k| (l[k], l[(k + 1) % l.len()])) {
            let mut from = a;
            for (end, over) in Tab::pieces(tabs, a, b, 0.0) {
                let to = a.lerp(b, end);
                if over.is_none() {
                    if !cutting {
                        pieces.push(vec![from]);
                    }
                    pieces.last_mut().expect("begun").push(to);
                }
                cutting = over.is_none();
                from = to;
            }
        }
        // the last goes on into the first, unless a tab lies on the place where the way begins
        if pieces.len() > 1 && cutting && pieces[0][0] == l[0] {
            let first = pieces.remove(0);
            pieces.last_mut().expect("one more").extend(&first[1..]);
        }
        out.extend(pieces);
    }
    out
}

/// Cuts along a way; gives how long it is.
pub(crate) fn cut_along(o: &mut String, l: &[DVec2], s: &CutSettings) -> f64 {
    let _ = writeln!(o, "G0 X{:.3} Y{:.3}\nM3 S{:.0}\nG4 P{:.2}", l[0].x, l[0].y, s.power, s.pierce);
    let mut len = 0.0;
    for (i, q) in l.iter().enumerate().skip(1) {
        len += (*q - l[i - 1]).length();
        if i == 1 {
            let _ = writeln!(o, "G1 X{:.3} Y{:.3} F{:.0}", q.x, q.y, s.feed);
        } else {
            let _ = writeln!(o, "G1 X{:.3} Y{:.3}", q.x, q.y);
        }
    }
    *o += "M5\n";
    len
}

/// The holes and pieces of the part that `loops` from [`profile_cut`] leave out, being narrower
/// than the cut or than the cells of a large plate: where each is, and how large.
pub fn cut_left_out(mesh: &TriMesh, s: &CutSettings, loops: &[Vec<DVec2>]) -> Vec<(DVec2, f64)> {
    let segs = cut_section(mesh, s);
    let level = s.kerf / 2.0;
    let outline = Outline::new(&segs, 0.01);
    let paths: Vec<(DVec2, DVec2)> = loops.iter().flat_map(|l| (0..l.len()).map(|k| (l[k], l[(k + 1) % l.len()]))).collect();
    let cut = Outline::new(&paths, level + 0.05);
    // the outline's rings, piece by piece
    let key = |p: DVec2| ((p.x * 1e4).round() as i64, (p.y * 1e4).round() as i64);
    let mut at: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    segs.iter().enumerate().for_each(|(k, (a, b))| [a, b].into_iter().for_each(|p| at.entry(key(*p)).or_default().push(k)));
    let mut seen = vec![false; segs.len()];
    let mut out = Vec::new();
    for k in 0..segs.len() {
        let mut todo = vec![k];
        let (mut lo, mut hi, mut free, mut done) = (DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY), false, false);
        while let Some(k) = todo.pop() {
            if std::mem::replace(&mut seen[k], true) {
                continue;
            }
            let (a, b) = segs[k];
            (lo, hi) = (lo.min(a).min(b), hi.max(a).max(b));
            todo.extend([a, b].iter().flat_map(|p| &at[&key(*p)]).filter(|n| !seen[**n]));
            // only where it borders on the open is there something to cut
            let side = (b - a).perp().normalize_or_zero() * 1e-3;
            let m = (a + b) / 2.0;
            if outline.holds(m + side) != outline.holds(m - side) {
                free = true;
                done |= [a, m, b].iter().any(|p| cut.nearest(*p).is_some_and(|q| (q - *p).length() < level + 0.02));
            }
        }
        if free && !done {
            out.push(((lo + hi) / 2.0, (hi - lo).max_element()));
        }
    }
    out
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
pub(crate) fn spread(v: &[f64], nx: usize, ny: usize, r: f64, low: bool, or: f64) -> Vec<f64> {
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

/// The height of the highest triangle over the middle of each cell; `NEG_INFINITY` where there is
/// none.
pub(crate) fn tops(mesh: &TriMesh, lo: DVec2, cell: f64, [nx, ny]: [usize; 2]) -> Vec<f64> {
    let centre = |i: usize, j: usize| lo + DVec2::new((i as f64 + 0.5) * cell, (j as f64 + 0.5) * cell);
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
    part
}

/// Material from above: how high it stands in each cell.
#[derive(Debug, Clone)]
pub(crate) struct Field {
    pub lo: DVec2,
    pub cell: f64,
    pub nx: usize,
    pub ny: usize,
    pub z: Vec<f64>,
    /// Nothing stands higher.
    pub top: f64,
}

/// The end of a cutter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape {
    pub r: f64,
    pub ball: bool,
}

impl Field {
    /// Takes away what the cutter passes on a straight way, and notes the line that did it. Gives
    /// how much stood in the way at most.
    pub fn cut(&mut self, p: DVec3, q: DVec3, tool: Shape, line: u32, by: &mut [u32]) -> f64 {
        let Field { lo, cell, nx, ny, z: stock, top } = self;
        let (lo, cell, nx, ny, r) = (*lo, *cell, *nx, *ny, tool.r);
        let (a, d) = (p.truncate(), (q - p).truncate());
        let (mn, mx) = (a.min(a + d) - DVec2::splat(r), a.max(a + d) + DVec2::splat(r));
        let hi = lo + DVec2::new(nx as f64, ny as f64) * cell;
        if p.z.min(q.z) >= *top || mx.x < lo.x || mx.y < lo.y || mn.x > hi.x || mn.y > hi.y {
            return 0.0;
        }
        let low = |v: f64| ((v / cell - 0.5).floor().max(0.0)) as usize;
        let high = |v: f64, n: usize| ((v / cell - 0.5).ceil().max(0.0) as usize).min(n.saturating_sub(1));
        let (i0, i1) = (low(mn.x - lo.x), high(mx.x - lo.x, nx));
        let (j0, j1) = (low(mn.y - lo.y), high(mx.y - lo.y, ny));
        let l2 = d.length_squared();
        let (level, long) = (p.z == q.z, l2.sqrt());
        let slope = (q.z - p.z) / long;
        let mut most = 0.0f64;
        let lowest = p.z.min(q.z);
        for j in j0..=j1 {
            for i in i0..=i1 {
                // most of what is under a cutter has gone before
                if stock[j * nx + i] <= lowest {
                    continue;
                }
                let c = lo + DVec2::new((i as f64 + 0.5) * cell, (j as f64 + 0.5) * cell);
                let t = if l2 > 0.0 { ((c - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let off = (a + d * t - c).length_squared();
                if off <= r * r {
                    // straight down or up it is the lower end that counts
                    let mut z = if l2 > 0.0 && level { p.z } else { p.z.min(q.z) };
                    let mut away = off;
                    if l2 > 0.0 && !level && slope.is_finite() {
                        // on a slope the lowest over this cell is not where it is nearest: the
                        // cutter covers it from `foot - half` to `foot + half` along the way
                        let foot = (c - a).dot(d) / long;
                        let beside = ((c - a).length_squared() - foot * foot).max(0.0);
                        let half = (r * r - beside).max(0.0).sqrt();
                        let at = if tool.ball { foot - slope * half / (1.0 + slope * slope).sqrt() } else { foot - slope.signum() * half };
                        let at = at.clamp(0.0, long);
                        z = p.z + slope * at;
                        away = beside + (at - foot) * (at - foot);
                    }
                    if tool.ball {
                        z += r - (r * r - away).max(0.0).sqrt();
                    }
                    let k = j * nx + i;
                    if z < stock[k] {
                        most = most.max(stock[k] - z);
                        (stock[k], by[k]) = (z, line);
                    }
                }
            }
        }
        most
    }
}

/// Looks that a program never cuts with a spindle that stands still or turns the wrong way (a beam without power), nor
/// with no feed: that is no matter of the way, which is followed elsewhere, but it breaks the cutter or burns the
/// sheet all the same. By the numbers as they are written: a speed of 0.4 is written as S0.
pub(crate) fn turns(code: &str) -> Result<(), String> {
    let (mut on, mut speed, mut feed, mut rapid) = (false, 0.0f64, 0.0f64, true);
    for (n, text) in code.lines().enumerate() {
        let words = text.split(['(', ';']).next().unwrap_or("").trim();
        if words.starts_with(['%', 'O']) {
            continue;
        }
        let bad = |why: &str| Err(format!("line {} ({}) {why}", n + 1, text.trim()));
        let (mut moves, mut cycle) = (false, false);
        for w in words.split_whitespace() {
            let v: f64 = match w.get(1..).and_then(|v| v.parse().ok()) {
                Some(v) if f64::is_finite(v) => v,
                _ => return bad("cannot be read"),
            };
            match w.as_bytes()[0] {
                b'G' if v <= 3.0 => rapid = v == 0.0,
                b'G' if (81.0..=89.0).contains(&v) => cycle = true,
                b'M' if v == 3.0 => on = true,
                b'M' if v == 4.0 => return bad("turns the cutter the wrong way round"),
                b'M' if v == 5.0 => on = false,
                b'S' => speed = v,
                b'F' => feed = v,
                b'X' | b'Y' | b'Z' => moves = true,
                _ => {}
            }
        }
        if on && speed <= 0.0 {
            return bad("starts the spindle, or the beam, with nothing: the speed has to be above 0");
        }
        if moves && (cycle || !rapid) {
            if !on {
                return bad("cuts while the spindle stands still");
            }
            if feed <= 0.0 {
                return bad("cuts without a feed: that has to be above 0");
            }
        }
    }
    Ok(())
}

/// Where the machine is, from line to line.
pub(crate) struct Machine {
    pub at: DVec3,
    pub rapid: bool,
}

impl Machine {
    /// Does what a line says. `hole` gives the drill for a place, where it is not the cutter.
    #[allow(clippy::too_many_arguments)]
    pub fn line(&mut self, field: &mut Field, line: u32, text: &str, tool: Shape, hole: &dyn Fn(DVec2) -> Option<Shape>, by: &mut [u32], crashes: &mut Vec<Crash>) -> Result<(), String> {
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
        let at = self.at;
        let (mut to, mut moves, mut peck, mut from) = (at, false, false, None);
        for w in words.split_whitespace() {
            let Some(letter) = w.chars().next().filter(|c| c.is_ascii_uppercase() && *c != 'O') else { continue };
            let v: f64 = w[1..].parse().map_err(|_| format!("line {line} ({text}) cannot be read"))?;
            match letter {
                'G' if v == 0.0 || v == 1.0 => self.rapid = v == 0.0,
                'G' if v == 83.0 => peck = true,
                // what changes nothing about the way: units, absolute, plane, feed, dwell, path
                // blending, tool length, end of a cycle, where zero is set
                'G' if [21.0, 90.0, 17.0, 94.0, 4.0, 64.0, 43.0, 80.0].contains(&v) || (54.0..=59.0).contains(&v) => {}
                'G' => return Err(format!("line {line} ({text}): G{v} is not known here, so the program cannot be checked")),
                'X' => (to.x, moves) = (v, true),
                'Y' => (to.y, moves) = (v, true),
                'Z' => (to.z, moves) = (v, true),
                'R' if peck => from = Some(v),
                _ => {}
            }
        }
        if !moves {
            return Ok(());
        }
        // rapid moves have to miss by a hair; rounding to a thousandth is no crash
        let quick = Shape { r: tool.r - 0.005, ..tool };
        let mut quickly = |field: &mut Field, p: DVec3, q: DVec3| {
            let deep = field.cut(p, q, quick, line, by);
            if deep > 0.003 {
                crashes.push(Crash { line: line as usize, text: text.trim().into(), depth: deep });
            }
        };
        if peck {
            let start = DVec3::new(to.x, to.y, from.unwrap_or(at.z));
            quickly(field, at, to.with_z(at.z));
            quickly(field, to.with_z(at.z), start);
            field.cut(start, to, hole(to.truncate()).unwrap_or(tool), line, by);
            self.at = start;
            return Ok(());
        }
        if self.rapid {
            quickly(field, at, to);
        } else {
            field.cut(at, to, tool, line, by);
        }
        self.at = to;
        Ok(())
    }
}

/// How low each cell can get with a flat cutter of radius `r` (in cells) that does not touch what
/// is solid. `side` is how exact the walls are; beyond the edge all is at `floor`.
pub(crate) fn reachable(solid: &[f64], nx: usize, ny: usize, r: f64, side: f64, floor: f64) -> Vec<f64> {
    let spare = side.max(0.0) + 1.5;
    // with a border: a cutter beside the edge may touch what is inside
    let b = (2.0 * r + 2.0 * spare) as usize + 2;
    let (mx, my) = (nx + 2 * b, ny + 2 * b);
    let mut wide = vec![floor; mx * my];
    for (j, row) in solid.chunks_exact(nx).enumerate() {
        wide[(j + b) * mx + b..][..nx].copy_from_slice(row);
    }
    let stand = spread(&wide, mx, my, r + spare, false, floor);
    let best = spread(&spread(&stand, mx, my, r, true, floor), mx, my, spare + 1.0, false, floor);
    (0..ny).flat_map(|j| best[(j + b) * mx + b..][..nx].iter().copied()).collect()
}

/// The lowest within `by` cells of each, as a square; nothing beyond the edge. So walls move in by
/// that much.
pub(crate) fn shrunk(part: &[f64], nx: usize, ny: usize, by: f64) -> Vec<f64> {
    let reach = by.max(0.0).ceil() as isize;
    if reach == 0 {
        return part.to_vec();
    }
    let lowest = |v: &[f64], at: &dyn Fn(isize) -> Option<usize>| (-reach..=reach).map(|d| at(d).map_or(f64::NEG_INFINITY, |k| v[k])).fold(f64::INFINITY, f64::min);
    let inside = |v: isize, n: usize| (v >= 0 && v < n as isize).then_some(v as usize);
    let tmp: Vec<f64> = (0..nx * ny).map(|c| lowest(part, &|d| inside((c % nx) as isize + d, nx).map(|i| c / nx * nx + i))).collect();
    (0..nx * ny).map(|c| lowest(&tmp, &|d| inside((c / nx) as isize + d, ny).map(|j| j * nx + c % nx))).collect()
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
    let stock = vec![top; nx * ny];
    let part = tops(mesh, lo, cell, [nx, ny]);
    let r_tool = tp.settings.tool.diameter / 2.0;
    let mut field = Field { lo, cell, nx, ny, z: stock, top };
    let mut by = vec![0u32; nx * ny];
    let mut machine = Machine { at: DVec3::new(tp.stock_min.x, tp.stock_min.y, f64::INFINITY), rapid: true };
    let mut crashes = Vec::new();
    let flat = |r: f64| Shape { r, ball: false };
    // a drill of the hole's size may measure a hair more or less than it in the mesh; any other cutter counts as it is
    let hole = |p: DVec2| tp.holes.iter().find(|h| (h.0 - p).length() < 2e-3 && drills(2.0 * r_tool, h.1) && drills(h.1, 2.0 * r_tool)).map(|h| flat(h.1 / 2.0));
    for (n, text) in code.lines().enumerate() {
        machine.line(&mut field, n as u32 + 1, text, flat(r_tool), &hole, &mut by, &mut crashes)?;
    }
    turns(code)?;
    let stock = field.z;
    let checked = shrunk(&part, nx, ny, side_tolerance / cell);
    let area = cell * cell;
    let removed_volume = stock.iter().map(|h| (top - h) * area).sum();
    // programs say heights to a thousandth: half of one too low, and a little, is no gouge
    let tol = 6e-4;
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
    let best = reachable(&solid, nx, ny, r_tool / cell, side_tolerance / cell, floor);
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
        tp.passes.push(Pass { kind: MoveKind::Drill, z: 0.0, pts: vec![DVec2::new(1.0, 2.0)], closed: false, from: None, open: false, helix: None });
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

    /// Each of these was written once, and would have broken the cutter, the part or the machine.
    #[test]
    fn nothing_is_cut_standing_still() {
        let good = "G21 G90 G17 G94\nG0 Z5\nM3 S12000\nG4 P2\nG0 X0 Y0\nG1 Z-1 F200\nG1 X9 F800\nG83 X1 Y1 Z-3 R1 Q1 F100\nG80\nG0 Z5\nM5\nM30\n";
        assert_eq!(turns(good), Ok(()));
        for (from, to, why) in [
            ("S12000", "S0", "above 0"), ("S12000", "S-500", "above 0"), ("S12000", "SNaN", "cannot be read"), ("M3 S12000", "", "stands still"), ("M3 ", "M4 ", "wrong way"),
            ("F200", "F0", "without a feed"), ("F200", "", "without a feed"), ("F800", "F-800", "without a feed"), ("F100", "F0", "without a feed"), ("F800", "Finf", "cannot be read"), ("G4 P2", "M5", "stands still"),
        ] {
            let bad = good.replacen(from, to, 1);
            assert!(turns(&bad).is_err_and(|e| e.contains(why)), "{from} -> {to}: {:?}", turns(&bad));
        }
        let part = mill::block(DVec3::ZERO, DVec3::new(20.0, 20.0, 5.0));
        let s = MillSettings::default();
        assert!(plan(&part, &s).is_ok());
        for bad in [
            MillSettings { spindle_rpm: 0.0, ..s.clone() }, MillSettings { spindle_rpm: -500.0, ..s.clone() }, MillSettings { spindle_rpm: f64::NAN, ..s.clone() }, MillSettings { spindle_rpm: 0.4, ..s.clone() },
            MillSettings { feed: 0.0, ..s.clone() }, MillSettings { feed: -800.0, ..s.clone() }, MillSettings { feed: f64::INFINITY, ..s.clone() }, MillSettings { plunge_feed: 0.0, ..s.clone() },
            MillSettings { clearance: 0.0, ..s.clone() }, MillSettings { clearance: -10.0, ..s.clone() }, MillSettings { stock_top: -2.0, ..s.clone() }, MillSettings { stock_margin: -1.0, ..s.clone() },
            MillSettings { allowance: f64::NAN, ..s.clone() }, MillSettings { tool: Tool { flute_length: f64::NAN, ..s.tool.clone() }, ..s.clone() },
        ] {
            assert!(plan(&part, &bad).is_err(), "{bad:?}");
        }
        let c = CutSettings::default();
        for bad in [CutSettings { feed: 0.0, ..c.clone() }, CutSettings { feed: -1.0, ..c.clone() }, CutSettings { power: 0.0, ..c.clone() }, CutSettings { power: f64::NAN, ..c.clone() }, CutSettings { kerf: -0.1, ..c.clone() }, CutSettings { kerf: f64::NAN, ..c.clone() }, CutSettings { pierce: -1.0, ..c.clone() }] {
            assert!(profile_cut(&part, &bad).is_err(), "{bad:?}");
        }
        assert!(profile_cut(&part, &c).is_ok());
    }

    /// A 6 mm cutter was once sent into a hole of 3, and the check took it for a drill of 3.
    #[test]
    fn no_cutter_goes_into_a_narrower_hole() {
        let ring = |r: f64, n: u32| (0..n).map(move |k| DVec2::from_angle(k as f64 / n as f64 * 2.0 * PI) * r + DVec2::splat(20.0));
        // a round plate with a hole of 3
        let n = 64;
        let mut m = TriMesh::default();
        for z in [0.0f32, 5.0] { for r in [15.0, 1.5] { ring(r, n).for_each(|p| m.positions.push([p.x as f32, p.y as f32, z])); } }
        for k in 0..n {
            let (a, b) = (k, (k + 1) % n);
            let mut four = |a: u32, b: u32, c: u32, d: u32| m.indices.extend([a, b, c, a, c, d]);
            four(a, b, b + 2 * n, a + 2 * n);
            four(b + n, a + n, a + 3 * n, b + 3 * n);
            four(b, a, a + n, b + n);
            four(a + 2 * n, b + 2 * n, b + 3 * n, a + 3 * n);
        }
        let with = |d: f64| plan(&m, &MillSettings { tool: Tool { diameter: d, ..MillSettings::default().tool }, drill_max_diameter: 5.0, ..Default::default() }).unwrap();
        let big = with(6.0);
        assert!(big.holes.is_empty() && big.narrow == 1 && !mill_gcode(&big).0.contains("G83"));
        // it is cut free: that is told, and only of a job that goes that far
        assert!(big.comes_loose().is_some() && mill_gcode(&big).0.contains("(CHECK: it mills down to the underside of the stock at Z0.000"));
        let above = plan(&m, &MillSettings { bottom: Some(1.0), ..big.settings.clone() }).unwrap();
        assert!(above.comes_loose().is_none() && !mill_gcode(&above).0.contains("CHECK"));
        let fits = with(3.0);
        assert!(fits.holes.len() == 1 && fits.narrow == 0 && check(&m, &fits, &mill_gcode(&fits).0).unwrap().fault().is_none());
        // and if such a program came along all the same, it is found out
        let mut wrong = big.clone();
        wrong.holes = fits.holes.clone();
        wrong.passes.push(Pass { kind: MoveKind::Drill, z: 0.0, pts: vec![fits.holes[0].0], closed: false, from: None, open: false, helix: None });
        assert!(check(&m, &wrong, &mill_gcode(&wrong).0).unwrap().fault().is_some_and(|e| e.contains("into the part")));
    }
}
