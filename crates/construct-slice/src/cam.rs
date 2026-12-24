//! 2.5D milling: area clearing (roughing) at step-down levels, a finishing pass along the part's
//! walls, drilling of vertical round holes, and G-code for a 3-axis mill.
//!
//! The tool reaches down from above, so at each depth the part it must avoid is everything that
//! exists at that depth *or above it* (the union of sections from the top down). Tool-centre paths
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
    let sections: Vec<Bits> = par_map(levels.len(), |k| section_at(levels[k] + 1e-4));
    // what the tool must avoid at each level: everything at or above it
    let mut keep_out: Vec<Bits> = Vec::with_capacity(levels.len());
    // the region of the part above the first level, between top and level 0
    let mut acc = section_at(hi.z - 1e-4);
    for sct in &sections {
        for (a, b) in acc.iter_mut().zip(sct) {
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
    let per_level = par_map(levels.len(), |k| {
        let z = levels[k];
        let d = distance_inside(&g, &keep_out[k], false);
        let far = d.iter().zip(&rect).filter(|(_, q)| **q > 0.0).map(|(x, _)| *x).fold(0.0, f64::max);
        let mut passes = Vec::new();
        let first = r + s.allowance;
        let mut lvl = first;
        let mut rings = Vec::new();
        while lvl <= far + so {
            let val: Vec<f64> = d.iter().zip(&rect).map(|(x, q)| (x - lvl).min(*q)).collect();
            rings.push(contours(&g, &val));
            lvl += so;
        }
        // outside in: start in the open and work towards the part
        for loops in rings.into_iter().rev() {
            for lp in loops {
                passes.push(Pass { kind: MoveKind::Rough, z, pts: lp, closed: true });
            }
        }
        (passes, d)
    });
    let mut passes = Vec::new();
    let mut walls = Vec::new();
    for (k, (p, d)) in per_level.into_iter().enumerate() {
        passes.extend(p);
        walls.push((levels[k], d));
    }
    if s.finish {
        // one finishing loop at the tool radius, at each level, after roughing
        for (z, d) in &walls {
            let val: Vec<f64> = d.iter().zip(&rect).map(|(x, q)| (x - r).min(*q)).collect();
            for lp in contours(&g, &val) {
                passes.push(Pass { kind: MoveKind::Finish, z: *z, pts: lp, closed: true });
            }
        }
    }
    let mut holes = Vec::new();
    if s.drill_max_diameter > 0.0 {
        let low = section_at(lo.z + 1e-3);
        let high = section_at(hi.z - 1e-3);
        holes = find_holes(&g, &low, &high, bottom, s.drill_max_diameter);
        for (c, _, zb) in &holes {
            passes.push(Pass { kind: MoveKind::Drill, z: *zb, pts: vec![*c], closed: false });
        }
    }
    Ok(Toolpath { passes, settings: s.clone(), stock_min, stock_max, holes })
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
        // stay down only between neighbouring loops, a stepover apart: nothing of the part fits
        // between those; else lift
        let hop = (start - at).truncate().length();
        if (at.z - p.z).abs() < 1e-9 && hop <= s.stepover * s.tool.diameter * 1.01 {
            let _ = writeln!(o, "G1 X{:.3} Y{:.3} F{:.0}", start.x, start.y, s.feed);
            st.cut(p.kind, hop, hop / s.feed);
        } else {
            let up = safe - at.z;
            // rapids end above the stock: from there on there may be material in the way
            let down = (tp.stock_max.z + 1.0).min(safe);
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
            at = DVec3::new(q.x, q.y, p.z);
        }
    }
    let _ = writeln!(o, "G0 Z{safe:.3}\nM5\nM30");
    let _ = writeln!(o, "(cutting {:.0} mm, rapids {:.0} mm, about {:.1} min)", st.cutting_length, st.rapid_length, st.time_min);
    (o, st)
}

/// 2D profile cutting (laser, waterjet, plasma): the outline of the part's section at `z`,
/// offset outwards by half the kerf (and into holes), holes first, then outer boundaries.
/// Returns the G-code and the cut length.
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
    let m = rasterise(&g, &section(&pos, &mesh.indices, z));
    let d = distance_inside(&g, &m, false);
    let level = s.kerf / 2.0;
    // cells inside the part get a negative value so the iso-line wraps the material
    let val: Vec<f64> = (0..d.len()).map(|c| if bit(&m, c) { -level - g.cell } else { d[c] - level }).collect();
    let mut loops = contours(&g, &val);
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
}

