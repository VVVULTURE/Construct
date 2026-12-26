//! Closed loops and regions of a sketch, the input to extrude and revolve.
//!
//! Loops are found from connectivity: curves that share a point (or whose end points are
//! joined by a coincident constraint, or coincide within tolerance after solving) are
//! connected. A connected group in which every junction joins exactly two curves is one closed
//! loop; a circle is a loop by itself. Loops nest into regions by containment (even-odd).
//!
//! Curves that cross without a shared point, and junctions of three or more, are no loops of that kind and are reported as
//! issues. What they enclose is found by `cells`, and is taken only where it is picked: [`Sketch2d::shapes`].

use crate::{Geom, Id, Kind, Sketch2d, dist};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

/// One oriented piece of a loop, in sketch coordinates (mm).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Seg {
    Line {
        a: [f64; 2],
        b: [f64; 2],
        curve: Id,
    },
    /// Arc around `c` with radius `r` from angle `a0` to `a1`; counter-clockwise when
    /// `a1 > a0`, clockwise when `a1 < a0`.
    Arc {
        c: [f64; 2],
        r: f64,
        a0: f64,
        a1: f64,
        curve: Id,
    },
    Circle {
        c: [f64; 2],
        r: f64,
        curve: Id,
    },
    /// A spline or ellipse as an exact clamped NURBS, oriented start to end. A closed one
    /// (ellipse, closed spline) is a loop on its own, like a circle.
    Spline {
        n: crate::spline::Nurbs2,
        curve: Id,
    },
}

impl Seg {
    pub fn curve(&self) -> Id {
        match self {
            Seg::Line { curve, .. }
            | Seg::Arc { curve, .. }
            | Seg::Circle { curve, .. }
            | Seg::Spline { curve, .. } => *curve,
        }
    }
    /// Whether this segment closes on itself (circle, ellipse, closed spline).
    pub fn is_closed(&self) -> bool {
        match self {
            Seg::Circle { .. } => true,
            Seg::Spline { n, .. } => n.is_closed(),
            _ => false,
        }
    }
    /// Points along the segment (inclusive of start; end included for lines/arcs).
    pub fn sample(&self, per_turn: usize) -> Vec<[f64; 2]> {
        match self {
            Seg::Line { a, b, .. } => vec![*a, *b],
            Seg::Arc { c, r, a0, a1, .. } => {
                let n = (((a1 - a0).abs() / TAU) * per_turn as f64).ceil().max(2.0) as usize;
                (0..=n)
                    .map(|i| {
                        let t = a0 + (a1 - a0) * i as f64 / n as f64;
                        [c[0] + r * t.cos(), c[1] + r * t.sin()]
                    })
                    .collect()
            }
            Seg::Circle { c, r, .. } => (0..per_turn)
                .map(|i| {
                    let t = TAU * i as f64 / per_turn as f64;
                    [c[0] + r * t.cos(), c[1] + r * t.sin()]
                })
                .collect(),
            Seg::Spline { n, .. } => n.sample((per_turn / 6).max(8)),
        }
    }
}

/// A closed loop of segments, oriented counter-clockwise.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loop {
    pub segs: Vec<Seg>,
}

impl Loop {
    pub fn polygon(&self) -> Vec<[f64; 2]> {
        let mut pts = Vec::new();
        for s in &self.segs {
            let mut p = s.sample(96);
            if !matches!(s, Seg::Circle { .. }) {
                p.pop();
            }
            pts.extend(p);
        }
        pts
    }
    pub fn signed_area(&self) -> f64 {
        polygon_area(&self.polygon())
    }
    pub fn curves(&self) -> BTreeSet<Id> {
        self.segs.iter().map(|s| s.curve()).collect()
    }
    fn reverse(&mut self) {
        self.segs.reverse();
        for s in &mut self.segs {
            match s {
                Seg::Line { a, b, .. } => std::mem::swap(a, b),
                Seg::Arc { a0, a1, .. } => std::mem::swap(a0, a1),
                Seg::Circle { .. } => {}
                Seg::Spline { n, .. } => *n = n.reversed(),
            }
        }
    }
}

/// A face-to-be: one outer loop and the loops directly inside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// Stable key: the sorted curve ids of the outer loop, then of each hole. Features store
    /// this to select profiles, so the selection survives dimension edits.
    pub key: String,
    pub outer: Loop,
    pub holes: Vec<Loop>,
    pub area: f64,
    pub centroid: [f64; 2],
}

/// What a sketch encloses.
#[derive(Debug, Clone, Default)]
pub struct Shapes {
    /// The regions of the even-odd rule, which is what a step takes that names no profile.
    pub regions: Vec<Region>,
    /// What that rule leaves open, as the area in a circle in a rectangle, and what lies between curves that cross or
    /// branch. A step takes these only where it names them.
    pub open: Vec<Region>,
    /// The keys of regions that other curves cut into several of `open`.
    pub divided: Vec<String>,
    pub issues: Vec<SketchIssue>,
}

impl Shapes {
    /// The shapes to pick from: none lies over another.
    pub fn picks(&self) -> impl Iterator<Item = &Region> {
        self.regions.iter().filter(|r| !self.divided.contains(&r.key)).chain(&self.open)
    }

