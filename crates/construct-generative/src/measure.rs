//! A finished part against the way it is made, measured by itself: how much of its walls lies lower than a printer can do,
//! what a tool does not reach, whether walls are straight. Nothing here asks how the part was found.

use super::smooth::{FINER, filled};
use super::*;

/// What is left of a limit of the machine on a finished part.
#[derive(Debug, Clone, PartialEq)]
pub struct Measured {
    /// In plain words, with its size.
    pub said: String,
    /// How much misses the limit: mm² of walls, or mm³ of what no tool takes.
    pub off: f64,
    /// Whether that is nothing, or no more than can be told by such a measurement.
    pub keeps: bool,
    /// Whether it says that a print needs supports.
    pub supports: bool,
}

/// Walls that miss their angle by this together are as good as none (a share of all walls).
const HARDLY: f64 = 1e-3;
/// A flat strip as narrow as this between two sides is bridged by a printer as a rule (mm). How wide the widest is, is always
/// told: one that does less can judge by that.
const BRIDGED: f64 = 2.0;
/// A wall this near to straight is (degrees).
const STRAIGHT: f64 = 1.0;

struct Side {
    normal: DVec3,
    middle: DVec3,
    area: f64,
}

fn sides(m: &TriMesh) -> Vec<Side> {
    (0..m.triangle_count())
        .filter_map(|t| {
            let [a, b, c] = m.tri(t);
            let n = (b - a).cross(c - a);
            (n.length() > 1e-12).then(|| Side { normal: n.normalize(), middle: (a + b + c) / 3.0, area: n.length() / 2.0 })
        })
        .collect()
}

/// Whether a place lies in a closed mesh: how often a line from it, along no axis, goes out.
fn inside(m: &TriMesh, p: DVec3) -> bool {
    let way = DVec3::new(0.5773, 0.6124, 0.5402);
    let through = (0..m.triangle_count()).filter(|t| {
        let [a, b, c] = m.tri(*t);
        let (u, v) = (b - a, c - a);
        let h = way.cross(v);
        let d = u.dot(h);
        if d.abs() < 1e-12 {
            return false;
        }
        let s = p - a;
        let x = s.dot(h) / d;
        let q = s.cross(u);
        let y = way.dot(q) / d;
        x >= 0.0 && y >= 0.0 && x + y <= 1.0 && v.dot(q) / d > 0.0
    });
    through.count() % 2 == 1
}

/// A patch of walls that are too low: its area, about how wide it is, and its lowest angle from the bed.
struct Low {
    area: f64,
    wide: f64,
    least: f64,
}

/// How wide a patch is at its widest: the largest circle in it, by how far places in it are from its rim. No less than it is, and up
/// to a twentieth more.
fn widest(all: &[[DVec3; 3]], rim: &[(DVec3, DVec3)]) -> f64 {
    let to_rim = |p: DVec3| rim.iter().map(|(a, b)| { let d = *b - *a; (*a + d * ((p - *a).dot(d) / d.length_squared().max(1e-24)).clamp(0.0, 1.0) - p).length() }).fold(f64::INFINITY, f64::min);
    let mut far = 0.0f64;
    // the distance changes no more than the place does: what cannot beat the best is not cut any smaller
    let mut todo: Vec<[DVec3; 3]> = all.to_vec();
    while let Some(t) = todo.pop() {
        let m = (t[0] + t[1] + t[2]) / 3.0;
        let here = to_rim(m);
        far = far.max(here);
        let reach = t.iter().map(|p| p.distance(m)).fold(0.0, f64::max);
        if here + reach > 1.05 * far + 1e-3 {
            let [a, b, c] = [(t[0] + t[1]) / 2.0, (t[1] + t[2]) / 2.0, (t[2] + t[0]) / 2.0];
            todo.extend([[t[0], a, c], [a, t[1], b], [c, b, t[2]], [a, b, c]]);
        }
    }
    2.0 * (1.05 * far + 1e-3)
}

