//! Sections of a loft made to start alike. The kernel joins the places at the same share of each
//! section's length, counted from where the section starts and the way it runs; both only come
//! from how a sketch was drawn, and would twist the loft or turn it inside out.

use construct_geom::{Frame3, PRegion, PSeg};
use glam::{DVec2, DVec3};

/// One section: curves in a plane, joined end to end.
pub type Section = (Frame3, Vec<PSeg>);

/// Places compared round a section.
const PLACES: usize = 96;

fn points(s: &PSeg, n: usize) -> Vec<DVec2> {
    let at = |c: &DVec2, r: f64, a: f64| *c + DVec2::from_angle(a) * r;
    let t = |k: usize| k as f64 / n as f64;
    match s {
        PSeg::Line { a, b, .. } => (0..n).map(|k| a.lerp(*b, t(k))).collect(),
        PSeg::Arc { c, r, a0, a1, .. } => (0..n).map(|k| at(c, *r, a0 + (a1 - a0) * t(k))).collect(),
        PSeg::Circle { c, r, .. } => (0..n).map(|k| at(c, *r, std::f64::consts::TAU * t(k))).collect(),
        PSeg::Spline { degree, knots, ctrl, weights, .. } => {
            let c = construct_sketch::spline::Nurbs2 { degree: *degree, knots: knots.clone(), ctrl: ctrl.iter().map(|p| p.to_array()).collect(), weights: weights.clone() };
            let (lo, hi) = c.domain();
            (0..n).map(|k| DVec2::from(c.eval(lo + (hi - lo) * t(k)))).collect()
        }
    }
}

fn end(s: &PSeg) -> DVec2 {
    match s {
        PSeg::Line { b, .. } => *b,
        PSeg::Arc { c, r, a1, .. } => *c + DVec2::from_angle(*a1) * *r,
        PSeg::Circle { c, r, .. } => *c + DVec2::new(*r, 0.0),
        PSeg::Spline { ctrl, .. } => ctrl.last().copied().unwrap_or_default(),
    }
}

/// The same curve run the other way.
fn back(s: &PSeg) -> PSeg {
    match s {
        PSeg::Line { a, b, tag } => PSeg::Line { a: *b, b: *a, tag: *tag },
        PSeg::Arc { c, r, a0, a1, tag } => PSeg::Arc { c: *c, r: *r, a0: *a1, a1: *a0, tag: *tag },
        PSeg::Circle { .. } => s.clone(),
        PSeg::Spline { degree, knots, ctrl, weights, tag } => {
            let (lo, hi) = (knots.first().copied().unwrap_or(0.0), knots.last().copied().unwrap_or(1.0));
            PSeg::Spline { degree: *degree, knots: knots.iter().rev().map(|k| lo + hi - k).collect(), ctrl: ctrl.iter().rev().copied().collect(), weights: weights.iter().rev().copied().collect(), tag: *tag }
        }
    }
}

/// A section as it is compared.
struct Shape {
    /// The places its curves start at, as shares of its length.
    starts: Vec<f64>,
    /// Along it in space, close together, with the share of the length run so far.
    line: Vec<(DVec3, f64)>,
    closed: bool,
    middle: DVec3,
    /// Square to it, the way it runs round by the right-hand rule; as long as twice its area.
    normal: DVec3,
    size: f64,
}

impl Shape {
    fn new((fr, segs): &Section) -> Shape {
        let mut line: Vec<(DVec3, f64)> = Vec::new();
        let (mut run, mut starts) = (0.0, Vec::new());
        let mut last: Option<DVec3> = None;
        let mut put = |p: DVec2, line: &mut Vec<(DVec3, f64)>| {
            let p = fr.to_world(p);
            run += last.map_or(0.0, |l| l.distance(p));
            last = Some(p);
            line.push((p, run));
            run
        };
        for s in segs {
            for (k, p) in points(s, 64).into_iter().enumerate() {
                let at = put(p, &mut line);
                if k == 0 {
                    starts.push(at);
                }
            }
        }
        let stop = segs.last().map(end).unwrap_or_default();
        put(stop, &mut line);
        let whole = line.last().map_or(0.0, |l| l.1).max(1e-12);
        line.iter_mut().for_each(|l| l.1 /= whole);
        starts.iter_mut().for_each(|s| *s /= whole);
        let closed = line[0].0.distance(line[line.len() - 1].0) < 1e-6 * (1.0 + whole);
        // each stretch counts by its length
        let (mut middle, mut sum) = (DVec3::ZERO, 0.0);
        for w in line.windows(2) {
            let l = w[1].1 - w[0].1;
            middle += (w[0].0 + w[1].0) / 2.0 * l;
            sum += l;
        }
        middle /= sum.max(1e-12);
        let normal = line.windows(2).map(|w| (w[0].0 - middle).cross(w[1].0 - middle)).sum();
        let size = (line.windows(2).map(|w| ((w[0].0 + w[1].0) / 2.0 - middle).length_squared() * (w[1].1 - w[0].1)).sum::<f64>()).sqrt().max(1e-12);
        Shape { starts, line, closed, middle, normal, size }
    }

