//! Drawings saved with the design. Their dimensions are tied to named edges, so they follow
//! the model.

use crate::EdgeRef;
use crate::command::CommandError;
use construct_drawing::{DimDir, Spec, ViewKind};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    pub name: String,
    pub spec: Spec,
    /// A parts list and balloons from the bill of materials.
    #[serde(default)]
    pub parts_list: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dims: Vec<DrawingDim>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingDim {
    pub view: ViewKind,
    pub kind: DimKind,
    /// Where its text is from the middle of what it measures, in sheet mm.
    pub offset: [f64; 2],
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

/// A point of the model a dimension starts from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PointRef {
    /// Where two edges meet.
    Corner(EdgeRef, EdgeRef),
    /// The centre of a round edge.
    Centre(EdgeRef),
    /// The start (false) or end of an edge that meets no other alone.
    End(EdgeRef, bool),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DimKind {
    Linear { a: PointRef, b: PointRef, dir: DimDir },
    /// The distance between two edges that are parallel in the view.
    Between { a: EdgeRef, b: EdgeRef },
    Round { edge: EdgeRef, diameter: bool },
    Angle { a: EdgeRef, b: EdgeRef },
}

impl Drawing {
    /// A sheet of the design with nothing added yet.
    pub fn new(name: impl Into<String>, title: impl Into<String>) -> Drawing {
        Drawing { name: name.into(), spec: Spec { title: title.into(), ..Default::default() }, parts_list: false, dims: vec![] }
    }

    pub(crate) fn check(&self) -> Result<(), CommandError> {
        let bad = |s: String| Err(CommandError::Invalid(format!("drawing {}: {s}", self.name)));
        let s = &self.spec;
        let mut names: Vec<char> = s.sections.iter().map(|x| x.name).chain(s.details.iter().map(|x| x.name)).collect();
        names.sort();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return bad("sections and details need different letters".into());
        }
        for x in &s.sections {
            if let Err(e) = x.axes() {
                return bad(format!("section {}: {e}", x.name));
            }
        }
        for x in &s.details {
            if !(x.radius > 0.0 && x.radius.is_finite() && x.factor > 0.0 && x.factor.is_finite()) {
                return bad(format!("detail {}: its radius and enlargement must be positive", x.name));
            }
            if let Err(e) = construct_drawing::sheet::axes(s, ViewKind::Detail(x.name)) {
                return bad(format!("detail {}: {e}", x.name));
            }
        }
        if s.scale.is_some_and(|k| !(k > 0.0 && k.is_finite())) {
            return bad("the scale must be positive".into());
        }
        if construct_drawing::unit_mm(&s.unit).is_none() {
            return bad(format!("unknown unit '{}'", s.unit));
        }
        Ok(())
    }
}

/// The first letter no section or detail uses.
pub fn next_letter(s: &Spec) -> Option<char> {
    // I, O and Q are left out, as on paper drawings: they read as 1 and 0
    ('A'..='Z').filter(|c| !"IOQ".contains(*c)).find(|c| !s.sections.iter().any(|x| x.name == *c) && !s.details.iter().any(|x| x.name == *c))
}
