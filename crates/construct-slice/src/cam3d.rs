//! 3D milling: parallel (raster) finishing over a part with a ball or flat end mill, by
//! drop-cutter: at each point along each line the tool is lowered until it first touches
//! the part's triangles (a vertex, an edge or a facet).

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cutter {
    Ball,
    Flat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finish3d {
    pub cutter: Cutter,
    pub diameter: f64,
    /// Distance between raster lines (mm).
    pub stepover: f64,
    /// Distance between points along a line before simplification (mm).
    pub step: f64,
    /// Lines run along x (0°) or y (90°).
    pub along_y: bool,
    /// Lowest tip height (the stock's floor).
    pub floor: f64,
    /// Beyond the part's outline on each side (mm).
    pub margin: f64,
    pub feed: f64,
    pub plunge_feed: f64,
    pub spindle_rpm: f64,
    /// Rapid height above the part's top.
    pub clearance: f64,
    /// Points that stay within this of a straight line are dropped (mm).
    pub tolerance: f64,
    /// What is steeper than this (rad) is done in level rounds, a stepover apart in height, and
    /// not in lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steep: Option<f64>,
}

impl Default for Finish3d {
    fn default() -> Self {
        Finish3d { cutter: Cutter::Ball, diameter: 6.0, stepover: 0.5, step: 0.25, along_y: false, floor: f64::NEG_INFINITY, margin: 0.0, feed: 1200.0, plunge_feed: 300.0, spindle_rpm: 15000.0, clearance: 5.0, tolerance: 0.005, steep: None }
    }
}

/// The tool-tip paths: one polyline per raster line, zig-zag.
#[derive(Debug, Clone)]
pub struct Path3d {
    pub lines: Vec<Vec<DVec3>>,
    /// For each line, the height at which the tool can go straight to it from the end of the one
    /// before; infinite where it lifts in between.
    pub over: Vec<f64>,
    pub settings: Finish3d,
    pub top: f64,
}

struct Tri {
    a: DVec3,
    b: DVec3,
    c: DVec3,
    n: DVec3,
    lo: DVec2,
    hi: DVec2,
    top: f64,
}

fn inside_xy(p: DVec2, t: &Tri) -> bool {
    let (a, b, c) = (t.a.truncate(), t.b.truncate(), t.c.truncate());
    let d = (b - a).perp_dot(c - a);
    if d.abs() < 1e-14 {
        return false;
    }
    let w1 = (p - a).perp_dot(c - a) / d;
    let w2 = (b - a).perp_dot(p - a) / d;
    w1 >= -1e-12 && w2 >= -1e-12 && w1 + w2 <= 1.0 + 1e-12
}

fn plane_z(p: DVec2, t: &Tri) -> f64 {
    // n·(q − a) = 0 → z
    t.a.z - (t.n.x * (p.x - t.a.x) + t.n.y * (p.y - t.a.y)) / t.n.z
}

/// Highest tip height at which a ball of radius r centred over `p` touches the triangle.
fn drop_ball(p: DVec2, r: f64, t: &Tri) -> f64 {
    let mut best = f64::NEG_INFINITY;
    // facet: the centre sits r along the (upward) normal from the contact point
    if t.n.z > 1e-12 {
        let q = p - t.n.truncate() * r;
        if inside_xy(q, t) {
            best = best.max(plane_z(q, t) + r * t.n.z - r);
        }
    }
    // vertices
    for v in [t.a, t.b, t.c] {
        let h2 = (v.truncate() - p).length_squared();
        if h2 <= r * r {
            best = best.max(v.z + (r * r - h2).sqrt() - r);
        }
    }
    // edges: the centre on the cylinder of radius r about the edge's line
    for (a, b) in [(t.a, t.b), (t.b, t.c), (t.c, t.a)] {
        let e = b - a;
        let len = e.length();
        if len < 1e-12 {
            continue;
        }
        let u = e / len;
        let k = 1.0 - u.z * u.z;
        if k < 1e-12 {
            continue; // vertical edges touch first at their ends
        }
        let (dx, dy) = (p.x - a.x, p.y - a.y);
        let s0 = dx * u.x + dy * u.y;
        // Z = centre z − a.z:  k Z² − 2 s0 uz Z + (dx² + dy² − s0² − r²) = 0
        let cq = dx * dx + dy * dy - s0 * s0 - r * r;
        let disc = s0 * s0 * u.z * u.z - k * cq;
        if disc < 0.0 {
            continue;
        }
        let z = (s0 * u.z + disc.sqrt()) / k;
        let along = s0 + z * u.z;
        if along >= 0.0 && along <= len {
            best = best.max(a.z + z - r);
        }
    }
    best
}

/// Highest tip height at which a flat disc of radius r centred over `p` touches the triangle.
fn drop_flat(p: DVec2, r: f64, t: &Tri) -> f64 {
    let mut best = f64::NEG_INFINITY;
    let mut take = |q: DVec2, z: f64| {
        if (q - p).length_squared() <= r * r * (1.0 + 1e-12) {
            best = best.max(z);
        }
    };
    for v in [t.a, t.b, t.c] {
        take(v.truncate(), v.z);
    }
    // edge ∩ disc: the ends of the clipped segment (z is linear along it)
    for (a, b) in [(t.a, t.b), (t.b, t.c), (t.c, t.a)] {
        let d = (b - a).truncate();
        let f = a.truncate() - p;
        let qa = d.length_squared();
        if qa < 1e-14 {
            continue;
        }
        let qb = 2.0 * f.dot(d);
        let qc = f.length_squared() - r * r;
        let disc = qb * qb - 4.0 * qa * qc;
        if disc < 0.0 {
            continue;
        }
        for s in [(-qb - disc.sqrt()) / (2.0 * qa), (-qb + disc.sqrt()) / (2.0 * qa)] {
            if (0.0..=1.0).contains(&s) {
                let q = a + (b - a) * s;
                take(q.truncate(), q.z);
            }
        }
    }
    // facet: the disc's rim point up the slope (or the centre on a level facet)
    if t.n.z > 1e-12 {
        let g = -t.n.truncate();
        let q = if g.length() > 1e-12 { p + g.normalize() * r } else { p };
        if inside_xy(q, t) {
            take(q, plane_z(q, t));
        }
    }
    best
}

/// How low the cutter can go anywhere over the part.
pub(crate) struct Dropper {
    tris: Vec<Tri>,
    /// A coarse grid of the triangles by their xy box.
    bins: Vec<Vec<u32>>,
    size: (usize, usize),
    cell: f64,
    lo: DVec3,
    hi: DVec3,
    floor: f64,
    r: f64,
    cutter: Cutter,
}

fn bin(v: f64, o: f64, cell: f64, n: usize) -> usize {
    (((v - o) / cell).floor().max(0.0) as usize).min(n - 1)
}

impl Dropper {
    pub(crate) fn new(mesh: &TriMesh, s: &Finish3d, r: f64) -> Result<Dropper, String> {
        if mesh.indices.is_empty() {
            return Err("nothing to machine".into());
        }
        let tris: Vec<Tri> = mesh
            .indices
            .chunks_exact(3)
            .filter_map(|t| {
                let v = |i: u32| {
                    let p = mesh.positions[i as usize];
                    DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
                };
                let (a, b, c) = (v(t[0]), v(t[1]), v(t[2]));
                let n = (b - a).cross(c - a);
                let n = n.try_normalize()?;
                // only the side seen from above matters to a tool coming down
                let n = if n.z < 0.0 { -n } else { n };
                Some(Tri { a, b, c, n, lo: a.truncate().min(b.truncate()).min(c.truncate()), hi: a.truncate().max(b.truncate()).max(c.truncate()), top: a.z.max(b.z).max(c.z) })
            })
            .collect();
        let (lo, hi) = tris.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(l, h), t| (l.min(t.a).min(t.b).min(t.c), h.max(t.a).max(t.b).max(t.c)));
        let floor = if s.floor.is_finite() { s.floor } else { lo.z };
        // a coarse grid of triangles by xy box, for speed
        let cell = (2.0 * r).max(1.0);
        let gx = (((hi.x - lo.x) / cell).ceil() as usize).max(1);
        let gy = (((hi.y - lo.y) / cell).ceil() as usize).max(1);
        if gx * gy > 4_000_000 {
            return Err("the part is too large for this tool; use a larger tool or split it".into());
        }
        let mut bins: Vec<Vec<u32>> = vec![Vec::new(); gx * gy];
        for (k, t) in tris.iter().enumerate() {
            for j in bin(t.lo.y - r, lo.y, cell, gy)..=bin(t.hi.y + r, lo.y, cell, gy) {
                for i in bin(t.lo.x - r, lo.x, cell, gx)..=bin(t.hi.x + r, lo.x, cell, gx) {
                    bins[j * gx + i].push(k as u32);
                }
            }
        }
        // the highest first: once the tip stands over the next one, no other can hold it up
        bins.iter_mut().for_each(|b| b.sort_by(|x, y| tris[*y as usize].top.total_cmp(&tris[*x as usize].top)));
        Ok(Dropper { tris, bins, size: (gx, gy), cell, lo, hi, floor, r, cutter: s.cutter })
    }

    /// The lowest the tip can go at a place.
    pub(crate) fn drop(&self, p: DVec2) -> f64 {
        let Dropper { tris, bins, size: (gx, gy), cell, lo, hi, floor, r, cutter } = self;
        let (r, cell) = (*r, *cell);
        let mut z = *floor;
        if p.x < lo.x - r || p.x > hi.x + r || p.y < lo.y - r || p.y > hi.y + r {
            return z;
        }
        for &k in &bins[bin(p.y, lo.y, cell, *gy) * gx + bin(p.x, lo.x, cell, *gx)] {
            let t = &tris[k as usize];
            if t.top <= z {
                break;
            }
            if p.x + r < t.lo.x || p.x - r > t.hi.x || p.y + r < t.lo.y || p.y - r > t.hi.y {
                continue;
            }
            let h = match cutter {
                Cutter::Ball => drop_ball(p, r, t),
                Cutter::Flat => drop_flat(p, r, t),
            };
            z = z.max(h);
        }
        z
    }
}

