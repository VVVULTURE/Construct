//! The enclosed shapes of a sketch whose curves cross, branch or end on one another: every curve is cut where another
//! meets it, and each area the pieces close round is a shape of its own, less what lies in it.
//!
//! What makes no area is left out: pieces with a loose end, and those with the same area on both sides.

use crate::profile::{Loop, Region, Seg, polygon_area, polygon_centroid};
use crate::{Id, Sketch2d, dist};
use std::collections::BTreeMap;
use std::f64::consts::TAU;

type P = [f64; 2];

/// Places nearer to each other than this are one, as for the ends of a chain.
const SAME: f64 = 1e-6;

/// A curve between two places where others meet it. `t0` and `t1` are how far along the curve it runs, from 0 to 1; past 1
/// where it goes over the start of a closed curve.
#[derive(Debug, Clone)]
struct Piece {
    of: usize,
    t0: f64,
    t1: f64,
    from: usize,
    to: usize,
}

fn part(s: &Seg, t0: f64, t1: f64) -> Seg {
    match s {
        Seg::Line { a, b, curve } => {
            let at = |t: f64| if t == 0.0 { *a } else if t == 1.0 { *b } else { [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t] };
            Seg::Line { a: at(t0), b: at(t1), curve: *curve }
        }
        Seg::Arc { c, r, a0, a1, curve } => {
            let at = |t: f64| if t == 1.0 { *a1 } else { a0 + (a1 - a0) * t };
            Seg::Arc { c: *c, r: *r, a0: at(t0), a1: at(t1), curve: *curve }
        }
        Seg::Circle { c, r, curve } if t1 - t0 < 1.0 => Seg::Arc { c: *c, r: *r, a0: TAU * t0, a1: TAU * t1, curve: *curve },
        Seg::Circle { .. } => s.clone(),
        Seg::Spline { n, curve } => {
            let (lo, hi) = n.domain();
            let at = |t: f64| if t == 0.0 { lo } else if t == 1.0 { hi } else { lo + (hi - lo) * t };
            let n = if t0 == 0.0 && t1 == 1.0 {
                n.clone()
            } else if t1 <= 1.0 {
                n.piece(at(t0), at(t1))
            } else if t0 >= 1.0 {
                n.piece(at(t0 - 1.0), at(t1 - 1.0))
            } else {
                n.piece(at(t0), hi).then(&n.piece(lo, at(t1 - 1.0)))
            };
            Seg::Spline { n, curve: *curve }
        }
    }
}

fn turned(s: Seg) -> Seg {
    match s {
        Seg::Line { a, b, curve } => Seg::Line { a: b, b: a, curve },
        Seg::Arc { c, r, a0, a1, curve } => Seg::Arc { c, r, a0: a1, a1: a0, curve },
        Seg::Circle { .. } => s,
        Seg::Spline { n, curve } => Seg::Spline { n: n.reversed(), curve },
    }
}

fn place(s: &Seg, t: f64) -> P {
    match s {
        Seg::Line { a, b, .. } => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t],
        Seg::Arc { c, r, a0, a1, .. } => {
            let a = a0 + (a1 - a0) * t;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        }
        Seg::Circle { c, r, .. } => [c[0] + r * (TAU * t).cos(), c[1] + r * (TAU * t).sin()],
        Seg::Spline { n, .. } => {
            let (lo, hi) = n.domain();
            n.eval(lo + (hi - lo) * t)
        }
    }
}

/// How far along a curve the place nearest to `p` is.
fn along(s: &Seg, p: P) -> f64 {
    match s {
        Seg::Line { a, b, .. } => {
            let d = [b[0] - a[0], b[1] - a[1]];
            ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1])
        }
        Seg::Arc { c, a0, a1, .. } => {
            let t = ((p[1] - c[1]).atan2(p[0] - c[0]) - a0).rem_euclid(TAU);
            // a hair before the start is nearly a whole turn after it
            (if t > (a1 - a0 + TAU) / 2.0 { t - TAU } else { t }) / (a1 - a0)
        }
        Seg::Circle { c, .. } => (p[1] - c[1]).atan2(p[0] - c[0]).rem_euclid(TAU) / TAU,
        Seg::Spline { n, .. } => {
            let (lo, hi) = n.domain();
            (crate::meet::nearest(n, p).0 - lo) / (hi - lo)
        }
    }
}

