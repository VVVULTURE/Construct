//! Turning: the part spins about the z axis; its turned envelope (largest radius at each z)
//! is roughed from round stock in passes toward the chuck (−z) and finished in one pass,
//! for a tool that cannot plunge steeper than its relief allows.

use super::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnSettings {
    /// Stock diameter (mm); 0 = the part's largest diameter plus 2 mm.
    pub stock_diameter: f64,
    /// Radial depth of each roughing pass (mm).
    pub depth_of_cut: f64,
    /// Material left on the radius for the finishing pass (mm).
    pub allowance: f64,
    /// The steepest the tool can dive toward the chuck, from the z axis (degrees; 90 = straight in).
    pub max_plunge_angle: f64,
    /// Sampling along z (mm).
    pub step: f64,
    /// Feed per revolution (mm/rev) for roughing and finishing.
    pub rough_feed: f64,
    pub finish_feed: f64,
    pub spindle_rpm: f64,
    /// Face the end of the stock first.
    pub face: bool,
    /// How far past the part's end the stock sticks out (mm).
    pub face_stock: f64,
    /// Radius of the tool's nose (mm); 0 = a sharp point. Inserts come with 0.2, 0.4, 0.8 and
    /// 1.2 (02, 04, 08 and 12 at the end of their ISO name).
    #[serde(default = "nose")]
    pub nose_radius: f64,
}

fn nose() -> f64 {
    0.4
}

impl TurnPath {
    /// How much of the length (mm) is a recess the tool cannot dive into.
    pub fn unreached(&self) -> f64 {
        (1..self.zs.len()).filter(|i| self.reach[*i] - self.profile[*i] > 1e-6).map(|i| self.zs[i] - self.zs[i - 1]).sum()
    }
}

impl Default for TurnSettings {
    fn default() -> Self {
        TurnSettings { stock_diameter: 0.0, depth_of_cut: 1.0, allowance: 0.2, max_plunge_angle: 30.0, step: 0.05, rough_feed: 0.25, finish_feed: 0.08, spindle_rpm: 1200.0, face: true, face_stock: 1.0, nose_radius: nose() }
    }
}

/// A turning job: (z, radius) paths, each cut toward the chuck. They are ways of the corner that
/// the nose's lowest and foremost points make, which is where a tool is measured, so the program
/// runs without G41/G42.
#[derive(Debug, Clone)]
pub struct TurnPath {
    pub zs: Vec<f64>,
    /// Largest radius of the part at each z.
    pub profile: Vec<f64>,
    /// What the tool can reach from outside (the profile, with recesses it cannot dive into
    /// left filled).
    pub reach: Vec<f64>,
    /// From outside to the middle, and past it by the nose's radius, or a pip would stay; two
    /// places for each cut.
    pub facing: Vec<DVec2>,
    /// Those that do not start at the free end start just off the stock, behind a shoulder.
    pub rough: Vec<Vec<DVec2>>,
    pub finish: Vec<DVec2>,
    pub stock_radius: f64,
    pub z_end: f64,
    pub settings: TurnSettings,
}

/// The part's largest radius about the z axis at height z (−∞ if nothing is there).
fn radius_at(tris: &[[DVec3; 3]], z: f64) -> f64 {
    let mut best = f64::NEG_INFINITY;
    for t in tris {
        let (lo, hi) = (t[0].z.min(t[1].z).min(t[2].z), t[0].z.max(t[1].z).max(t[2].z));
        if z < lo || z > hi {
            continue;
        }
        // the plane cuts the triangle along a segment; the distance from the axis is convex
        // along it, so the largest is at an end
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (za, zb) = (a.z, b.z);
            if (za - z) * (zb - z) > 0.0 {
                continue;
            }
            let p = if (zb - za).abs() < 1e-12 {
                // an edge lying in the plane: both ends count
                best = best.max(a.truncate().length());
                b
            } else {
                a + (b - a) * ((z - za) / (zb - za))
            };
            best = best.max(p.truncate().length());
        }
    }
    best
}

