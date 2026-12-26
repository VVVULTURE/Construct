//! Joints solved together: a chain of joints whose ends are joined too (a four-bar linkage, a crank with a piston). Joints whose
//! value is given drive it, those left blank go along.

use crate::{BodyId, Document, FeatureId, FeatureKind, JointKind, JointMotion, JointOrigin};
use glam::{DMat4, DQuat, DVec3};

/// Where a joint's motions stand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Values {
    pub angle: f64,
    pub offset: f64,
    /// Planar joints.
    pub slide: [f64; 2],
    /// Ball joints: tilted by this after the turn, then turned freely by `round`.
    pub tilt: f64,
    pub round: DQuat,
}

/// A joint that has placed its bodies.
#[derive(Debug, Clone)]
pub struct Link {
    pub joint: FeatureId,
    pub bodies: Vec<BodyId>,
    /// The body it is on; none for a place in space.
    pub on: Option<BodyId>,
    pub kind: JointKind,
    /// An as-built joint whose part stands where it was put, though what it is on has moved since. The two belong together as
    /// they stood when the part was put there: joints made after that had not moved anything yet, the others were at rest.
    pub apart: bool,
    /// Where in the timeline the joint is, and where the step that put its part there: made it, or moved it last.
    pub order: usize,
    pub since: usize,
    /// How its bodies move from where they stand to where they stood before the joint.
    pub before: DMat4,
    /// Its frame in space, with the body it is on where that stands now.
    pub there: DMat4,
    /// Which way the offset goes in that frame.
    pub way: DVec3,
    pub rest: Values,
    pub at: Values,
    /// Lowest and highest angle and offset.
    pub limits: [(f64, f64); 2],
    /// Which motions were left blank: angle, offset, slide x, slide y, all turns of a ball.
    pub free: [bool; 5],
    /// The joint it is linked to, which motion of that, which of its own, and how much for one.
    pub follows: Option<(FeatureId, JointMotion, JointMotion, f64)>,
}

/// Two places that are joined, each on a body or in space.
#[derive(Debug, Clone)]
pub struct Closing {
    pub on: [Option<BodyId>; 2],
    /// As they stand now.
    pub at: [DMat4; 2],
    pub kind: JointKind,
}

/// How a mechanism came to stand.
#[derive(Debug, Clone)]
pub struct Found {
    /// By link, in the order they were given: the values, and how its bodies move from where they stood.
    pub links: Vec<(Values, DMat4)>,
    /// By link the values with every driven joint at rest and all closings held.
    pub rest: Vec<Values>,
    /// How much of the way from rest it got, 1 for all of it.
    pub way: f64,
    /// Motions that nothing holds.
    pub loose: usize,
}

impl Link {
    /// How its bodies move when it goes from one place to another, seen from what it is on.
    fn turned(&self, from: &Values, to: &Values) -> DMat4 {
        self.there * self.motion(to) * self.motion(from).inverse() * self.there.inverse()
    }

    fn motion(&self, v: &Values) -> DMat4 {
        DMat4::from_translation(DVec3::new(v.slide[0], v.slide[1], 0.0) + self.way * v.offset) * DMat4::from_rotation_z(v.angle) * DMat4::from_rotation_x(v.tilt) * DMat4::from_quat(v.round)
    }
}

/// The kinds a chain can be closed by.
pub fn closes(kind: JointKind) -> bool {
    matches!(kind, JointKind::Revolute | JointKind::Cylindrical | JointKind::Planar | JointKind::Ball | JointKind::PinSlot)
}