    /// The shapes a step takes that names these profiles; none named means all regions.
    pub fn chosen<'a>(&'a self, profiles: &'a [String]) -> impl Iterator<Item = &'a Region> {
        let open = if profiles.is_empty() { &[][..] } else { &self.open };
        self.regions.iter().chain(open).filter(|r| profiles.is_empty() || profiles.contains(&r.key))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SketchIssue {
    OpenChain { curves: Vec<Id> },
    Branching { point: Id },
    Crossing { a: Id, b: Id },
    /// A circle drawn twice in one place; the second is left out.
    Double { a: Id, b: Id },
}

impl std::fmt::Display for SketchIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SketchIssue::OpenChain { curves } => write!(
                f,
                "open chain of {} curve(s) does not form a profile",
                curves.len()
            ),
            SketchIssue::Branching { point } => write!(
                f,
                "three or more curves meet at point {point}: click the shapes between them one by one, as they do not count as profiles by themselves"
            ),
            SketchIssue::Double { a, b } => write!(f, "curve {b} lies on curve {a}, so it is left out"),
            SketchIssue::Crossing { a, b } => write!(
                f,
                "curves {a} and {b} cross: click the shapes between them one by one; with all profiles, each outline counts whole"
            ),
        }
    }
}

pub(crate) fn polygon_area(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        * 0.5
}

pub(crate) fn polygon_centroid(p: &[[f64; 2]]) -> [f64; 2] {
    let a = polygon_area(p);
    if a.abs() < 1e-300 {
        return p.first().copied().unwrap_or([0.0, 0.0]);
    }
    let n = p.len();
    let (mut cx, mut cy) = (0.0, 0.0);
    for i in 0..n {
        let (q, r) = (p[i], p[(i + 1) % n]);
        let k = q[0] * r[1] - r[0] * q[1];
        cx += (q[0] + r[0]) * k;
        cy += (q[1] + r[1]) * k;
    }
    [cx / (6.0 * a), cy / (6.0 * a)]
}

pub fn point_in_polygon(pt: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a[1] > pt[1]) != (b[1] > pt[1])
            && pt[0] < (b[0] - a[0]) * (pt[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

struct Dsu(BTreeMap<Id, Id>);
impl Dsu {
    fn find(&mut self, x: Id) -> Id {
        let p = *self.0.get(&x).unwrap_or(&x);
        if p == x {
            return x;
        }
        let r = self.find(p);
        self.0.insert(x, r);
        r
    }
    fn union(&mut self, a: Id, b: Id) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0.insert(ra.max(rb), ra.min(rb));
        }
    }
}

impl Sketch2d {
    /// Closed loops formed by the non-construction curves, plus issues for geometry that
    /// does not close.
    pub fn loops(&self) -> (Vec<Loop>, Vec<SketchIssue>) {
        let mut issues = Vec::new();
        let mut dsu = Dsu(BTreeMap::new());
        for c in &self.constraints {
            if let Kind::Coincident(a, b) = c.kind
                && self.point(a).is_some()
                && self.point(b).is_some()
            {
                dsu.union(a, b);
            }
        }
        // End points that coincide geometrically are joined as well.
        let ends: Vec<Id> = self
            .curves
            .iter()
            .filter(|c| !c.construction)
            .flat_map(|c| match c.geom.ends() {
                Some((a, b)) => vec![a, b],
                None => vec![],
            })
            .collect();
        for i in 0..ends.len() {
            for j in i + 1..ends.len() {
                if let (Some(p), Some(q)) = (self.pos(ends[i]), self.pos(ends[j]))
                    && dist(p, q) < 1e-6
                {
                    dsu.union(ends[i], ends[j]);
                }
            }
        }
        let mut loops = Vec::new();
        // node -> list of (curve id, other node)
        let mut adj: BTreeMap<Id, Vec<(Id, Id)>> = BTreeMap::new();
        for c in self.curves.iter().filter(|c| !c.construction) {
            match &c.geom {
                Geom::Circle { c: cc, r } => {
                    if let Some(p) = self.pos(*cc) {
                        let same = |l: &&Loop| matches!(l.segs[0], Seg::Circle { c: o, r: q, .. } if dist(o, p) < 1e-6 && (q - r).abs() < 1e-6);
                        if let Some(l) = loops.iter().find(same) {
                            issues.push(SketchIssue::Double { a: l.segs[0].curve(), b: c.id });
                            continue;
                        }
                        loops.push(Loop {
                            segs: vec![Seg::Circle {
                                c: p,
                                r: *r,
                                curve: c.id,
                            }],
                        });
                    }
                }
                g if g.is_closed() => {
                    if let Some(n) = self.nurbs(c.id) {
                        loops.push(Loop { segs: vec![Seg::Spline { n, curve: c.id }] });
                    }
                }
                g => {
                    let Some((a, b)) = g.ends() else { continue };
                    let (na, nb) = (dsu.find(a), dsu.find(b));
                    adj.entry(na).or_default().push((c.id, nb));
                    adj.entry(nb).or_default().push((c.id, na));
                }
            }
        }
        let mut used: BTreeSet<Id> = BTreeSet::new();
        let mut visited_nodes: BTreeSet<Id> = BTreeSet::new();
        for (&n, _) in adj.iter() {
            if visited_nodes.contains(&n) {
                continue;
            }
            // collect the component
            let mut comp = vec![n];
            let mut stack = vec![n];
            visited_nodes.insert(n);
            while let Some(k) = stack.pop() {
                for (_, o) in &adj[&k] {
                    if visited_nodes.insert(*o) {
                        comp.push(*o);
                        stack.push(*o);
                    }
                }
            }
            let curves: BTreeSet<Id> = comp
                .iter()
                .flat_map(|k| adj[k].iter().map(|(c, _)| *c))
                .collect();
            let bad: Vec<Id> = comp.iter().copied().filter(|k| adj[k].len() != 2).collect();
            if !bad.is_empty() {
                if bad.iter().any(|k| adj[k].len() > 2) {
                    for k in bad.iter().filter(|k| adj[k].len() > 2) {
                        issues.push(SketchIssue::Branching { point: *k });
                    }
                } else {
                    issues.push(SketchIssue::OpenChain {
                        curves: curves.iter().copied().collect(),
                    });
                }
                continue;
            }
            // walk the cycle
            let mut segs = Vec::new();
            let start = n;
            let mut cur = n;
            let mut prev_curve: Option<Id> = None;
            loop {
                let &(cid, next) = adj[&cur]
                    .iter()
                    .find(|(c, _)| Some(*c) != prev_curve && !used.contains(c))
                    .unwrap_or(&adj[&cur][0]);
                if used.contains(&cid) {
                    break;
                }
                used.insert(cid);
                if let Some(seg) = self.oriented_seg(cid, cur, &mut dsu) {
                    segs.push(seg);
                }
                prev_curve = Some(cid);
                cur = next;
                if cur == start {
                    break;
                }
            }
            if !segs.is_empty() {
                loops.push(Loop { segs });
            }
        }
        for l in loops.iter_mut() {
            if l.signed_area() < 0.0 {
                l.reverse();
            }
        }
        issues.extend(loops.iter().filter_map(crosses_itself).map(|(a, b)| SketchIssue::Crossing { a, b }));
        // crossing detection between loops
        for i in 0..loops.len() {
            for j in i + 1..loops.len() {
                if let Some((a, b)) = loops_cross(&loops[i], &loops[j]) {
                    issues.push(SketchIssue::Crossing { a, b });
                }
            }
        }
        (loops, issues)
    }

