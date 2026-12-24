//! Fewer triangles where they are not needed: edges drawn together, the least harmful first
//! (Garland and Heckbert, Surface Simplification Using Quadric Error Metrics, 1997). How far the
//! surface has gone from what it was is measured, not taken from the error that orders them.

use crate::TriMesh;
use glam::DVec3;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

/// When to stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Until {
    /// No place of the mesh as it was is further than this from the new one, nor one of its rims
    /// and of the lines between groups from those.
    Off(f64),
    /// So many triangles are left, or none more can go.
    Left(usize),
}

pub struct Simple {
    pub mesh: TriMesh,
    /// The group of each triangle, where groups were given.
    pub groups: Vec<u32>,
    /// The furthest a corner or middle of a triangle as it was is from the new surface, or one of
    /// a rim from the new rim.
    pub off: f64,
}

/// A sum of squared distances to planes.
#[derive(Debug, Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn plane(n: DVec3, at: DVec3, weight: f64) -> Quadric {
        let d = -n.dot(at);
        Quadric([n.x * n.x, n.x * n.y, n.x * n.z, n.x * d, n.y * n.y, n.y * n.z, n.y * d, n.z * n.z, n.z * d, d * d].map(|v| v * weight))
    }
    fn plus(&self, o: &Quadric) -> Quadric {
        Quadric(std::array::from_fn(|i| self.0[i] + o.0[i]))
    }
    fn of(&self, p: DVec3) -> f64 {
        let [a, b, c, d, e, f, g, h, i, j] = self.0;
        (p.x * (a * p.x + 2.0 * (b * p.y + c * p.z + d)) + p.y * (e * p.y + 2.0 * (f * p.z + g)) + p.z * (h * p.z + 2.0 * i) + j).max(0.0)
    }
    /// The place where it is least, where that is one place.
    fn least(&self) -> Option<DVec3> {
        let [a, b, c, d, e, f, g, h, i, _] = self.0;
        let (x, y, z) = (DVec3::new(a, b, c), DVec3::new(b, e, f), DVec3::new(c, f, h));
        let det = x.dot(y.cross(z));
        let size = (a + e + h) / 3.0;
        // (a fine mesh is nearly flat from corner to corner: were it taken for flat, old corners would
        // be used and round things would shrink)
        if !(det > 1e-8 * size * size * size) {
            return None;
        }
        let r = -DVec3::new(d, g, i);
        Some(DVec3::new(r.dot(y.cross(z)), x.dot(r.cross(z)), x.dot(y.cross(r))) / det)
    }
}

/// An edge to be drawn together at a place, as it was judged with its ends at these versions.
struct Next {
    cost: f64,
    ends: [u32; 2],
    when: u32,
    to: DVec3,
}

impl PartialEq for Next {
    fn eq(&self, o: &Next) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Next {}
impl PartialOrd for Next {
    fn partial_cmp(&self, o: &Next) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Next {
    fn cmp(&self, o: &Next) -> Ordering {
        // the least first, and always the same one of equals
        o.cost.total_cmp(&self.cost).then_with(|| o.ends.cmp(&self.ends)).then_with(|| o.when.cmp(&self.when))
    }
}

/// How far a place is from a triangle, squared (Ericson, Real-Time Collision Detection, 5.1.5).
fn apart(p: DVec3, [a, b, c]: [DVec3; 3]) -> f64 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return ap.length_squared();
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return bp.length_squared();
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (ap - ab * (d1 / (d1 - d3))).length_squared();
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return cp.length_squared();
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (ap - ac * (d2 / (d2 - d6))).length_squared();
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return (bp - (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)))).length_squared();
    }
    let n = ab.cross(ac);
    let l = n.length_squared();
    if l > 0.0 { ap.dot(n).powi(2) / l } else { ap.length_squared().min(bp.length_squared()).min(cp.length_squared()) }
}

const NONE: u32 = u32::MAX;

