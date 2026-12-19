//! The sheet metal rule of a design: what its sheet metal features use where they say nothing
//! themselves.

use crate::FeatureKind;
use serde::{Deserialize, Serialize};

/// Expressions, like the fields they stand in for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetRule {
    pub name: String,
    pub thickness: String,
    /// Inside radius of a bend.
    pub bend_radius: String,
    /// Where in the thickness a bend keeps its length: 0 inside, 1 outside.
    pub k_factor: String,
}

impl SheetRule {
    fn new(name: &str, thickness: &str, bend_radius: &str, k_factor: &str) -> SheetRule {
        SheetRule { name: name.into(), thickness: thickness.into(), bend_radius: bend_radius.into(), k_factor: k_factor.into() }
    }

    /// This rule for another thickness, with a name that says so; itself when it has it already.
    pub fn with_thickness(&self, was: Option<f64>, mm: f64) -> SheetRule {
        if was.is_some_and(|w| (w - mm).abs() < 1e-6) {
            return self.clone();
        }
        let t = format!("{mm:.6}");
        let t = t.trim_end_matches('0').trim_end_matches('.');
        SheetRule { name: format!("{} ({t} mm thick)", self.name), thickness: format!("{t} mm"), ..self.clone() }
    }

    pub fn expressions(&self) -> [&str; 3] {
        [&self.thickness, &self.bend_radius, &self.k_factor]
    }

    /// The feature with its blank sheet metal fields filled in; none when it has no blanks.
    pub fn fill(&self, kind: &FeatureKind) -> Option<FeatureKind> {
        let blank = |s: &String| s.trim().is_empty();
        let mut k = match kind {
            FeatureKind::ContourFlange { thickness, bend_radius, .. } if blank(thickness) || blank(bend_radius) => kind.clone(),
            FeatureKind::EdgeFlange { bend_radius, k_factor, .. } | FeatureKind::Bend { bend_radius, k_factor, .. } if blank(bend_radius) || blank(k_factor) => kind.clone(),
            FeatureKind::Unfold { k_factor, .. } if blank(k_factor) => kind.clone(),
            FeatureKind::JoinByBend { bend_radius, .. } if blank(bend_radius) => kind.clone(),
            _ => return None,
        };
        let put = |to: &mut String, from: &String| {
            if to.trim().is_empty() {
                to.clone_from(from);
            }
        };
        match &mut k {
            FeatureKind::ContourFlange { thickness, bend_radius, .. } => {
                put(thickness, &self.thickness);
                put(bend_radius, &self.bend_radius);
            }
            FeatureKind::EdgeFlange { bend_radius, k_factor, .. } | FeatureKind::Bend { bend_radius, k_factor, .. } => {
                put(bend_radius, &self.bend_radius);
                put(k_factor, &self.k_factor);
            }
            FeatureKind::Unfold { k_factor, .. } => put(k_factor, &self.k_factor),
            FeatureKind::JoinByBend { bend_radius, .. } => put(bend_radius, &self.bend_radius),
            _ => {}
        }
        Some(k)
    }
}

impl Default for SheetRule {
    fn default() -> Self {
        library().swap_remove(0)
    }
}

/// Rules to start from. Bend radius and K-factor are usual starting values: a shop's own test
/// bends decide.
pub fn library() -> Vec<SheetRule> {
    vec![
        SheetRule::new("Steel 1.5 mm", "1.5 mm", "1.5 mm", "0.44"),
        SheetRule::new("Steel 1 mm", "1 mm", "1 mm", "0.44"),
        SheetRule::new("Steel 2 mm", "2 mm", "2 mm", "0.44"),
        SheetRule::new("Steel 3 mm", "3 mm", "3 mm", "0.44"),
        SheetRule::new("Aluminium 1.5 mm", "1.5 mm", "2 mm", "0.42"),
        SheetRule::new("Aluminium 2 mm", "2 mm", "3 mm", "0.42"),
        SheetRule::new("Stainless 1 mm", "1 mm", "1.5 mm", "0.45"),
    ]
}