    /// The segment for a curve, the way it was drawn; a closed one whole.
    pub(crate) fn natural(&self, cid: Id) -> Option<Seg> {
        let c = self.curve(cid)?;
        match (&c.geom, c.geom.ends()) {
            (Geom::Circle { c, r }, _) => Some(Seg::Circle { c: self.pos(*c)?, r: *r, curve: cid }),
            (_, None) => Some(Seg::Spline { n: self.nurbs(cid)?, curve: cid }),
            (_, Some((a, _))) => self.oriented_seg(cid, a, &mut Dsu(BTreeMap::new())),
        }
    }

    /// The segment for curve `cid`, oriented to start at junction node `from`.
    fn oriented_seg(&self, cid: Id, from: Id, dsu: &mut Dsu) -> Option<Seg> {
        let c = self.curve(cid)?;
        match c.geom {
            Geom::Line { a, b } => {
                let (pa, pb) = (self.pos(a)?, self.pos(b)?);
                if dsu.find(a) == from {
                    Some(Seg::Line {
                        a: pa,
                        b: pb,
                        curve: cid,
                    })
                } else {
                    Some(Seg::Line {
                        a: pb,
                        b: pa,
                        curve: cid,
                    })
                }
            }
            Geom::Arc { c: cc, a, b } => {
                let (pc, pa, pb) = (self.pos(cc)?, self.pos(a)?, self.pos(b)?);
                let r = dist(pc, pa);
                let t0 = (pa[1] - pc[1]).atan2(pa[0] - pc[0]);
                let mut t1 = (pb[1] - pc[1]).atan2(pb[0] - pc[0]);
                while t1 <= t0 + 1e-12 {
                    t1 += TAU;
                }
                if dsu.find(a) == from {
                    Some(Seg::Arc {
                        c: pc,
                        r,
                        a0: t0,
                        a1: t1,
                        curve: cid,
                    })
                } else {
                    Some(Seg::Arc {
                        c: pc,
                        r,
                        a0: t1,
                        a1: t0,
                        curve: cid,
                    })
                }
            }
            Geom::Spline { ref pts, closed: false, .. } | Geom::CpSpline { ctrl: ref pts, closed: false, .. } | Geom::Nurbs { ctrl: ref pts, .. } => {
                let n = self.nurbs(cid)?;
                if dsu.find(pts[0]) == from {
                    Some(Seg::Spline { n, curve: cid })
                } else {
                    Some(Seg::Spline { n: n.reversed(), curve: cid })
                }
            }
            Geom::Conic { a, .. } | Geom::EllipseArc { from: a, .. } => {
                let n = self.nurbs(cid)?;
                if dsu.find(a) == from {
                    Some(Seg::Spline { n, curve: cid })
                } else {
                    Some(Seg::Spline { n: n.reversed(), curve: cid })
                }
            }
            _ => None,
        }
    }

    /// Regions (outer loop with holes) under the even-odd rule, in a deterministic order. This is what "all profiles" means.
    pub fn regions(&self) -> (Vec<Region>, Vec<SketchIssue>) {
        let (all, _, issues) = self.nested();
        (all, issues)
    }

