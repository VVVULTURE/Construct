//! Snap fits: a springy arm with a hook on its end that catches in the other half of a case.

use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::f64::consts::FRAC_PI_2;

/// What a snap hook looks like. Lengths and angles are expressions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snap {
    /// Across the arm, along the edge that catches.
    pub width: String,
    /// Of the arm, the way it bends.
    pub thickness: String,
    /// From the foot of the arm to the edge that catches.
    pub length: String,
    /// How far the hook sticks out, and so how far the arm bends as it goes in.
    pub hook: String,
    /// From the edge that catches to the tip.
    pub tip: String,
    /// Between the arm and the side that catches; empty: square. A smaller one lets go when
    /// pulled.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub catch: String,
    /// Which way the hook points, turned from the sketch's x direction.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub turn: String,
    /// Room around the hook in the body that takes it.
    pub gap: String,
}

impl Snap {
    /// The sizes, with `eval` to work out an expression; its flag says whether it is an angle.
    pub fn sizes(&self, eval: impl Fn(&str, bool) -> Result<f64, String>) -> Result<Sizes, String> {
        Ok(Sizes {
            width: eval(&self.width, false)?,
            thickness: eval(&self.thickness, false)?,
            length: eval(&self.length, false)?,
            hook: eval(&self.hook, false)?,
            tip: eval(&self.tip, false)?,
            catch: if self.catch.trim().is_empty() { FRAC_PI_2 } else { eval(&self.catch, true)? },
            gap: eval(&self.gap, false)?,
        })
    }

    pub fn texts(&self) -> Vec<&str> {
        let mut v = vec![self.width.as_str(), &self.thickness, &self.length, &self.hook, &self.tip, &self.catch, &self.turn, &self.gap];
        v.retain(|t| !t.is_empty());
        v
    }

    pub fn texts_mut(&mut self) -> Vec<&mut String> {
        let mut v = vec![&mut self.width, &mut self.thickness, &mut self.length, &mut self.hook, &mut self.tip, &mut self.catch, &mut self.turn, &mut self.gap];
        v.retain(|t| !t.is_empty());
        v
    }
}

/// A snap hook in numbers: millimetres and radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub width: f64,
    pub thickness: f64,
    pub length: f64,
    pub hook: f64,
    pub tip: f64,
    pub catch: f64,
    pub gap: f64,
}

impl Sizes {
    pub fn check(&self) -> Result<(), String> {
        if [self.width, self.thickness, self.length, self.hook, self.tip].iter().any(|v| !(*v > 0.0)) {
            return Err("the width, thickness, length, hook and tip must all be above zero".into());
        }
        if !(self.catch > 0.0 && self.catch <= FRAC_PI_2 + 1e-12) {
            return Err("the angle of the side that catches is above 0 and at most 90 degrees".into());
        }
        if self.rise() >= self.tip {
            return Err("the side that catches slopes past the tip: make its angle or the tip larger".into());
        }
        if !(self.gap >= 0.0 && self.gap < self.length) {
            return Err("the gap must be zero or more, and less than the length of the arm".into());
        }
        Ok(())
    }

    /// How far up the side that catches goes between the arm and the point of the hook.
    fn rise(&self) -> f64 {
        self.hook * self.catch.cos() / self.catch.sin()
    }

    /// The arm and hook from the side, as (the way the hook points, up), the arm's middle at 0.
    pub fn profile(&self) -> [DVec2; 6] {
        let (t, top) = (self.thickness / 2.0, self.length + self.tip);
        [(-t, 0.0), (t, 0.0), (t, self.length), (t + self.hook, self.length + self.rise()), (t, top), (-t, top)].map(DVec2::from)
    }

    /// The room they need in the other body, likewise; `gap` wider on each side as well.
    pub fn room(&self) -> [DVec2; 6] {
        let (t, g, top) = (self.thickness / 2.0 + self.gap, self.gap, self.length + self.tip + self.gap);
        [(-t, 0.0), (t, 0.0), (t, self.length - g), (t + self.hook, self.length - g), (t + self.hook, top), (-t, top)].map(DVec2::from)
    }

    /// The strain at the foot of the arm when its end is bent by the depth of the hook: an end
    /// load F bends a beam by F L³ / 3EI and strains its foot by F L (t/2) / EI.
    pub fn strain(&self) -> f64 {
        1.5 * self.thickness * self.hook / (self.length * self.length)
    }
}
