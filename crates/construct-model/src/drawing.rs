//! Drawings saved with the design. Their dimensions are tied to named edges, so they follow
//! the model.

use crate::EdgeRef;
use crate::command::CommandError;
use construct_drawing::{AnnotationKind, DimDir, Spec, ViewKind};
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<DrawingNote>,
}

/// A note, tolerance frame, datum, surface texture or weld symbol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingNote {
    pub at: NoteAt,
    /// From what it points at to the symbol, in sheet mm; on the sheet, where it stands.
    pub offset: [f64; 2],
    pub kind: AnnotationKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NoteAt {
    /// Standing on the sheet, pointing at nothing (notes only).
    Sheet,
    Point(ViewKind, PointRef),
    /// Part of the way (0 to 1) along an edge.
    Edge(ViewKind, EdgeRef, f64),
}

impl NoteAt {
    pub fn view(&self) -> Option<ViewKind> {
        match self {
            NoteAt::Sheet => None,
            NoteAt::Point(v, _) | NoteAt::Edge(v, ..) => Some(*v),
        }
    }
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
        Drawing { name: name.into(), spec: Spec { title: title.into(), ..Default::default() }, parts_list: false, dims: vec![], notes: vec![] }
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
        for n in &self.notes {
            if n.at == NoteAt::Sheet && !matches!(n.kind, AnnotationKind::Note { .. }) {
                return bad("only a note can stand on the sheet by itself".into());
            }
            if n.offset.iter().any(|v| !v.is_finite()) || matches!(n.at, NoteAt::Edge(_, _, t) if !(0.0..=1.0).contains(&t)) {
                return bad("a symbol is nowhere on the sheet".into());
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

/// The first letter no datum on the sheet uses.
pub fn next_datum(d: &Drawing) -> char {
    let used = |c: &char| d.notes.iter().any(|n| matches!(&n.kind, AnnotationKind::Datum { letter } if letter.eq_ignore_ascii_case(&c.to_string())));
    ('A'..='Z').filter(|c| !"IOQ".contains(*c)).find(|c| !used(c)).unwrap_or('A')
}

/// The first letter no section or detail uses.
pub fn next_letter(s: &Spec) -> Option<char> {
    // I, O and Q are left out, as on paper drawings: they read as 1 and 0
    ('A'..='Z').filter(|c| !"IOQ".contains(*c)).find(|c| !s.sections.iter().any(|x| x.name == *c) && !s.details.iter().any(|x| x.name == *c))
}