    /// Every enclosed shape, each less the shapes in it.
    pub fn shapes(&self) -> Shapes {
        let (regions, mut open, issues) = self.nested();
        let mut divided = vec![];
        if issues.iter().any(|i| !matches!(i, SketchIssue::Double { .. })) {
            // the same shape whichever way its holes are told
            let same = |k: &str| {
                let mut parts: Vec<String> = k.split('|').map(String::from).collect();
                parts[1..].sort();
                parts
            };
            let cells = self.cells();
            let known: BTreeSet<Vec<String>> = cells.iter().map(|c| same(&c.key)).collect();
            divided = regions.iter().filter(|r| !known.contains(&same(&r.key))).map(|r| r.key.clone()).collect();
            let old: BTreeMap<Vec<String>, String> = regions.iter().chain(&open).map(|r| (same(&r.key), r.key.clone())).collect();
            let taken: BTreeSet<Vec<String>> = regions.iter().map(|r| same(&r.key)).collect();
            open = cells
                .into_iter()
                .filter(|c| !taken.contains(&same(&c.key)))
                .map(|c| Region { key: old.get(&same(&c.key)).cloned().unwrap_or(c.key), ..c })
                .collect();
        }
        Shapes { regions, open, divided, issues }
    }

    fn nested(&self) -> (Vec<Region>, Vec<Region>, Vec<SketchIssue>) {
        let (loops, issues) = self.loops();
        let polys: Vec<Vec<[f64; 2]>> = loops.iter().map(|l| l.polygon()).collect();
        let areas: Vec<f64> = polys.iter().map(|p| polygon_area(p).abs()).collect();
        // containment depth: how many loops contain loop i (tested by a point of loop i)
        let contains = |outer: usize, inner: usize| -> bool {
            outer != inner && areas[outer] > areas[inner] && lies_inside(&loops[outer], &polys[outer], &polys[inner])
        };
        let depth: Vec<usize> = (0..loops.len())
            .map(|i| (0..loops.len()).filter(|&o| contains(o, i)).count())
            .collect();
        let (mut regions, mut open) = (Vec::new(), Vec::new());
        for i in 0..loops.len() {
            let holes: Vec<usize> = (0..loops.len())
                .filter(|&h| depth[h] == depth[i] + 1 && contains(i, h))
                .collect();
            let mut area = areas[i];
            let c0 = polygon_centroid(&polys[i]);
            let (mut cx, mut cy) = (c0[0] * areas[i], c0[1] * areas[i]);
            for &h in &holes {
                area -= areas[h];
                let ch = polygon_centroid(&polys[h]);
                cx -= ch[0] * areas[h];
                cy -= ch[1] * areas[h];
            }
            let key_of = |l: &Loop| {
                l.curves()
                    .iter()
                    .map(|c| c.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            };
            let mut key = key_of(&loops[i]);
            for &h in &holes {
                key.push('|');
                key.push_str(&key_of(&loops[h]));
            }
            let mut hole_loops: Vec<Loop> = holes.iter().map(|&h| loops[h].clone()).collect();
            for hl in hole_loops.iter_mut() {
                hl.reverse(); // holes clockwise
            }
            let of = if depth[i] % 2 == 0 { &mut regions } else { &mut open };
            of.push(Region {
                key,
                outer: loops[i].clone(),
                holes: hole_loops,
                area,
                // one that crosses itself may have none
                centroid: if area.abs() > 1e-300 { [cx / area, cy / area] } else { c0 },
            });
        }
        regions.sort_by(|a, b| a.key.cmp(&b.key));
        open.sort_by(|a, b| a.key.cmp(&b.key));
        (regions, open, issues)
    }
}

/// The box round some points: least x and y, greatest x and y.
fn bounds(p: &[[f64; 2]]) -> [f64; 4] {
    p.iter().fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |m, q| [m[0].min(q[0]), m[1].min(q[1]), m[2].max(q[0]), m[3].max(q[1])])
}

/// The box a segment surely lies in.
pub(crate) fn seg_box(s: &Seg) -> [f64; 4] {
    match s {
        Seg::Line { a, b, .. } => bounds(&[*a, *b]),
        Seg::Circle { c, r, .. } => [c[0] - r, c[1] - r, c[0] + r, c[1] + r],
        // what lies between the samples bulges no farther than this
        Seg::Arc { r, .. } => {
            let b = bounds(&s.sample(48));
            [b[0] - r * 0.003, b[1] - r * 0.003, b[2] + r * 0.003, b[3] + r * 0.003]
        }
        // within its control points
        Seg::Spline { n, .. } => bounds(&n.ctrl),
    }
}

fn apart(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] > b[2] || b[0] > a[2] || a[1] > b[3] || b[1] > a[3]
}

/// Whether two segments cross between their ends. Curves are taken as they are: chords in their
/// place cross where the curves pass close by each other.
fn segs_cross(a: &Seg, b: &Seg) -> bool {
    if let (Seg::Line { a: p, b: q, .. }, Seg::Line { a: r, b: s, .. }) = (a, b) {
        return seg_intersect(*p, *q, *r, *s);
    }
    let round = |s: &Seg| match s {
        Seg::Circle { c, r, .. } | Seg::Arc { c, r, .. } => Some((*c, *r)),
        _ => None,
    };
    if let (Some((c, r)), Some((o, q))) = (round(a), round(b)) {
        let d = dist(c, o);
        if d >= r + q || d <= (r - q).abs() {
            return false;
        }
    }
    let whole = |s: &Seg| match s {
        Seg::Line { a, b, .. } => crate::meet::straight(*a, *b),
        Seg::Circle { c, r, .. } | Seg::Arc { c, r, .. } => crate::meet::circle(*c, *r),
        Seg::Spline { n, .. } => n.clone(),
    };
    let (na, nb) = (whole(a), whole(b));
    let within = |s: &Seg, p: [f64; 2]| s.is_closed() || (s.distance(p) < 1e-6 && dist(p, s.start()) > 1e-6 && dist(p, s.end()) > 1e-6);
    crate::meet::crossings(&na, &nb).into_iter().any(|(u, v)| {
        let ((p, d), (_, e)) = (na.eval_d(u), nb.eval_d(v));
        // only touching is not crossing
        let sine = (d[0] * e[1] - d[1] * e[0]) / (d[0].hypot(d[1]) * e[0].hypot(e[1])).max(1e-300);
        sine.abs() > 1e-6 && within(a, p) && within(b, p)
    })
}