/// The joint that drives a closed chain a blank one goes along in: the first of it with a value of its own. None where the
/// joint is in no closed chain, has a value itself, or nothing drives it.
pub fn driver(doc: &Document, joint: FeatureId) -> Option<FeatureId> {
    let given = |id: FeatureId| match doc.feature(id).map(|f| &f.kind) {
        Some(FeatureKind::Joint { angle, offset, slide, tilt, link: None, .. }) => [angle, offset, &slide[0], &slide[1], tilt].into_iter().any(|t| !t.trim().is_empty()),
        _ => false,
    };
    // the bodies each step ties together
    let whole = |o: &JointOrigin| -> Vec<BodyId> {
        match o {
            JointOrigin::Origin(id) => doc.components.iter().find(|c| c.origin == Some(*id)).map(|c| crate::component::with_parts(&doc.components, &c.name).into_iter().flat_map(|c| c.bodies.clone()).collect()).unwrap_or_default(),
            o => o.body().map(|b| doc.rigid_group(b)).unwrap_or_default(),
        }
    };
    let ties: Vec<(FeatureId, bool, Vec<BodyId>)> = doc.active().iter().filter(|f| !f.suppressed).filter_map(|f| match &f.kind {
        FeatureKind::Joint { moving, target, .. } => Some((f.id, false, [doc.rigid_group(*moving), whole(target)].concat())),
        FeatureKind::CloseLoop { a, b, .. } => Some((f.id, true, [whole(a), whole(b)].concat())),
        _ => None,
    }).collect();
    let mut bodies = ties.iter().find(|t| t.0 == joint)?.2.clone();
    let mut with = vec![];
    while let Some(t) = ties.iter().find(|t| !with.contains(&t.0) && t.2.iter().any(|b| bodies.contains(b))) {
        with.push(t.0);
        bodies.extend(&t.2);
    }
    let closed = ties.iter().any(|t| t.1 && with.contains(&t.0));
    if !closed || given(joint) {
        return None;
    }
    ties.iter().map(|t| t.0).find(|id| with.contains(id) && given(*id))
}

struct Mechanism<'a> {
    links: &'a [Link],
    /// By link where its driven motions are to go.
    goals: Vec<Values>,
    closings: &'a [Closing],
    /// By link the one that carries it, and by closing those that carry its two places.
    carried: Vec<Option<usize>>,
    ends: Vec<[Option<usize>; 2]>,
    /// By closing whether its axes point the same way (1) or against each other (-1).
    same: Vec<f64>,
    /// The free motions: of which link, and which.
    free: Vec<(usize, usize)>,
    /// By link how what it is on moves to where it stood when its own part was put there.
    from: Vec<DMat4>,
    /// How large it is, to weigh angles against lengths.
    size: f64,
}