struct Work {
    at: Vec<DVec3>,
    quadric: Vec<Quadric>,
    version: Vec<u32>,
    round: Vec<Vec<u32>>,
    faces: Vec<[u32; 3]>,
    alive: Vec<bool>,
    group: Vec<u32>,
    /// Places of the mesh as it was, hung on the triangle that is nearest now: the first of each
    /// triangle, and the next of each place.
    first: Vec<u32>,
    next: Vec<u32>,
    places: Vec<DVec3>,
    /// The same for the edges that have to stay lines: over a hole there is no surface that would
    /// tell how far a rim has gone.
    lines: std::collections::HashMap<[u32; 2], Vec<DVec3>>,
}

/// An edge, whichever way it is named.
fn key(a: u32, b: u32) -> [u32; 2] {
    [a.min(b), a.max(b)]
}

impl Work {
    fn tri(&self, f: u32) -> [DVec3; 3] {
        self.faces[f as usize].map(|v| self.at[v as usize])
    }

    fn beside(&self, v: u32) -> Vec<u32> {
        let mut n: Vec<u32> = self.round[v as usize].iter().flat_map(|f| self.faces[*f as usize]).filter(|o| *o != v).collect();
        n.sort_unstable();
        n.dedup();
        n
    }

    /// The triangles at an edge.
    fn at_edge(&self, a: u32, b: u32) -> Vec<u32> {
        self.round[a as usize].iter().copied().filter(|f| self.faces[*f as usize].contains(&b)).collect()
    }

    /// Whether an edge has to stay a line: the end of the mesh, or of a group. None: more than
    /// two triangles meet there.
    fn rim(&self, a: u32, b: u32) -> Option<bool> {
        match self.at_edge(a, b)[..] {
            [_] => Some(true),
            [f, g] => Some(self.group[f as usize] != self.group[g as usize]),
            _ => None,
        }
    }

    /// How many such lines come together at a corner; none where the surface is no surface there.
    fn rims(&self, v: u32) -> Option<usize> {
        self.beside(v).into_iter().map(|o| self.rim(v, o)).try_fold(0, |n, r| r.map(|r| n + usize::from(r)))
    }

    /// Where an edge would best be drawn together to, and what that costs. None: never.
    fn judge(&self, a: u32, b: u32) -> Option<Next> {
        let rim = self.rim(a, b)?;
        let (ra, rb) = (self.rims(a)?, self.rims(b)?);
        let (p, q) = (self.at[a as usize], self.at[b as usize]);
        let sum = self.quadric[a as usize].plus(&self.quadric[b as usize]);
        // a line's end stays where it is, and so does a line itself
        let (fast_a, fast_b) = if rim { (ra != 2, rb != 2) } else { (ra > 0, rb > 0) };
        let to = match (fast_a, fast_b) {
            (true, true) => return None,
            (true, false) => p,
            (false, true) => q,
            _ => {
                let mid = (p + q) / 2.0;
                let long = p.distance(q);
                match sum.least().filter(|x| x.distance(mid) < long) {
                    Some(x) => x,
                    None => [mid, p, q].into_iter().min_by(|x, y| sum.of(*x).total_cmp(&sum.of(*y)))?,
                }
            }
        };
        let when = self.version[a as usize] + self.version[b as usize];
        // of those that change nothing the short ones first, which leaves no slivers
        Some(Next { cost: sum.of(to) + 1e-12 * p.distance_squared(q).powi(2), ends: [a, b], when, to })
    }

    /// Whether the edge can go without the surface touching itself or folding over.
    fn sound(&self, a: u32, b: u32, to: DVec3, gone: &[u32]) -> bool {
        let (na, nb) = (self.beside(a), self.beside(b));
        let both = na.iter().filter(|v| nb.binary_search(v).is_ok()).count();
        if both != gone.len() || na.len() + nb.len() < 7 {
            return false;
        }
        for (v, o) in [(a, b), (b, a)] {
            for f in &self.round[v as usize] {
                let ids = self.faces[*f as usize];
                if ids.contains(&o) {
                    continue;
                }
                let was = self.tri(*f);
                let now: [DVec3; 3] = std::array::from_fn(|i| if ids[i] == v { to } else { was[i] });
                let area = |t: &[DVec3; 3]| (t[1] - t[0]).cross(t[2] - t[0]);
                let (m, n) = (area(&was), area(&now));
                let longest = (0..3).map(|i| now[i].distance_squared(now[(i + 1) % 3])).fold(0.0, f64::max);
                // (a sliver has no way it looks that could be trusted; it may become a better one)
                if n.length() <= 1e-3 * longest && n.length() <= m.length() || m.length() > 1e-9 * longest && n.dot(m) < 0.2 * n.length() * m.length() {
                    return false;
                }
            }
        }
        true
    }