/// How far a part is from round about the z axis: the most by which its outline's distance from the axis differs at one height
/// (mm), and that height. Holes within the outline do not count, nor what is thinner than `step` along the axis.
///
/// A mesh of a round body has flats of its own, as deep as the mesh is exact: up to `within`, square to what a lathe would
/// make of the part, nothing is told. (On a flat slope they make more of a difference at one height.)
pub fn off_round(mesh: &TriMesh, step: f64, within: f64) -> Option<(f64, f64)> {
    let mut tris: Vec<[DVec3; 3]> = mesh.indices.chunks_exact(3).map(|t| [0, 1, 2].map(|k| DVec3::from(mesh.positions[t[k] as usize].map(f64::from)))).collect();
    let low = |t: &[DVec3; 3]| t[0].z.min(t[1].z).min(t[2].z);
    tris.sort_by(|a, b| low(a).total_cmp(&low(b)));
    // between the heights of the corners the outline changes evenly: just beside each of them, and in the middle, is enough
    let mut at: Vec<f64> = tris.iter().flatten().map(|p| p.z).collect();
    at.sort_by(f64::total_cmp);
    let top = at.last().copied();
    at.dedup_by(|a, b| *a - *b < step);
    at.extend(top.filter(|t| at.last().is_some_and(|l| l < t)));
    let heights: Vec<f64> = at.windows(2).flat_map(|w| { let d = w[1] - w[0]; [w[0] + 1e-3 * d, w[0] + 0.5 * d, w[1] - 1e-3 * d] }).collect();
    // the least and the most of it at each height; the most is what a lathe makes
    let all = par_map(heights.len(), |k| out_of_round(&tris[..tris.partition_point(|t| low(t) <= heights[k])], heights[k]));
    let turned: Vec<DVec2> = heights.iter().zip(&all).map(|(z, r)| DVec2::new(*z, r.1)).collect();
    let square = |k: usize| {
        let p = DVec2::new(heights[k], all[k].0);
        let mut near = all[k].1 - all[k].0;
        let mut look = |a: DVec2, b: DVec2| {
            let d = b - a;
            near = near.min((a + d * ((p - a).dot(d) / d.length_squared().max(1e-24)).clamp(0.0, 1.0) - p).length());
            (b.x - p.x).abs() < near
        };
        (k + 1..turned.len()).all(|i| look(turned[i - 1], turned[i]));
        (0..k).rev().all(|i| look(turned[i + 1], turned[i]));
        near
    };
    (0..heights.len()).filter(|k| all[*k].1 - all[*k].0 > within && square(*k) > within).map(|k| (all[k].1 - all[k].0, heights[k])).reduce(|a, b| if b.0 > a.0 { b } else { a })
}

/// The smallest and the largest distance of the outline from the axis at one height, over all angles.
fn out_of_round(tris: &[[DVec3; 3]], z: f64) -> (f64, f64) {
    // the section, as pieces from one angle on to another
    let mut cut: Vec<(DVec2, DVec2)> = Vec::new();
    for t in tris.iter().filter(|t| t[0].z.max(t[1].z).max(t[2].z) > z) {
        let ends: Vec<DVec2> = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].into_iter().filter(|(a, b)| (a.z > z) != (b.z > z)).map(|(a, b)| a.lerp(b, (z - a.z) / (b.z - a.z)).truncate()).collect();
        if let [a, b] = ends[..] {
            let turned = a.perp_dot(b);
            // (one that points at the axis is seen from there as a corner of its neighbours)
            if turned.abs() > 1e-12 {
                cut.push(if turned > 0.0 { (a, b) } else { (b, a) });
            }
        }
    }
    if cut.is_empty() {
        return (0.0, 0.0);
    }
    let angle = |p: DVec2| p.to_angle().rem_euclid(2.0 * PI);
    let mut ends: Vec<f64> = Vec::with_capacity(3 * cut.len());
    for (a, b) in &cut {
        ends.extend([angle(*a), angle(*b)]);
        // where it is nearest to the axis
        let d = *b - *a;
        let t = -a.dot(d) / d.length_squared();
        if t > 0.0 && t < 1.0 {
            ends.push(angle(*a + d * t));
        }
    }
    ends.sort_by(f64::total_cmp);
    // corners that meet are not at the same angle to the last digit
    const SAME: f64 = 1e-5;
    ends.dedup_by(|a, b| *a - *b < SAME);
    if ends.len() > 1 && ends[0] + 2.0 * PI - ends[ends.len() - 1] < SAME {
        ends.pop();
    }
    // the outermost piece just after each of these angles and just before the next
    let hair = 2.0 * SAME;
    let n = ends.len();
    let mut far = vec![[0.0f64; 2]; n];
    for (a, b) in &cut {
        let (from, over) = (angle(*a), a.angle_to(*b));
        let first = ends.partition_point(|e| *e < from - SAME);
        for k in 0..n {
            let i = (first + k) % n;
            let (e, next) = (ends[i], ends[(i + 1) % n]);
            let gone = (e - from + SAME).rem_euclid(2.0 * PI) - SAME;
            if gone >= over - SAME {
                break;
            }
            let gap = (next - e).rem_euclid(2.0 * PI);
            for (s, dir) in [e + hair.min(gap / 2.0), next - hair.min(gap / 2.0)].into_iter().enumerate() {
                // where the ray meets the line through both ends
                let u = DVec2::from_angle(dir);
                let r = a.perp_dot(*b) / u.perp_dot(*b - *a);
                far[i][s] = far[i][s].max(r);
            }
        }
    }
    far.iter().flatten().fold((f64::INFINITY, 0.0), |(l, h): (f64, f64), r| (l.min(*r), h.max(*r)))
}

