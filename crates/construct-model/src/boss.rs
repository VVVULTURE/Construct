//! Bosses: the posts of a moulded part that take a screw or a pin.

use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// What a boss looks like. Lengths, angles and counts are expressions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Boss {
    /// Across its top.
    pub diameter: String,
    pub height: String,
    /// How far its side leans out toward the base, so it leaves the mould; empty: straight.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole: Option<BossHole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ribs: Option<BossRibs>,
}

/// The hole down the middle of a boss.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BossHole {
    pub diameter: String,
    /// From the top; empty: the height of the boss. A deeper one goes into the part.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub depth: String,
}

/// Ribs around a boss, evenly spread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BossRibs {
    pub count: String,
    pub thickness: String,
    /// How far they reach out from the foot of the boss.
    pub length: String,
    /// How far up the boss they go.
    pub height: String,
}

impl Boss {
    pub fn texts(&self) -> Vec<&str> {
        let mut v = vec![self.diameter.as_str(), &self.height, &self.draft];
        if let Some(h) = &self.hole {
            v.extend([h.diameter.as_str(), &h.depth]);
        }
        if let Some(r) = &self.ribs {
            v.extend([r.count.as_str(), &r.thickness, &r.length, &r.height]);
        }
        v.retain(|t| !t.is_empty());
        v
    }

    pub fn texts_mut(&mut self) -> Vec<&mut String> {
        let mut v = vec![&mut self.diameter, &mut self.height, &mut self.draft];
        if let Some(h) = &mut self.hole {
            v.extend([&mut h.diameter, &mut h.depth]);
        }
        if let Some(r) = &mut self.ribs {
            v.extend([&mut r.count, &mut r.thickness, &mut r.length, &mut r.height]);
        }
        v.retain(|t| !t.is_empty());
        v
    }
}

/// A boss in numbers: millimetres and radians, radii rather than diameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sizes {
    pub radius: f64,
    pub height: f64,
    pub draft: f64,
    /// Radius and depth.
    pub hole: Option<(f64, f64)>,
    pub ribs: Option<Ribs>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ribs {
    pub count: usize,
    pub thickness: f64,
    pub length: f64,
    pub height: f64,
}

impl Sizes {
    pub fn check(&self) -> Result<(), String> {
        let no = |t: &str| Err(t.to_string());
        if !(self.radius > 0.0 && self.height > 0.0) {
            return no("the boss needs a diameter and a height above zero");
        }
        if !(0.0..PI / 4.0).contains(&self.draft) {
            return no("the draft of a boss is from 0 to less than 45 degrees");
        }
        if let Some((r, d)) = self.hole {
            if !(r > 0.0 && d > 0.0) {
                return no("the hole needs a diameter and a depth above zero");
            }
            if r >= self.radius {
                return no("the hole is as wide as the boss: make it smaller");
            }
        }
        if let Some(r) = self.ribs {
            if !(r.thickness > 0.0 && r.length > 0.0 && r.height > 0.0) {
                return no("the ribs need a thickness, a length and a height above zero");
            }
            if r.height >= self.height {
                return no("the ribs must end below the top of the boss");
            }
            // they part ways inside the boss, and their inner ends stay in it
            let room = if r.count > 2 { (PI / r.count as f64).sin().min(0.75) } else { 0.75 };
            if r.thickness >= 2.0 * self.radius * room {
                return no("the ribs are too thick or too many for this boss");
            }
        }
        Ok(())
    }

    /// The boss's radius at a height.
    fn radius_at(&self, z: f64) -> f64 {
        self.radius + (self.height - z) * self.draft.tan()
    }

    /// Half the boss seen from the side, as (out from the axis, up), to turn about the axis.
    pub fn shank(&self) -> [DVec2; 4] {
        [DVec2::ZERO, DVec2::new(self.radius_at(0.0), 0.0), DVec2::new(self.radius, self.height), DVec2::new(0.0, self.height)]
    }

    /// The hole likewise.
    pub fn hole_profile(&self) -> Option<[DVec2; 4]> {
        let (r, d) = self.hole?;
        let (top, end) = (self.height, self.height - d);
        Some([DVec2::new(0.0, end), DVec2::new(r, end), DVec2::new(r, top), DVec2::new(0.0, top)])
    }

    /// A rib likewise, to thicken: from inside the boss out to its foot, sloping so that it
    /// meets the boss at the rib's height.
    pub fn rib_profile(&self) -> Option<Vec<DVec2>> {
        let r = self.ribs?;
        let (foot, meets) = (DVec2::new(self.radius_at(0.0) + r.length, 0.0), DVec2::new(self.radius_at(r.height), r.height));
        let inner = self.radius / 2.0;
        // the slope carries on inside the boss, but not out of its top
        let slope = (meets - foot) / (foot.x - meets.x);
        let end = meets + slope * (meets.x - inner);
        let cap = (r.height + self.height) / 2.0;
        let mut v = vec![DVec2::new(inner, 0.0), foot];
        if end.y > cap {
            v.extend([meets + slope * ((cap - meets.y) / slope.y), DVec2::new(inner, cap)]);
        } else {
            v.push(end);
        }
        Some(v)
    }
}