impl Mechanism<'_> {
    /// Values with every driven motion `s` of its way from rest, and `x` for the free ones.
    fn values(&self, s: f64, x: &[f64], round: &[DQuat]) -> Vec<Values> {
        let on = |a: f64, b: f64| a + (b - a) * s;
        let mut all: Vec<Values> = self.links.iter().zip(&self.goals).map(|(l, to)| Values {
            angle: on(l.rest.angle, to.angle),
            offset: on(l.rest.offset, to.offset),
            slide: [0, 1].map(|i| on(l.rest.slide[i], to.slide[i])),
            tilt: on(l.rest.tilt, to.tilt),
            round: l.rest.round,
        }).collect();
        for (k, (i, m)) in self.free.iter().enumerate() {
            let v = &mut all[*i];
            match m {
                0 => v.angle = x[k] / self.size,
                1 => v.offset = x[k],
                2 | 3 => v.slide[m - 2] = x[k],
                4 => {
                    v.round = round[*i];
                    // (small turns on top of it: `settle` takes them in)
                    v.round = (DQuat::from_scaled_axis(DVec3::new(x[k], x[k + 1], x[k + 2]) / self.size) * v.round).normalize();
                }
                _ => {}
            }
        }
        // what is linked goes by how far the other has moved
        for i in 0..self.links.len() {
            let Some((of, which, own, much)) = self.links[i].follows else { continue };
            let Some(o) = self.links.iter().position(|l| l.joint == of) else { continue };
            let read = |v: &Values, m: JointMotion| if m == JointMotion::Angle { v.angle } else { v.offset };
            let moved = read(&all[o], which) - read(&self.links[o].rest, which);
            // its own value has the push of the other in it, as that stood
            let had = read(&self.links[o].at, which) - read(&self.links[o].rest, which);
            let (r, a) = (read(&self.links[i].rest, own), read(&self.links[i].at, own));
            let v = on(r, a - had * much) + moved * much;
            *if own == JointMotion::Angle { &mut all[i].angle } else { &mut all[i].offset } = v;
        }
        all
    }

    /// How the bodies of every link move from where they stand.
    fn moves(&self, all: &[Values]) -> Vec<DMat4> {
        let mut out: Vec<DMat4> = vec![];
        for (i, l) in self.links.iter().enumerate() {
            let with = self.carried[i].map_or(DMat4::IDENTITY, |c| out[c]);
            out.push(if l.apart {
                with * l.turned(&l.rest, &all[i]) * self.from[i].inverse() * l.turned(&l.at, &l.rest)
            } else {
                with * l.turned(&l.at, &all[i])
            });
        }
        out
    }

    /// How far the closings are from holding, as lengths.
    fn off(&self, moves: &[DMat4]) -> Vec<f64> {
        let mut out = vec![];
        for ((c, e), same) in self.closings.iter().zip(&self.ends).zip(&self.same) {
            let [a, b] = [0, 1].map(|k| e[k].map_or(DMat4::IDENTITY, |i| moves[i]) * c.at[k]);
            let apart = (a.w_axis - b.w_axis).truncate();
            let z = b.z_axis.truncate();
            let askew = (a.z_axis.truncate() * *same - z) * self.size;
            let across = apart - z * apart.dot(z);
            match c.kind {
                JointKind::Ball => out.extend(apart.to_array()),
                JointKind::Revolute => out.extend(apart.to_array().into_iter().chain(askew.to_array())),
                JointKind::Planar => out.extend([apart.dot(z)].into_iter().chain(askew.to_array())),
                // a pin in a slot: beside it, not along it
                JointKind::PinSlot => out.extend([apart.dot(z), apart.dot(b.y_axis.truncate())].into_iter().chain(askew.to_array())),
                _ => out.extend(across.to_array().into_iter().chain(askew.to_array())),
            }
        }
        out
    }

    fn slopes(&self, s: f64, x: &[f64], round: &[DQuat]) -> nalgebra::DMatrix<f64> {
        let h = 1e-6 * self.size.max(1.0);
        let at = |x: &[f64]| self.off(&self.moves(&self.values(s, x, round)));
        let cols: Vec<Vec<f64>> = (0..x.len()).map(|k| {
            let (mut up, mut down) = (x.to_vec(), x.to_vec());
            up[k] += h;
            down[k] -= h;
            at(&up).iter().zip(at(&down)).map(|(u, d)| (u - d) / (2.0 * h)).collect()
        }).collect();
        nalgebra::DMatrix::from_fn(cols.first().map_or(0, Vec::len), x.len(), |r, c| cols[c][r])
    }

    /// The free motions with the closings held, from `x` on; and how far off the worst is then.
    fn settle(&self, s: f64, x: &mut Vec<f64>, round: &mut [DQuat]) -> f64 {
        let cost = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
        let mut r = self.off(&self.moves(&self.values(s, x, round)));
        let mut damp = 1e-6;
        for _ in 0..100 {
            if cost(&r).sqrt() < 1e-12 * self.size || x.is_empty() {
                break;
            }
            let j = self.slopes(s, x, round);
            let (jj, jr) = (j.transpose() * &j, j.transpose() * nalgebra::DVector::from_column_slice(&r));
            let mut better = false;
            for _ in 0..12 {
                let mut m = jj.clone();
                (0..x.len()).for_each(|k| m[(k, k)] += damp);
                if let Some(d) = m.cholesky().map(|c| c.solve(&jr)) {
                    let next: Vec<f64> = x.iter().zip(d.iter()).map(|(a, b)| a - b).collect();
                    let q = self.off(&self.moves(&self.values(s, &next, round)));
                    if cost(&q) < cost(&r) {
                        (*x, r, better) = (next, q, true);
                        damp = (damp * 0.1).max(1e-14);
                        break;
                    }
                }
                damp *= 10.0;
            }
            if !better {
                break;
            }
        }
        // turns of balls are kept as they are, and counted from nothing again
        let all = self.values(s, x, round);
        for (k, (i, _)) in self.free.iter().enumerate().filter(|f| f.1.1 == 4) {
            round[*i] = all[*i].round;
            x[k..k + 3].fill(0.0);
        }
        r.iter().fold(0.0, |m: f64, v| m.max(v.abs()))
    }

    /// A free motion that is past its limit.
    fn past(&self, all: &[Values]) -> bool {
        self.links.iter().zip(all).any(|(l, v)| [(v.angle, l.limits[0]), (v.offset, l.limits[1])].iter().any(|(v, (lo, hi))| *v < lo - 1e-9 || *v > hi + 1e-9))
    }
}

