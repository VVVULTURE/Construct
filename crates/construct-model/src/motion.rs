//! Motion studies: several joints moving on a timing of their own, over the steps of a study.

use crate::{Document, FeatureId, FeatureKind, JointKind, JointMotion};
use construct_params::{Dim, Evaluated};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionStudy {
    pub name: String,
    /// The study runs from step 0 to this one.
    pub steps: u32,
    /// How long that takes when it is played.
    pub seconds: f64,
    pub tracks: Vec<Track>,
}

/// One motion of one joint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub joint: FeatureId,
    pub motion: JointMotion,
    /// By step, each at another one. It moves evenly from one to the next, and rests before the
    /// first and after the last.
    pub keys: Vec<Key>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub step: u32,
    /// The joint's angle or offset there, as it would be typed in the joint.
    pub value: String,
}

impl JointMotion {
    pub fn dim(self) -> Dim {
        if self == JointMotion::Angle { Dim::ANGLE } else { Dim::LENGTH }
    }
}

/// The motions a joint has of its own: none when it is rigid or follows another.
pub fn motions(kind: &FeatureKind) -> &'static [JointMotion] {
    use JointMotion::{Angle, Offset};
    match kind {
        FeatureKind::Joint { link: Some(_), .. } => &[],
        FeatureKind::Joint { kind, .. } => match kind {
            JointKind::Rigid => &[],
            JointKind::Revolute | JointKind::Ball => &[Angle],
            JointKind::Slider => &[Offset],
            JointKind::Planar => &[Angle],
            JointKind::Cylindrical | JointKind::PinSlot => &[Angle, Offset],
        },
        _ => &[],
    }
}

impl Track {
    /// Where it is at a step.
    pub fn at(&self, step: f64, ev: &Evaluated) -> Result<f64, String> {
        let read = |k: &Key| ev.eval_field(&k.value, self.motion.dim()).map_err(|e| format!("step {}: {e}", k.step));
        let after = self.keys.iter().position(|k| f64::from(k.step) >= step);
        match after {
            None => read(self.keys.last().ok_or("a joint in a motion study needs a point")?),
            Some(0) => read(&self.keys[0]),
            Some(i) => {
                let (a, b) = (&self.keys[i - 1], &self.keys[i]);
                let t = (step - f64::from(a.step)) / f64::from(b.step - a.step);
                let (x, y) = (read(a)?, read(b)?);
                Ok(x + (y - x) * t)
            }
        }
    }
}

impl MotionStudy {
    /// More steps than this take too long to check.
    pub const MOST: u32 = 10_000;

    pub fn check(&self, doc: &Document) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().any(char::is_control) {
            return Err("a motion study needs a name of one line".into());
        }
        if self.steps == 0 || self.steps > Self::MOST {
            return Err(format!("a motion study has 1 to {} steps", Self::MOST));
        }
        if !(self.seconds > 0.0 && self.seconds <= 3600.0) {
            return Err("a motion study plays for up to an hour".into());
        }
        for (i, t) in self.tracks.iter().enumerate() {
            let f = doc.feature(t.joint).ok_or("a joint of the motion study is gone")?;
            if !motions(&f.kind).contains(&t.motion) {
                return Err(match &f.kind {
                    FeatureKind::Joint { link: Some(_), .. } => format!("{} follows another joint: move that one", f.name),
                    _ => format!("{} does not {}", f.name, if t.motion == JointMotion::Angle { "turn" } else { "slide" }),
                });
            }
            if self.tracks[..i].iter().any(|o| o.joint == t.joint && o.motion == t.motion) {
                return Err(format!("{} is in the motion study twice", f.name));
            }
            if t.keys.is_empty() {
                return Err(format!("{} needs a point in the motion study", f.name));
            }
            if t.keys.windows(2).any(|k| k[0].step >= k[1].step) || t.keys.iter().any(|k| k.step > self.steps) {
                return Err(format!("the points of {} must be at steps of their own, one after another, up to step {}", f.name, self.steps));
            }
            for k in &t.keys {
                construct_params::Expr::parse(&k.value).map_err(|e| format!("{}, step {}: {e}", f.name, k.step))?;
            }
        }
        Ok(())
    }

    /// Puts the joints where they are at a step. Joints deleted since are left out.
    pub fn pose(&self, doc: &mut Document, step: f64) -> Result<(), String> {
        let ev = doc.params.evaluate(doc.units);
        for t in &self.tracks {
            let v = t.at(step, &ev)?;
            if let Some(FeatureKind::Joint { angle, offset, .. }) = doc.feature_mut(t.joint).map(|f| &mut f.kind) {
                match t.motion {
                    JointMotion::Angle => *angle = format!("{:.9} deg", v.to_degrees()),
                    JointMotion::Offset => *offset = format!("{v:.9} mm"),
                }
            }
        }
        Ok(())
    }
}

/// One the design has already is let through as it is: a joint changed since must not keep the
/// others from being edited.
pub fn check_motions(all: &[MotionStudy], doc: &Document) -> Result<(), String> {
    for (i, m) in all.iter().enumerate() {
        if !doc.motions.contains(m) {
            m.check(doc)?;
        }
        if all[..i].iter().any(|o| o.name.trim().to_lowercase() == m.name.trim().to_lowercase()) {
            return Err(format!("there are two motion studies called '{}'", m.name.trim()));
        }
    }
    Ok(())
}