    /// The place at a share of the length.
    fn at(&self, share: f64) -> DVec3 {
        let s = if self.closed { share.rem_euclid(1.0) } else { share };
        let i = self.line.partition_point(|l| l.1 <= s).clamp(1, self.line.len() - 1);
        let (a, b) = (self.line[i - 1], self.line[i]);
        a.0.lerp(b.0, ((s - a.1) / (b.1 - a.1).max(1e-15)).clamp(0.0, 1.0))
    }

    /// Places from `start` on, about the middle and of size 1.
    fn round(&self, start: f64, back: bool) -> Vec<DVec3> {
        let n = if self.closed { PLACES } else { PLACES - 1 };
        (0..PLACES).map(|k| { let s = k as f64 / n as f64; (self.at(if back { start - s } else { start + s }) - self.middle) / self.size }).collect()
    }
}

/// The least turn that brings one direction onto another.
fn turn(from: DVec3, to: DVec3) -> glam::DQuat {
    match (from.try_normalize(), to.try_normalize()) {
        (Some(a), Some(b)) => glam::DQuat::from_rotation_arc(a, b),
        _ => glam::DQuat::IDENTITY,
    }
}

/// `s` started and run to match `by`; `toward` is the way from the earlier of the two to the
/// later one.
fn matched(s: &Section, by: &Section, toward: DVec3) -> Section {
    let (a, b) = (Shape::new(by), Shape::new(s));
    let (fr, segs) = s;
    if a.closed != b.closed {
        return s.clone();
    }
    // whether it runs round the other way, as seen along the loft
    let (na, nb) = (a.normal.normalize_or_zero(), b.normal.normalize_or_zero());
    let w = toward.normalize_or_zero();
    let other = b.closed && if na.dot(w).abs() > 0.05 && nb.dot(w).abs() > 0.05 { na.dot(w) * nb.dot(w) < 0.0 } else { na.dot(nb) < 0.0 };
    if let ([PSeg::Circle { c, r, tag }], true) = (&segs[..], a.closed) {
        // a circle starts anywhere: over against where the other one does
        let lie = turn(na, if other { -nb } else { nb });
        let first = lie * (a.at(0.0) - a.middle);
        // run the other way it is the same circle in a frame that looks from behind
        let (y, c) = if other { (-fr.y, DVec2::new(c.x, -c.y)) } else { (fr.y, *c) };
        let from = if first.length() < 1e-9 { 0.0 } else { first.dot(y).atan2(first.dot(fr.x)) };
        return (Frame3 { origin: fr.origin, x: fr.x, y }, vec![PSeg::Arc { c, r: *r, a0: from, a1: from + std::f64::consts::TAU, tag: *tag }]);
    }
    let all_back = || segs.iter().rev().map(back).collect::<Vec<PSeg>>();
    let want = a.round(0.0, false);
    let far = |got: Vec<DVec3>, lie: glam::DQuat| want.iter().zip(got).map(|(p, q)| (lie * *p).distance_squared(q)).sum::<f64>();
    if !b.closed {
        // an open one: from the end that lies over against the other's start
        let to = |p: Vec<DVec3>| far(p, glam::DQuat::IDENTITY);
        return if to(b.round(1.0, true)) < to(b.round(0.0, false)) - 1e-9 { (*fr, all_back()) } else { s.clone() };
    }
    let lie = turn(na, if other { -nb } else { nb });
    // the corner to start from
    let mut best = (f64::INFINITY, 0);
    for (k, start) in b.starts.iter().enumerate() {
        let d = far(b.round(*start, other), lie);
        if d < best.0 - 1e-9 {
            best = (d, k);
        }
    }
    let mut out = if other { all_back() } else { segs.clone() };
    // turned round, the curve that ended at the corner comes first
    let k = if other { (segs.len() - best.1) % segs.len() } else { best.1 };
    out.rotate_left(k);
    (*fr, out)
}