/// Simulates a flat end mill (and drills) following `tp` through a block of stock, and
/// compares what is left with the part. 3-axis, top-down: undercuts are out of reach anyway.
/// Cuts within `side_tolerance` of a wall (the planner's own accuracy, about two of its cells)
/// are not counted as gouges; cuts into floors and tops are, at any depth.
pub fn simulate(mesh: &TriMesh, tp: &Toolpath, cell: f64, side_tolerance: f64) -> Result<Simulation, String> {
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
    // cut: every cell within the cutter's radius of the centre path goes down to the pass depth
    let mut cut = |p: DVec2, q: DVec2, z: f64, r: f64| {
        let mn = p.min(q) - DVec2::splat(r);
        let mx = p.max(q) + DVec2::splat(r);
        let i0 = (((mn.x - lo.x) / cell - 0.5).floor().max(0.0)) as usize;
        let i1 = ((((mx.x - lo.x) / cell - 0.5).ceil()).max(0.0) as usize).min(nx.saturating_sub(1));
        let j0 = (((mn.y - lo.y) / cell - 0.5).floor().max(0.0)) as usize;
        let j1 = ((((mx.y - lo.y) / cell - 0.5).ceil()).max(0.0) as usize).min(ny.saturating_sub(1));
        let d = q - p;
        let l2 = d.length_squared();
        for j in j0..=j1 {
            for i in i0..=i1 {
                let c = centre(i, j);
                let t = if l2 > 0.0 { ((c - p).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                if (p + d * t - c).length_squared() <= r * r {
                    let k = j * nx + i;
                    if z < stock[k] {
                        stock[k] = z;
                    }
                }
            }
        }
    };
    let r_tool = tp.settings.tool.diameter / 2.0;
    for pass in &tp.passes {
        if pass.pts.is_empty() {
            continue;
        }
        let r = if pass.kind == MoveKind::Drill {
            tp.holes.iter().find(|h| (h.0 - pass.pts[0]).length() < 1e-6).map(|h| h.1 / 2.0).unwrap_or(r_tool)
        } else {
            r_tool
        };
        let n = pass.pts.len();
        if n == 1 {
            cut(pass.pts[0], pass.pts[0], pass.z, r);
            continue;
        }
        for k in 0..n - 1 {
            cut(pass.pts[k], pass.pts[k + 1], pass.z, r);
        }
        if pass.closed {
            cut(pass.pts[n - 1], pass.pts[0], pass.z, r);
        }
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
    let (mut max_gouge, mut gouged_cells, mut max_rest, mut sum_rest, mut part_cells) = (0.0f64, 0usize, 0.0f64, 0.0, 0usize);
    for k in 0..stock.len() {
        // gouges against the part shrunk by the side tolerance; material left against the part
        // as it is
        if checked[k] > f64::NEG_INFINITY && stock[k] - checked[k] < -tol {
            gouged_cells += 1;
            max_gouge = max_gouge.max(checked[k] - stock[k]);
        }
        if part[k] > f64::NEG_INFINITY {
            part_cells += 1;
            let d = (stock[k] - part[k]).max(0.0);
            max_rest = max_rest.max(d);
            sum_rest += d;
        }
    }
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

    /// Every rapid of the G-code as a machine reads it stays above the stock, with the settings
    /// one starts with too, and steps larger than the way left above a pass.
    #[test]
    fn rapids_stay_above_the_stock() {
        for (stepdown, clearance) in [(2.0, MillSettings::default().clearance), (5.0, 3.0), (0.5, 0.5)] {
            let s = MillSettings { stepdown, clearance, ..MillSettings::default() };
            let tp = plan(&pocket_block(), &s).unwrap();
            let (g, _) = mill_gcode(&tp);
            let (mut z, mut rapids, mut plunges) = (f64::INFINITY, 0, 0);
            for l in g.lines().filter(|l| l.starts_with("G0 ") || l.starts_with("G1 ")) {
                let to = l.split(' ').find_map(|w| w.strip_prefix('Z')).map_or(z, |v| v.parse().unwrap());
                if l.starts_with("G0 ") {
                    assert!(to > tp.stock_max.z && z > tp.stock_min.z - 1e-9, "{l}");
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
        tp.passes.push(Pass { kind: MoveKind::Drill, z: 0.0, pts: vec![DVec2::new(1.0, 2.0)], closed: false });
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