/// Where the corner of a tool with a round nose has to be so that the nose just touches the
/// profile: (z, radius) points over the whole length, by z.
fn beside_nose(zs: &[f64], reach: &[f64], nose: f64) -> Vec<DVec2> {
    let mut line = simplify2(&zs.iter().zip(reach).map(|(z, r)| DVec2::new(*z, *r)).collect::<Vec<_>>());
    if nose <= 0.0 {
        return line;
    }
    // at both ends the part goes on as it is there
    let (first, last) = (line[0], line[line.len() - 1]);
    line.insert(0, DVec2::new(first.x - 3.0 * nose, first.y));
    line.push(DVec2::new(last.x + 3.0 * nose, last.y));
    // the nose's middle, over z: the highest that any piece within reach holds it
    let middle = |z: f64| -> f64 {
        let from = line.partition_point(|p| p.x < z - nose).saturating_sub(1);
        let mut best = f64::NEG_INFINITY;
        for w in line[from..].windows(2) {
            let (a, b) = (w[0], w[1]);
            if a.x > z + nose {
                break;
            }
            let on = |t: f64| {
                let off = t - z;
                let r = if b.x - a.x > 1e-12 { a.y + (b.y - a.y) * ((t - a.x) / (b.x - a.x)) } else { a.y.max(b.y) };
                if off.abs() <= nose { r + (nose * nose - off * off).sqrt() } else { f64::NEG_INFINITY }
            };
            let (lo, hi) = (a.x.max(z - nose), b.x.min(z + nose));
            if lo > hi {
                continue;
            }
            let slope = (b.y - a.y) / (b.x - a.x).max(1e-12);
            let touch = z + nose * slope / (1.0 + slope * slope).sqrt();
            best = best.max(on(lo)).max(on(hi)).max(on(touch.clamp(lo, hi)));
        }
        best
    };
    let mut at: Vec<f64> = line.iter().flat_map(|p| [p.x - nose, p.x, p.x + nose]).flat_map(|z| [z - 1e-4, z, z + 1e-4]).collect();
    // where the part gets thicker from its chuck end on, the nose touches it there only from a
    // little past the end
    let steep = line.windows(2).filter(|w| w[0].x < first.x + nose && w[1].y > w[0].y).map(|w| (w[1].y - w[0].y) / (w[1] - w[0]).length()).fold(0.0, f64::max);
    let (from, to) = (first.x - nose * steep, last.x + nose);
    at.retain(|z| *z > from && *z < to);
    at.extend([from, to]);
    at.sort_by(f64::total_cmp);
    at.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let mut out = vec![DVec2::new(from, middle(from))];
    for z in &at[1..] {
        // halved until a straight way between two places is true to 0.001 mm
        let mut todo = vec![(DVec2::new(*z, middle(*z)), 0)];
        while let Some((b, depth)) = todo.pop() {
            let a = out[out.len() - 1];
            let m = (a.x + b.x) / 2.0;
            let r = middle(m);
            let off = (r - (a.y + b.y) / 2.0).abs() / (1.0 + ((b.y - a.y) / (b.x - a.x)).powi(2)).sqrt();
            if (off > 0.001 || (depth == 0 && b.x - a.x > nose / 2.0)) && depth < 16 {
                todo.extend([(b, depth + 1), (DVec2::new(m, r), depth + 1)]);
            } else {
                out.push(b);
            }
        }
    }
    out.iter().map(|p| *p - DVec2::splat(nose)).collect()
}