/// The walls lower than an angle from the bed (degrees), over a height along `up`, each patch that hangs together by itself.
/// `held` says of a place and the way out of it that something else lies beneath.
fn low_walls(m: &TriMesh, up: DVec3, over: f64, lowest: f64, held: &dyn Fn(DVec3, DVec3) -> bool) -> Vec<Low> {
    let mut low: std::collections::BTreeMap<usize, f64> = Default::default();
    for t in 0..m.triangle_count() {
        let [a, b, c] = m.tri(t);
        let (n, at) = ((b - a).cross(c - a).normalize_or_zero(), (a + b + c) / 3.0);
        if n.dot(up) >= 0.0 || at.dot(up) <= over {
            continue;
        }
        // the angle of a wall from the bed is that of its normal from straight down
        let angle = (-n.dot(up)).clamp(-1.0, 1.0).acos().to_degrees();
        if angle < lowest - 1e-3 && !held(at, n) {
            low.insert(t, angle);
        }
    }
    let edges = |t: usize| { let v = &m.indices[3 * t..3 * t + 3]; [0, 1, 2].map(|k| { let (a, b) = (v[k], v[(k + 1) % 3]); (a.min(b), a.max(b)) }) };
    let mut on: std::collections::HashMap<(u32, u32), Vec<usize>> = Default::default();
    low.keys().for_each(|t| edges(*t).into_iter().for_each(|e| on.entry(e).or_default().push(*t)));
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for t in low.keys() {
        let (mut todo, mut area, mut least) = (vec![*t], 0.0, 90.0f64);
        let (mut its, mut rim): (Vec<[DVec3; 3]>, Vec<(DVec3, DVec3)>) = (vec![], vec![]);
        while let Some(t) = todo.pop() {
            if !seen.insert(t) {
                continue;
            }
            let p = m.tri(t);
            area += (p[1] - p[0]).cross(p[2] - p[0]).length() / 2.0;
            least = least.min(low[&t]);
            its.push(p);
            for (k, e) in edges(t).iter().enumerate() {
                if on[e].len() == 1 {
                    rim.push((p[k], p[(k + 1) % 3]));
                }
                todo.extend(on[e].iter().filter(|q| !seen.contains(q)));
            }
        }
        if area > 0.0 {
            out.push(Low { area, wide: widest(&its, &rim), least });
        }
    }
    out
}

fn keeps_or(off: f64, all: f64, fine: String, wrong: String) -> Measured {
    let keeps = off <= HARDLY * all;
    Measured { said: if keeps { fine } else { wrong }, off, keeps, supports: false }
}

/// Those of `free` cells that are not bridged by a short way between two that are held, in the same layer of a print that goes up
/// along `axis`.
fn unbridged(free: &[bool], there: &[bool], n: [usize; 3], axis: usize, cell: f64) -> Vec<bool> {
    let far = (BRIDGED / cell + 1e-9).floor() as usize;
    let step = [1, n[0], n[0] * n[1]];
    let bridged = |e: usize| {
        [(axis + 1) % 3, (axis + 2) % 3].iter().any(|a| {
            let at = e / step[*a] % n[*a];
            let to = |k: usize, up: bool| if up { (at + k < n[*a]).then(|| e + k * step[*a]) } else { (at >= k).then(|| e - k * step[*a]) };
            // how far it is to one that is held, if all up to there is
            let held = |up: bool| (1..=far).find(|k| to(*k, up).is_none_or(|q| !free[q])).filter(|k| to(*k, up).is_some_and(|q| there[q]));
            held(true).zip(held(false)).is_some_and(|(a, b)| a + b - 1 <= far)
        })
    };
    (0..free.len()).map(|e| free[e] && !bridged(e)).collect()
}

/// The cells that stay, as they are held, loaded or kept, with nothing that holds them in the printer, but for short ways that are
/// bridged. None is of a part that exists already.
fn hanging_cells(o: &Outcome, l: &Light) -> Vec<bool> {
    let Some(b) = l.making.print.filter(|_| !o.kept_cells.is_empty()) else { return vec![] };
    let made = o.made();
    let mut free = vec![false; made.len()];
    unheld(&made, o.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang).into_iter().filter(|e| o.kept_cells[*e]).for_each(|e| free[e] = true);
    unbridged(&free, &made, o.dims, b.axis, o.cell)
}

