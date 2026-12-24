//! The plastic rule of a design: what Design Advice asks of a part that is to be moulded.

use serde::{Deserialize, Serialize};

/// Expressions, like the fields of features.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlasticRule {
    pub name: String,
    pub thinnest: String,
    pub thickest: String,
    /// How far a wall may be from the usual one of its body: 0.6 is 60 percent of it.
    pub variation: String,
    /// The least draft.
    pub draft: String,
    /// The narrowest gap between two walls.
    pub gap: String,
}

impl PlasticRule {
    fn new(name: &str, thinnest: f64, thickest: f64) -> PlasticRule {
        PlasticRule { name: name.into(), thinnest: format!("{thinnest} mm"), thickest: format!("{thickest} mm"), variation: "0.6".into(), draft: "1 deg".into(), gap: "1 mm".into() }
    }

    pub fn expressions(&self) -> [&str; 5] {
        [&self.thinnest, &self.thickest, &self.variation, &self.draft, &self.gap]
    }

    pub(crate) fn expressions_mut(&mut self) -> [&mut String; 5] {
        [&mut self.thinnest, &mut self.thickest, &mut self.variation, &mut self.draft, &mut self.gap]
    }

    /// The figures: the two thicknesses and the gap in mm, the variation, the draft in degrees.
    pub fn values(&self, ev: &construct_params::Evaluated) -> Result<[f64; 5], String> {
        use construct_params::Dim;
        let get = |t: &str, dim| ev.eval_field(t, dim).map_err(|e| format!("{}: '{t}': {e}", self.name));
        let v = [get(&self.thinnest, Dim::LENGTH)?, get(&self.thickest, Dim::LENGTH)?, get(&self.variation, Dim::NONE)?, get(&self.draft, Dim::ANGLE)?.to_degrees(), get(&self.gap, Dim::LENGTH)?];
        if !(v[0] >= 0.0 && v[1] > v[0]) {
            return Err(format!("{}: the thickest wall must be thicker than the thinnest", self.name));
        }
        if !(v[2] > 0.0 && (0.0..90.0).contains(&v[3]) && v[4] >= 0.0) {
            return Err(format!("{}: the change of thickness must be over 0, the draft from 0 to 90 degrees, the gap not negative", self.name));
        }
        Ok(v)
    }
}

impl Default for PlasticRule {
    fn default() -> Self {
        library().swap_remove(0)
    }
}

/// Rules to start from. The thicknesses are those Protolabs publishes for injection moulding
/// (protolabs.com, Design Guidelines for injection moulding, read on 2026-12-24). The draft of 1
/// degree is where its guide to mouldability starts, and the change of 60 percent its advice that
/// a wall next to another be no thinner than 40 percent of it. The gap is a starting value of
/// our own: the maker of the mould decides.
pub fn library() -> Vec<PlasticRule> {
    [
        ("ABS", 1.143, 3.556),
        ("Acetal", 0.762, 3.048),
        ("Acrylic", 0.635, 12.7),
        ("Liquid crystal polymer", 0.762, 3.048),
        ("Long-fibre reinforced plastics", 1.905, 25.4),
        ("Nylon", 0.762, 2.921),
        ("Polycarbonate", 1.016, 3.81),
        ("Polyester", 0.635, 3.175),
        ("Polyethylene", 0.762, 5.08),
        ("Polyphenylene sulfide", 0.508, 4.572),
        ("Polypropylene", 0.889, 3.81),
        ("Polystyrene", 0.889, 3.81),
        ("Polyurethane", 2.032, 19.05),
    ]
    .map(|(n, a, b)| PlasticRule::new(n, a, b))
    .into()
}
