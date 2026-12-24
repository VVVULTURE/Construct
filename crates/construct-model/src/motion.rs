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
    /// It gathers speed and slows down instead, at rest at the first point, the last, and where
    /// it turns back; it goes past no point on the way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smooth: bool,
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
        let n = self.keys.len();
        if n == 0 {
            return Err("a joint in a motion study needs a point".into());
        }
        let i = match self.keys.iter().position(|k| f64::from(k.step) >= step) {
            None => return read(&self.keys[n - 1]),
            Some(0) => return read(&self.keys[0]),
            Some(i) => i,
        };
        let long = |i: usize| f64::from(self.keys[i].step - self.keys[i - 1].step);
        let t = (step - f64::from(self.keys[i - 1].step)) / long(i);
        let (x, y) = (read(&self.keys[i - 1])?, read(&self.keys[i])?);
        if !self.smooth {
            return Ok(x + (y - x) * t);
        }
        // a cubic from point to point whose slopes are such that it never overshoots (Fritsch
        // and Butland 1984, as in PCHIP)
        let slope = |k: usize| -> Result<f64, String> {
            if k == 0 || k + 1 == n {
                return Ok(0.0);
            }
            let (a, b, c) = (read(&self.keys[k - 1])?, read(&self.keys[k])?, read(&self.keys[k + 1])?);
            let (h, g) = (long(k), long(k + 1));
            let (d, e) = ((b - a) / h, (c - b) / g);
            if d * e <= 0.0 {
                return Ok(0.0);
            }
            let (u, v) = (2.0 * g + h, g + 2.0 * h);
            Ok((u + v) / (u / d + v / e))
        };
        let (p, q) = (slope(i - 1)? * long(i), slope(i)? * long(i));
        let s = 1.0 - t;
        Ok(x * s * s * (1.0 + 2.0 * t) + p * t * s * s + y * t * t * (3.0 - 2.0 * t) - q * t * t * s)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_motions_start_and_stop_softly_and_overshoot_nothing() {
        let ev = crate::Document::new("x").params.evaluate(Default::default());
        let keys = |v: &[(u32, &str)]| v.iter().map(|(step, v)| Key { step: *step, value: (*v).into() }).collect::<Vec<_>>();
        let mut t = Track { joint: FeatureId(1), motion: JointMotion::Offset, keys: keys(&[(10, "0"), (50, "20 mm")]), smooth: true };
        let at = |t: &Track, s: f64| t.at(s, &ev).unwrap();
        // the usual S from rest to rest, and still outside of it
        for (s, want) in [(0.0, 0.0), (10.0, 0.0), (20.0, 20.0 * 0.15625), (30.0, 10.0), (50.0, 20.0), (70.0, 20.0)] {
            assert!((at(&t, s) - want).abs() < 1e-12, "{s}: {}", at(&t, s));
        }
        // on, a stop, back, and quicker at last: within each stretch it stays between its ends,
        // and nowhere does the speed jump
        t.keys = keys(&[(0, "0"), (10, "1"), (30, "10"), (40, "10"), (60, "-5"), (65, "-20"), (100, "-21")]);
        let v: Vec<f64> = (0..=1000).map(|i| at(&t, f64::from(i) / 10.0)).collect();
        for w in t.keys.windows(2) {
            let (a, b) = (w[0].step as usize * 10, w[1].step as usize * 10);
            let (lo, hi) = (v[a].min(v[b]), v[a].max(v[b]));
            assert!(v[a..=b].iter().all(|x| *x >= lo - 1e-9 && *x <= hi + 1e-9));
        }
        let speed: Vec<f64> = v.windows(2).map(|w| (w[1] - w[0]) * 10.0).collect();
        assert!(speed.windows(2).all(|w| (w[1] - w[0]).abs() < 0.3), "{:?}", speed.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max));
        assert!(speed[0].abs() < 0.01 && speed[999].abs() < 0.01);
        // the even way is as before
        t.smooth = false;
        assert!((at(&t, 20.0) - 5.5).abs() < 1e-12);
    }
}
