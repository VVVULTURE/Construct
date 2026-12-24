//! How a design is lit and seen in a render: kept with it, so that it is there again when the
//! file is opened. Not the size and the number of samples, which are of the picture made.

use serde::{Deserialize, Deserializer, Serialize};
use std::ops::RangeInclusive;

/// The surroundings a render knows.
pub const ENVIRONMENTS: [&str; 6] = ["Studio", "Sharp highlights", "Overcast", "Warm light", "Cool light", "Dark sky"];
/// The most lights besides the sun.
pub const LIGHTS: usize = 4;

/// The sun: degrees round Z from +X, and above the ground.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sun {
    pub azimuth: f32,
    pub elevation: f32,
    pub strength: f32,
}

/// A round light beside the model, placed and sized by the model's diagonal.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Light {
    pub azimuth: f32,
    pub elevation: f32,
    pub distance: f32,
    pub radius: f32,
    pub strength: f32,
    /// sRGB.
    pub color: [u8; 3],
}

impl Default for Light {
    fn default() -> Self {
        Light { azimuth: 30.0, elevation: 35.0, distance: 1.5, radius: 0.2, strength: 1.0, color: [255; 3] }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rendering {
    /// One of `ENVIRONMENTS`.
    pub environment: String,
    pub sun: Sun,
    pub lights: Vec<Light>,
    pub ground: bool,
    /// 0 matt, 1 polished.
    pub reflection: f32,
    pub exposure: f32,
    /// A plain backdrop, sRGB; none: the sky.
    pub background: Option<[u8; 3]>,
    /// The lens's radius as a part of the distance in focus; 0: all of it sharp.
    pub blur: f32,
    /// The focal length in mm, on a 35 mm frame; none: as the program has it.
    pub focal: Option<f32>,
}

impl Default for Rendering {
    fn default() -> Self {
        Rendering {
            environment: ENVIRONMENTS[0].into(),
            sun: Sun { azimuth: -127.0, elevation: 50.0, strength: 1.7 },
            lights: vec![],
            ground: true,
            reflection: 0.0,
            exposure: 1.0,
            background: None,
            blur: 0.0,
            focal: None,
        }
    }
}

type Number<'a> = (&'static str, &'a mut f32, RangeInclusive<f32>, f32);

impl Rendering {
    /// Every number with what it may be, and what it is if it is none.
    fn numbers(&mut self) -> Vec<Number<'_>> {
        let d = Rendering::default();
        let mut all: Vec<Number> = vec![
            ("the sun's direction", &mut self.sun.azimuth, -360.0..=360.0, d.sun.azimuth),
            ("the sun's height", &mut self.sun.elevation, -90.0..=90.0, d.sun.elevation),
            ("the sun's brightness", &mut self.sun.strength, 0.0..=1000.0, d.sun.strength),
            ("the ground's reflection", &mut self.reflection, 0.0..=1.0, d.reflection),
            ("the exposure", &mut self.exposure, 0.01..=16.0, d.exposure),
            ("the blur", &mut self.blur, 0.0..=0.5, d.blur),
        ];
        if let Some(f) = &mut self.focal {
            all.push(("the focal length", f, 1.0..=2000.0, 38.0));
        }
        for l in &mut self.lights {
            let d = Light::default();
            // a light does not reach the middle of the model
            let far = if l.distance.is_finite() { l.distance.clamp(0.01, 100.0) } else { d.distance };
            all.extend([
                ("a light's direction", &mut l.azimuth, -360.0..=360.0, d.azimuth),
                ("a light's height", &mut l.elevation, -90.0..=90.0, d.elevation),
                ("a light's distance", &mut l.distance, 0.01..=100.0, d.distance),
                ("a light's size", &mut l.radius, 0.0..=far * 0.99, far * 0.1),
                ("a light's brightness", &mut l.strength, 0.0..=1000.0, d.strength),
            ] as [Number; 5]);
        }
        all
    }

    pub fn check(&self) -> Result<(), String> {
        if !ENVIRONMENTS.contains(&self.environment.as_str()) {
            return Err(format!("unknown surroundings '{}' ({})", self.environment, ENVIRONMENTS.join(", ")));
        }
        if self.lights.len() > LIGHTS {
            return Err(format!("{} lights; {LIGHTS} are the most", self.lights.len()));
        }
        match self.clone().numbers().into_iter().find(|(_, v, range, _)| !range.contains(v)) {
            Some((what, v, range, _)) => Err(format!("{what} goes from {} to {}, not {v}", range.start(), range.end())),
            None => Ok(()),
        }
    }

    /// The nearest that a render can use.
    fn usable(mut self) -> Rendering {
        if !ENVIRONMENTS.contains(&self.environment.as_str()) {
            self.environment = ENVIRONMENTS[0].into();
        }
        self.lights.truncate(LIGHTS);
        for (_, v, range, plain) in self.numbers() {
            *v = if v.is_finite() { v.clamp(*range.start(), *range.end()) } else { plain };
        }
        self
    }
}

/// From a file: what a render could not use is brought into range, and one that is no
/// rendering at all is left out, so that neither keeps the design from opening.
pub(crate) fn from_file<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Rendering>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| serde_json::from_value::<Rendering>(v).ok()).map(Rendering::usable))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;
    use crate::command::{Command, History};

    #[test]
    fn a_rendering_is_kept_checked_and_undone() {
        let mut doc = Document::new("r");
        let plain = doc.to_json();
        // nothing of it in a design without, which is one from before there was any
        assert!(!plain.contains("rendering"));
        let mut h = History::new();
        let r = Rendering {
            environment: "Dark sky".into(),
            lights: vec![Light { color: [255, 120, 0], ..Default::default() }, Light { azimuth: 150.0, strength: 0.3, ..Default::default() }],
            background: Some([1, 2, 3]),
            focal: Some(85.0),
            blur: 0.02,
            ..Default::default()
        };
        let set = |r: &Rendering| Command::SetRendering { rendering: Some(r.clone()) };
        h.apply(&mut doc, &set(&r)).unwrap();
        assert_eq!(Document::from_json(&doc.to_json()).unwrap(), doc);
        assert_eq!(doc.rendering.as_ref(), Some(&r));
        let light = |l: Light| Rendering { lights: vec![l], ..r.clone() };
        for (bad, why) in [
            (Rendering { environment: "Moon".into(), ..r.clone() }, "Moon"),
            (Rendering { lights: vec![Light::default(); 5], ..r.clone() }, "5 lights"),
            (Rendering { exposure: f32::NAN, ..r.clone() }, "exposure"),
            (Rendering { sun: Sun { strength: f32::INFINITY, ..r.sun }, ..r.clone() }, "sun's brightness"),
            (Rendering { focal: Some(0.0), ..r.clone() }, "focal"),
            (light(Light { distance: f32::NAN, ..Default::default() }), "distance"),
            (light(Light { radius: 1.5, ..Default::default() }), "size"),
        ] {
            let e = h.apply(&mut doc, &set(&bad)).unwrap_err().to_string();
            assert!(e.contains(why), "{e} without {why}");
        }
        assert_eq!(doc.rendering.as_ref(), Some(&r));
        h.undo(&mut doc);
        assert!(doc.rendering.is_none() && doc.to_json() == plain);
    }

    #[test]
    fn what_a_file_says_of_a_rendering_is_made_usable() {
        let read = |r: &str| {
            let text = Document::new("r").to_json();
            let at = text.rfind('}').unwrap();
            Document::from_json(&format!("{}, \"rendering\": {r} {}", &text[..at], &text[at..])).map(|d| d.rendering)
        };
        // too much of everything: the nearest that will do, four of a thousand lights
        let many = vec![r#"{"distance": 1e9, "radius": 1e9, "strength": -4}"#; 1000].join(",");
        let r = read(&format!(r#"{{"environment": "Moon", "exposure": 1e30, "blur": -1, "focal": 0, "sun": {{"azimuth": 10, "elevation": 1e6, "strength": 2}}, "lights": [{many}]}}"#)).unwrap().unwrap();
        assert_eq!((r.environment.as_str(), r.exposure, r.blur, r.focal, r.lights.len()), ("Studio", 16.0, 0.0, Some(1.0), 4));
        assert_eq!(r.sun, Sun { azimuth: 10.0, elevation: 90.0, strength: 2.0 });
        assert_eq!(r.lights[3], Light { distance: 100.0, radius: 99.0, strength: 0.0, ..Default::default() });
        assert!(r.check().is_ok());
        // 1e300 fits a double and is endless in a float
        assert_eq!(read(r#"{"exposure": 1e300}"#).unwrap().unwrap().exposure, 1.0);
        // what is missing is as it is without
        assert_eq!(read(r#"{"ground": false}"#).unwrap().unwrap(), Rendering { ground: false, ..Default::default() });
        // no rendering at all
        for bad in ["7", "null", r#""x""#, r#"{"exposure": null}"#, r#"{"exposure": "NaN"}"#, r#"{"lights": 3}"#, r#"{"lights": [{"color": [300, 0, 0]}]}"#] {
            assert_eq!(read(bad).unwrap(), None, "{bad}");
        }
        // and what is no number in JSON is refused with the whole file, as anywhere in it
        for bad in ["{\"exposure\": NaN}", "{\"exposure\": 1e999}"] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
