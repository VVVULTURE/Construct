//! Thin extrude: turns a profile, or open lines, into the cross section of a wall along it.
//!
//! The walls are ordinary profiles with holes, so extruding them, tapering them and naming
//! their faces need nothing of their own.

use crate::WallSide;
use construct_geom::{PRegion, PSeg};
use glam::DVec2;
use std::f64::consts::{PI, TAU};

/// Added to a curve's tag for the face on the material's side of the wall.
const INNER: u32 = 1 << 30;
/// Tags of the two ends of an open wall.
const ENDS: u32 = 1 << 31;

/// What an offset line or arc lies on.
#[derive(Clone, Copy)]
enum On {
    Line(DVec2, DVec2),
    Circle(DVec2, f64),
}

fn left(u: DVec2) -> DVec2 {
    DVec2::new(-u.y, u.x)
}

fn at(c: DVec2, r: f64, a: f64) -> DVec2 {
    c + DVec2::new(a.cos(), a.sin()) * r
}

fn ends(s: &PSeg) -> Result<(DVec2, DVec2), String> {
    match s {
        PSeg::Line { a, b, .. } => Ok((*a, *b)),
        PSeg::Arc { c, r, a0, a1, .. } => Ok((at(*c, *r, *a0), at(*c, *r, *a1))),
        PSeg::Circle { .. } => Err("a circle cannot join other curves".into()),
        PSeg::Spline { .. } => Err("a thin wall follows lines, arcs and circles; this profile has a spline or an ellipse. Extrude it as a surface and thicken that".into()),
    }
}

fn meet(a: On, b: On) -> Vec<DVec2> {
    match (a, b) {
        (On::Line(p, u), On::Line(q, v)) => {
            let k = u.perp_dot(v);
            if k.abs() < 1e-12 { vec![] } else { vec![p + u * ((q - p).perp_dot(v) / k)] }
        }
        (On::Line(p, u), On::Circle(c, r)) | (On::Circle(c, r), On::Line(p, u)) => {
            let foot = p + u * (c - p).dot(u);
            let h = r * r - (foot - c).length_squared();
            if h < 0.0 { vec![] } else { vec![foot + u * h.sqrt(), foot - u * h.sqrt()] }
        }
        (On::Circle(c, r), On::Circle(d, s)) => {
            let l = (d - c).length();
            if l < 1e-12 {
                return vec![];
            }
            let u = (d - c) / l;
            let x = (l * l + r * r - s * s) / (2.0 * l);
            let h = r * r - x * x;
            if h < 0.0 { vec![] } else { vec![c + u * x + left(u) * h.sqrt(), c + u * x - left(u) * h.sqrt()] }
        }
    }
}

/// The angle from `a` to `b` the short way round.
fn turn(a: f64, b: f64) -> f64 {
    let d = (b - a).rem_euclid(TAU);
    if d > PI { d - TAU } else { d }
}

/// A chain moved `d` to the left of its direction, its corners kept sharp.
fn shift(chain: &[PSeg], d: f64, closed: bool) -> Result<Vec<PSeg>, String> {
    if d == 0.0 {
        return Ok(chain.to_vec());
    }
    let thick = || "the wall is too thick for this profile: part of it would vanish".to_string();
    // each curve moved by itself: what it lies on, and where its ends went
    let mut on = Vec::new();
    for s in chain {
        let (a, b) = ends(s)?;
        on.push(match s {
            PSeg::Line { .. } => {
                let u = (b - a).normalize();
                (On::Line(a + left(u) * d, u), a + left(u) * d, b + left(u) * d)
            }
            PSeg::Arc { c, r, a0, a1, .. } => {
                let r = if a1 > a0 { r - d } else { r + d };
                if r < 1e-9 {
                    return Err(thick());
                }
                (On::Circle(*c, r), at(*c, r, *a0), at(*c, r, *a1))
            }
            _ => unreachable!("ends() refuses these"),
        });
    }
    let n = chain.len();
    let mut joint = vec![DVec2::ZERO; n + 1];
    for k in 0..=n {
        joint[k] = if !closed && k == 0 {
            on[0].1
        } else if !closed && k == n {
            on[n - 1].2
        } else {
            let (i, j) = ((k + n - 1) % n, k % n);
            if (on[i].2 - on[j].1).length() < 1e-6 {
                on[i].2
            } else {
                let corner = ends(&chain[j])?.0;
                meet(on[i].0, on[j].0)
                    .into_iter()
                    .min_by(|a, b| (*a - corner).length().total_cmp(&(*b - corner).length()))
                    .ok_or("the sides of the wall do not meet at a corner; try a thinner wall")?
            }
        };
    }
    let mut out = Vec::new();
    for (k, s) in chain.iter().enumerate() {
        let (a, b) = (joint[k], joint[k + 1]);
        out.push(match (s, on[k].0) {
            (PSeg::Arc { a0, a1, tag, .. }, On::Circle(c, r)) => {
                let ang = |p: DVec2| (p - c).to_angle();
                let (s0, s1) = (a0 + turn(*a0, ang(a)), a1 + turn(*a1, ang(b)));
                if (s1 - s0) * (a1 - a0).signum() < 1e-9 || (s1 - s0).abs() >= TAU {
                    return Err(thick());
                }
                PSeg::Arc { c, r, a0: s0, a1: s1, tag: *tag }
            }
            (_, On::Line(_, u)) => {
                if (b - a).dot(u) < 1e-9 {
                    return Err(thick());
                }
                PSeg::Line { a, b, tag: s.tag() }
            }
            _ => unreachable!("a line stays a line"),
        });
    }
    Ok(out)
}