/// How much of what is held, loaded or has to stay hangs in the air (mm², seen from below).
pub fn hanging(o: &Outcome, l: &Light) -> f64 {
    hanging_cells(o, l).iter().filter(|h| **h).count() as f64 * o.cell * o.cell
}

/// The other ways up in which nothing of what stays would hang, whatever the search does: by the filter alone, with all the room
/// there is.
pub fn other_ways_up(o: &Outcome, l: &Light) -> Vec<(usize, bool)> {
    let Some(b) = l.making.print.filter(|_| o.may.len() == o.solid.len()) else { return vec![] };
    let apart = if o.apart.is_empty() { vec![false; o.solid.len()] } else { o.apart.clone() };
    (0..6)
        .map(|k| (k / 2, k % 2 == 1))
        .filter(|w| *w != (b.axis, b.down) && !l.making.mirror[w.0])
        .filter(|(axis, down)| {
            let Ok(mut p) = printing::Printer::new(o.dims, *axis, *down, b.overhang) else { return false };
            p.stays(&o.may, &o.kept_cells, &apart, b.overhang);
            let free: Vec<bool> = p.own().iter().map(|o| *o == printing::Own::Hangs).collect();
            !unbridged(&free, &o.may, o.dims, *axis, o.cell).contains(&true)
        })
        .collect()
}

/// What hangs in words: how much, where, and whether it would not another way up.
fn hangs(o: &Outcome, l: &Light) -> Option<Measured> {
    let cells = hanging_cells(o, l);
    let off = cells.iter().filter(|h| **h).count() as f64 * o.cell * o.cell;
    if off == 0.0 {
        return None;
    }
    let (piece, count) = pieces(&cells, o.dims);
    let mut all = vec![(0usize, DVec3::INFINITY, DVec3::NEG_INFINITY); count];
    for e in (0..cells.len()).filter(|e| cells[*e]) {
        let at = o.origin + DVec3::new((e % o.dims[0]) as f64, (e / o.dims[0] % o.dims[1]) as f64, (e / o.dims[0] / o.dims[1]) as f64) * o.cell;
        let p = &mut all[piece[e] as usize];
        *p = (p.0 + 1, p.1.min(at), p.2.max(at + o.cell));
    }
    all.sort_by_key(|p| std::cmp::Reverse(p.0));
    let places: Vec<String> = all.iter().take(3).map(|(n, a, b)| format!("{:.0} mm² at x {:.0} to {:.0}, y {:.0} to {:.0}, z {:.0} to {:.0}", *n as f64 * o.cell * o.cell, a.x, b.x, a.y, b.y, a.z, b.z)).collect();
    let more = if count > 3 { format!(", and {} smaller places", count - 3) } else { String::new() };
    let ways: Vec<String> = other_ways_up(o, l).iter().map(|(a, down)| format!("{}{}", if *down { '-' } else { '+' }, ["x", "y", "z"][*a])).collect();
    let help = if ways.is_empty() { "No other way up is without that".to_string() } else { format!("With {} up nothing of them would hang", ways.join(" or ")) };
    let said = format!("Printing: NEEDS SUPPORTS. {off:.0} mm² of what is held, loaded or has to stay hang in the air, with no room in the part to put something beneath: {}{more}. They are there, and in the figures. {help}.", places.join("; "));
    Some(Measured { off, keeps: false, supports: true, said })
}

/// How much of each place that is a body hangs in the air when it is printed along with the new part, as one (mm²): the undersides
/// of the places are the user's, and lie on nothing.
pub fn places_hang(j: &Join, q: &Joined, l: &Light, o: &Outcome) -> Vec<(String, f64)> {
    let Some(b) = l.making.print else { return vec![] };
    let mut free = vec![false; o.solid.len()];
    unheld(&o.solid, o.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang).into_iter().for_each(|e| free[e] = true);
    let free = unbridged(&free, &o.solid, o.dims, b.axis, o.cell);
    let all = j.places.iter().zip(&q.places).zip(&q.bodies).filter(|p| *p.1);
    all.map(|((p, cells), _)| (p.name.clone(), cells.iter().zip(&free).filter(|c| *c.0 && *c.1).count() as f64 * o.cell * o.cell)).filter(|p| p.1 > 0.0).collect()
}