/// The places met so far, found again by where they are.
#[derive(Default)]
struct Nodes {
    at: Vec<P>,
    grid: BTreeMap<(i64, i64), Vec<usize>>,
}

impl Nodes {
    fn of(&mut self, p: P) -> usize {
        let cell = |v: f64| (v / (4.0 * SAME)).floor() as i64;
        let (x, y) = (cell(p[0]), cell(p[1]));
        for i in x - 1..=x + 1 {
            for j in y - 1..=y + 1 {
                if let Some(n) = self.grid.get(&(i, j)).and_then(|v| v.iter().find(|n| dist(self.at[**n], p) < SAME)) {
                    return *n;
                }
            }
        }
        self.at.push(p);
        self.grid.entry((x, y)).or_default().push(self.at.len() - 1);
        self.at.len() - 1
    }
}

/// One way along a piece: `piece * 2`, and one more for against the curve.
type Half = usize;

struct Net {
    curves: Vec<Seg>,
    nodes: Vec<P>,
    pieces: Vec<Piece>,
    /// Places along every piece, the way its curve runs, close enough together to tell on which side of another it is.
    drawn: Vec<Vec<P>>,
}

impl Net {
    fn from(&self, h: Half) -> usize {
        if h % 2 == 0 { self.pieces[h / 2].from } else { self.pieces[h / 2].to }
    }

    fn to(&self, h: Half) -> usize {
        self.from(h ^ 1)
    }

    fn seg(&self, h: Half) -> Seg {
        let p = &self.pieces[h / 2];
        let s = part(&self.curves[p.of], p.t0, p.t1);
        if h % 2 == 0 { s } else { turned(s) }
    }

    /// The way a piece leaves its first place, as the angle at which it first comes through a circle of `r` round that place.
    /// Pieces meet nowhere but at their ends, so round a small enough circle they stand in the order they leave in, also
    /// where they leave along each other.
    fn leaves(&self, h: Half, r: f64) -> f64 {
        let (o, p) = (self.nodes[self.from(h)], &self.pieces[h / 2]);
        let s = &self.curves[p.of];
        let n = self.drawn[h / 2].len() - 1;
        let at = |k: f64| {
            let k = if h % 2 == 0 { k } else { 1.0 - k };
            let t = p.t0 + (p.t1 - p.t0) * k;
            place(s, if t > 1.0 { t - 1.0 } else { t })
        };
        let far = (1..=n).find(|i| dist(at(*i as f64 / n as f64), o) >= r).unwrap_or(n);
        let (mut a, mut b) = ((far - 1) as f64 / n as f64, far as f64 / n as f64);
        for _ in 0..60 {
            let m = (a + b) / 2.0;
            if dist(at(m), o) < r { a = m } else { b = m }
        }
        let q = at(b);
        (q[1] - o[1]).atan2(q[0] - o[0])
    }

    /// Every way round an area, each with the area to its left.
    fn rounds(&self, used: &[bool]) -> Vec<Vec<Half>> {
        let mut out: BTreeMap<usize, Vec<Half>> = BTreeMap::new();
        for h in (0..self.pieces.len() * 2).filter(|h| used[h / 2]) {
            out.entry(self.from(h)).or_default().push(h);
        }
        for (n, hs) in &mut out {
            if hs.len() < 3 {
                continue;
            }
            let reach = |h: &Half| self.drawn[h / 2].iter().map(|p| dist(*p, self.nodes[*n])).fold(0.0, f64::max);
            let r = hs.iter().map(reach).fold(f64::INFINITY, f64::min) * 0.25;
            hs.sort_by(|a, b| self.leaves(*a, r).total_cmp(&self.leaves(*b, r)).then(a.cmp(b)));
        }
        // at the end of a piece, on along the next one to the right of where it came from
        let next = |h: Half| {
            let hs = &out[&self.to(h)];
            let i = hs.iter().position(|x| *x == h ^ 1).unwrap_or(0);
            hs[(i + hs.len() - 1) % hs.len()]
        };
        let mut seen = vec![false; self.pieces.len() * 2];
        let mut rounds = Vec::new();
        for h in (0..self.pieces.len() * 2).filter(|h| used[h / 2]) {
            if seen[h] {
                continue;
            }
            let (mut round, mut x) = (Vec::new(), h);
            while !seen[x] {
                seen[x] = true;
                round.push(x);
                x = next(x);
            }
            rounds.push(round);
        }
        rounds
    }