    /// Draws the edge together, unless that takes a place further than `most` from the surface.
    /// How far the furthest then is.
    fn draw(&mut self, a: u32, b: u32, to: DVec3, gone: &[u32], most: f64) -> Option<f64> {
        let mut around: Vec<u32> = self.round[a as usize].iter().chain(&self.round[b as usize]).copied().collect();
        around.sort_unstable();
        around.dedup();
        let stay: Vec<u32> = around.iter().copied().filter(|f| !gone.contains(f)).collect();
        let now: Vec<[DVec3; 3]> = stay.iter().map(|f| self.faces[*f as usize].map(|v| if v == a || v == b { to } else { self.at[v as usize] })).collect();
        // the new corner may not stand off by itself either, where no place as it was would tell
        let mut worst = around.iter().map(|f| apart(to, self.tri(*f))).fold(f64::INFINITY, f64::min);
        if worst > most * most {
            return None;
        }
        let mut hung = vec![];
        for f in &around {
            let mut s = self.first[*f as usize];
            while s != NONE {
                let (k, d) = now.iter().map(|t| apart(self.places[s as usize], *t)).enumerate().min_by(|x, y| x.1.total_cmp(&y.1))?;
                if d > most * most {
                    return None;
                }
                worst = worst.max(d);
                hung.push((s, stay[k]));
                s = self.next[s as usize];
            }
        }
        // the lines that end in one of the two end where they meet from now on
        let mut lines: Vec<(u32, Vec<DVec3>)> = vec![];
        if self.lines.contains_key(&key(a, b)) {
            let old: Vec<[u32; 2]> = [(a, b), (b, a)].into_iter().flat_map(|(v, not)| self.beside(v).into_iter().filter(move |o| *o != not).map(move |o| key(v, o))).filter(|k| self.lines.contains_key(k)).collect();
            lines = old.iter().map(|k| if k[0] == a || k[0] == b { k[1] } else { k[0] }).map(|o| (o, vec![])).collect();
            lines.sort_unstable_by_key(|l| l.0);
            lines.dedup_by_key(|l| l.0);
            for p in old.iter().chain([&key(a, b)]).flat_map(|k| &self.lines[k]) {
                let near = |o: u32| { let q = self.at[o as usize]; let d = q - to; (to + d * ((*p - to).dot(d) / d.length_squared().max(f64::MIN_POSITIVE)).clamp(0.0, 1.0)).distance_squared(*p) };
                let (k, d) = lines.iter().map(|l| near(l.0)).enumerate().min_by(|x, y| x.1.total_cmp(&y.1))?;
                if d > most * most {
                    return None;
                }
                worst = worst.max(d);
                lines[k].1.push(*p);
            }
            for k in old.iter().chain([&key(a, b)]) {
                self.lines.remove(k);
            }
        }
        // (of a corner inside and one on a line, the line's may be the one that loses its number)
        for o in self.beside(b).into_iter().filter(|o| *o != a) {
            if let Some(places) = self.lines.remove(&key(b, o)) {
                self.lines.insert(key(a, o), places);
            }
        }
        for (o, places) in lines {
            self.lines.insert(key(a, o), places);
        }
        for f in &around {
            self.first[*f as usize] = NONE;
        }
        for (s, f) in hung {
            self.next[s as usize] = std::mem::replace(&mut self.first[f as usize], s);
        }
        for f in gone {
            self.alive[*f as usize] = false;
            for v in self.faces[*f as usize] {
                self.round[v as usize].retain(|x| x != f);
            }
        }
        for f in std::mem::take(&mut self.round[b as usize]) {
            for v in &mut self.faces[f as usize] {
                if *v == b {
                    *v = a;
                }
            }
            self.round[a as usize].push(f);
        }
        self.at[a as usize] = to;
        self.quadric[a as usize] = self.quadric[a as usize].plus(&self.quadric[b as usize]);
        self.version[a as usize] += self.version[b as usize] + 1;
        Some(worst.sqrt())
    }
}