/// Plans parallel finishing over the part.
pub fn finish(mesh: &TriMesh, s: &Finish3d) -> Result<Path3d, String> {
    finish_round(mesh, None, s, &std::sync::atomic::AtomicBool::new(false))
}

/// The same, over what holds the part too, that far away from it.
pub(crate) fn finish_round(mesh: &TriMesh, fixtures: Option<(&TriMesh, f64)>, s: &Finish3d, stop: &std::sync::atomic::AtomicBool) -> Result<Path3d, String> {
    if !(s.diameter > 0.0 && s.stepover > 0.0 && s.step > 0.0) {
        return Err("the tool diameter, stepover and step must be positive".into());
    }
    if !(s.spindle_rpm >= 0.5 && s.feed >= 0.5 && s.plunge_feed >= 0.5 && [s.spindle_rpm, s.feed, s.plunge_feed].iter().all(|v| v.is_finite())) {
        return Err("the spindle's speed and the feeds have to be at least 1, or the cutter is driven in standing still".into());
    }
    if !(s.clearance >= cam::OVER && s.clearance.is_finite()) {
        return Err(format!("rapid moves have to go at least {} mm over all there is, not {} mm", cam::OVER, s.clearance));
    }
    let part = Dropper::new(mesh, s, s.diameter / 2.0)?;
    let (lo, hi) = (part.lo, part.hi);
    let held = match fixtures {
        Some((f, away)) => Some((Dropper::new(f, &Finish3d { floor: -1e9, ..s.clone() }, s.diameter / 2.0 + away)?, away)),
        None => None,
    };
    // (a wider ball stands higher beside a clamp than the cutter would: that is on the safe side)
    let drop = |p: DVec2| held.iter().map(|(h, away)| h.drop(p) + away).fold(part.drop(p), f64::max);
    let m = s.margin.max(0.0);
    let (a0, a1, b0, b1) = if s.along_y { (lo.y - m, hi.y + m, lo.x - m, hi.x + m) } else { (lo.x - m, hi.x + m, lo.y - m, hi.y + m) };
    let heights = |q: DVec2| DVec3::new(q.x, q.y, drop(q));
    let near = (s.tolerance * 0.5).max(1e-5);
    let slopes = match s.steep {
        Some(limit) if !(10f64.to_radians()..=80f64.to_radians()).contains(&limit) => return Err(format!("what counts as steep begins between 10 and 80 degrees, not at {:.0}", limit.to_degrees())),
        Some(limit) => {
            let pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
            let faces: Vec<f64> = cam::floors(&pos, &mesh.indices).iter().map(|f| f.0).collect();
            Some((limit, faces))
        }
        None => None,
    };
    let bare = |p: DVec2| part.drop(p);
    let ground = slopes.as_ref().map(|(limit, faces)| steep::Ground {
        drop: &drop,
        part: held.is_some().then_some(&bare),
        lo: lo.truncate(),
        hi: hi.truncate(),
        beyond: s.diameter / 2.0 + 3.0 * s.stepover,
        top: hi.z,
        floor: part.floor,
        faces,
        stepover: s.stepover,
        limit: *limit,
        tolerance: s.tolerance.max(1e-4),
        stop,
    });
    let slopes = ground.as_ref().map(steep::Slopes::new);
    let nl = ((b1 - b0) / s.stepover).ceil() as usize + 1;
    let np = ((a1 - a0) / s.step).ceil() as usize + 1;
    let lines = par_map(nl, |li| {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return vec![];
        }
        let b = (b0 + li as f64 * s.stepover).min(b1);
        let at = |a: f64| {
            let p = if s.along_y { DVec2::new(b, a) } else { DVec2::new(a, b) };
            DVec3::new(p.x, p.y, drop(p))
        };
        let samples: Vec<DVec3> = (0..np).map(|k| at((a0 + k as f64 * s.step).min(a1))).collect();
        // adaptive: where the straight move between two samples would pass below what the
        // tool needs at its middle, put the middle in (to a depth of 8 halvings)
        let mut pts = vec![samples[0]];
        for w in samples.windows(2) {
            refine(w[0], w[1], &heights, near, 8, &mut pts);
        }
        if slopes.is_some() {
            return pts;
        }
        if li % 2 == 1 {
            pts.reverse();
        }
        // half the tolerance for the chords between samples, half for simplifying
        simplify(&pts, s.tolerance * 0.5)
    });
    if stop.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(mill::STOPPED.into());
    }
    // whether each goes on from the one before: between neighbouring lines, if the step is short
    let (lines, joined): (Vec<Vec<DVec3>>, Vec<bool>) = match (&ground, &slopes) {
        (Some(w), Some(g)) => {
            let ways: Vec<steep::Way> = g.rounds(w).into_iter().chain(steep::lines(lines.iter().map(|l| g.gentle(l)).collect(), s.stepover)).collect();
            (par_map(ways.len(), |k| simplify(&ways[k].pts, s.tolerance * 0.5)), ways.iter().map(|w| w.joined).collect())
        }
        _ => {
            let joined = (0..lines.len()).map(|k| k > 0 && (lines[k][0] - *lines[k - 1].last().unwrap()).truncate().length() <= s.stepover * 1.5 + 1e-9).collect();
            (lines, joined)
        }
    };
    if stop.load(std::sync::atomic::Ordering::Relaxed) {
        return Err(mill::STOPPED.into());
    }
    let mut over = vec![f64::INFINITY; lines.len()];
    for k in (1..lines.len()).filter(|k| joined[*k]) {
        let (a, b): (DVec3, DVec3) = (*lines[k - 1].last().unwrap(), lines[k][0]);
        let n = ((b - a).truncate().length() / s.step.min(0.1)).ceil().max(1.0) as usize;
        over[k] = (0..=n).map(|i| drop(a.truncate().lerp(b.truncate(), i as f64 / n as f64))).fold(a.z.max(b.z), f64::max);
    }
    Ok(Path3d { lines, over, settings: s.clone(), top: hi.z })
}