pub fn plan(mesh: &TriMesh, s: &TurnSettings) -> Result<TurnPath, String> {
    if !(s.depth_of_cut > 0.0 && s.step > 0.0 && s.allowance >= 0.0) {
        return Err("the depth of cut and step must be positive and the allowance not negative".into());
    }
    if !(s.nose_radius >= 0.0 && s.nose_radius.is_finite()) {
        return Err("the nose radius cannot be negative".into());
    }
    if !(s.spindle_rpm >= 0.5 && s.spindle_rpm.is_finite() && s.rough_feed >= 0.0005 && s.finish_feed >= 0.0005 && s.rough_feed.is_finite() && s.finish_feed.is_finite()) {
        return Err("the spindle's speed and the feeds have to be above 0, or the tool is driven in standing still".into());
    }
    if !(s.stock_diameter >= 0.0 && s.stock_diameter.is_finite() && s.face_stock.is_finite()) {
        return Err("the stock's diameter cannot be negative; 0 takes the part's and 2 mm".into());
    }
    if !(s.max_plunge_angle > 0.0 && s.max_plunge_angle <= 90.0) {
        return Err("the plunge angle must be in (0, 90] degrees".into());
    }
    let tris: Vec<[DVec3; 3]> = mesh
        .indices
        .chunks_exact(3)
        .map(|t| {
            let v = |i: u32| {
                let p = mesh.positions[i as usize];
                DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
            };
            [v(t[0]), v(t[1]), v(t[2])]
        })
        .collect();
    if tris.is_empty() {
        return Err("nothing to turn".into());
    }
    let (z0, z1) = tris.iter().flatten().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.z), b.max(p.z)));
    let n = ((z1 - z0) / s.step).ceil() as usize;
    if n > 2_000_000 {
        return Err("the part is too long for this step".into());
    }
    // the step grid, plus each vertex height and just either side of it, so steps in the
    // profile come out square
    let mut zs: Vec<f64> = (0..=n).map(|i| (z0 + i as f64 * s.step).min(z1)).collect();
    for p in tris.iter().flatten() {
        for z in [p.z - 1e-4, p.z, p.z + 1e-4] {
            if z >= z0 && z <= z1 {
                zs.push(z);
            }
        }
    }
    zs.sort_by(f64::total_cmp);
    zs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let n = zs.len() - 1;
    let profile: Vec<f64> = zs.iter().map(|&z| radius_at(&tris, z).max(0.0)).collect();
    let rmax = profile.iter().copied().fold(0.0, f64::max);
    let stock_radius = if s.stock_diameter > 0.0 { s.stock_diameter / 2.0 } else { rmax + 1.0 };
    if stock_radius < rmax - 1e-9 {
        return Err(format!("the stock (Ø{:.3}) is smaller than the part (Ø{:.3})", stock_radius * 2.0, rmax * 2.0));
    }
    // reach: moving toward the chuck the tool can drop by at most tan(angle) per mm of z
    let slope = if s.max_plunge_angle >= 90.0 { f64::INFINITY } else { s.max_plunge_angle.to_radians().tan() };
    let mut reach = profile.clone();
    for i in (0..n).rev() {
        let dz = zs[i + 1] - zs[i];
        reach[i] = reach[i].max(reach[i + 1] - slope * dz);
    }
    let way = beside_nose(&zs, &reach, s.nose_radius);
    let floor: Vec<f64> = way.iter().map(|p| p.y + s.allowance).collect();
    let last = way.len() - 1;
    // roughing: levels from the stock down. Each pass runs from the free end toward the
    // chuck at its level, or on the floor where the floor stands above the level, wherever
    // there is material over the floor (the floor below the previous level).
    let mut rough = Vec::new();
    let lowest = floor.iter().copied().fold(f64::INFINITY, f64::min);
    let mut prev = stock_radius;
    while prev > lowest + 1e-9 {
        let level = (prev - s.depth_of_cut).max(lowest);
        let mut pass = Vec::new();
        let mut take = |pass: &mut Vec<DVec2>| {
            if pass.len() >= 2 {
                rough.push(simplify2(pass));
            }
            pass.clear();
        };
        for i in (0..last).rev() {
            // from the free end toward the chuck: this piece of the floor, where it is below the
            // level before
            let (a, b) = (DVec2::new(way[i + 1].x, floor[i + 1]), DVec2::new(way[i].x, floor[i]));
            let crossing = |y: f64| ((a.y < y) != (b.y < y)).then(|| (y - a.y) / (b.y - a.y));
            let (from, to) = match (a.y < prev - 1e-9, b.y < prev - 1e-9) {
                // a shoulder: the tool backs straight out here (the G-code retracts in X), and
                // what is behind it is a pass of its own
                (false, false) => {
                    take(&mut pass);
                    continue;
                }
                (true, true) => (0.0, 1.0),
                (true, false) => (0.0, crossing(prev).unwrap_or(1.0)),
                (false, true) => (crossing(prev).unwrap_or(0.0), 1.0),
            };
            let at = |t: f64| {
                let p = a.lerp(b, t);
                DVec2::new(p.x, p.y.max(level))
            };
            if pass.is_empty() {
                if i + 1 < last || from > 0.0 {
                    pass.push(DVec2::new(at(from).x, prev + 0.5));
                }
                pass.push(at(from));
            }
            if let Some(t) = crossing(level).filter(|t| *t > from && *t < to) {
                pass.push(at(t));
            }
            pass.push(at(to));
            if to < 1.0 {
                take(&mut pass);
            }
        }
        take(&mut pass);
        prev = level;
    }
    let finish = simplify2(&way.iter().rev().copied().collect::<Vec<_>>());
    let z_end = z1 + s.face_stock.max(0.0);
    let facing = if s.face && s.face_stock > 0.0 { {
        let cuts = (s.face_stock / s.depth_of_cut).ceil();
        (1..=cuts as usize).flat_map(|k| { let z = z_end - s.face_stock * k as f64 / cuts; [DVec2::new(z, stock_radius + 1.0), DVec2::new(z, -s.nose_radius)] }).collect()
    } } else { vec![] };
    Ok(TurnPath { zs, profile, reach, facing, rough, finish, stock_radius, z_end, settings: s.clone() })
}