fn backwards(v: &[PSeg]) -> Vec<PSeg> {
    v.iter()
        .rev()
        .map(|s| match s.clone() {
            PSeg::Line { a, b, tag } => PSeg::Line { a: b, b: a, tag },
            PSeg::Arc { c, r, a0, a1, tag } => PSeg::Arc { c, r, a0: a1, a1: a0, tag },
            s => s,
        })
        .collect()
}

fn inner(v: &mut [PSeg]) {
    for s in v {
        match s {
            PSeg::Line { tag, .. } | PSeg::Arc { tag, .. } | PSeg::Circle { tag, .. } | PSeg::Spline { tag, .. } => *tag |= INNER,
        }
    }
}

/// How far the wall reaches to the right and to the left of the curves.
fn reach(t: f64, side: WallSide) -> (f64, f64) {
    match side {
        WallSide::Inside => (0.0, t),
        WallSide::Outside => (t, 0.0),
        WallSide::Centre => (t / 2.0, t / 2.0),
    }
}

/// Whether the outline of a wall runs through itself.
fn tangled(r: &PRegion) -> bool {
    let mut pieces: Vec<(DVec2, DVec2)> = Vec::new();
    for s in r.outer.iter().chain(r.holes.iter().flatten()) {
        match s {
            PSeg::Line { a, b, .. } => pieces.push((*a, *b)),
            PSeg::Arc { c, r, a0, a1, .. } => {
                let n = ((a1 - a0).abs() / (PI / 48.0)).ceil().max(2.0) as usize;
                let p = |i: usize| at(*c, *r, a0 + (a1 - a0) * i as f64 / n as f64);
                pieces.extend((0..n).map(|i| (p(i), p(i + 1))));
            }
            _ => {}
        }
    }
    // on both sides of a line by more than rounding
    let astride = |a: DVec2, b: DVec2, c: DVec2, d: DVec2| {
        let off = |p: DVec2| (b - a).perp_dot(p - a) / (b - a).length();
        let (x, y) = (off(c), off(d));
        x.min(y) < -1e-9 && x.max(y) > 1e-9
    };
    pieces.iter().enumerate().any(|(i, (a, b))| {
        pieces[i + 1..].iter().any(|(c, d)| {
            a.min(*b).cmple(c.max(*d)).all() && c.min(*d).cmple(a.max(*b)).all() && astride(*a, *b, *c, *d) && astride(*c, *d, *a, *b)
        })
    })
}

/// `make` at the thickness asked for, unless it would run into itself there or touch itself.
fn checked(t: f64, make: impl Fn(f64) -> Result<PRegion, String>) -> Result<PRegion, String> {
    if tangled(&make(t + 1e-6)?) {
        return Err("the wall is too thick for this profile: it would run into itself".into());
    }
    make(t)
}

/// The wall along one loop of a profile. `hole`: the loop bounds a hole, so it runs clockwise.
fn along_loop(lp: &[PSeg], hole: bool, t: f64, side: WallSide) -> Result<PRegion, String> {
    checked(t, |t| {
        let (right, into) = reach(t, side);
        if let [PSeg::Circle { c, r, tag }] = lp {
            // into the material is towards the centre, or away from it round a hole
            let s = if hole { -1.0 } else { 1.0 };
            let (far, near) = (r + s * right, r - s * into);
            if far.min(near) < 1e-9 {
                return Err("the wall is too thick for this profile: part of it would vanish".into());
            }
            let ring = |r: f64, tag: u32| vec![PSeg::Circle { c: *c, r, tag }];
            let (far, near) = (ring(far, *tag), ring(near, *tag | INNER));
            return Ok(if hole { PRegion { outer: near, holes: vec![far] } } else { PRegion { outer: far, holes: vec![near] } });
        }
        let far = shift(lp, -right, true)?;
        let mut near = backwards(&shift(lp, into, true)?);
        inner(&mut near);
        Ok(if hole { PRegion { outer: near, holes: vec![far] } } else { PRegion { outer: far, holes: vec![near] } })
    })
}

/// The walls along the outline and round the holes of a profile.
pub fn round_profile(r: &PRegion, t: f64, side: WallSide) -> Result<Vec<PRegion>, String> {
    std::iter::once((&r.outer, false)).chain(r.holes.iter().map(|h| (h, true))).map(|(l, hole)| along_loop(l, hole, t, side)).collect()
}

/// The wall along an open chain; its inside is the left of the chain's direction.
pub fn along_chain(chain: &[PSeg], t: f64, side: WallSide) -> Result<PRegion, String> {
    checked(t, |t| {
        let (right, into) = reach(t, side);
        let mut outer = shift(chain, -right, false)?;
        let mut back = backwards(&shift(chain, into, false)?);
        inner(&mut back);
        let tag = ENDS | (chain[0].tag() << 1);
        let (start, end) = (ends(&outer[0])?.0, ends(&outer[outer.len() - 1])?.1);
        let (there, home) = (ends(&back[0])?.0, ends(&back[back.len() - 1])?.1);
        outer.push(PSeg::Line { a: end, b: there, tag: tag | 1 });
        outer.extend(back);
        outer.push(PSeg::Line { a: home, b: start, tag });
        Ok(PRegion { outer, holes: vec![] })
    })
}