/// Pushes the points after `a` up to `b`, adding middles wherever the straight move from
/// `a` to `b` would pass more than `tol` off the height the tool needs there. Above it matters
/// as well: at a step a middle that is still low says nothing about the rest of the way up.
fn refine(a: DVec3, b: DVec3, f: &dyn Fn(DVec2) -> DVec3, tol: f64, depth: u32, out: &mut Vec<DVec3>) {
    if depth > 0 {
        let m = f((a.truncate() + b.truncate()) / 2.0);
        if (m.z - (a.z + b.z) / 2.0).abs() > tol {
            refine(a, m, f, tol, depth - 1, out);
            refine(m, b, f, tol, depth - 1, out);
            return;
        }
    }
    out.push(b);
}

/// Drops points that lie within `tol` of the line through their kept neighbours.
pub(crate) fn simplify(pts: &[DVec3], tol: f64) -> Vec<DVec3> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    let mut anchor = 0;
    for i in 1..pts.len() - 1 {
        // can the segment anchor → i+1 stand for everything between?
        let (a, b) = (pts[anchor], pts[i + 1]);
        let d = b - a;
        let l2 = d.length_squared().max(1e-24);
        let ok = (anchor + 1..=i).all(|k| {
            let t = ((pts[k] - a).dot(d) / l2).clamp(0.0, 1.0);
            (a + d * t - pts[k]).length() <= tol
        });
        if !ok {
            out.push(pts[i]);
            anchor = i;
        }
    }
    out.push(pts[pts.len() - 1]);
    out
}