/// The sections of a loft, in order, each started and run to match its neighbour. The first one
/// with corners stays as it is and the others go by it.
pub fn aligned(sections: &[Section]) -> Vec<Section> {
    let mut all = sections.to_vec();
    if all.len() < 2 || all.iter().any(|s| s.1.is_empty()) {
        return all;
    }
    let first = all.iter().position(|s| !matches!(s.1[..], [PSeg::Circle { .. }])).unwrap_or(0);
    let middle: Vec<DVec3> = all.iter().map(|s| Shape::new(s).middle).collect();
    for k in first + 1..all.len() {
        all[k] = matched(&all[k], &all[k - 1], middle[k] - middle[k - 1]);
    }
    for k in (0..first).rev() {
        all[k] = matched(&all[k], &all[k + 1], middle[k + 1] - middle[k]);
    }
    all
}

/// The outlines of the profiles in every section, then each of their holes, all of them aligned.
/// A hole goes on as the one that lies nearest over against it.
pub fn loops(sections: &[(Frame3, PRegion)]) -> Vec<Vec<Section>> {
    let mut out = vec![aligned(&sections.iter().map(|(f, r)| (*f, r.outer.clone())).collect::<Vec<_>>())];
    let Some((f, r)) = sections.first() else { return out };
    for h in &r.holes {
        let mut one: Vec<Section> = vec![(*f, h.clone())];
        for (k, (f, r)) in sections.iter().enumerate().skip(1) {
            // where the hole lies in its profile, carried over by the profiles themselves
            let (was, now) = (Shape::new(&out[0][k - 1]), Shape::new(&out[0][k]));
            let lies = Shape::new(&one[k - 1]).middle - was.middle;
            let want = now.middle + turn(was.normal, now.normal) * lies * (now.size / was.size);
            let next = r.holes.iter().map(|h| (*f, h.clone())).min_by(|a, b| middle(a).distance(want).total_cmp(&middle(b).distance(want)));
            one.extend(next);
        }
        out.push(aligned(&one));
    }
    out
}

pub fn middle(s: &Section) -> DVec3 {
    Shape::new(s).middle
}

/// Where a path starts and ends.
pub fn ends((fr, segs): &Section) -> [DVec3; 2] {
    let first = segs.first().map(|s| points(s, 1)[0]).unwrap_or_default();
    [first, segs.last().map(end).unwrap_or_default()].map(|p| fr.to_world(p))
}

pub fn reversed((fr, segs): &Section) -> Section {
    (*fr, segs.iter().rev().map(back).collect())
}

/// A path run from `a` towards `b`.
pub fn from_near(p: &Section, a: DVec3, b: DVec3) -> Section {
    let [s, e] = ends(p);
    if (e - s).dot(b - a) < 0.0 { reversed(p) } else { p.clone() }
}

fn spline(s: &PSeg) -> Option<construct_sketch::spline::Nurbs2> {
    let PSeg::Spline { degree, knots, ctrl, weights, .. } = s else { return None };
    Some(construct_sketch::spline::Nurbs2 { degree: *degree, knots: knots.clone(), ctrl: ctrl.iter().map(|p| p.to_array()).collect(), weights: weights.clone() })
}