/// How the bodies of a link move to where they stood right after step `then` of the timeline, with the joints made by then
/// at rest.
fn stood(links: &[Link], carried: &[Option<usize>], i: usize, then: usize) -> DMat4 {
    let l = &links[i];
    if l.order > then {
        return l.before;
    }
    let on = |then: usize| carried[i].map_or(DMat4::IDENTITY, |c| stood(links, carried, c, then));
    let own = l.turned(&l.at, &l.rest);
    if l.apart { on(then) * on(l.since).inverse() * own } else { on(then) * own }
}

/// Brings the joints to where all closings hold, on the way that leads there from rest without a jump. `Err` says what is in
/// the way of even beginning.
pub fn solve(links: &[Link], closings: &[Closing]) -> Result<Found, String> {
    on_the_way(links, links.iter().map(|l| l.at).collect(), closings, None)
}

/// From where the joints stand, the motion of one of them to another value: how far that got, and how the bodies of every link
/// move. None where the closings do not hold to begin with.
pub fn drive(links: &[Link], closings: &[Closing], joint: usize, motion: JointMotion, to: f64) -> Option<(f64, Vec<DMat4>)> {
    let mut links = links.to_vec();
    for l in &mut links {
        (l.rest, l.apart) = (l.at, false);
    }
    links[joint].free[motion as usize] = false;
    let mut goals: Vec<Values> = links.iter().map(|l| l.at).collect();
    let value = if motion == JointMotion::Angle { &mut goals[joint].angle } else { &mut goals[joint].offset };
    let from = std::mem::replace(value, to);
    let found = on_the_way(&links, goals, closings, Some(joint)).ok()?;
    Some((from + (to - from) * found.way, found.links.into_iter().map(|l| l.1).collect()))
}

