//! Design Advice: what of a body will be hard to mould in plastic. How thick its walls are, what
//! keeps it from leaving the mould, which walls have too little draft, and where the steel of the
//! mould between two walls would be thin.
//!
//! Thickness is the size of the largest ball that lies within the body against a point of its
//! surface and touches a wall across from it. Near an edge and in a lump the ball meets the wall
//! beside it first; there it is the largest ball anywhere in the body that reaches the point, or
//! as near to it as a ball comes to the corner of a box. So the narrow side of a plate is as
//! thick as the plate, and a lump as thick as the ball that fits it. Read from the display mesh.

use crate::analysis::corner_normals;
use construct_model::BodyId;
use construct_model::engine::{Engine, Scene, SceneBody};
use glam::DVec3;

/// What is asked of a body. Lengths in mm.
#[derive(Debug, Clone, PartialEq)]
pub struct Limits {
    pub thinnest: f64,
    pub thickest: f64,
    /// How far a wall may be from the usual one of the body, 0.6 being 60 percent of it.
    pub variation: f64,
    /// The least draft, in degrees.
    pub draft: f64,
    /// The narrowest gap between walls.
    pub gap: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fault {
    TooThin,
    TooThick,
    /// Within the limits, but far from the usual thickness.
    Uneven,
    Undercut,
    LittleDraft,
    NarrowGap,
}

impl Fault {
    pub const ALL: [Fault; 6] = [Fault::TooThin, Fault::TooThick, Fault::Uneven, Fault::Undercut, Fault::LittleDraft, Fault::NarrowGap];

    pub fn title(self) -> &'static str {
        match self {
            Fault::TooThin => "Too thin",
            Fault::TooThick => "Too thick",
            Fault::Uneven => "Large change of thickness",
            Fault::Undercut => "Undercut",
            Fault::LittleDraft => "Too little draft",
            Fault::NarrowGap => "Narrow gap",
        }
    }
}

/// A part of a face with one fault.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub fault: Fault,
    /// The face, by its place in the body's list.
    pub face: usize,
    /// How much of the face, in mm².
    pub area: f64,
    /// The worst found there: mm, or degrees of draft; for an undercut nothing.
    pub worst: f64,
    /// Where that is, and the way out of the body there.
    pub at: DVec3,
    pub out: DVec3,
}

/// A piece of the surface.
#[derive(Debug, Clone, PartialEq)]
pub struct Patch {
    pub at: [DVec3; 3],
    pub normals: [DVec3; 3],
    pub face: u32,
    /// The wall behind it; none where no wall was found.
    pub thick: Option<f64>,
    /// The gap in front of it, if another wall stands there.
    pub gap: Option<f64>,
    /// Draft in degrees, 90 across the pull.
    pub draft: f64,
    pub undercut: bool,
}