fn loops_cross(a: &Loop, b: &Loop) -> Option<(Id, Id)> {
    let (ba, bb): (Vec<_>, Vec<_>) = (a.segs.iter().map(seg_box).collect(), b.segs.iter().map(seg_box).collect());
    for (sa, x) in a.segs.iter().zip(&ba) {
        for (sb, y) in b.segs.iter().zip(&bb) {
            if !apart(x, y) && segs_cross(sa, sb) {
                return Some((sa.curve(), sb.curve()));
            }
        }
    }
    None
}

/// Two segments of one loop that cross, as in a bow tie: it goes round no one area.
fn crosses_itself(l: &Loop) -> Option<(Id, Id)> {
    let mut by_x: Vec<([f64; 4], &Seg)> = l.segs.iter().map(|s| (seg_box(s), s)).collect();
    by_x.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    for (i, (x, a)) in by_x.iter().enumerate() {
        for (y, b) in by_x[i + 1..].iter().take_while(|(y, _)| y[0] <= x[2]) {
            if !apart(x, y) && segs_cross(a, b) {
                return Some((a.curve().min(b.curve()), a.curve().max(b.curve())));
            }
        }
    }
    None
}

/// Whether a loop lies within another that it does not cross. The outer one is taken as a
/// polygon, so only places farther from it than its chords are from its arcs can tell.
pub(crate) fn lies_inside(outer: &Loop, poly: &[[f64; 2]], inner: &[[f64; 2]]) -> bool {
    let (o, i) = (outer.segs.iter().map(seg_box).fold([f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |m, b| [m[0].min(b[0]), m[1].min(b[1]), m[2].max(b[2]), m[3].max(b[3])]), bounds(inner));
    if apart(&o, &i) {
        return false;
    }
    let n = inner.len();
    let step = n.div_ceil(16);
    let at: Vec<[f64; 2]> = (0..n).step_by(step).flat_map(|k| { let (p, q) = (inner[k], inner[(k + 1) % n]); [p, [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0]] }).collect();
    let curved = outer.segs.iter().any(|s| !matches!(s, Seg::Line { .. }));
    let size = (o[2] - o[0]).max(o[3] - o[1]);
    let far = |p: [f64; 2], poly: &[[f64; 2]]| {
        (0..poly.len()).map(|k| Seg::Line { a: poly[k], b: poly[(k + 1) % poly.len()], curve: 0 }.distance(p)).fold(f64::INFINITY, f64::min)
    };
    let says = |poly: &[[f64; 2]], slack: f64| {
        let clear: Vec<_> = at.iter().filter(|p| far(**p, poly) > slack).collect();
        (!clear.is_empty()).then(|| clear.iter().all(|p| point_in_polygon(**p, poly)))
    };
    // 96 chords to the turn are within a two-thousandth of the radius
    says(poly, if curved { size * 1e-3 } else { size * 1e-12 }).unwrap_or_else(|| {
        let fine: Vec<[f64; 2]> = outer.segs.iter().flat_map(|s| { let mut p = s.sample(9600); if !matches!(s, Seg::Circle { .. }) { p.pop(); } p }).collect();
        says(&fine, if curved { size * 1e-7 } else { 0.0 }).unwrap_or(false)
    })
}

fn seg_intersect(p1: [f64; 2], p2: [f64; 2], q1: [f64; 2], q2: [f64; 2]) -> bool {
    let o = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let (d1, d2, d3, d4) = (o(q1, q2, p1), o(q1, q2, p2), o(p1, p2, q1), o(p1, p2, q2));
    // strict crossing only; touching end points are not a crossing
    d1 * d2 < -1e-12 && d3 * d4 < -1e-12
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_with_hole_is_one_region() {
        let mut s = Sketch2d::default();
        s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        s.add_circle([20.0, 10.0], 5.0);
        let (r, issues) = s.regions();
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].holes.len(), 1);
        let exact = 800.0 - std::f64::consts::PI * 25.0;
        assert!((r[0].area - exact).abs() / exact < 2e-3, "{}", r[0].area);
        assert!((r[0].centroid[0] - 20.0).abs() < 1e-6);
    }

    #[test]
    fn separate_and_nested_regions() {
        let mut s = Sketch2d::default();
        s.add_rectangle([0.0, 0.0], [10.0, 10.0]);
        s.add_rectangle([20.0, 0.0], [30.0, 10.0]);
        s.add_circle([25.0, 5.0], 4.0);
        s.add_circle([25.0, 5.0], 2.0); // island inside the hole
        let (r, _) = s.regions();
        assert_eq!(r.len(), 3);
        assert_eq!(r.iter().filter(|x| x.holes.len() == 1).count(), 1);
    }

    #[test]
    fn every_enclosed_shape_is_there_once() {
        let mut s = Sketch2d::default();
        s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        let (ring, _) = s.add_circle([20.0, 10.0], 8.0);
        let (mid, _) = s.add_circle([20.0, 10.0], 5.0);
        let (dot, _) = s.add_circle([20.0, 10.0], 2.0);
        let Shapes { regions: r, open, issues, .. } = s.shapes();
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(s.regions().0, r);
        let keys = |v: &[Region]| v.iter().map(|r| r.key.clone()).collect::<Vec<_>>();
        assert!(keys(&open).contains(&format!("{ring}|{mid}")) && keys(&open).contains(&dot.to_string()) && open.len() == 2, "{:?}", keys(&open));
        // together they fill the rectangle
        let all: f64 = r.iter().chain(&open).map(|r| r.area).sum();
        assert!((all - 800.0).abs() < 1e-6, "{all}");
        // the shape keeps its key when what is round it goes
        s.curves.retain(|c| ![ring, mid].contains(&c.id));
        assert_eq!(keys(&s.shapes().open), [dot.to_string()]);
    }

    #[test]
    fn open_and_branching_are_issues() {
        let mut s = Sketch2d::default();
        s.add_line_xy([0.0, 0.0], [5.0, 0.0]);
        let (r, issues) = s.regions();
        assert!(r.is_empty());
        assert!(matches!(issues[0], SketchIssue::OpenChain { .. }));
    }

    #[test]
    fn arcs_close_loops_with_lines() {
        // A slot: two lines and two semicircle arcs sharing end points.
        let mut s = Sketch2d::default();
        let a = s.add_point(0.0, -5.0);
        let b = s.add_point(20.0, -5.0);
        let c = s.add_point(20.0, 5.0);
        let d = s.add_point(0.0, 5.0);
        let c1 = s.add_point(20.0, 0.0);
        let c0 = s.add_point(0.0, 0.0);
        s.add_line(a, b);
        s.add_line(c, d);
        let id = s.next_id + 1;
        s.next_id = id;
        s.curves.push(crate::SCurve {
            id,
            geom: Geom::Arc { c: c1, a: b, b: c },
            construction: false,
        });
        let id2 = s.next_id + 1;
        s.next_id = id2;
        s.curves.push(crate::SCurve {
            id: id2,
            geom: Geom::Arc { c: c0, a: d, b: a },
            construction: false,
        });
        let (r, issues) = s.regions();
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(r.len(), 1);
        let exact = 200.0 + std::f64::consts::PI * 25.0;
        assert!(
            (r[0].area - exact).abs() / exact < 1e-3,
            "{} vs {exact}",
            r[0].area
        );
    }

    #[test]
    fn region_key_is_stable_across_dimension_changes() {
        let mut s = Sketch2d::default();
        let l = s.add_rectangle([0.0, 0.0], [10.0, 10.0]);
        let k0 = s.regions().0[0].key.clone();
        s.constrain(Kind::Length {
            l: l[0],
            value: "30".into(),
        });
        crate::solve::solve(&mut s, &|t, _| t.parse::<f64>().map_err(|e| e.to_string()));
        assert_eq!(s.regions().0[0].key, k0);
    }
}