/// G-code for the finishing paths (tip positions; set the tool length to the tip).
pub fn finish_gcode(p: &Path3d) -> (String, f64) {
    let s = &p.settings;
    let safe = p.top + s.clearance;
    let mut o = String::new();
    let _ = writeln!(o, "(generated by Construct {}: 3D {} finish, {} {:.3} mm, stepover {} mm)", env!("CARGO_PKG_VERSION"), if s.steep.is_some() { "steep and shallow" } else { "parallel" }, if s.cutter == Cutter::Ball { "ball" } else { "flat" }, s.diameter, s.stepover);
    o += "(for a part that is cleared already: it goes straight down to the surface)\n";
    o += "G21 G90 G17 G94\n";
    let _ = writeln!(o, "M3 S{:.0}", s.spindle_rpm);
    let _ = writeln!(o, "G0 Z{safe:.3}");
    let mut len = 0.0;
    for (i, l) in p.lines.iter().enumerate() {
        let Some(first) = l.first() else { continue };
        let linked = i > 0 && p.over[i].is_finite();
        if linked {
            let q = p.lines[i - 1].last().unwrap();
            let z = p.over[i];
            let _ = writeln!(o, "G1 Z{z:.4} F{:.0}", s.plunge_feed);
            let _ = writeln!(o, "G1 X{:.4} Y{:.4} F{:.0}", first.x, first.y, s.feed);
            len += (first.truncate() - q.truncate()).length();
        } else {
            if i > 0 {
                let _ = writeln!(o, "G0 Z{safe:.3}");
            }
            let _ = writeln!(o, "G0 X{:.4} Y{:.4}", first.x, first.y);
        }
        let _ = writeln!(o, "G1 Z{:.4} F{:.0}", first.z, s.plunge_feed);
        for (k, q) in l.iter().enumerate().skip(1) {
            len += (*q - l[k - 1]).length();
            if k == 1 {
                let _ = writeln!(o, "G1 X{:.4} Y{:.4} Z{:.4} F{:.0}", q.x, q.y, q.z, s.feed);
            } else {
                let _ = writeln!(o, "G1 X{:.4} Y{:.4} Z{:.4}", q.x, q.y, q.z);
            }
        }
    }
    let _ = writeln!(o, "G0 Z{safe:.3}\nM5\nM30\n(cutting {:.0} mm, about {:.1} min)", len, len / s.feed);
    (o, len)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The upper half of a sphere of radius `rad` (centre at the origin), as a fine UV mesh,
    /// with its flat base.
    fn dome(rad: f64, nu: usize, nv: usize) -> TriMesh {
        let mut positions = vec![[0.0, 0.0, rad as f32]];
        for j in 1..=nv {
            let th = std::f64::consts::FRAC_PI_2 * j as f64 / nv as f64;
            for i in 0..nu {
                let ph = std::f64::consts::TAU * i as f64 / nu as f64;
                positions.push([(rad * th.sin() * ph.cos()) as f32, (rad * th.sin() * ph.sin()) as f32, (rad * th.cos()) as f32]);
            }
        }
        let ring = |j: usize, i: usize| 1 + (j * nu + i % nu) as u32;
        let mut indices = Vec::new();
        for i in 0..nu {
            indices.extend([0, ring(0, i), ring(0, i + 1)]);
        }
        for j in 0..nv - 1 {
            for i in 0..nu {
                indices.extend([ring(j, i), ring(j + 1, i), ring(j + 1, i + 1)]);
                indices.extend([ring(j, i), ring(j + 1, i + 1), ring(j, i + 1)]);
            }
        }
        TriMesh { positions, indices }
    }

    #[test]
    fn ball_finish_follows_a_dome_and_never_gouges() {
        let rad = 20.0;
        let m = dome(rad, 180, 60);
        let s = Finish3d { cutter: Cutter::Ball, diameter: 6.0, stepover: 1.0, step: 0.25, floor: 0.0, margin: 4.0, ..Default::default() };
        let p = finish(&m, &s).unwrap();
        let r = 3.0;
        let mut checked = 0;
        for l in &p.lines {
            for q in l {
                let h = q.truncate().length();
                // over the dome the ball's centre sits rad + r from the sphere's centre
                if h < (rad + r) * 0.95 {
                    let expect = ((rad + r).powi(2) - h * h).sqrt() - r;
                    // a faceted dome lies inside the sphere: up to the facets' sag lower
                    assert!(q.z <= expect + 1e-6 && q.z >= expect - 0.03, "at {q}: {} vs {expect}", q.z);
                    checked += 1;
                }
            }
        }
        assert!(checked > 200);
        // gouge check: no mesh vertex inside the ball anywhere along the (simplified) path
        let verts: Vec<DVec3> = m.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
        for l in &p.lines {
            for w in l.windows(2) {
                for k in 0..=8 {
                    let q = w[0] + (w[1] - w[0]) * (k as f64 / 8.0);
                    let c = q + DVec3::Z * r;
                    for v in &verts {
                        assert!((*v - c).length() >= r - s.tolerance - 1e-6, "gouge at {q} by {} (vertex {v})", r - (*v - c).length());
                    }
                }
            }
        }
        let (g, len) = finish_gcode(&p);
        assert!(g.contains("M3 S15000") && len > 0.0);
    }

    #[test]
    fn flat_end_mill_rides_on_the_highest_point_under_it() {
        // a 20 × 20 × 10 block: a 6 mm flat cutter is on top whenever any of its disc is over
        // the block, and on the floor once wholly clear of it
        let b = |x: f32, y: f32, z: f32| [x * 20.0, y * 20.0, z * 10.0];
        let positions = vec![b(0., 0., 0.), b(1., 0., 0.), b(1., 1., 0.), b(0., 1., 0.), b(0., 0., 1.), b(1., 0., 1.), b(1., 1., 1.), b(0., 1., 1.)];
        let indices = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        let m = TriMesh { positions, indices };
        let s = Finish3d { cutter: Cutter::Flat, diameter: 6.0, stepover: 2.0, step: 0.5, floor: 0.0, margin: 6.0, tolerance: 0.0, ..Default::default() };
        let p = finish(&m, &s).unwrap();
        for l in &p.lines {
            for q in l {
                // distance from the cutter's axis to the block's square (in xy)
                let dx = (-q.x).max(q.x - 20.0).max(0.0);
                let dy = (-q.y).max(q.y - 20.0).max(0.0);
                let d = (dx * dx + dy * dy).sqrt();
                let want = if d <= 3.0 + 1e-9 { 10.0 } else { 0.0 };
                assert!((q.z - want).abs() < 1e-9, "at {q}: d {d}");
            }
        }
        // the ball version reaches over the edge on its curve: 3 − √(9 − d²) below the top
        let sb = Finish3d { cutter: Cutter::Ball, ..s.clone() };
        let pb = finish(&m, &sb).unwrap();
        for q in pb.lines.iter().flatten() {
            let dx = (-q.x).max(q.x - 20.0).max(0.0);
            let dy = (-q.y).max(q.y - 20.0).max(0.0);
            let d = (dx * dx + dy * dy).sqrt();
            if d <= 3.0 {
                let want = (10.0 + (9.0 - d * d).sqrt() - 3.0).max(0.0);
                assert!((q.z - want).abs() < 1e-9, "at {q}: {} vs {want}", q.z);
            }
        }
    }
}
