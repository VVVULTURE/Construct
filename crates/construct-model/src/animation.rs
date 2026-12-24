//! Storyboards: parts moved, turned, hidden, coloured, and the view led, by the time that has
//! gone. The design itself stays as it is.

use crate::views::NamedView;
use crate::{BodyId, Document};
use glam::{DAffine3, DQuat, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Storyboard {
    pub name: String,
    /// In any order; what begins later comes on top of what began before it.
    #[serde(default)]
    pub actions: Vec<Action>,
    /// How long it plays after the last action has ended.
    #[serde(default)]
    pub rest: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Action {
    /// When it begins and how long it takes, in seconds. One at 0 that takes no time sets up
    /// how things are at the beginning.
    pub at: f64,
    pub long: f64,
    /// Even speed all the way, else it starts and stops gently.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub even: bool,
    pub kind: ActionKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ActionKind {
    /// Bodies go along together: so far, and round `about` (a place on them as the design has
    /// them) by `angle` degrees.
    Move {
        bodies: Vec<BodyId>,
        #[serde(default)]
        by: DVec3,
        #[serde(default)]
        about: DVec3,
        #[serde(default = "up")]
        axis: DVec3,
        #[serde(default)]
        angle: f64,
    },
    /// Back to where the design has them.
    Home { bodies: Vec<BodyId> },
    /// At its beginning when they come, at its end when they go.
    Show { bodies: Vec<BodyId>, on: bool },
    Colour { bodies: Vec<BodyId>, rgb: [f32; 3] },
    /// The view goes to where it is seen from here.
    View(NamedView),
    /// A motion study plays, from its beginning to its end.
    Motion { study: String },
}

fn up() -> DVec3 {
    DVec3::Z
}

/// How all is at one time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pose {
    /// Where bodies are, from where the design has them; the others are there.
    pub places: BTreeMap<BodyId, DAffine3>,
    /// Bodies shown or hidden other than in the design.
    pub shown: BTreeMap<BodyId, bool>,
    /// The colour of bodies, and how much of it over their own.
    pub colours: BTreeMap<BodyId, ([f32; 3], f32)>,
    pub view: Option<NamedView>,
    /// Motion studies and how far along they are, from 0 to 1.
    pub motions: Vec<(String, f64)>,
}

impl ActionKind {
    pub fn bodies(&self) -> &[BodyId] {
        match self {
            ActionKind::Move { bodies, .. } | ActionKind::Home { bodies } | ActionKind::Show { bodies, .. } | ActionKind::Colour { bodies, .. } => bodies,
            _ => &[],
        }
    }

    pub fn bodies_mut(&mut self) -> Option<&mut Vec<BodyId>> {
        match self {
            ActionKind::Move { bodies, .. } | ActionKind::Home { bodies } | ActionKind::Show { bodies, .. } | ActionKind::Colour { bodies, .. } => Some(bodies),
            _ => None,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            ActionKind::Move { by, angle, .. } => match (*by != DVec3::ZERO, *angle != 0.0) {
                (_, false) => "Move",
                (false, true) => "Turn",
                _ => "Move and turn",
            },
            ActionKind::Home { .. } => "Restore Home",
            ActionKind::Show { on: true, .. } => "Show",
            ActionKind::Show { .. } => "Hide",
            ActionKind::Colour { .. } => "Colour",
            ActionKind::View(_) => "View",
            ActionKind::Motion { .. } => "Motion Study",
        }
    }
}

impl Action {
    pub fn end(&self) -> f64 {
        self.at + self.long
    }

    /// How much of it is done at a time, from 0 to 1.
    pub fn done(&self, t: f64) -> f64 {
        if t >= self.end() {
            return 1.0;
        }
        if t <= self.at {
            return 0.0;
        }
        let s = (t - self.at) / self.long;
        if self.even { s } else { s * s * (3.0 - 2.0 * s) }
    }
}

/// Part of a way between two views: the look round the middle, the distance by its ratio.
fn between(a: &NamedView, b: &NamedView, s: f64) -> NamedView {
    // the shorter way round
    let turn = (b.azimuth - a.azimuth + 180.0).rem_euclid(360.0) - 180.0;
    let mix = |x: f64, y: f64| x + (y - x) * s;
    NamedView {
        name: b.name.clone(),
        target: a.target.lerp(b.target, s),
        azimuth: a.azimuth + turn * s,
        elevation: mix(a.elevation, b.elevation),
        distance: a.distance * (b.distance / a.distance).powf(s),
        // the projection cannot be half of each
        orthographic: if s < 0.5 { a.orthographic } else { b.orthographic },
        focal: mix(a.focal, b.focal),
        shows: if s < 0.5 { &a.shows } else { &b.shows }.clone(),
    }
}

impl Storyboard {
    /// Longer ones are not made: an hour.
    pub const MOST: f64 = 3600.0;

    pub fn new(name: impl Into<String>) -> Storyboard {
        Storyboard { name: name.into(), actions: vec![], rest: 1.0 }
    }

    /// How long it plays.
    pub fn long(&self) -> f64 {
        self.actions.iter().map(Action::end).fold(0.0, f64::max) + self.rest
    }

    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().any(char::is_control) {
            return Err("a storyboard needs a name of one line".into());
        }
        let time = |t: f64| (0.0..=Self::MOST).contains(&t);
        if !time(self.rest) || !time(self.long()) {
            return Err("a storyboard plays for up to an hour".into());
        }
        for (i, a) in self.actions.iter().enumerate() {
            let bad = |t: &str| Err(format!("action {} ({}): {t}", i + 1, a.kind.label()));
            if !time(a.at) || !time(a.long) {
                return bad("its time is not one");
            }
            match &a.kind {
                ActionKind::Move { by, about, axis, angle, .. } if !(by.is_finite() && about.is_finite() && angle.is_finite() && axis.is_finite() && (*angle == 0.0 || axis.length() > 1e-9)) => return bad("it goes nowhere that can be said"),
                ActionKind::Colour { rgb, .. } if !rgb.iter().all(|c| (0.0..=1.0).contains(c)) => return bad("its colour is not one"),
                ActionKind::View(v) => {
                    if let Err(e) = v.check() {
                        return bad(&e);
                    }
                }
                k if k.bodies().is_empty() && !matches!(k, ActionKind::Motion { .. }) => return bad("it has no bodies"),
                _ => {}
            }
        }
        Ok(())
    }

    /// How all is at a time. `middle` is where a body's middle is in the design, which bodies
    /// that go home do so by; `now` is the view before the first one it is led to.
    pub fn at(&self, t: f64, middle: &dyn Fn(BodyId) -> DVec3, now: Option<&NamedView>) -> Pose {
        let mut order: Vec<&Action> = self.actions.iter().filter(|a| a.at <= t).collect();
        order.sort_by(|a, b| a.at.total_cmp(&b.at));
        let mut p = Pose { view: None, ..Default::default() };
        let mut from = now.cloned();
        for a in order {
            let s = a.done(t);
            match &a.kind {
                ActionKind::Move { bodies, by, about, axis, angle } => {
                    let axis = axis.normalize_or(DVec3::Z);
                    // round the place where it is by now, on the first of them
                    let led = bodies.first().and_then(|b| p.places.get(b)).copied().unwrap_or(DAffine3::IDENTITY);
                    let o = led.transform_point3(*about);
                    let go = DAffine3::from_translation(*by * s + o) * DAffine3::from_quat(DQuat::from_axis_angle(axis, (angle * s).to_radians())) * DAffine3::from_translation(-o);
                    for b in bodies {
                        let q = p.places.entry(*b).or_insert(DAffine3::IDENTITY);
                        *q = go * *q;
                    }
                }
                ActionKind::Home { bodies } => {
                    for b in bodies {
                        let Some(q) = p.places.get_mut(b) else { continue };
                        if s >= 1.0 {
                            p.places.remove(b);
                            continue;
                        }
                        let (_, turn, _) = q.to_scale_rotation_translation();
                        let c = middle(*b);
                        let at = q.transform_point3(c).lerp(c, s);
                        *q = DAffine3::from_translation(at) * DAffine3::from_quat(turn.slerp(DQuat::IDENTITY, s)) * DAffine3::from_translation(-c);
                    }
                }
                ActionKind::Show { bodies, on } => {
                    if *on || s >= 1.0 {
                        p.shown.extend(bodies.iter().map(|b| (*b, *on)));
                    }
                }
                ActionKind::Colour { bodies, rgb } => {
                    for b in bodies {
                        let to = match p.colours.get(b) {
                            // from the colour it was given before
                            Some((c, had)) => (std::array::from_fn(|i| { let f = s as f32; let own = had + (1.0 - had) * f; if own > 0.0 { (c[i] * had * (1.0 - f) + rgb[i] * f) / own.max(1e-6) } else { rgb[i] } }), had + (1.0 - had) * s as f32),
                            None => (*rgb, s as f32),
                        };
                        p.colours.insert(*b, to);
                    }
                }
                ActionKind::View(v) => {
                    let next = match &from {
                        Some(f) => between(f, v, s),
                        None => v.clone(),
                    };
                    from = Some(next.clone());
                    p.view = Some(next);
                }
                ActionKind::Motion { study } => {
                    p.motions.retain(|m| m.0 != *study);
                    p.motions.push((study.clone(), s));
                }
            }
        }
        p
    }

    /// Whether anything is somewhere else because of a body.
    pub fn uses(&self, b: BodyId) -> bool {
        self.actions.iter().any(|a| a.kind.bodies().contains(&b))
    }
}

/// The parts of an assembly that go apart as one: with `deep` every innermost component and loose
/// body, else what stands at the top of the component tree. Bodies that are not `there` are left
/// out.
pub fn parts(doc: &Document, there: &[BodyId], deep: bool) -> Vec<Vec<BodyId>> {
    let mut left: BTreeSet<BodyId> = there.iter().copied().collect();
    let mut out = vec![];
    for c in &doc.components {
        if !deep && !c.parent.is_empty() {
            continue;
        }
        let all: Vec<BodyId> = if deep { c.bodies.clone() } else { crate::component::with_parts(&doc.components, &c.name).into_iter().flat_map(|c| c.bodies.iter().copied()).collect() };
        let all: Vec<BodyId> = all.into_iter().filter(|b| left.remove(b)).collect();
        if !all.is_empty() {
            out.push(all);
        }
    }
    out.extend(left.into_iter().map(|b| vec![b]));
    out
}

/// Actions that pull an assembly apart, each part away from the middle of all by `factor` times
/// its distance from it in x, y and z; `seconds` for all together, one after another if `in_turn`, the
/// outermost first. `at` gives a body's middle and volume.
pub fn explode(parts: &[Vec<BodyId>], at: &dyn Fn(BodyId) -> (DVec3, f64), factor: DVec3, begin: f64, seconds: f64, in_turn: bool) -> Vec<Action> {
    let weighed = |all: &mut dyn Iterator<Item = BodyId>| {
        let (mut sum, mut mass) = (DVec3::ZERO, 0.0);
        for b in all {
            let (c, v) = at(b);
            sum += c * v.max(1e-9);
            mass += v.max(1e-9);
        }
        if mass > 0.0 { sum / mass } else { DVec3::ZERO }
    };
    let middle = weighed(&mut parts.iter().flatten().copied());
    let mut go: Vec<(DVec3, &Vec<BodyId>, DVec3)> = parts.iter().map(|p| { let c = weighed(&mut p.iter().copied()); (((c - middle) * factor).map(|v| (v * 1e6).round() / 1e6 + 0.0), p, c) }).filter(|g| g.0.length() > 1e-6).collect();
    go.sort_by(|a, b| b.0.length().total_cmp(&a.0.length()));
    let each = if in_turn { seconds / go.len().max(1) as f64 } else { seconds };
    go.into_iter()
        .enumerate()
        .map(|(i, (by, p, c))| Action { at: if in_turn { begin + each * i as f64 } else { begin }, long: each, even: false, kind: ActionKind::Move { bodies: p.clone(), by, about: c, axis: DVec3::Z, angle: 0.0 } })
        .collect()
}

pub fn check_storyboards(all: &[Storyboard]) -> Result<(), String> {
    for (i, s) in all.iter().enumerate() {
        s.check().map_err(|e| format!("{}: {e}", s.name))?;
        if all[..i].iter().any(|o| o.name.trim().to_lowercase() == s.name.trim().to_lowercase()) {
            return Err(format!("there are two storyboards called '{}'", s.name.trim()));
        }
    }
    Ok(())
}