impl Sketch2d {
    /// The given curves joined end to end into one ordered chain (open or closed), for sweep
    /// paths and rails. Construction curves may be used. Fails when the curves do not form a
    /// single unbranched chain.
    pub fn chain(&self, curves: &[Id]) -> Result<Vec<Seg>, String> {
        if curves.is_empty() {
            return Err("no path curves selected".into());
        }
        // each curve as (seg, start, end)
        let mut items: Vec<(Seg, [f64; 2], [f64; 2])> = Vec::new();
        for id in curves {
            let c = self.curve(*id).ok_or_else(|| format!("curve {id} does not exist"))?;
            let item = match c.geom {
                Geom::Spline { closed: false, .. }
                | Geom::CpSpline { closed: false, .. }
                | Geom::Nurbs { .. }
                | Geom::EllipseArc { .. }
                | Geom::Conic { .. } => {
                    let n = self.nurbs(c.id).ok_or("the curve cannot be built")?;
                    let (a, b) = (n.eval(n.domain().0), n.eval(n.domain().1));
                    (Seg::Spline { n, curve: c.id }, a, b)
                }
                Geom::Spline { .. } | Geom::Ellipse { .. } | Geom::CpSpline { .. } => {
                    if curves.len() > 1 {
                        return Err("a closed curve can only be a path on its own".into());
                    }
                    let n = self.nurbs(c.id).ok_or("the curve cannot be built")?;
                    return Ok(vec![Seg::Spline { n, curve: c.id }]);
                }
                Geom::Line { a, b } => {
                    let (pa, pb) = (self.pos(a).ok_or("missing point")?, self.pos(b).ok_or("missing point")?);
                    (Seg::Line { a: pa, b: pb, curve: c.id }, pa, pb)
                }
                Geom::Arc { c: cc, a, b } => {
                    let (pc, pa, pb) = (self.pos(cc).ok_or("missing point")?, self.pos(a).ok_or("missing point")?, self.pos(b).ok_or("missing point")?);
                    let r = dist(pc, pa);
                    let a0 = (pa[1] - pc[1]).atan2(pa[0] - pc[0]);
                    let mut a1 = (pb[1] - pc[1]).atan2(pb[0] - pc[0]);
                    while a1 <= a0 {
                        a1 += std::f64::consts::TAU;
                    }
                    (Seg::Arc { c: pc, r, a0, a1, curve: c.id }, pa, pb)
                }
                Geom::Circle { c: cc, r } => {
                    if curves.len() > 1 {
                        return Err("a circle can only be a path on its own".into());
                    }
                    let pc = self.pos(cc).ok_or("missing point")?;
                    return Ok(vec![Seg::Circle { c: pc, r, curve: c.id }]);
                }
            };
            items.push(item);
        }
        let close = |p: [f64; 2], q: [f64; 2]| dist(p, q) < 1e-6;
        // start from an end that no other curve touches (an open chain), else anywhere
        let degree = |p: [f64; 2]| items.iter().filter(|(_, s, e)| close(*s, p) || close(*e, p)).count();
        let start_idx = items.iter().position(|(_, s, e)| degree(*s) == 1 || degree(*e) == 1).unwrap_or(0);
        let (seg, s, e) = items.remove(start_idx);
        // degrees were counted including the item itself: an open end has degree 1
        let open_at_end = degree_of(&items, e, &close) == 0 && degree_of(&items, s, &close) > 0;
        let (mut out, mut tip) = if open_at_end { (vec![reverse(seg)], s) } else { (vec![seg], e) };
        while !items.is_empty() {
            let Some(i) = items.iter().position(|(_, a, b)| close(*a, tip) || close(*b, tip)) else {
                return Err("the path curves are not connected end to end".into());
            };
            let (seg, a, b) = items.remove(i);
            if close(a, tip) {
                out.push(seg);
                tip = b;
            } else {
                out.push(reverse(seg));
                tip = a;
            }
        }
        Ok(out)
    }
}