impl Patch {
    fn area(&self) -> f64 {
        (self.at[1] - self.at[0]).cross(self.at[2] - self.at[0]).length() / 2.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Advice {
    pub body: BodyId,
    /// The thickness half of the surface is under.
    pub usual: Option<f64>,
    pub patches: Vec<Patch>,
}

impl Advice {
    /// Whether a piece has a fault, and how bad: the figure told with it.
    pub fn wrong(&self, p: &Patch, fault: Fault, l: &Limits) -> Option<f64> {
        // a size that is just as asked is right; the mesh is not finer than this
        let near = 1e-3;
        match fault {
            Fault::TooThin => p.thick.filter(|t| *t < l.thinnest * (1.0 - near)),
            Fault::TooThick => p.thick.filter(|t| *t > l.thickest * (1.0 + near)),
            Fault::Uneven => {
                let (t, u) = (p.thick?, self.usual?);
                ((t - u).abs() > (l.variation + near) * u && t >= l.thinnest * (1.0 - near) && t <= l.thickest * (1.0 + near)).then_some(t)
            }
            Fault::Undercut => p.undercut.then_some(0.0),
            Fault::LittleDraft => (!p.undercut && p.draft < l.draft - 1e-3).then_some(p.draft),
            Fault::NarrowGap => p.gap.filter(|g| *g < l.gap * (1.0 - near)),
        }
    }

    /// Everything wrong, face by face, the largest first within each kind.
    pub fn alerts(&self, l: &Limits) -> Vec<Alert> {
        let mut all: std::collections::BTreeMap<(Fault, u32), Alert> = Default::default();
        for p in &self.patches {
            for fault in Fault::ALL {
                let Some(v) = self.wrong(p, fault, l) else { continue };
                let at = (p.at[0] + p.at[1] + p.at[2]) / 3.0;
                let out = (p.normals[0] + p.normals[1] + p.normals[2]).normalize_or_zero();
                let a = all.entry((fault, p.face)).or_insert(Alert { fault, face: p.face as usize, area: 0.0, worst: v, at, out });
                a.area += p.area();
                let u = self.usual.unwrap_or(0.0);
                let worse = match fault {
                    Fault::TooThick => v > a.worst,
                    Fault::Uneven => (v - u).abs() > (a.worst - u).abs(),
                    _ => v < a.worst,
                };
                if worse {
                    (a.worst, a.at, a.out) = (v, at, out);
                }
            }
        }
        let mut out: Vec<Alert> = all.into_values().collect();
        out.sort_by(|a, b| a.fault.cmp(&b.fault).then(b.area.total_cmp(&a.area)));
        out
    }
}

/// How many pieces a surface is cut into, or a few times as many as its mesh has triangles.
const PIECES: f64 = 24_000.0;
/// Walls look at each other when their normals are at least 120 degrees apart. A face that has
/// turned by less than 45 is taken as going on round.
const ACROSS: f64 = -0.5;
const ROUND: f64 = 0.7;
/// How far from its middle a ball counts, in radii: the corner of a box is at the root of 3.
const REACH: f64 = 1.8;

/// Looks at one body, alone, for a mould that opens along `pull` both ways.
pub fn advise(engine: &mut Engine, scene: &Scene, body: BodyId, pull: DVec3) -> Result<Advice, String> {
    let b = scene.body(body).ok_or_else(|| format!("body {body} is not in the model"))?;
    let d = pull.try_normalize().ok_or("the pull direction is zero")?;
    if matches!(b.kind, construct_model::engine::SceneBodyKind::Sheet { .. }) {
        return Err(format!("{} is a surface and has no thickness", b.name));
    }
    let undercut = undercuts(engine, b, d)?;
    let turned = corner_normals(engine, b)?;
    let corner = |t: usize, j: usize| glam::Vec3::from(b.mesh.positions[b.mesh.indices[t * 3 + j] as usize]).as_dvec3();
    let n = b.mesh.indices.len() / 3;
    let mut tris = vec![];
    let mut whole = 0.0;
    for t in 0..n {
        let c: [DVec3; 3] = std::array::from_fn(|j| corner(t, j));
        let cross = (c[1] - c[0]).cross(c[2] - c[0]);
        let Some(flat) = cross.try_normalize() else { continue };
        whole += cross.length() / 2.0;
        tris.push(Tri { at: c, normal: flat, of: t });
    }
    if tris.is_empty() {
        return Err(format!("{} has no surface to look at", b.name));
    }
    let tree = Tree::new(&tris);
    // even pieces, so that a large flat face made of two triangles is looked at all over
    let most = whole / PIECES * 2.0;
    let mut patches = vec![];
    for t in &tris {
        let own: [DVec3; 3] = std::array::from_fn(|j| {
            let v = turned[&(b.mesh.indices[t.of * 3 + j], b.mesh.tri_face[t.of])].normalize_or(t.normal);
            if v.dot(t.normal) > 0.94 { v } else { t.normal }
        });
        // how far a chord of the mesh stands off its curve
        let arc = (0..3).map(|i| (t.at[(i + 1) % 3] - t.at[i]).dot(own[(i + 1) % 3] - own[i]).abs() / 8.0).fold(0.0, f64::max);
        let mut todo = vec![(t.at, own)];
        while let Some((at, own)) = todo.pop() {
            let sides = [0, 1, 2].map(|i| at[i].distance(at[(i + 1) % 3]));
            let k = (0..3).max_by(|a, b| sides[*a].total_cmp(&sides[*b])).unwrap_or(0);
            let area = (at[1] - at[0]).cross(at[2] - at[0]).length() / 2.0;
            if area > most || (sides[k] > 3.0 * most.sqrt() && area > most / 50.0) {
                let (a, e, c) = (k, (k + 1) % 3, (k + 2) % 3);
                let (m, w) = ((at[a] + at[e]) / 2.0, (own[a] + own[e]) / 2.0);
                todo.push(([at[a], m, at[c]], [own[a], w, own[c]]));
                todo.push(([m, at[e], at[c]], [w, own[e], own[c]]));
                continue;
            }
            let mean = (own[0] + own[1] + own[2]).normalize_or(t.normal);
            let mid = (at[0] + at[1] + at[2]) / 3.0;
            patches.push(Patch { at, normals: own, face: b.mesh.tri_face[t.of], thick: None, gap: None, draft: mean.dot(d).abs().min(1.0).asin().to_degrees(), undercut: undercut.covers(mid, mean, arc) });
        }
    }
    // the balls, on all cores but one
    let far = tree.size();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1).max(1));
    let share = patches.len().div_ceil(cores).max(1);
    let mut wall = vec![false; patches.len()];
    let mut balls = vec![(DVec3::ZERO, 0.0f64); patches.len()];
    std::thread::scope(|s| {
        for ((some, wall), balls) in patches.chunks_mut(share).zip(wall.chunks_mut(share)).zip(balls.chunks_mut(share)) {
            let (tree, tris) = (&tree, &tris);
            s.spawn(move || {
                for ((p, w), b) in some.iter_mut().zip(wall).zip(balls) {
                    let mid = (p.at[0] + p.at[1] + p.at[2]) / 3.0;
                    let n = (p.normals[0] + p.normals[1] + p.normals[2]).normalize_or_zero();
                    if let Some((size, across)) = ball(tree, tris, mid, -n, n, far) {
                        *b = (mid - n * size / 2.0, size / 2.0);
                        if across {
                            (p.thick, *w) = (Some(size), true);
                        } else {
                            *b = grown(tree, tris, mid, b.0, far);
                        }
                    }
                    if let Some((size, true)) = ball(tree, tris, mid, n, n, far) {
                        p.gap = Some(size);
                    }
                }
            });
        }
    });
    // elsewhere: the largest of all these balls that reaches there
    let boxes: Vec<Tri> = balls.iter().map(|(c, r)| { let e = DVec3::splat(r * REACH); Tri { at: [*c - e, *c + e, *c], normal: DVec3::ZERO, of: 0 } }).collect();
    let tree = Tree::new(&boxes);
    let mut top = vec![0.0f64; tree.nodes.len()];
    // what a box holds comes after it
    for n in (0..tree.nodes.len()).rev() {
        let (_, _, first, count) = tree.nodes[n];
        top[n] = if count > 0 { tree.order[first..first + count].iter().map(|i| balls[*i].1).fold(0.0, f64::max) } else { top[first].max(top[first + 1]) };
    }
    std::thread::scope(|s| {
        for (some, wall) in patches.chunks_mut(share).zip(wall.chunks(share)) {
            let (tree, balls, top) = (&tree, &balls, &top);
            s.spawn(move || {
                for (p, _) in some.iter_mut().zip(wall).filter(|(_, w)| !**w) {
                    let mid = (p.at[0] + p.at[1] + p.at[2]) / 3.0;
                    let mut best = 0.0;
                    let mut todo = vec![0usize];
                    while let Some(n) = todo.pop() {
                        let (lo, hi, first, count) = tree.nodes[n];
                        if top[n] <= best || mid.cmplt(lo).any() || mid.cmpgt(hi).any() {
                            continue;
                        }
                        if count == 0 {
                            // the one with the larger ball first
                            let two = if top[first] > top[first + 1] { [first + 1, first] } else { [first, first + 1] };
                            todo.extend(two);
                            continue;
                        }
                        for i in &tree.order[first..first + count] {
                            let (c, r) = balls[*i];
                            if r > best && c.distance(mid) <= r * REACH {
                                best = r;
                            }
                        }
                    }
                    p.thick = (best > 0.0).then_some(2.0 * best);
                }
            });
        }
    });
    let mut by: Vec<(f64, f64)> = patches.iter().filter_map(|p| Some((p.thick?, p.area()))).collect();
    by.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = by.iter().map(|b| b.1).sum::<f64>() / 2.0;
    let mut sum = 0.0;
    let usual = by.iter().find(|b| { sum += b.1; sum >= half }).map(|b| b.0);
    Ok(Advice { body, usual, patches })
}