/// The mesh with fewer triangles. Its outline, where it is open, and the lines between `groups`
/// (one for each triangle, or none given) stay as closely as the rest; edges where more than two
/// triangles meet are left alone. None if `quit` says so.
pub fn simplify(m: &TriMesh, groups: &[u32], until: Until, quit: &dyn Fn() -> bool) -> Option<Simple> {
    // corners at one place are one; done here, so that each triangle keeps its number
    let (mut at, mut seen) = (vec![], std::collections::HashMap::new());
    let one: Vec<u32> = m.positions.iter().map(|p| *seen.entry(p.map(|v| (v + 0.0).to_bits())).or_insert_with(|| { at.push(DVec3::from(p.map(f64::from))); at.len() as u32 - 1 })).collect();
    let ids: Vec<u32> = m.indices.iter().map(|i| one[*i as usize]).collect();
    // near the origin nothing is lost
    let mid = at.iter().sum::<DVec3>() / at.len().max(1) as f64;
    let at: Vec<DVec3> = at.iter().map(|p| *p - mid).collect();
    let mut w = Work { quadric: vec![Quadric::default(); at.len()], version: vec![0; at.len()], round: vec![vec![]; at.len()], at, faces: vec![], alive: vec![], group: vec![], first: vec![], next: vec![], places: vec![], lines: Default::default() };
    for (k, t) in ids.chunks_exact(3).enumerate() {
        if t[0] == t[1] || t[1] == t[2] || t[2] == t[0] {
            continue;
        }
        let f = w.faces.len() as u32;
        t.iter().for_each(|v| w.round[*v as usize].push(f));
        w.faces.push([t[0], t[1], t[2]]);
        w.group.push(groups.get(k).copied().unwrap_or(0));
    }
    let n = w.faces.len();
    (w.alive, w.first) = (vec![true; n], vec![NONE; n]);
    let mut hung = vec![false; w.at.len()];
    for f in 0..n {
        let t = w.tri(f as u32);
        let own = w.faces[f].into_iter().zip(t).filter(|(v, _)| !std::mem::replace(&mut hung[*v as usize], true)).map(|(_, p)| p);
        for p in own.chain([(t[0] + t[1] + t[2]) / 3.0]) {
            w.next.push(w.first[f]);
            w.first[f] = w.places.len() as u32;
            w.places.push(p);
        }
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let size = n.length() / 2.0;
        if let Some(n) = n.try_normalize() {
            let q = Quadric::plane(n, t[0], size);
            w.faces[f].into_iter().for_each(|v| w.quadric[v as usize] = w.quadric[v as usize].plus(&q));
        }
    }
    let mut edges = vec![];
    let mut lines = std::collections::HashMap::new();
    for (f, t) in w.faces.iter().enumerate() {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            // walls on the lines that stay hold them where they are
            if w.rim(a, b) == Some(true) {
                let (p, q, o) = (w.at[a as usize], w.at[b as usize], w.at[t[(i + 2) % 3] as usize]);
                lines.insert(key(a, b), vec![p, (p + q) / 2.0, q]);
                let wall = (q - p).cross((q - p).cross(o - p));
                if let Some(n) = wall.try_normalize() {
                    edges.push((f, a, b, Some(Quadric::plane(n, p, 10.0 * p.distance_squared(q)))));
                    continue;
                }
            }
            edges.push((f, a, b, None));
        }
    }
    w.lines = lines;
    for (_, a, b, q) in &edges {
        if let Some(q) = q {
            for v in [a, b] {
                w.quadric[*v as usize] = w.quadric[*v as usize].plus(q);
            }
        }
    }
    let mut pairs: Vec<[u32; 2]> = edges.iter().map(|(_, a, b, _)| [*a.min(b), *a.max(b)]).collect();
    pairs.sort_unstable();
    pairs.dedup();
    let mut heap: BinaryHeap<Next> = pairs.into_iter().filter_map(|[a, b]| w.judge(a, b)).collect();
    let (most, least) = match until {
        Until::Off(d) => (d, 0),
        Until::Left(n) => (f64::INFINITY, n),
    };
    let (mut left, mut off, mut turns) = (n, 0.0f64, 0u32);
    while left > least {
        let Some(e) = heap.pop() else { break };
        turns = turns.wrapping_add(1);
        if turns % 1024 == 0 && quit() {
            return None;
        }
        let [a, b] = e.ends;
        if w.version[a as usize] + w.version[b as usize] != e.when || w.round[a as usize].is_empty() || w.round[b as usize].is_empty() {
            continue;
        }
        let gone = w.at_edge(a, b);
        if gone.is_empty() || !w.sound(a, b, e.to, &gone) {
            continue;
        }
        let Some(d) = w.draw(a, b, e.to, &gone, most) else { continue };
        off = off.max(d);
        left -= gone.len();
        let near = w.beside(a);
        heap.extend(near.into_iter().filter_map(|o| w.judge(a.min(o), a.max(o))));
    }
    let mut out = Simple { mesh: TriMesh::default(), groups: vec![], off };
    let mut number = vec![NONE; w.at.len()];
    for (f, t) in w.faces.iter().enumerate().filter(|(f, _)| w.alive[*f]) {
        for v in t {
            if number[*v as usize] == NONE {
                number[*v as usize] = out.mesh.positions.len() as u32;
                out.mesh.positions.push((w.at[*v as usize] + mid).as_vec3().to_array());
            }
            out.mesh.indices.push(number[*v as usize]);
        }
        out.groups.push(w.group[f]);
    }
    if groups.is_empty() {
        out.groups.clear();
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyse;

    fn go(m: &TriMesh, groups: &[u32], until: Until) -> Simple {
        simplify(m, groups, until, &|| false).unwrap()
    }

    /// A surface over a grid of n by n squares.
    fn over(n: usize, at: impl Fn(f64, f64) -> DVec3) -> TriMesh {
        let mut m = TriMesh::default();
        for j in 0..=n {
            for i in 0..=n {
                m.positions.push(at(i as f64 / n as f64, j as f64 / n as f64).as_vec3().to_array());
            }
        }
        let k = |i: usize, j: usize| (j * (n + 1) + i) as u32;
        for j in 0..n {
            for i in 0..n {
                m.indices.extend([k(i, j), k(i + 1, j), k(i + 1, j + 1), k(i, j), k(i + 1, j + 1), k(i, j + 1)]);
            }
        }
        m
    }

    fn ball(n: usize) -> TriMesh {
        use std::f64::consts::PI;
        over(n, |u, v| { let (a, b) = (2.0 * PI * u, PI * v); DVec3::new(b.sin() * a.cos(), b.sin() * a.sin(), -b.cos()) * 10.0 }).welded(1e-5)
    }

    /// A box of 20 by 10 by 6 of many triangles.
    fn block(n: usize) -> TriMesh {
        let mut all = TriMesh::default();
        let s = DVec3::new(20.0, 10.0, 6.0);
        for (o, x, y) in [(DVec3::ZERO, DVec3::Y, DVec3::X), (DVec3::Z, DVec3::X, DVec3::Y), (DVec3::ZERO, DVec3::X, DVec3::Z), (DVec3::Y, DVec3::Z, DVec3::X), (DVec3::ZERO, DVec3::Z, DVec3::Y), (DVec3::X, DVec3::Y, DVec3::Z)] {
            let m = over(n, |u, v| (o + x * u + y * v) * s);
            let k = all.positions.len() as u32;
            all.positions.extend(&m.positions);
            all.indices.extend(m.indices.iter().map(|i| i + k));
        }
        all.welded(1e-5)
    }

    #[test]
    fn a_box_of_many_triangles_is_twelve_again() {
        let m = block(12);
        assert_eq!(m.triangle_count(), 1728);
        let s = go(&m, &[], Until::Off(1e-4));
        assert_eq!(s.mesh.triangle_count(), 12);
        let a = analyse(&s.mesh, 45.0);
        assert!(a.watertight() && (a.volume - 1200.0).abs() < 1e-3 && s.off <= 1e-4, "{} {}", a.volume, s.off);
        // no further than that, whatever is asked
        let s = go(&m, &[], Until::Left(0));
        assert!(s.mesh.triangle_count() >= 4 && analyse(&s.mesh, 45.0).watertight());
    }

    #[test]
    fn a_ball_stays_within_what_is_allowed() {
        let m = ball(120);
        let all = m.triangle_count();
        let mut last = all;
        for off in [0.005, 0.05, 0.5] {
            let s = go(&m, &[], Until::Off(off));
            let a = analyse(&s.mesh, 45.0);
            assert!(a.watertight() && s.off <= off, "{off}: {}", s.off);
            // the other way round as well: no new corner or middle is further from the ball
            let far = (0..s.mesh.triangle_count()).flat_map(|i| { let t = s.mesh.tri(i); [t[0], t[1], t[2], (t[0] + t[1] + t[2]) / 3.0] }).map(|p| (p.length() - 10.0).abs()).fold(0.0, f64::max);
            assert!(far < 1.6 * off + 0.01, "{off}: {far}");
            // even triangles of edge l stand l²/6r off a ball that holds their corners, and half as
            // much where the ball runs through the middle between
            let best = 4.0 * std::f64::consts::PI * 100.0 / (3f64.sqrt() / 4.0 * 6.0 * 10.0 * off * 2.0);
            let n = s.mesh.triangle_count();
            println!("{off}: {n} of {all}, about {best:.0} at best, {:.4} off, {far:.4} back", s.off);
            assert!(n < last && (n as f64) < 3.0 * best, "{n} {best}");
            last = n;
        }
        // by number: less of its volume goes than with even triangles that have their corners on
        // the ball, whose middles are l²/6r inside
        for k in [8000, 2000, 500] {
            let s = go(&m, &[], Until::Left(k));
            let a = analyse(&s.mesh, 45.0);
            let deep = 4.0 * std::f64::consts::PI * 100.0 / k as f64 * 4.0 / 3f64.sqrt() / 60.0;
            let lost = 1.0 - a.volume / analyse(&m, 45.0).volume;
            println!("{k}: {lost:.5} of the volume lost");
            assert!((k - 1..=k).contains(&s.mesh.triangle_count()) && a.watertight() && lost.abs() < 3.0 * deep / 2.0 / 10.0, "{k}: {lost}");
        }
    }

    /// Open, with a wave in it and two groups: rims, corners and the line between stay.
    #[test]
    fn rims_and_groups_stay() {
        let n = 40;
        let m = over(n, |u, v| DVec3::new(u * 40.0, v * 40.0, 2.0 * (u * 9.0).sin()));
        let groups: Vec<u32> = (0..m.triangle_count()).map(|k| u32::from(k / 2 % n >= 17)).collect();
        let s = go(&m, &groups, Until::Off(0.05));
        assert!(s.mesh.triangle_count() < m.triangle_count() / 8 && s.groups.len() == s.mesh.triangle_count());
        for x in [0.0, 40.0] {
            for y in [0.0, 40.0] {
                assert!(s.mesh.positions.iter().any(|p| (p[0] - x).hypot(p[1] - y) < 0.06), "{x} {y}");
            }
        }
        // seen from above it is the same square, and each group has its part of it
        let area = |g: u32| (0..s.mesh.triangle_count()).filter(|k| s.groups[*k] == g).map(|k| { let t = s.mesh.tri(k); (t[1] - t[0]).cross(t[2] - t[0]).z / 2.0 }).sum::<f64>();
        assert!((area(0) - 17.0 * 40.0).abs() < 1.0 && (area(1) - 23.0 * 40.0).abs() < 1.0, "{} {}", area(0), area(1));
        assert!(simplify(&ball(60), &[], Until::Off(0.1), &|| true).is_none());
    }

    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_large_one_takes() {
        for n in [200, 700] {
            let m = ball(n);
            for until in [Until::Off(0.01), Until::Left(m.triangle_count() / 10)] {
                let t = std::time::Instant::now();
                let s = go(&m, &[], until);
                println!("{} to {} in {:.2} s, {:.4} off", m.triangle_count(), s.mesh.triangle_count(), t.elapsed().as_secs_f64(), s.off);
            }
        }
    }
}