fn degree_of(items: &[(Seg, [f64; 2], [f64; 2])], p: [f64; 2], close: &dyn Fn([f64; 2], [f64; 2]) -> bool) -> usize {
    items.iter().filter(|(_, s, e)| close(*s, p) || close(*e, p)).count()
}

/// Points along one segment, dense enough for arc-length measurement of curved ones.
fn seg_polyline(s: &Seg) -> Vec<[f64; 2]> {
    match s {
        Seg::Line { a, b, .. } => vec![*a, *b],
        Seg::Circle { c, r, .. } => (0..=256)
            .map(|i| {
                let t = std::f64::consts::TAU * i as f64 / 256.0;
                [c[0] + r * t.cos(), c[1] + r * t.sin()]
            })
            .collect(),
        Seg::Arc { .. } => s.sample(1024),
        Seg::Spline { n, .. } => n.sample(64),
    }
}

/// The total length of a chain (lines and arcs exact, splines measured on a dense polyline).
pub fn chain_length(chain: &[Seg]) -> f64 {
    chain
        .iter()
        .map(|s| match s {
            Seg::Line { a, b, .. } => dist(*a, *b),
            Seg::Arc { r, a0, a1, .. } => r * (a1 - a0).abs(),
            Seg::Circle { r, .. } => std::f64::consts::TAU * r,
            Seg::Spline { .. } => seg_polyline(s).windows(2).map(|w| dist(w[0], w[1])).sum(),
        })
        .sum()
}

/// The point and unit tangent at arc length `d` along a chain (clamped to its ends).
pub fn chain_point(chain: &[Seg], d: f64) -> Option<([f64; 2], [f64; 2])> {
    // a circular piece from angle s0 to s1 (signed direction)
    let round = |c: [f64; 2], r: f64, s0: f64, s1: f64, along: f64| {
        let l = r * (s1 - s0).abs();
        let f = if l > 0.0 { (along / l).min(1.0) } else { 0.0 };
        let t = s0 + (s1 - s0) * f;
        let sg = (s1 - s0).signum();
        ([c[0] + r * t.cos(), c[1] + r * t.sin()], [-t.sin() * sg, t.cos() * sg])
    };
    let mut left = d.max(0.0);
    for (i, s) in chain.iter().enumerate() {
        let last = i + 1 == chain.len();
        match s {
            Seg::Line { a, b, .. } => {
                let l = dist(*a, *b);
                if left <= l || last {
                    let t = if l > 0.0 { (left / l).min(1.0) } else { 0.0 };
                    let u = if l > 0.0 { [(b[0] - a[0]) / l, (b[1] - a[1]) / l] } else { [1.0, 0.0] };
                    return Some(([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], u));
                }
                left -= l;
            }
            Seg::Arc { c, r, a0, a1, .. } => {
                let l = r * (a1 - a0).abs();
                if left <= l || last {
                    return Some(round(*c, *r, *a0, *a1, left));
                }
                left -= l;
            }
            Seg::Circle { c, r, .. } => {
                let l = std::f64::consts::TAU * r;
                if left <= l || last {
                    return Some(round(*c, *r, 0.0, std::f64::consts::TAU, left));
                }
                left -= l;
            }
            Seg::Spline { .. } => {
                let pts = seg_polyline(s);
                for w in pts.windows(2) {
                    let l = dist(w[0], w[1]);
                    if left <= l {
                        let t = if l > 0.0 { left / l } else { 0.0 };
                        let u = if l > 0.0 { [(w[1][0] - w[0][0]) / l, (w[1][1] - w[0][1]) / l] } else { [1.0, 0.0] };
                        return Some(([w[0][0] + (w[1][0] - w[0][0]) * t, w[0][1] + (w[1][1] - w[0][1]) * t], u));
                    }
                    left -= l;
                }
                if last {
                    let n = pts.len();
                    let l = dist(pts[n - 2], pts[n - 1]).max(1e-300);
                    return Some((pts[n - 1], [(pts[n - 1][0] - pts[n - 2][0]) / l, (pts[n - 1][1] - pts[n - 2][1]) / l]));
                }
            }
        }
    }
    None
}