/// That in words: for the new part by itself, or for `one` solid of it and its places.
pub fn with_places(j: &Join, q: &Joined, l: &Light, o: &Outcome, one: bool) -> Option<Measured> {
    let all = places_hang(j, q, l, o);
    if all.is_empty() {
        return None;
    }
    let off = all.iter().map(|p| p.1).sum();
    let which = all.iter().map(|(n, a)| format!("{a:.0} mm² of {n}")).collect::<Vec<_>>().join(", ");
    Some(if one || j.along {
        let help = if j.along { "Nothing in the room can be put beneath that; another way up or more room may do." } else { "Choose to print the places too, and the new part is made to hold them up." };
        Measured { off, keeps: false, supports: true, said: format!("Printing: NEEDS SUPPORTS as one with its places: {which} hang in the air. {help}") }
    } else {
        Measured { off, keeps: true, supports: false, said: format!("Printing: this is for the new part by itself. Printed as one with its places it would need supports: {which} hang in the air. Choose to print the places too if you want it as one.") }
    })
}

/// What the walls that are too low come to in words; `of` says what of, where it is not the new part.
fn low_words(low: &[Low], whole: f64, lowest: f64, of: &str) -> Measured {
    // where two leaning sides meet over a gap the last strip of it is flat, as narrow as the surface was made
    let narrow = BRIDGED;
    let wide: f64 = low.iter().filter(|s| s.wide > narrow).map(|s| s.area).sum();
    let off: f64 = low.iter().map(|s| s.area).sum();
    let least = low.iter().filter(|s| s.wide > narrow || wide <= HARDLY * whole).map(|s| s.least).fold(90.0, f64::min);
    let widest = low.iter().map(|s| s.wide).fold(0.0, f64::max);
    Measured {
        off: wide,
        keeps: wide <= HARDLY * whole,
        supports: wide > HARDLY * whole,
        said: if off <= HARDLY * whole {
            format!("Printing{of}: every wall is {lowest:.0}° from the bed or steeper, by a measurement of the finished surface.")
        } else if wide <= HARDLY * whole {
            format!("Printing{of}: every wall is {lowest:.0}° from the bed or steeper, but for {off:.0} mm² ({:.1} % of its surface) in strips no wider than {widest:.1} mm, mostly where arches close: they have to be bridged.", 100.0 * off / whole)
        } else {
            format!("Printing{of}: {wide:.0} mm² of its walls ({:.1} %) are lower than {lowest:.0}° from the bed, down to {least:.0}°, and up to {widest:.1} mm wide: they need supports. Another {:.0} mm² lie in strips narrower than {narrow:.1} mm.", 100.0 * wide / whole, off - wide)
        },
    }
}

/// A finished body with its places in it, as it will be printed: all of its walls, whoever made them.
pub fn measure_one(mesh: &TriMesh, l: &Light, cell: f64) -> Option<Measured> {
    let b = l.making.print?;
    let up = if b.down { -DVec3::AXES[b.axis] } else { DVec3::AXES[b.axis] };
    // faces that meet have corners of their own
    let mut at: std::collections::HashMap<[i64; 3], u32> = Default::default();
    let mut one = TriMesh::default();
    let same: Vec<u32> = mesh.positions.iter().map(|p| *at.entry(p.map(|v| (f64::from(v) * 1e4).round() as i64)).or_insert_with(|| { one.positions.push(*p); one.positions.len() as u32 - 1 })).collect();
    one.indices = mesh.indices.iter().map(|i| same[*i as usize]).collect();
    let bed = one.positions.iter().map(|p| DVec3::from(p.map(f64::from)).dot(up)).fold(f64::INFINITY, f64::min);
    let low = low_walls(&one, up, bed + 0.05 * cell, 90.0 - b.overhang, &|_, _| false);
    Some(low_words(&low, sides(&one).iter().map(|s| s.area).sum(), 90.0 - b.overhang, " as one with its places"))
}