fn on_the_way(links: &[Link], goals: Vec<Values>, closings: &[Closing], driven: Option<usize>) -> Result<Found, String> {
    let carrier = |b: &Option<BodyId>, before: usize| b.and_then(|b| links[..before].iter().rposition(|l| l.bodies.contains(&b)));
    let carried: Vec<Option<usize>> = links.iter().enumerate().map(|(i, l)| carrier(&l.on, i)).collect();
    let ends: Vec<[Option<usize>; 2]> = closings.iter().map(|c| c.on.each_ref().map(|b| carrier(b, links.len()))).collect();
    // only the joints that carry an end count
    let mut used = vec![false; links.len()];
    for e in ends.iter().flatten().chain([&driven]) {
        let mut at = *e;
        while let Some(i) = at {
            used[i] = true;
            at = carried[i];
        }
    }
    // (and those that are linked with them)
    for i in (0..links.len()).rev() {
        if used[i] && let Some(o) = links[i].follows.and_then(|f| links.iter().position(|l| l.joint == f.0)) {
            let mut at = Some(o);
            while let Some(i) = at {
                used[i] = true;
                at = carried[i];
            }
        }
    }
    let mut free = vec![];
    for (i, l) in links.iter().enumerate().filter(|(i, _)| used[*i]) {
        let own = l.follows.map(|f| f.2);
        if l.free[0] && own != Some(JointMotion::Angle) && !matches!(l.kind, JointKind::Rigid | JointKind::Slider | JointKind::Ball) {
            free.push((i, 0));
        }
        if l.free[1] && own != Some(JointMotion::Offset) && matches!(l.kind, JointKind::Slider | JointKind::Cylindrical | JointKind::PinSlot) {
            free.push((i, 1));
        }
        if l.kind == JointKind::Planar {
            free.extend((2..4).filter(|m| l.free[*m]).map(|m| (i, m)));
        }
        if l.kind == JointKind::Ball && l.free[4] {
            // (three of them, one after the other: the first stands for all)
            free.extend([(i, 4), (i, 5), (i, 6)]);
        }
    }
    if free.is_empty() && driven.is_none() {
        return Err("every joint of the chain has a value of its own: leave those blank that are to go along".into());
    }
    let mut all: Vec<DVec3> = closings.iter().flat_map(|c| c.at.map(|m| m.w_axis.truncate())).collect();
    all.extend(links.iter().zip(&used).filter(|u| *u.1).map(|(l, _)| l.there.w_axis.truncate()));
    let size = all.iter().fold(0.0, |m: f64, p| m.max(p.distance(all[0]))).max(1e-3);
    let from: Vec<DMat4> = links.iter().enumerate().map(|(i, l)| carried[i].map_or(DMat4::IDENTITY, |c| stood(links, &carried, c, l.since))).collect();
    let mut m = Mechanism { links, goals, closings, carried, ends, same: vec![1.0; closings.len()], free, from, size };
    let mut x: Vec<f64> = m.free.iter().map(|(i, k)| {
        let r = &links[*i].rest;
        match k {
            0 => r.angle * size,
            1 => r.offset,
            2 | 3 => r.slide[k - 2],
            _ => 0.0,
        }
    }).collect();
    let mut round: Vec<DQuat> = links.iter().map(|l| l.rest.round).collect();
    let begun = m.moves(&m.values(0.0, &x, &round));
    m.same = closings.iter().zip(&m.ends).map(|(c, e)| {
        let [a, b] = [0, 1].map(|k| (e[k].map_or(DMat4::IDENTITY, |i| begun[i]) * c.at[k]).z_axis.truncate());
        if a.dot(b) < 0.0 { -1.0 } else { 1.0 }
    }).collect();
    let good = 1e-8 * size.max(1.0);
    let start = (x.clone(), round.clone());
    let mut off = m.settle(0.0, &mut x, &mut round);
    // Bars that lie in one line pull and push along it, and none of them turns, though they could meet: then from a little beside,
    // always in the same order, so that it comes out the same everywhere.
    for (by, back) in [0.02, 0.2, 0.7].into_iter().flat_map(|a| [(a, false), (a, true)]) {
        if off <= good {
            break;
        }
        let (mut y, mut r) = start.clone();
        for (k, v) in y.iter_mut().enumerate().filter(|(k, _)| matches!(m.free[*k].1, 0 | 4..)) {
            *v += by * size / (1.0 + 0.37 * k as f64) * if back == (k % 2 == 0) { -1.0 } else { 1.0 };
        }
        let o = m.settle(0.0, &mut y, &mut r);
        if o < off && !(o <= good && m.past(&m.values(0.0, &y, &r))) {
            (off, x, round) = (o, y, r);
        }
    }
    if off > good {
        return Err(format!("the ends cannot be brought together: {off:.3} mm are left between them at best"));
    }
    if m.past(&m.values(0.0, &x, &round)) {
        return Err("the ends only come together with a joint beyond its limits".into());
    }
    let rest = m.values(0.0, &x, &round);
    // on from rest, by small steps
    let turn = links.iter().zip(&m.goals).zip(&used).filter(|u| *u.1).map(|((l, to), _)| (to.angle - l.rest.angle).abs().max((to.tilt - l.rest.tilt).abs())).fold(0.0, f64::max);
    let slide = links.iter().zip(&m.goals).zip(&used).filter(|u| *u.1).map(|((l, to), _)| (to.offset - l.rest.offset).abs().max((0..2).map(|i| (to.slide[i] - l.rest.slide[i]).abs()).fold(0.0, f64::max))).fold(0.0, f64::max);
    let steps = ((turn / 2f64.to_radians()).max(slide / size * 50.0).ceil()).clamp(1.0, 20_000.0);
    let (mut s, mut step) = (0.0, 1.0 / steps);
    let mut before: Option<(f64, Vec<f64>)> = None;
    while s < 1.0 {
        let next = (s + step).min(1.0);
        // where it goes if it goes on as it did: so it passes the places where it could turn back
        let mut y = match &before {
            Some((was, b)) => x.iter().zip(b).map(|(x, b)| x + (x - b) * (next - s) / (s - was)).collect(),
            None => x.clone(),
        };
        let guess = y.clone();
        let mut r = round.clone();
        let off = m.settle(next, &mut y, &mut r);
        let jump = y.iter().zip(&guess).enumerate().filter(|(k, _)| m.free[*k].1 < 4).any(|(_, (a, b))| (a - b).abs() > 0.2 * size);
        if off > good || jump || m.past(&m.values(next, &y, &r)) {
            step /= 2.0;
            if step < 1e-9 / steps {
                break;
            }
            continue;
        }
        before = Some((s, std::mem::replace(&mut x, y)));
        (s, round) = (next, r);
        step = (step * 1.5).min(1.0 / steps);
    }
    let all = m.values(s, &x, &round);
    let moves = m.moves(&all);
    let held = if x.is_empty() || closings.is_empty() { 0 } else { m.slopes(s, &x, &round).singular_values().iter().filter(|v| **v > 1e-6).count() };
    Ok(Found { links: all.into_iter().zip(moves).collect(), rest, way: s, loose: x.len() - held })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn still() -> Values {
        Values { angle: 0.0, offset: 0.0, slide: [0.0; 2], tilt: 0.0, round: DQuat::IDENTITY }
    }

    fn link(n: u32, on: Option<u32>, kind: JointKind, at: DVec3) -> Link {
        let b = |n| BodyId(FeatureId(n), 0);
        Link { joint: FeatureId(100 + n), bodies: vec![b(n)], on: on.map(b), kind, apart: false, order: n as usize, since: 0, before: DMat4::IDENTITY, there: DMat4::from_translation(at), way: DVec3::Z, rest: still(), at: still(), limits: [(f64::NEG_INFINITY, f64::INFINITY); 2], free: [true; 5], follows: None }
    }

    fn pin(a: u32, b: Option<u32>, at: [DVec3; 2], kind: JointKind) -> Closing {
        Closing { on: [Some(BodyId(FeatureId(a), 0)), b.map(|b| BodyId(FeatureId(b), 0))], at: at.map(DMat4::from_translation), kind }
    }

    /// Drives the first link to `a` from rest, its bodies standing there already as the timeline has them.
    fn driven(mut l: Vec<Link>, a: f64) -> Vec<Link> {
        l[0].free[0] = false;
        l[0].at.angle = a;
        let m = l[0].there * DMat4::from_rotation_z(a) * l[0].there.inverse();
        for k in 1..l.len() {
            if l[k].on == Some(l[0].bodies[0]) {
                l[k].there = m * l[k].there;
            }
        }
        l
    }

    /// A four-bar linkage, crank 20, coupler 50, rocker 40, ground 60, all the way round and back: the angle of the rocker is
    /// the one the two circles about its ends give (Freudenstein), on the side it began on.
    #[test]
    fn a_four_bar_linkage_goes_round() {
        let (a, b, c, d) = (20.0, 50.0, 40.0, 60.0);
        // drawn with the crank along the ground
        let bx = (40.0f64 * 40.0 + b * b - c * c) / 80.0;
        let top = DVec3::new(20.0 + bx, (b * b - bx * bx).sqrt(), 0.0);
        let links = || vec![link(1, None, JointKind::Revolute, DVec3::ZERO), link(2, Some(1), JointKind::Revolute, DVec3::new(a, 0.0, 0.0)), link(3, None, JointKind::Revolute, DVec3::new(d, 0.0, 0.0))];
        for t in [10.0, 90.0, 180.0, 270.0, 359.0, 725.0, -400.0f64] {
            let t = t.to_radians();
            let l = driven(links(), t);
            let turn = l[0].there * DMat4::from_rotation_z(t);
            // the end of the coupler, as it stands with the crank turned and nothing else
            let end = turn.transform_point3(top);
            let mut p = pin(2, Some(3), [end, top], JointKind::Cylindrical);
            p.at[0] = turn * DMat4::from_translation(top);
            let f = solve(&l, &[p]).unwrap();
            assert!(f.way == 1.0 && f.loose == 0, "{f:?}");
            let crank = DVec3::new(a * t.cos(), a * t.sin(), 0.0);
            let to = DVec3::new(d, 0.0, 0.0) - crank;
            let g = to.length();
            let along = (g * g + b * b - c * c) / (2.0 * g);
            let u = to / g;
            let want = crank + u * along + DVec3::new(-u.y, u.x, 0.0) * (b * b - along * along).sqrt();
            let is = f.links[2].1.transform_point3(top);
            assert!(is.distance(want) < 1e-7, "{} at {}: {is} for {want}", is.distance(want), t.to_degrees());
        }
    }

    /// A crank that is too long to go round stops where it is stretched out, and says how far it got.
    #[test]
    fn a_linkage_that_locks_stops_there() {
        // crank 40, coupler 30, rocker 30, ground 60: stretched out when the distance from the crank's end to the rocker's foot is 60
        let top = {
            let (p, q) = (DVec3::new(40.0, 0.0, 0.0), DVec3::new(60.0, 0.0, 0.0));
            (p + q) / 2.0 + DVec3::Y * (900.0f64 - 100.0).sqrt()
        };
        let l = driven(vec![link(1, None, JointKind::Revolute, DVec3::ZERO), link(2, Some(1), JointKind::Revolute, DVec3::new(40.0, 0.0, 0.0)), link(3, None, JointKind::Revolute, DVec3::new(60.0, 0.0, 0.0))], 120f64.to_radians());
        let mut p = pin(2, Some(3), [top, top], JointKind::Cylindrical);
        p.at[0] = DMat4::from_rotation_z(120f64.to_radians()) * DMat4::from_translation(top);
        let f = solve(&l, &[p]).unwrap();
        let want = ((1600.0 + 3600.0 - 3600.0) / (2.0 * 40.0 * 60.0f64)).acos();
        assert!((f.way * 120f64.to_radians() - want).abs() < 1e-5, "{} for {want}", f.way * 120f64.to_radians());
        // too short to meet at all
        let far = pin(2, None, [DVec3::new(70.0, 0.0, 0.0), DVec3::new(200.0, 0.0, 0.0)], JointKind::Cylindrical);
        let e = solve(&vec![link(1, None, JointKind::Revolute, DVec3::ZERO), link(2, Some(1), JointKind::Revolute, DVec3::new(40.0, 0.0, 0.0))], &[far]).unwrap_err();
        assert!(e.contains("cannot be brought together: 130.000 mm"), "{e}");
    }

    /// A crank of 15 with a rod of 45 on a piston: x = r cos t + sqrt(l2 - r2 sin2 t). And one with a limit on the piston.
    #[test]
    fn a_crank_drives_a_piston() {
        let along = |at: DVec3| DMat4::from_cols(DVec3::Y.extend(0.0), DVec3::Z.extend(0.0), DVec3::X.extend(0.0), at.extend(1.0));
        for (t, low) in [(50f64, f64::NEG_INFINITY), (180.0, f64::NEG_INFINITY), (300.0, f64::NEG_INFINITY), (180.0, -10.0)] {
            let t = t.to_radians();
            let mut l = vec![link(1, None, JointKind::Revolute, DVec3::ZERO), link(2, Some(1), JointKind::Revolute, DVec3::new(15.0, 0.0, 0.0)), link(3, None, JointKind::Slider, DVec3::ZERO)];
            l[2].there = along(DVec3::new(60.0, 0.0, 0.0));
            l[2].limits[1].0 = low;
            let l = driven(l, t);
            let mut p = pin(2, Some(3), [DVec3::ZERO, DVec3::new(60.0, 0.0, 0.0)], JointKind::Cylindrical);
            p.at[0] = DMat4::from_rotation_z(t) * DMat4::from_translation(DVec3::new(60.0, 0.0, 0.0));
            let f = solve(&l, &[p]).unwrap();
            let x = |t: f64| 15.0 * t.cos() + (45.0f64 * 45.0 - 225.0 * t.sin().powi(2)).sqrt();
            assert!((60.0 + f.links[2].0.offset - x(t * f.way)).abs() < 1e-7 && f.links[2].0.offset >= low - 1e-9, "{f:?}");
            assert_eq!(f.way == 1.0, low.is_infinite());
            assert!(low.is_infinite() || (f.links[2].0.offset - low).abs() < 1e-6);
        }
    }

    /// A rod with balls on both ends goes from a turned arm to a slide; it can turn about itself, and that is told.
    #[test]
    fn a_rod_between_balls() {
        let t = 70f64.to_radians();
        let mut l = vec![link(1, None, JointKind::Revolute, DVec3::ZERO), link(2, Some(1), JointKind::Ball, DVec3::new(10.0, 0.0, 0.0)), link(3, None, JointKind::Slider, DVec3::new(10.0, 0.0, 30.0))];
        l[2].way = DVec3::Z;
        let l = driven(l, t);
        let mut p = pin(2, Some(3), [DVec3::ZERO, DVec3::new(10.0, 0.0, 30.0)], JointKind::Ball);
        p.at[0] = DMat4::from_rotation_z(t) * DMat4::from_translation(DVec3::new(10.0, 0.0, 30.0));
        let f = solve(&l, &[p]).unwrap();
        let across = 2.0 * 10.0 * (t / 2.0).sin();
        let want = (900.0 - across * across).sqrt() - 30.0;
        assert!((f.links[2].0.offset - want).abs() < 1e-7 && f.way == 1.0 && f.loose == 1, "{want} {f:?}");
    }

    /// The second crank is linked to the first and goes twice as far, the other way.
    #[test]
    fn a_linked_joint_goes_along() {
        let t = 40f64.to_radians();
        let mut l = vec![link(1, None, JointKind::Slider, DVec3::ZERO), link(2, None, JointKind::Revolute, DVec3::new(5.0, 0.0, 0.0)), link(3, None, JointKind::Revolute, DVec3::ZERO)];
        // a slide in x that pushes nothing, two wheels, and a pin of the first wheel held at a turn of 40 degrees
        l[1].follows = Some((FeatureId(103), JointMotion::Angle, JointMotion::Angle, -2.0));
        l.swap(1, 2);
        l.swap(0, 1);
        let end = DVec3::new(5.0, 0.0, 0.0) + DVec3::new(3.0 * (-2.0 * t).cos(), 3.0 * (-2.0 * t).sin(), 0.0);
        let f = solve(&l, &[pin(2, None, [DVec3::new(8.0, 0.0, 0.0), end], JointKind::Ball)]).unwrap();
        assert!((f.links[0].0.angle - t).abs() < 1e-8 && (f.links[2].0.angle + 2.0 * t).abs() < 1e-8, "{f:?}");
    }

    /// Two bars in one line with the place their end is to go to: they fold, to the side the first turns to, and what is out of
    /// their reach is refused all the same.
    #[test]
    fn bars_in_one_line_fold() {
        let at = |x: f64| DVec3::new(x, 0.0, 0.0);
        let links = || vec![link(0, None, JointKind::Revolute, at(0.0)), link(1, Some(0), JointKind::Revolute, at(20.0))];
        for to in [30.0, 45.0, 11.0, -20.0, -49.0] {
            let found = solve(&links(), &[pin(1, None, [at(50.0), at(to)], JointKind::Cylindrical)]).unwrap_or_else(|e| panic!("{to}: {e}"));
            let end = found.links[1].1.transform_point3(at(50.0));
            assert!(end.distance(at(to)) < 1e-6, "{to}: {end}");
            // 20 and 30 long, and the pin between them off the line
            let mid = found.links[0].1.transform_point3(at(20.0));
            assert!((mid.length() - 20.0).abs() < 1e-6 && (mid.distance(at(to)) - 30.0).abs() < 1e-6, "{to}: {mid}");
        }
        for to in [5.0, 55.0, -60.0] {
            let e = solve(&links(), &[pin(1, None, [at(50.0), at(to)], JointKind::Cylindrical)]).err().unwrap_or_else(|| panic!("{to}"));
            assert!(e.contains("cannot be brought together: 5.000") || e.contains("cannot be brought together: 10.000"), "{to}: {e}");
        }
    }
}