    /// The loop of a way round, pieces of one curve that follow each other as one, and what tells it from others.
    fn close(&self, round: &[Half]) -> (Loop, Vec<(Id, bool, bool)>) {
        let goes_on = |a: Half, b: Half| {
            let (p, q) = (&self.pieces[a / 2], &self.pieces[b / 2]);
            let ends = if a % 2 == 0 { (p.t1, q.t0) } else { (p.t0, q.t1) };
            p.of == q.of && a % 2 == b % 2 && a != b && (ends.0 - ends.1).abs() < 1e-12
        };
        // over the start of a closed curve
        let wraps = |a: Half, b: Half| {
            let (p, q) = (&self.pieces[a / 2], &self.pieces[b / 2]);
            let ends = if a % 2 == 0 { (p.t1, q.t0) } else { (q.t1, p.t0) };
            p.of == q.of && a % 2 == b % 2 && self.curves[p.of].is_closed() && (ends.0 - ends.1 - 1.0).abs() < 1e-12
        };
        let n = round.len();
        let start = (0..n).find(|i| { let (a, b) = (round[(i + n - 1) % n], round[*i]); !goes_on(a, b) && !wraps(a, b) }).unwrap_or(0);
        let mut runs: Vec<(usize, f64, f64, bool)> = Vec::new();
        for k in 0..n {
            let h = round[(start + k) % n];
            let p = &self.pieces[h / 2];
            let before = (k > 0).then(|| round[(start + k - 1) % n]);
            match (runs.last_mut(), before) {
                (Some(run), Some(b)) if goes_on(b, h) || wraps(b, h) => if h % 2 == 0 { run.2 += p.t1 - p.t0 } else { run.1 -= p.t1 - p.t0 },
                _ => runs.push((p.of, p.t0, p.t1, h % 2 == 0)),
            }
        }
        let mut segs = Vec::new();
        let mut says = Vec::new();
        for (of, mut t0, mut t1, forward) in runs {
            if t0 < -1e-12 {
                (t0, t1) = (t0 + 1.0, t1 + 1.0);
            }
            let hair = |t: f64| if t.abs() < 1e-12 { 0.0 } else if (t - 1.0).abs() < 1e-12 { 1.0 } else { t };
            let all = t1 - t0 > 1.0 - 1e-12;
            let s = if all { self.curves[of].clone() } else { part(&self.curves[of], hair(t0), hair(t1)) };
            says.push((s.curve(), forward, all));
            segs.push(if forward { s } else { turned(s) });
        }
        (Loop { segs }, says)
    }
}

/// How a loop is told in the key of its shape: curves that are whole as in every key, by their numbers in order; else the
/// curves the way they follow each other, each with the way it is gone along.
fn told(says: &[(Id, bool, bool)]) -> String {
    if says.iter().all(|s| s.2) {
        let mut ids: Vec<Id> = says.iter().map(|s| s.0).collect();
        ids.sort_unstable();
        ids.dedup();
        return ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    }
    let one: Vec<(Id, bool)> = says.iter().map(|s| (s.0, s.1)).collect();
    let n = one.len();
    let first = (0..n).map(|k| (0..n).map(|i| one[(k + i) % n]).collect::<Vec<_>>()).min().unwrap_or_default();
    format!("~{}", first.iter().map(|(i, f)| format!("{i}{}", if *f { '+' } else { '-' })).collect::<String>())
}