/// Drops points on straight runs (collinear within 1e-6 mm, the mesh being f32).
fn simplify2(p: &[DVec2]) -> Vec<DVec2> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut out = vec![p[0]];
    for i in 1..p.len() - 1 {
        let (a, b, c) = (*out.last().unwrap(), p[i], p[i + 1]);
        if ((b - a).perp_dot(c - a)).abs() > 1e-6 * (c - a).length().max(1.0) {
            out.push(b);
        }
    }
    out.push(p[p.len() - 1]);
    out
}

/// Lathe G-code: X is the diameter, Z along the spindle; feeds per revolution.
pub fn gcode(t: &TurnPath) -> String {
    let s = &t.settings;
    let mut o = String::new();
    let x = |r: f64| 2.0 * r;
    let safe_x = x(t.stock_radius + 2.0);
    let safe_z = t.z_end + 2.0;
    let _ = writeln!(o, "(generated by Construct {}: turning, stock diameter {:.3}, part along Z)", env!("CARGO_PKG_VERSION"), x(t.stock_radius));
    if s.nose_radius > 0.0 {
        let _ = writeln!(o, "(tool nose radius {} mm is in the path: run it without G41/G42, tool measured at its lowest and foremost points)", s.nose_radius);
    }
    // what the machine cannot know, and the one who stands at it has to
    let deepest = t.finish.iter().chain(t.rough.iter().flatten()).map(|p| p.x).fold(f64::INFINITY, f64::min);
    let _ = writeln!(o, "(Z0 is the model's origin: the part goes from Z{:.3} to Z{:.3}, the stock has to end at Z{:.3})", t.zs[0], t.zs[t.zs.len() - 1], t.z_end);
    let _ = writeln!(o, "(the tool goes down to Z{deepest:.3}: chuck and jaws have to stay below that)");
    // v = pi D n: what the chuck, the jaws and the stock have to bear is for the one at the machine to judge
    let _ = writeln!(o, "(at {:.0} rpm the outside of the stock goes {:.0} m/min: chuck, jaws and tool have to be made for that)", s.spindle_rpm, std::f64::consts::PI * 2.0 * t.stock_radius * s.spindle_rpm / 1000.0);
    o += "(written for LinuxCNC: where G7, G90 or G95 mean something else, as on many Fanuc lathes, it must not be run)\n";
    o += "G18 G21 G90 G95 G7 (XZ plane, mm, absolute, feed per rev, diameter mode)\n";
    let _ = writeln!(o, "G97 S{:.0} M3", s.spindle_rpm);
    // away from the chuck first, then in: not slantwise from wherever it stands
    let _ = writeln!(o, "G0 Z{safe_z:.3}\nG0 X{safe_x:.3}");
    if !t.facing.is_empty() {
        o += "(face)\n";
        for c in t.facing.chunks_exact(2) {
            let _ = writeln!(o, "G0 X{:.3}\nG0 Z{:.4}", x(c[0].y), c[0].x);
            let _ = writeln!(o, "G1 X{:.3} F{:.3}", x(c[1].y), s.rough_feed);
            let _ = writeln!(o, "G0 Z{safe_z:.3}");
        }
    }
    let run = |o: &mut String, pass: &[DVec2], feed: f64| {
        let Some(f) = pass.first() else { return };
        if f.x < t.zs[t.zs.len() - 1] - 1e-9 {
            // behind a shoulder: along outside the stock, then in
            let _ = writeln!(o, "G0 Z{:.4}\nG0 X{:.3}\nG1 F{feed:.3}", f.x, x(f.y));
        } else {
            let _ = writeln!(o, "G0 X{:.3}", x(f.y));
            let _ = writeln!(o, "G1 Z{:.4} F{:.3}", f.x, feed);
        }
        for p in &pass[1..] {
            let _ = writeln!(o, "G1 X{:.4} Z{:.4}", x(p.y), p.x);
        }
        // off the part radially, then back to the end
        let _ = writeln!(o, "G0 X{safe_x:.3}\nG0 Z{safe_z:.3}");
    };
    o += "(rough)\n";
    for p in &t.rough {
        run(&mut o, p, s.rough_feed);
    }
    o += "(finish)\n";
    run(&mut o, &t.finish, s.finish_feed);
    o += "M5\nM30\n";
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A solid of revolution about z from a (z, r) profile, closed with end caps.
    fn revolve(profile: &[(f64, f64)], seg: usize) -> TriMesh {
        let mut positions = Vec::new();
        for &(z, r) in profile {
            for k in 0..seg {
                let a = std::f64::consts::TAU * k as f64 / seg as f64;
                positions.push([(r * a.cos()) as f32, (r * a.sin()) as f32, z as f32]);
            }
        }
        let mut indices = Vec::new();
        let id = |j: usize, k: usize| (j * seg + k % seg) as u32;
        for j in 0..profile.len() - 1 {
            for k in 0..seg {
                indices.extend([id(j, k), id(j, k + 1), id(j + 1, k + 1), id(j, k), id(j + 1, k + 1), id(j + 1, k)]);
            }
        }
        let c0 = positions.len() as u32;
        positions.push([0.0, 0.0, profile[0].0 as f32]);
        let c1 = positions.len() as u32;
        positions.push([0.0, 0.0, profile.last().unwrap().0 as f32]);
        let last = profile.len() - 1;
        for k in 0..seg {
            indices.extend([c0, id(0, k + 1), id(0, k)]);
            indices.extend([c1, id(last, k), id(last, k + 1)]);
        }
        TriMesh { positions, indices }
    }

    fn at(t: &TurnPath, z: f64) -> usize {
        t.zs.iter().position(|v| (v - z).abs() < 1e-9).unwrap()
    }

    #[test]
    fn stepped_shaft_profile_roughing_and_finish() {
        // Ø20 for z 0..30, Ø12 for z 30..50
        let m = revolve(&[(0.0, 10.0), (30.0, 10.0), (30.0, 6.0), (50.0, 6.0)], 64);
        let s = TurnSettings { stock_diameter: 25.0, step: 0.5, nose_radius: 0.0, ..Default::default() };
        let t = plan(&m, &s).unwrap();
        assert!((t.profile[at(&t, 10.0)] - 10.0).abs() < 1e-5 && (t.profile[at(&t, 40.0)] - 6.0).abs() < 1e-5);
        // a step up toward the chuck is a shoulder: the tool reaches the whole profile
        for (r, p) in t.reach.iter().zip(&t.profile) {
            assert!((r - p).abs() < 1e-5);
        }
        // no roughing point inside the allowance, and nothing more than a depth of cut left
        for pass in &t.rough {
            for q in pass {
                let i = t.zs.partition_point(|z| *z < q.x - 1e-9).min(t.zs.len() - 1);
                assert!(q.y >= t.reach[i] + s.allowance - 1e-9, "pass at {q} cuts into the allowance");
            }
        }
        for (i, z) in t.zs.iter().enumerate() {
            // the lowest any pass goes at this z (passes are polylines in z)
            let lowest = t
                .rough
                .iter()
                .flat_map(|p| p.windows(2))
                .filter_map(|w| {
                    let (a, b) = (w[0], w[1]);
                    let (lo, hi) = (a.x.min(b.x), a.x.max(b.x));
                    if *z < lo - 1e-9 || *z > hi + 1e-9 {
                        return None;
                    }
                    Some(if (b.x - a.x).abs() < 1e-12 { a.y.min(b.y) } else { a.y + (b.y - a.y) * (z - a.x) / (b.x - a.x) })
                })
                .fold(t.stock_radius, f64::min);
            // roughing leaves exactly the allowance everywhere
            assert!((lowest - (t.reach[i] + s.allowance)).abs() < 1e-6, "at z {z}: {lowest} left over {}", t.reach[i]);
        }
        // the finish is the profile: 4 corners after simplification (end, step down, step, chuck)
        assert_eq!(t.finish.len(), 4, "{:?}", t.finish);
        let g = gcode(&t);
        assert!((t.finish[1] - DVec2::new(30.0001, 6.0)).length() < 1e-5 && (t.finish[2] - DVec2::new(30.0, 10.0)).length() < 1e-5, "{:?}", t.finish);
        assert!(g.contains("G7") && g.contains("X12.0000 Z30.0001") && g.contains("X20.0000 Z30.0000"), "{g}");
    }

    #[test]
    fn a_groove_is_only_reached_as_far_as_the_tool_can_dive() {
        // Ø20 with a Ø14 groove at z 20..25
        let m = revolve(&[(0.0, 10.0), (20.0, 10.0), (20.0, 7.0), (25.0, 7.0), (25.0, 10.0), (40.0, 10.0)], 64);
        let s = TurnSettings { stock_diameter: 22.0, step: 0.5, max_plunge_angle: 30.0, ..Default::default() };
        let t = plan(&m, &s).unwrap();
        let tan = 30f64.to_radians().tan();
        for z in [21.0, 22.0, 24.0] {
            let want = 10.0 - tan * (25.0 - z);
            assert!((t.reach[at(&t, z)] - want).abs() < 1e-5, "z {z}: {} vs {want}", t.reach[at(&t, z)]);
        }
        // the wall at z = 20 faces the end, so the tool climbs it
        assert!((t.reach[at(&t, 19.5)] - 10.0).abs() < 1e-5);
        // a grooving tool (straight in) reaches the bottom
        let t90 = plan(&m, &TurnSettings { max_plunge_angle: 90.0, ..s.clone() }).unwrap();
        assert!((t90.reach[at(&t90, 22.0)] - 7.0).abs() < 1e-5);
        // a stock smaller than the part is refused
        assert!(plan(&m, &TurnSettings { stock_diameter: 18.0, ..s }).is_err());
    }
}