/// How long a curve is up to a parameter of it, or the whole.
fn run(c: &construct_sketch::spline::Nurbs2, to: f64) -> f64 {
    // by Gauss's rule over short stretches
    const X: [f64; 3] = [-0.774_596_669_241_483_4, 0.0, 0.774_596_669_241_483_4];
    const W: [f64; 3] = [5.0 / 9.0, 8.0 / 9.0, 5.0 / 9.0];
    let (lo, hi) = (c.domain().0, to);
    let mut cuts: Vec<f64> = c.knots.iter().copied().filter(|k| *k > lo && *k < hi).chain([lo, hi]).collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let speed = |u: f64| { let d = c.eval_d(u).1; d[0].hypot(d[1]) };
    cuts.windows(2)
        .flat_map(|w| (0..32).map(move |i| (w[0] + (w[1] - w[0]) * i as f64 / 32.0, (w[1] - w[0]) / 32.0)))
        .map(|(a, h)| (0..3).map(|k| W[k] * speed(a + h * (1.0 + X[k]) / 2.0)).sum::<f64>() * h / 2.0)
        .sum()
}

fn long(s: &PSeg) -> f64 {
    match s {
        PSeg::Line { a, b, .. } => a.distance(*b),
        PSeg::Arc { r, a0, a1, .. } => r * (a1 - a0).abs(),
        PSeg::Circle { r, .. } => r * std::f64::consts::TAU,
        PSeg::Spline { .. } => spline(s).map_or(0.0, |c| run(&c, c.domain().1)),
    }
}

pub fn length((_, segs): &Section) -> f64 {
    segs.iter().map(long).sum()
}

/// The first `d` mm of a path.
pub fn first_part((fr, segs): &Section, d: f64) -> Section {
    let mut left = d;
    let mut out = Vec::new();
    for s in segs {
        let l = long(s);
        if left >= l * (1.0 - 1e-12) {
            out.push(s.clone());
            left -= l;
            if left <= 1e-9 * d {
                break;
            }
            continue;
        }
        let t = left / l;
        out.push(match s {
            PSeg::Line { a, b, tag } => PSeg::Line { a: *a, b: a.lerp(*b, t), tag: *tag },
            PSeg::Arc { c, r, a0, a1, tag } => PSeg::Arc { c: *c, r: *r, a0: *a0, a1: a0 + (a1 - a0) * t, tag: *tag },
            PSeg::Circle { c, r, tag } => PSeg::Arc { c: *c, r: *r, a0: 0.0, a1: std::f64::consts::TAU * t, tag: *tag },
            PSeg::Spline { tag, .. } => {
                let Some(c) = spline(s) else { break };
                let (lo, hi) = c.domain();
                let (mut a, mut b) = (lo, hi);
                for _ in 0..60 {
                    let m = (a + b) / 2.0;
                    if run(&c, m) < left { a = m } else { b = m }
                }
                let n = c.piece(lo, (a + b) / 2.0);
                PSeg::Spline { degree: n.degree, knots: n.knots, ctrl: n.ctrl.into_iter().map(DVec2::from).collect(), weights: n.weights, tag: *tag }
            }
        });
        break;
    }
    (*fr, out)
}

/// How a profile grows on its way along a path, as the guide beside it comes nearer or goes
/// further away: where the guide crosses the plane square to the path, against the start.
pub fn scales(path: &Section, guide: &Section) -> Result<Vec<(f64, f64)>, String> {
    let (p, g) = (Shape::new(path), Shape::new(guide));
    let off = |share: f64| -> Option<f64> {
        let at = p.at(share);
        let h = 1e-4;
        let way = (p.at((share + h).min(1.0)) - p.at((share - h).max(0.0))).try_normalize()?;
        let side = |q: DVec3| (q - at).dot(way);
        // of several places the nearest
        let hits = g.line.windows(2).filter_map(|w| {
            let (a, b) = (side(w[0].0), side(w[1].0));
            (a.min(b) <= 1e-7 && a.max(b) >= -1e-7).then(|| if (b - a).abs() < 1e-15 { w[0].0 } else { w[0].0.lerp(w[1].0, (-a / (b - a)).clamp(0.0, 1.0)) })
        });
        hits.map(|q| q.distance(at)).min_by(f64::total_cmp)
    };
    let missing = "the guide has to run beside the path all the way: past its start and up to its end";
    let first = off(0.0).ok_or(missing)?;
    if first < 1e-6 {
        return Err("the guide starts on the path itself, so the profile cannot grow by the distance to it".into());
    }
    const N: usize = 48;
    (1..=N).map(|k| { let s = k as f64 / N as f64; off(s).map(|d| (s, d / first)).ok_or_else(|| missing.to_string()) }).collect()
}