/// The largest ball against `p` on the side `into`, which touches no wall but the one `p` is on:
/// its size, and whether what it meets looks back at `p`. None if it meets nothing.
fn ball(tree: &Tree, tris: &[Tri], p: DVec3, into: DVec3, normal: DVec3, far: f64) -> Option<(f64, bool)> {
    if into == DVec3::ZERO {
        return None;
    }
    let mut r = far;
    let mut met = None;
    for _ in 0..60 {
        let c = p + into * r;
        let Some((i, q)) = tree.nearest(tris, c, r * (1.0 - 1e-7), |t| t.normal.dot(normal) < ROUND) else { break };
        let v = q - p;
        let along = v.dot(into);
        if along <= 1e-12 * far {
            // it lies beside p, not before it
            return Some((0.0, false));
        }
        let next = v.length_squared() / (2.0 * along);
        met = Some(i);
        if next >= r * (1.0 - 1e-7) {
            break;
        }
        r = next;
    }
    met.map(|i| (2.0 * r, tris[i].normal.dot(normal) < ACROSS))
}

/// A ball that is held in a corner by `p` and another wall, moved out of it for as long as it
/// grows and still reaches `p`: its middle and radius.
fn grown(tree: &Tree, tris: &[Tri], p: DVec3, from: DVec3, far: f64) -> (DVec3, f64) {
    let room = |c: DVec3| tree.nearest(tris, c, far, |_| true).map_or((0.0, c), |(_, q)| (c.distance(q), q));
    let mut c = from;
    let (mut r, mut q) = room(c);
    let mut step = far.min(4.0 * r);
    for _ in 0..60 {
        if step <= 1e-4 * r || r <= 0.0 {
            break;
        }
        // away from the wall it is nearest to, and from p
        let ways = [(c - q).normalize_or_zero() + (c - p).normalize_or_zero(), c - q, c - p];
        let better = ways.iter().find_map(|w| {
            let to = c + w.normalize_or_zero() * step;
            let (d, at) = room(to);
            (d > r * (1.0 + 1e-6) && to.distance(p) <= REACH * d && inside(from, to, tree, tris)).then_some((to, d, at))
        });
        match better {
            Some(b) => (c, r, q) = b,
            None => step /= 2.0,
        }
    }
    (c, r)
}