/// A smooth part or a solid's surface between its places.
pub fn measure(j: &Join, q: &Joined, l: &Light, o: &Outcome, mesh: &TriMesh) -> Vec<Measured> {
    let all = sides(mesh);
    let whole: f64 = all.iter().map(|s| s.area).sum();
    let placed = |p: DVec3, near: f64| {
        let r = near / o.cell;
        let c = (p - o.origin) / o.cell;
        let range = |a: usize| ((c[a] - r).floor().max(0.0) as usize)..((c[a] + r).floor() as i64 + 1).clamp(0, o.dims[a] as i64) as usize;
        range(2).any(|k| range(1).any(|i| range(0).any(|h| { let e = (k * o.dims[1] + i) * o.dims[0] + h; q.places.iter().any(|p| p[e]) })))
    };
    // the part reaches a little into bodies, to be one with them: what lies in them is no wall of it
    let bodies: Vec<&TriMesh> = j.places.iter().filter_map(|p| if let Spot::Body(m) = &p.spot { Some(m) } else { None }).collect();
    let boxes: Vec<(DVec3, DVec3)> = bodies.iter().map(|m| m.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(a, b), p| (a.min(p), b.max(p)))).collect();
    let within = |p: DVec3| bodies.iter().zip(&boxes).any(|(m, b)| p.cmpge(b.0).all() && p.cmple(b.1).all() && inside(m, p));
    let mut out = Vec::new();
    if let Some(b) = l.making.print {
        let up = if b.down { -DVec3::AXES[b.axis] } else { DVec3::AXES[b.axis] };
        let lowest = 90.0 - b.overhang;
        // what lies on the bed is held by it, and what lies on a place by that
        let bed = super::smooth::bed_of(b, o);
        let low = mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from)).dot(up)).fold(f64::INFINITY, f64::min).max(bed);
        let low = low_walls(mesh, up, low + 0.05 * o.cell, lowest, &|p, n| placed(p + n * 0.5 * o.cell, 0.0) || within(p));
        out.push(low_words(&low, whole, lowest, ""));
    }
    out.extend(hangs(o, l));
    out.extend(with_places(j, q, l, o, false).filter(|_| hanging(o, l) == 0.0));
    if let Some(a) = l.making.plate {
        let along = DVec3::AXES[a];
        let straight = STRAIGHT.to_radians().sin();
        let bent = |s: &&Side| { let on = s.normal.dot(along).abs(); on > straight && on < STRAIGHT.to_radians().cos() };
        let off: f64 = all.iter().filter(bent).filter(|s| !placed(s.middle, 0.5 * o.cell) && !within(s.middle)).map(|s| s.area).sum();
        let axis = ["x", "y", "z"][a];
        out.push(keeps_or(off, whole, format!("All walls stand straight along {axis}."), format!("{off:.1} mm² of its walls ({:.1} %) do not stand straight along {axis}: the cut makes them so, and takes or leaves a little there.", 100.0 * off / whole.max(1e-9))));
    }
    if let Some(m) = &l.making.mill {
        let parts = if o.solid.len() * 8 <= FINER { 2 } else { 1 };
        let (c, solid, _) = filled(j, q, o, mesh, parts);
        out.push(reached(&solid, c.dims, m, c.cell));
    }
    out
}