/// Such a list for the first part of the path only.
pub fn scales_to(all: &[(f64, f64)], share: f64) -> Vec<(f64, f64)> {
    let at = |s: f64| {
        let i = all.partition_point(|a| a.0 < s).min(all.len() - 1);
        let (a, b) = (if i == 0 { (0.0, 1.0) } else { all[i - 1] }, all[i]);
        a.1 + (b.1 - a.1) * ((s - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)
    };
    if all.is_empty() { vec![] } else { (1..=all.len()).map(|k| { let s = k as f64 / all.len() as f64; (s, at(s * share)) }).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(p: &[[f64; 2]]) -> Vec<PSeg> {
        (0..p.len()).map(|k| PSeg::Line { a: p[k].into(), b: p[(k + 1) % p.len()].into(), tag: k as u32 }).collect()
    }

    /// Where a section starts, and the place a quarter of its length on.
    fn begins(s: &Section) -> [DVec3; 2] {
        let s = Shape::new(s);
        [s.at(0.0), s.at(0.25)]
    }

    #[test]
    fn sections_start_and_run_alike() {
        let level = |z: f64| Frame3 { origin: DVec3::Z * z, ..Frame3::WORLD };
        let sq = [[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
        let a = (level(0.0), ring(&sq));
        for first in 0..4 {
            let mut p = sq.map(|p| [p[0] * 2.0 + 1.0, p[1] * 3.0]);
            p.rotate_left(first);
            for reversed in [false, true] {
                if reversed {
                    p.reverse();
                }
                // a circle between them has no corner to say where it starts
                let c = (level(5.0), vec![PSeg::Circle { c: DVec2::ZERO, r: 6.0, tag: 9 }]);
                let out = aligned(&[a.clone(), c, (level(10.0), ring(&p))]);
                let near = |got: [DVec3; 2], want: [[f64; 3]; 2]| assert!((0..2).all(|i| got[i].distance(want[i].into()) < 1e-3), "{first} {reversed}: {got:?} for {want:?}");
                near(begins(&out[0]), [[-5.0, -5.0, 0.0], [5.0, -5.0, 0.0]]);
                let r = 6.0 * 0.5f64.sqrt();
                near(begins(&out[1]), [[-r, -r, 5.0], [r, -r, 5.0]]);
                // 20 wide and 30 high, a quarter of the way round is 25
                near(begins(&out[2]), [[-9.0, -15.0, 10.0], [11.0, -10.0, 10.0]]);
            }
        }
        // drawn on planes that look down, and round a bend of a right angle
        let down = Frame3 { origin: DVec3::Z * 10.0, x: DVec3::X, y: -DVec3::Y };
        let out = aligned(&[a.clone(), (down, ring(&sq))]);
        assert!(begins(&out[1])[0].distance(DVec3::new(-5.0, -5.0, 10.0)) < 1e-9 && begins(&out[1])[1].distance(DVec3::new(5.0, -5.0, 10.0)) < 1e-3);
        let out = aligned(&[a.clone(), (down, vec![PSeg::Circle { c: DVec2::ZERO, r: 1.0, tag: 0 }])]);
        assert!(begins(&out[1])[1].distance(DVec3::new(0.5f64.sqrt(), -(0.5f64.sqrt()), 10.0)) < 1e-3);
        let side = Frame3 { origin: DVec3::new(20.0, 0.0, 20.0), x: DVec3::Y, y: DVec3::Z };
        for f in [side, Frame3 { x: -side.x, ..side }] {
            let out = aligned(&[a.clone(), (f, ring(&sq))]);
            // up turned to +x: what was at -x is on top
            assert!(begins(&out[1])[0].distance(DVec3::new(20.0, -5.0, 25.0)) < 1e-9, "{:?}", begins(&out[1]));
        }
        // open ones: a line drawn the other way
        let line = |a: [f64; 2], b: [f64; 2]| vec![PSeg::Line { a: a.into(), b: b.into(), tag: 0 }];
        let out = aligned(&[(level(0.0), line([0.0, 0.0], [10.0, 0.0])), (level(5.0), line([12.0, 1.0], [-1.0, 1.0]))]);
        assert!(begins(&out[1])[0].distance(DVec3::new(-1.0, 1.0, 5.0)) < 1e-9);
    }
}