/// Whether nothing of the surface stands between two points.
fn inside(a: DVec3, b: DVec3, tree: &Tree, tris: &[Tri]) -> bool {
    let d = b - a;
    let mut todo = vec![0usize];
    while let Some(n) = todo.pop() {
        let (lo, hi, first, count) = tree.nodes[n];
        let (t0, t1) = ((lo - a) / d, (hi - a) / d);
        // 0/0 where the way lies in a side of the box: taken as within
        let pick = |x: f64, or: f64| if x.is_nan() { or } else { x };
        let near = (0..3).map(|k| pick(t0[k].min(t1[k]), 0.0)).fold(0.0, f64::max);
        let away = (0..3).map(|k| pick(t0[k].max(t1[k]), 1.0)).fold(1.0, f64::min);
        if near > away {
            continue;
        }
        if count == 0 {
            todo.extend([first, first + 1]);
            continue;
        }
        for t in tree.order[first..first + count].iter().map(|i| &tris[*i]) {
            let (e, f) = (t.at[1] - t.at[0], t.at[2] - t.at[0]);
            let h = d.cross(f);
            let det = e.dot(h);
            if det.abs() < 1e-300 {
                continue;
            }
            let s = a - t.at[0];
            let u = s.dot(h) / det;
            let k = s.cross(e);
            let v = d.dot(k) / det;
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&(f.dot(k) / det)) {
                return false;
            }
        }
    }
    true
}

struct Tri {
    at: [DVec3; 3],
    normal: DVec3,
    of: usize,
}

/// Triangles in boxes within boxes.
struct Tree {
    /// Low, high, then either the first of two boxes or, with a count, the first of some triangles.
    nodes: Vec<(DVec3, DVec3, usize, usize)>,
    order: Vec<usize>,
}

impl Tree {
    fn new(tris: &[Tri]) -> Tree {
        let mid: Vec<DVec3> = tris.iter().map(|t| (t.at[0] + t.at[1] + t.at[2]) / 3.0).collect();
        let mut t = Tree { nodes: vec![(DVec3::ZERO, DVec3::ZERO, 0, 0)], order: (0..tris.len()).collect() };
        let mut todo = vec![(0usize, 0usize, tris.len())];
        while let Some((node, a, b)) = todo.pop() {
            let (mut lo, mut hi, mut ml, mut mh) = (DVec3::INFINITY, DVec3::NEG_INFINITY, DVec3::INFINITY, DVec3::NEG_INFINITY);
            for i in &t.order[a..b] {
                for p in tris[*i].at {
                    (lo, hi) = (lo.min(p), hi.max(p));
                }
                (ml, mh) = (ml.min(mid[*i]), mh.max(mid[*i]));
            }
            if b - a <= 4 || ml == mh {
                t.nodes[node] = (lo, hi, a, b - a);
                continue;
            }
            let w = mh - ml;
            let k = if w.x >= w.y && w.x >= w.z { 0 } else if w.y >= w.z { 1 } else { 2 };
            let m = (a + b) / 2;
            t.order[a..b].select_nth_unstable_by(m - a, |x, y| mid[*x][k].total_cmp(&mid[*y][k]));
            let first = t.nodes.len();
            t.nodes[node] = (lo, hi, first, 0);
            t.nodes.extend([(DVec3::ZERO, DVec3::ZERO, 0, 0); 2]);
            todo.push((first, a, m));
            todo.push((first + 1, m, b));
        }
        t
    }