/// What no tool gets to of the empty cells round a shape.
fn reached(solid: &[bool], n: [usize; 3], m: &Milling, cell: f64) -> Measured {
    // a shape in cells is up to half a cell off, so a tool half a cell slimmer is what can be told
    let radius = (m.radius / cell - 0.5).max(0.0);
    let left = unreached(solid, &vec![true; solid.len()], n, &m.from, radius);
    // those in the crook of two cells alone are the cells' own edges
    let mut is = vec![false; solid.len()];
    left.iter().for_each(|e| is[*e] = true);
    let step = [1, n[0], n[0] * n[1]];
    let block = |e: usize| {
        let at = [e % n[0], e / n[0] % n[1], e / n[0] / n[1]];
        (0..8).any(|k| {
            let lo = [0, 1, 2].map(|a| at[a] as i64 - (k >> a & 1));
            (0..3).all(|a| lo[a] >= 0 && lo[a] + 1 < n[a] as i64) && (0..8).all(|c| is[(0..3).map(|a| (lo[a] as usize + (c >> a & 1)) * step[a]).sum::<usize>()])
        })
    };
    let off = left.iter().filter(|e| block(**e)).count() as f64 * cell.powi(3);
    let tool = if m.radius > 0.0 { format!("a tool {} mm across", (200.0 * m.radius).round() / 100.0) } else { "a tool".to_string() };
    let ways = if m.from.len() > 6 { format!(" from any of the {} directions that were looked at", m.from.len()) } else { String::new() };
    let mould = m.radius == 0.0 && m.from.len() == 2;
    keeps_or(
        off,
        solid.iter().filter(|s| **s).count() as f64 * cell.powi(3),
        if mould { "Mould: nothing is undercut, both halves come off. Its walls have no draft.".into() } else { format!("Milling: {tool} reaches everything{ways}, as far as cells of {cell:.2} mm can tell.") },
        if mould { format!("Mould: {off:.1} mm³ are undercut: a half does not come off there.") } else { format!("Milling: {tool} does not get to {off:.1} mm³{ways}: that much stays, and makes the part so much heavier.") },
    )
}