/// The same chain walked the other way.
pub fn reverse_chain(c: Vec<Seg>) -> Vec<Seg> {
    c.into_iter().rev().map(reverse).collect()
}

impl Seg {
    /// How far a place is from the segment.
    pub fn distance(&self, p: [f64; 2]) -> f64 {
        match self {
            Seg::Line { a, b, .. } => {
                let d = [b[0] - a[0], b[1] - a[1]];
                let l2 = d[0] * d[0] + d[1] * d[1];
                let t = if l2 > 0.0 { (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
                dist(p, [a[0] + d[0] * t, a[1] + d[1] * t])
            }
            Seg::Circle { c, r, .. } => (dist(p, *c) - r).abs(),
            Seg::Arc { c, r, a0, a1, .. } => {
                let along = ((p[1] - c[1]).atan2(p[0] - c[0]) - a0.min(*a1)).rem_euclid(TAU);
                if along <= (a1 - a0).abs() { (dist(p, *c) - r).abs() } else { dist(p, self.start()).min(dist(p, self.end())) }
            }
            Seg::Spline { n, .. } => dist(p, crate::meet::nearest(n, p).1),
        }
    }
    pub fn start(&self) -> [f64; 2] {
        if let Seg::Spline { n, .. } = self {
            return n.eval(n.domain().0);
        }
        match *self {
            Seg::Line { a, .. } => a,
            Seg::Arc { c, r, a0, .. } => [c[0] + r * a0.cos(), c[1] + r * a0.sin()],
            Seg::Circle { c, r, .. } => [c[0] + r, c[1]],
            Seg::Spline { .. } => unreachable!(),
        }
    }
    pub fn end(&self) -> [f64; 2] {
        if let Seg::Spline { n, .. } = self {
            return n.eval(n.domain().1);
        }
        match *self {
            Seg::Line { b, .. } => b,
            Seg::Arc { c, r, a1, .. } => [c[0] + r * a1.cos(), c[1] + r * a1.sin()],
            Seg::Circle { c, r, .. } => [c[0] + r, c[1]],
            Seg::Spline { .. } => unreachable!(),
        }
    }
}

fn reverse(s: Seg) -> Seg {
    match s {
        Seg::Line { a, b, curve } => Seg::Line { a: b, b: a, curve },
        Seg::Arc { c, r, a0, a1, curve } => Seg::Arc { c, r, a0: a1, a1: a0, curve },
        c @ Seg::Circle { .. } => c,
        Seg::Spline { n, curve } if !n.is_closed() => Seg::Spline { n: n.reversed(), curve },
        c @ Seg::Spline { .. } => c,
    }
}

#[cfg(test)]
mod chain_tests {
    use super::*;
    #[test]
    fn chains_lines_and_arcs_in_any_order_and_direction() {
        let mut s = Sketch2d::default();
        let (l1, ..) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
        let arc = s.add_arc([10.0, 5.0], 5.0, -std::f64::consts::FRAC_PI_2, 0.0);
        let (l2, ..) = s.add_line_xy([15.0, 20.0], [15.0, 5.0]); // reversed on purpose
        let ch = s.chain(&[l2, l1, arc]).unwrap();
        let mut ch = ch;
        if ch[0].curve() != l1 {
            ch = reverse_chain(ch);
        }
        assert_eq!(ch.iter().map(|g| g.curve()).collect::<Vec<_>>(), vec![l1, arc, l2]);
        // consecutive segments meet
        for w in ch.windows(2) {
            assert!(dist(w[0].end(), w[1].start()) < 1e-9, "{:?}", w);
        }
        match ch[2] {
            Seg::Line { a, b, .. } => assert!(dist(a, [15.0, 5.0]) < 1e-9 && dist(b, [15.0, 20.0]) < 1e-9),
            _ => panic!(),
        }
        let (l3, ..) = s.add_line_xy([50.0, 50.0], [60.0, 50.0]);
        assert!(s.chain(&[l1, l3]).is_err());
    }
}

#[cfg(test)]
mod chain_point_tests {
    use super::*;
    #[test]
    fn points_along_lines_and_arcs_by_arc_length() {
        let mut s = Sketch2d::default();
        let (l1, ..) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
        let arc = s.add_arc([10.0, 5.0], 5.0, -std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
        let ch = s.chain(&[l1, arc]).unwrap();
        let ch = if ch[0].curve() == l1 { ch } else { reverse_chain(ch) };
        let total = chain_length(&ch);
        assert!((total - (10.0 + 5.0 * std::f64::consts::PI)).abs() < 1e-9);
        let (p, t) = chain_point(&ch, 4.0).unwrap();
        assert!(dist(p, [4.0, 0.0]) < 1e-9 && dist(t, [1.0, 0.0]) < 1e-9);
        // a quarter of the way round the arc: 45 degrees past the bottom
        let (p, t) = chain_point(&ch, 10.0 + 5.0 * std::f64::consts::FRAC_PI_4).unwrap();
        let a = -std::f64::consts::FRAC_PI_4;
        assert!(dist(p, [10.0 + 5.0 * a.cos(), 5.0 + 5.0 * a.sin()]) < 1e-9, "{p:?}");
        assert!(dist(t, [-a.sin(), a.cos()]) < 1e-9, "{t:?}");
        // the end, and beyond it, is the arc's end heading back in -x
        let (p, t) = chain_point(&ch, total + 3.0).unwrap();
        assert!(dist(p, [10.0, 10.0]) < 1e-9 && dist(t, [-1.0, 0.0]) < 1e-9, "{p:?} {t:?}");
    }
}