    fn size(&self) -> f64 {
        (self.nodes[0].1 - self.nodes[0].0).length()
    }

    /// The nearest point of the wanted triangles that is nearer than `far`.
    fn nearest(&self, tris: &[Tri], p: DVec3, far: f64, want: impl Fn(&Tri) -> bool) -> Option<(usize, DVec3)> {
        let off = |n: usize| p.distance_squared(p.clamp(self.nodes[n].0, self.nodes[n].1));
        let (mut best, mut found) = (far * far, None);
        let mut todo = vec![(off(0), 0usize)];
        while let Some((d, n)) = todo.pop() {
            if d >= best {
                continue;
            }
            let (_, _, first, count) = self.nodes[n];
            if count > 0 {
                for &i in self.order[first..first + count].iter().filter(|i| want(&tris[**i])) {
                    let q = construct_fea::nearest_on_triangle(p, &tris[i].at);
                    let d = p.distance_squared(q);
                    if d < best {
                        (best, found) = (d, Some((i, q)));
                    }
                }
            } else {
                let mut two = [(off(first), first), (off(first + 1), first + 1)];
                if two[0].0 < two[1].0 {
                    two.swap(0, 1);
                }
                todo.extend(two);
            }
        }
        found
    }
}

/// The limits of a design's plastic rule, or of the usual one.
pub fn limits(doc: &construct_model::Document) -> Result<(construct_model::plastic::PlasticRule, Limits), String> {
    let rule = doc.plastic_rule.clone().unwrap_or_default();
    let [thinnest, thickest, variation, draft, gap] = rule.values(&doc.params.evaluate(doc.units))?;
    Ok((rule, Limits { thinnest, thickest, variation, draft, gap }))
}

/// Everything in words, for the command line and assistants.
pub fn report(engine: &mut Engine, scene: &Scene, doc: &construct_model::Document, body: BodyId, pull: DVec3) -> Result<String, String> {
    let (rule, l) = limits(doc)?;
    let a = advise(engine, scene, body, pull)?;
    let b = scene.body(body).ok_or("no such body")?;
    let mut o = format!("{}: walls {:.3} to {:.3} mm, at most {:.0} % off the usual, draft {:.3} deg, gaps {:.3} mm\n", rule.name, l.thinnest, l.thickest, l.variation * 100.0, l.draft, l.gap);
    if let Some(u) = a.usual {
        o += &format!("usual thickness {u:.3} mm\n");
    }
    let all = a.alerts(&l);
    for w in &all {
        let worst = match w.fault {
            Fault::Undercut => String::new(),
            Fault::LittleDraft => format!(", {:.3} deg", w.worst.max(0.0)),
            _ => format!(", {:.3} mm", w.worst),
        };
        o += &format!("{}: {}{worst}, {:.2} mm2, at ({:.3}, {:.3}, {:.3})\n", w.fault.title(), b.face_names.get(w.face).map_or("?", |n| n), w.area, w.at.x, w.at.y, w.at.z);
    }
    if all.is_empty() {
        o += "nothing found\n";
    }
    Ok(o)
}

/// What a body itself covers from both sides of the pull.
struct Covered {
    d: DVec3,
    size: f64,
    /// Seen from the side the pull points to, and from the other.
    sides: [crate::analysis::Shade; 2],
}

fn undercuts(_engine: &mut Engine, b: &SceneBody, d: DVec3) -> Result<Covered, String> {
    let at = |i: &u32| glam::Vec3::from(b.mesh.positions[*i as usize]).as_dvec3();
    let tris: Vec<[DVec3; 3]> = b.mesh.indices.chunks_exact(3).map(|t| [at(&t[0]), at(&t[1]), at(&t[2])]).collect();
    let (lo, hi) = tris.iter().flatten().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    Ok(Covered { d, size: (hi - lo).length(), sides: [d, -d].map(|d| crate::analysis::Shade::new(d, tris.iter().copied())) })
}

impl Covered {
    fn covers(&self, p: DVec3, n: DVec3, arc: f64) -> bool {
        // the ends of a round wall are not cut at the same places, so that one can reach over
        // the other by twice the height of an arc
        let off = self.size * 1e-5 + 2.5 * arc;
        let q = p + n * off;
        [(self.d, &self.sides[0]), (-self.d, &self.sides[1])].iter().all(|(d, s)| n.dot(*d) < -1e-3 || s.covered(q, off * 1e-2))
    }
}