/// The same of a shape that is left in cells.
pub fn measure_cells(o: &Outcome, l: &Light) -> Vec<Measured> {
    let mut out = Vec::new();
    let face = o.cell * o.cell;
    let count = o.solid.iter().filter(|s| **s).count() as f64;
    if let Some(b) = l.making.print {
        let off = unheld(&o.made(), o.dims, b.axis, if b.down { -1 } else { 1 }, b.overhang).len() as f64 * face;
        let lowest = 90.0 - b.overhang;
        out.push(keeps_or(off, count * face, format!("Printing: its steps rise by {lowest:.0}° from the bed or steeper."), format!("Printing: {off:.1} mm² have nothing beneath them that holds them at {lowest:.0}°.")));
        out.iter_mut().for_each(|m| m.supports = !m.keeps);
    }
    out.extend(hangs(o, l));
    if let Some(m) = &l.making.mill {
        out.push(reached(&o.solid, o.dims, m, o.cell));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::smooth::tests::*;
    use super::*;
    use crate::tests::*;

    /// The largest circle in a patch: of a strip its width, of a square its side, of a strip with a wider place in it that.
    #[test]
    fn a_patch_is_as_wide_as_the_largest_circle_in_it() {
        let quad = |x0: f64, y0: f64, x1: f64, y1: f64| [[v(x0, y0, 0.0), v(x1, y0, 0.0), v(x1, y1, 0.0)], [v(x0, y0, 0.0), v(x1, y1, 0.0), v(x0, y1, 0.0)]];
        let near = |a: f64, b: f64| assert!(a >= b && a < 1.07 * b, "{a} {b}");
        let round = |p: &[(f64, f64)]| -> Vec<(DVec3, DVec3)> { (0..p.len()).map(|k| { let (a, b) = (p[k], p[(k + 1) % p.len()]); (v(a.0, a.1, 0.0), v(b.0, b.1, 0.0)) }).collect() };
        near(widest(&quad(0.0, 0.0, 30.0, 1.0), &round(&[(0.0, 0.0), (30.0, 0.0), (30.0, 1.0), (0.0, 1.0)])), 1.0);
        near(widest(&quad(0.0, 0.0, 3.0, 3.0), &round(&[(0.0, 0.0), (3.0, 0.0), (3.0, 3.0), (0.0, 3.0)])), 3.0);
        // half a millimetre wide and 30 long, with a square of 3 at its end: by its area and what is round it it would be 0.7
        let all: Vec<[DVec3; 3]> = [quad(0.0, 1.0, 30.0, 1.5), quad(30.0, 0.0, 33.0, 1.0), quad(30.0, 1.0, 33.0, 1.5), quad(30.0, 1.5, 33.0, 3.0)].concat();
        near(widest(&all, &round(&[(0.0, 1.0), (30.0, 1.0), (30.0, 0.0), (33.0, 0.0), (33.0, 3.0), (30.0, 3.0), (30.0, 1.5), (0.0, 1.5)])), 3.0);
    }

    /// A block 10 wide at its foot, 12 high and 20 long, with one side leaning out at 40° from the bed: that side is
    /// 12 / sin 40° by 20 mm, and nothing else of it is low. Lying on its head the side leans in and is fine.
    #[test]
    fn a_leaning_wall_is_measured() {
        let a = 40f64.to_radians();
        let out = 12.0 / a.tan();
        let at = |x: f64, y: f64, z: f64| [x as f32, y as f32, z as f32];
        let positions = [0.0, 20.0].iter().flat_map(|y| [at(0.0, *y, 0.0), at(10.0, *y, 0.0), at(10.0 + out, *y, 12.0), at(0.0, *y, 12.0)]).collect();
        let mut indices = vec![0, 1, 2, 0, 2, 3, 4, 6, 5, 4, 7, 6];
        for k in 0..4u32 { let n = (k + 1) % 4; indices.extend([k, k + 4, n, n, k + 4, n + 4]); }
        let m = TriMesh { positions, indices };
        assert!((construct_mesh::analyse(&m, 45.0).volume - 20.0 * 12.0 * (10.0 + out / 2.0)).abs() < 0.01);
        let free = |_: DVec3, _: DVec3| false;
        let low = low_walls(&m, DVec3::Z, 0.01, 45.0, &free);
        assert_eq!(low.len(), 1);
        let long = 12.0 / a.sin();
        assert!((low[0].area - long * 20.0).abs() < 0.01 && (low[0].least - 40.0).abs() < 1e-3 && low[0].wide >= long && low[0].wide < 1.08 * long, "{} {} {}", low[0].area, low[0].least, low[0].wide);
        assert!(low_walls(&m, DVec3::Z, 0.01, 39.9, &free).is_empty() && low_walls(&m, -DVec3::Z, -11.99, 45.0, &free).is_empty());
        // what lies on something else is held by that
        assert!(low_walls(&m, DVec3::Z, 0.01, 45.0, &|p, n| p.x > 5.0 && n.x > 0.0).is_empty());
    }

    /// Finished parts of every way of making, smooth, and as a solid where they have one: what the search kept to, a
    /// measurement that knows nothing of it finds kept as well.
    #[test]
    fn finished_parts_can_be_made() {
        let j = Join { cell: 2.5, member: 5.0, ..join_of(vec![body("a", block(v(0.0, 0.0, 0.0), v(5.0, 15.0, 10.0))), body("b", block(v(35.0, 0.0, 15.0), v(40.0, 15.0, 25.0)))], v(300.0, 0.0, -900.0)) };
        let q = join(&j).unwrap();
        let mill = |from: Vec<[i64; 3]>, d: f64| Making { mill: Some(Milling { from, radius: d / 2.0 }), ..Default::default() };
        for (name, making, solid_too) in [
            ("3 axis", mill(vec![[0, 0, 1], [0, 0, -1]], 6.0), true),
            ("5 axis", mill(all_round(), 8.0), false),
            ("2D", Making { plate: Some(1), ..mill(vec![[0, 1, 0]], 6.0) }, false),
            ("mould", mill(vec![[0, 1, 0], [0, -1, 0]], 0.0), false),
            ("print", Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() }, false),
        ] {
            let l = Light { making, ..light(&j, 12) };
            let r = lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
            let s = smooth(&j, &q, &l, &r.outcome, &AtomicBool::new(false)).unwrap();
            for m in measure_cells(&r.outcome, &l).iter().chain(&measure(&j, &q, &l, &r.outcome, &s.mesh)) {
                println!("{name}: {}", m.said);
                // (the cut that makes the sides of a plate leaves slivers at its corners,
                // and of a print less than a hundredth of its surface can be low where it was made smooth)
                let few = match name { "2D" if m.said.contains("straight") => 150.0, "print" => 0.01 * sides(&s.mesh).iter().map(|s| s.area).sum::<f64>(), _ => 0.0 };
                assert!(m.keeps || m.off < few, "{name}: {}", m.said);
            }
            if solid_too {
                let f = solid(&j, &q, &l, &r.outcome, 0, &AtomicBool::new(false)).unwrap();
                assert!(measure(&j, &q, &l, &r.outcome, &f.mesh).iter().all(|m| m.keeps), "{name} as a solid");
            }
        }
        // and one that was found without any limit is told not to keep them
        let l = light(&j, 12);
        let r = lightest(&q.problem, &l, &AtomicBool::new(false), &mut |_| true).unwrap();
        let s = smooth(&j, &q, &l, &r.outcome, &AtomicBool::new(false)).unwrap();
        for making in [mill(vec![[0, 0, 1]], 6.0), Making { print: Some(Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() }, mill(vec![[0, 1, 0], [0, -1, 0]], 0.0)] {
            let m = measure(&j, &q, &Light { making, ..l.clone() }, &r.outcome, &s.mesh);
            println!("free: {}", m[0].said);
            assert!(!m[0].keeps && m[0].off > 20.0);
        }
        assert!(measure(&j, &q, &l, &r.outcome, &s.mesh).is_empty());
    }

    /// A block of 30 by 16 by 20 with a passage through it whose roof is two sides at 45° that meet 13.3 over the bed: on samples 1
    /// apart the ridge comes out as a flat strip. Two thirds of that go, by a ridge that is no more than a sample too high.
    #[test]
    fn an_arch_closes_in_a_ridge() {
        use super::super::smooth::{Leans, ridges};
        let n = [40usize, 24, 28];
        let o = DVec3::new(-5.0, -4.0, -4.0);
        let field: Vec<f32> = (0..n[0] * n[1] * n[2])
            .map(|e| {
                let p = o + DVec3::new((e % n[0]) as f64, (e / n[0] % n[1]) as f64, (e / n[0] / n[1]) as f64);
                let block = (p.x - 15.0).abs().max((p.y - 8.0).abs() + 7.0).max((p.z - 10.0).abs() + 5.0) - 15.0;
                let roof = (p.z - (13.3 - (p.x - 15.2).abs())) / 2f64.sqrt();
                block.max(-(roof.max((p.x - 15.2).abs() - 7.0))) as f32
            })
            .collect();
        let (mut m, _, _) = construct_mesh::lattice::from_field(&field, o, 1.0, n);
        let b = Build { axis: 2, down: false, overhang: 45.0 };
        let out = Outcome::of_cells(DVec3::new(0.0, 0.0, 0.0), 2.0, [15, 8, 10], vec![true; 1200], vec![1.0; 1200]);
        let free = |_: DVec3, _: DVec3| false;
        let low = |m: &TriMesh| low_walls(m, DVec3::Z, 0.5, 44.5, &free).iter().map(|l| l.area).sum::<f64>();
        let (was, volume) = (low(&m), construct_mesh::analyse(&m, 45.0).volume);
        ridges(&mut m, &Leans::new(b, &out, &|_| false), 2.0, 1.0);
        let a = construct_mesh::analyse(&m, 45.0);
        let top = m.positions.iter().filter(|p| (p[0] - 15.2).abs() < 1.0 && p[1] > 1.0 && p[1] < 15.0 && p[2] > 5.0 && p[2] < 18.0).map(|p| p[2]).fold(0.0, f32::max);
        println!("low {was:.1} -> {:.2} mm², volume {volume:.0} -> {:.0}, ridge at {top:.2}", low(&m), a.volume);
        assert!(was > 10.0 && low(&m) < 0.35 * was && a.watertight() && a.volume < volume && a.volume > 0.985 * volume && top > 13.2 && top < 14.4);
        assert!(super::super::smooth::crossings(&m, 1.0).is_empty());
    }
}