impl Sketch2d {
    /// The enclosed shapes, where curves may cross, branch or end on one another.
    pub(crate) fn cells(&self) -> Vec<Region> {
        let mut drawn = self.clone();
        drawn.curves.retain(|c| !c.construction);
        let curves: Vec<Seg> = drawn.curves.iter().filter_map(|c| drawn.natural(c.id)).collect();
        let boxes: Vec<[f64; 4]> = curves.iter().map(crate::profile::seg_box).collect();
        let mut nodes = Nodes::default();
        let ends: Vec<Option<[P; 2]>> = curves.iter().map(|s| (!s.is_closed()).then(|| [place(s, 0.0), place(s, 1.0)])).collect();
        for p in ends.iter().flatten().flatten() {
            nodes.of(*p);
        }
        let mut pieces: Vec<Piece> = Vec::new();
        for (i, s) in curves.iter().enumerate() {
            let near = |j: &usize| {
                let (a, b) = (&boxes[i], &boxes[*j]);
                *j != i && a[0] <= b[2] + SAME && b[0] <= a[2] + SAME && a[1] <= b[3] + SAME && b[1] <= a[3] + SAME
            };
            let others: Vec<usize> = (0..curves.len()).filter(near).collect();
            let ids: Vec<Id> = others.iter().map(|j| curves[*j].curve()).collect();
            let mut ts = drawn.cuts_along(s.curve(), &ids);
            // where another one ends on it
            for p in others.iter().filter_map(|j| ends[*j]).flatten() {
                if s.distance(p) < SAME {
                    ts.push(along(s, p));
                }
            }
            ts.retain(|t| t.is_finite());
            ts.sort_by(f64::total_cmp);
            let mut cuts: Vec<(f64, usize)> = Vec::new();
            for t in ts {
                let n = nodes.of(place(s, t));
                if cuts.last().is_none_or(|c| c.1 != n || t - c.0 > 1e-6) {
                    cuts.push((t, n));
                }
            }
            if let Some([a, b]) = ends[i] {
                let (a, b) = (nodes.of(a), nodes.of(b));
                cuts.retain(|c| !(c.1 == a && c.0 < 1e-3 || c.1 == b && c.0 > 1.0 - 1e-3) && c.0 > 0.0 && c.0 < 1.0);
                cuts.insert(0, (0.0, a));
                cuts.push((1.0, b));
            } else {
                // its two ends are one place
                if cuts.len() > 1 && cuts[0].1 == cuts[cuts.len() - 1].1 && cuts[0].0 + 1.0 - cuts[cuts.len() - 1].0 < 1e-6 {
                    cuts.pop();
                }
                if cuts.is_empty() {
                    cuts.push((0.0, nodes.of(place(s, 0.0))));
                }
                cuts.push((cuts[0].0 + 1.0, cuts[0].1));
            }
            pieces.extend(cuts.windows(2).map(|w| Piece { of: i, t0: w[0].0, t1: w[1].0, from: w[0].1, to: w[1].1 }));
        }
        let look = |p: &Piece| -> Vec<P> {
            (0..=32).map(|k| { let t = p.t0 + (p.t1 - p.t0) * k as f64 / 32.0; place(&curves[p.of], if t > 1.0 { t - 1.0 } else { t }) }).collect()
        };
        // Two that lie on each other are one: the first drawn stays.
        let mut kept: Vec<Piece> = Vec::new();
        let mut seen: Vec<Vec<P>> = Vec::new();
        let mut between: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
        for p in pieces {
            let pts = look(&p);
            if p.from == p.to && pts.iter().all(|q| dist(*q, pts[0]) < SAME) {
                continue;
            }
            let same = between.entry((p.from.min(p.to), p.from.max(p.to))).or_default();
            let on = |k: &usize| { let s = part(&curves[kept[*k].of], kept[*k].t0, kept[*k].t1); [8, 16, 24].iter().all(|i| s.distance(pts[*i]) < SAME) };
            if same.iter().any(on) {
                continue;
            }
            same.push(kept.len());
            kept.push(p);
            seen.push(pts);
        }
        let net = Net { curves, nodes: nodes.at, pieces: kept, drawn: seen };

        let mut used = vec![true; net.pieces.len()];
        let rounds = loop {
            let rounds = net.rounds(&used);
            // with the same area on both sides
            let mut side = vec![usize::MAX; net.pieces.len() * 2];
            for (i, r) in rounds.iter().enumerate() {
                r.iter().for_each(|h| side[*h] = i);
            }
            let idle: Vec<usize> = (0..net.pieces.len()).filter(|p| used[*p] && side[p * 2] == side[p * 2 + 1]).collect();
            if idle.is_empty() {
                break rounds;
            }
            idle.into_iter().for_each(|p| used[p] = false);
        };

        // A way round that comes by a place twice is more than one loop: the outline, and what touches it from within.
        struct Shape {
            outer: (Loop, Vec<(Id, bool, bool)>),
            holes: Vec<(Loop, Vec<(Id, bool, bool)>)>,
            poly: Vec<P>,
            area: f64,
            group: usize,
            first: f64,
        }
        let mut group: Vec<usize> = (0..net.nodes.len()).collect();
        fn root(g: &mut [usize], mut i: usize) -> usize {
            while g[i] != i {
                g[i] = g[g[i]];
                i = g[i];
            }
            i
        }
        for (p, _) in net.pieces.iter().zip(&used).filter(|u| *u.1) {
            let (a, b) = (root(&mut group, p.from), root(&mut group, p.to));
            group[a] = b;
        }
        let mut shapes: Vec<Shape> = Vec::new();
        let mut around: Vec<(usize, (Loop, Vec<(Id, bool, bool)>), Vec<P>)> = Vec::new();
        for round in rounds {
            let of = root(&mut group, net.from(round[0]));
            let mut loops: Vec<Vec<Half>> = Vec::new();
            let mut way: Vec<Half> = Vec::new();
            for h in round {
                way.push(h);
                let end = net.to(h);
                if let Some(i) = way.iter().position(|x| net.from(*x) == end) {
                    loops.push(way.split_off(i));
                }
            }
            let mut outline = None;
            let mut holes = Vec::new();
            for l in loops {
                let first = net.pieces[l[0] / 2].t0;
                let ways_back = l.iter().all(|h| h % 2 == 1);
                let (lp, says) = net.close(&l);
                // a circle has no way of its own
                let circle = matches!(lp.segs[..], [Seg::Circle { .. }]);
                let area = if circle && ways_back { -polygon_area(&lp.polygon()) } else { polygon_area(&lp.polygon()) };
                if area > 0.0 {
                    outline = Some((lp, says, area, first));
                } else {
                    holes.push((lp, says));
                }
            }
            match outline {
                Some((lp, says, area, first)) => {
                    let poly = lp.polygon();
                    shapes.push(Shape { outer: (lp, says), holes, poly, area, group: of, first });
                }
                // the outside of a group: what holds it has these for holes
                None => around.extend(holes.into_iter().map(|h| { let p = h.0.polygon(); (of, h, p) })),
            }
        }
        for (of, hole, poly) in around {
            let holds = |s: &Shape| s.group != of && s.area > polygon_area(&poly).abs() && crate::profile::lies_inside(&s.outer.0, &s.poly, &poly);
            if let Some(i) = (0..shapes.len()).filter(|i| holds(&shapes[*i])).min_by(|a, b| shapes[*a].area.total_cmp(&shapes[*b].area)) {
                shapes[i].holes.push(hole);
            }
        }

        let mut out: Vec<(String, f64, Region)> = Vec::new();
        for s in shapes {
            let mut holes = s.holes;
            holes.sort_by_key(|h| h.0.curves().first().copied());
            let mut key = told(&s.outer.1);
            let (c0, mut area) = (polygon_centroid(&s.poly), s.area);
            let (mut cx, mut cy) = (c0[0] * area, c0[1] * area);
            for (l, says) in &holes {
                key.push('|');
                key.push_str(&told(says));
                let p = l.polygon();
                let (a, c) = (polygon_area(&p).abs(), polygon_centroid(&p));
                area -= a;
                cx -= c[0] * a;
                cy -= c[1] * a;
            }
            let centroid = if area.abs() > 1e-300 { [cx / area, cy / area] } else { c0 };
            out.push((key.clone(), s.first, Region { key, outer: s.outer.0, holes: holes.into_iter().map(|h| h.0).collect(), area, centroid }));
        }
        // Shapes between the same curves, as those between a line and a wave: told by which it is of how many, so that none
        // takes the place of another when there are more or fewer.
        out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.centroid[0].total_cmp(&b.2.centroid[0])).then(a.2.centroid[1].total_cmp(&b.2.centroid[1])));
        let mut i = 0;
        while i < out.len() {
            let n = out[i..].iter().take_while(|x| x.0 == out[i].0).count();
            if n > 1 {
                for (k, x) in out[i..i + n].iter_mut().enumerate() {
                    x.2.key.push_str(&format!("#{}/{n}", k + 1));
                }
            }
            i += n;
        }
        out.into_iter().map(|x| x.2).collect()
    }
}
