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
    /// Where the list is, when there is one.
    #[serde(default, skip_serializing_if = "ListOn::is_here")]
    pub list: ListOn,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dims: Vec<DrawingDim>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<DrawingNote>,
    /// Balloons moved or left out by hand.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub balloons: Vec<BalloonPlace>,
    /// The views that have balloons, when there is a parts list.
    #[serde(default = "iso_only", skip_serializing_if = "is_iso_only")]
    pub balloon_views: Vec<ViewKind>,
}

/// Where the parts list of a drawing stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ListOn {
    /// Beside the views.
    #[default]
    Here,
    /// On another sheet: this one has the balloons.
    Elsewhere,
    /// Alone on this sheet, going on where those before it end.
    Alone,
}

impl ListOn {
    fn is_here(&self) -> bool {
        *self == ListOn::Here
    }
}

fn iso_only() -> Vec<ViewKind> {
    vec![ViewKind::Iso]
}
fn is_iso_only(v: &[ViewKind]) -> bool {
    v == [ViewKind::Iso]
}

/// Where the balloon of a part goes in one view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "BalloonIn")]
pub struct BalloonPlace {
    pub view: ViewKind,
    /// A body of the part, so that it stays with it when the item numbers change.
    pub body: crate::BodyId,
    /// From the part to the balloon in sheet mm; none: no balloon here.
    pub offset: Option<[f64; 2]>,
}

/// As written now, or as before other views than the isometric one had balloons.
#[derive(Deserialize)]
#[serde(untagged)]
enum BalloonIn {
    Now { view: ViewKind, body: crate::BodyId, offset: Option<[f64; 2]> },
    Before(crate::BodyId, [f64; 2]),
}

impl From<BalloonIn> for BalloonPlace {
    fn from(b: BalloonIn) -> Self {
        match b {
            BalloonIn::Now { view, body, offset } => BalloonPlace { view, body, offset },
            BalloonIn::Before(body, at) => BalloonPlace { view: ViewKind::Iso, body, offset: Some(at) },
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<construct_drawing::Tolerance>,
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
    Linear {
        a: PointRef,
        b: PointRef,
        dir: DimDir,
        /// A zigzag in its line, for a length not drawn to scale.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        jog: bool,
    },
    /// How far `at` is from a shared `origin`, across or up.
    Ordinate { origin: PointRef, at: PointRef, dir: DimDir },
    /// The distance between two edges that are parallel in the view.
    Between {
        a: EdgeRef,
        b: EdgeRef,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        jog: bool,
    },
    Round {
        edge: EdgeRef,
        diameter: bool,
        /// A radius whose line is broken sideways, as its centre is far off.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        jog: bool,
    },
    /// The length along an arc.
    Arc { edge: EdgeRef },
    /// A chamfer's edge by how far it goes along `base` and its angle to it.
    Chamfer { edge: EdgeRef, base: EdgeRef },
    Angle { a: EdgeRef, b: EdgeRef },
}

/// How new sheets are set up: everything about a sheet but what is drawn on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Template {
    pub name: String,
    pub spec: Spec,
    #[serde(default)]
    pub parts_list: bool,
}

/// Sheets set up as the two standards most drawings follow.
pub fn standards() -> [Template; 2] {
    let t = |name: &str, sheet, projection, standard, unit: &str| Template { name: name.into(), spec: Spec { sheet, projection, standard, unit: unit.into(), ..Default::default() }, parts_list: false };
    [
        t("ISO: A3, first angle, mm", construct_drawing::SheetSize::A3, construct_drawing::Projection::FirstAngle, construct_drawing::Standard::Iso, "mm"),
        t("ASME: Tabloid, third angle, inch", construct_drawing::SheetSize::Tabloid, construct_drawing::Projection::ThirdAngle, construct_drawing::Standard::Asme, "in"),
    ]
}

impl Template {
    /// The settings of `d`, without its title, number, views, dimensions and notes.
    pub fn of(name: impl Into<String>, d: &Drawing) -> Template {
        let mut t = Template { name: name.into(), spec: Spec::default(), parts_list: d.parts_list };
        settings(&mut t.spec, &d.spec);
        t
    }

    /// Sets a drawing up this way. What is drawn on it stays.
    pub fn apply(&self, d: &mut Drawing) {
        settings(&mut d.spec, &self.spec);
        // a sheet that has nothing but the list keeps it
        if d.list != ListOn::Alone {
            d.parts_list = self.parts_list;
        }
    }
}

fn settings(to: &mut Spec, from: &Spec) {
    to.sheet = from.sheet;
    to.portrait = from.portrait;
    to.projection = from.projection;
    to.standard = from.standard;
    to.scale = from.scale;
    to.show_hidden = from.show_hidden;
    to.centres = from.centres;
    to.bolt_circles = from.bolt_circles;
    to.dimensions = from.dimensions;
    to.drawn_by = from.drawn_by.clone();
    to.company = from.company.clone();
    to.logo = from.logo.clone();
    // the rows come over by name; what is written in them is this sheet's
    let had = std::mem::take(&mut to.fields);
    to.fields = from.fields.iter().map(|(n, _)| (n.clone(), had.iter().find(|f| f.0 == *n).map(|f| f.1.clone()).unwrap_or_default())).collect();
    to.fields.extend(had.into_iter().filter(|f| !f.1.is_empty() && !from.fields.iter().any(|x| x.0 == f.0)));
    to.general = from.general.clone();
    to.unit = from.unit.clone();
    to.decimals = from.decimals;
    to.comma = from.comma;
    to.columns = from.columns.clone();
    // a view with something drawn on it stays
    let used: Vec<ViewKind> = to.sections.iter().map(|s| s.of).chain(to.details.iter().map(|d| d.of)).collect();
    to.omit = from.omit.iter().copied().filter(|k| !used.contains(k)).collect();
}

impl Drawing {
    /// A sheet of the design with nothing added yet.
    pub fn new(name: impl Into<String>, title: impl Into<String>) -> Drawing {
        Drawing { name: name.into(), spec: Spec { title: title.into(), ..Default::default() }, parts_list: false, list: ListOn::Here, dims: vec![], notes: vec![], balloons: vec![], balloon_views: iso_only() }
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
            if let Err(e) = x.bands(s) {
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
        for (i, n) in s.named.iter().enumerate() {
            if n.title.trim().is_empty() || n.title.chars().any(char::is_control) {
                return bad("a named view needs a name of one line".into());
            }
            if !(-360.0..=360.0).contains(&n.azimuth) || !(-90.0..=90.0).contains(&n.elevation) {
                return bad(format!("{}: a direction goes from -360 to 360 degrees and a height from -90 to 90", n.title));
            }
            if s.named[..i].iter().any(|o| o.id == n.id) {
                return bad(format!("two named views have the number {}", n.id));
            }
        }
        for (i, b) in s.breaks.iter().enumerate() {
            if !(b.from < b.to && b.from.is_finite() && b.to.is_finite()) {
                return bad("a break goes from one place to one further on".into());
            }
            let same = || s.breaks.iter().filter(|o| o.along == b.along);
            if same().count() > construct_drawing::sheet::BREAKS {
                return bad(format!("at most {} breaks along one direction", construct_drawing::sheet::BREAKS));
            }
            if s.breaks[..i].iter().any(|o| o.along == b.along && o.from <= b.to && b.from <= o.to) {
                return bad("two breaks overlap: delete one first".into());
            }
        }
        for n in &self.notes {
            let table = matches!(n.kind, AnnotationKind::Table { .. });
            if n.at == NoteAt::Sheet && !table && !matches!(n.kind, AnnotationKind::Note { .. } | AnnotationKind::Revision { .. }) {
                return bad("only a note, a table or a revision can stand on the sheet by itself".into());
            }
            if n.kind == AnnotationKind::Holes && !matches!(n.at, NoteAt::Point(..)) {
                return bad("a hole table measures from a corner or centre: it needs one to stand on".into());
            }
            if let AnnotationKind::Table { rows } = &n.kind {
                let (most, across) = construct_drawing::TABLE;
                let cols = rows.first().map_or(0, Vec::len);
                if n.at != NoteAt::Sheet {
                    return bad("a table stands on the sheet, not on an edge or corner".into());
                }
                if cols == 0 || rows.iter().any(|r| r.len() != cols) {
                    return bad("every row of a table needs the same number of cells, at least one".into());
                }
                if rows.len() > most || cols > across {
                    return bad(format!("a table may have {most} rows and {across} columns at most"));
                }
            }
            if n.offset.iter().any(|v| !v.is_finite()) || matches!(n.at, NoteAt::Edge(_, _, t) if !(0.0..=1.0).contains(&t)) {
                return bad("a symbol is nowhere on the sheet".into());
            }
        }
        if self.balloons.iter().any(|b| b.offset.iter().flatten().any(|v| !v.is_finite())) {
            return bad("a balloon is nowhere on the sheet".into());
        }
        if s.scale.is_some_and(|k| !(k > 0.0 && k.is_finite())) {
            return bad("the scale must be positive".into());
        }
        if s.columns.len() > construct_drawing::COLUMNS {
            return bad(format!("a parts list may have {} columns at most", construct_drawing::COLUMNS));
        }
        if let Some((_, c)) = s.columns.iter().enumerate().find(|(i, c)| s.columns[..*i].iter().any(|x| x.same(c))) {
            return bad(format!("the parts list has the column {} twice", c.heading()));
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

#[cfg(test)]
mod tests {
    use super::*;
    use construct_drawing::{DetailDef, SheetSize};

    #[test]
    fn a_template_sets_up_a_sheet_and_leaves_its_content() {
        let mut from = Drawing::new("One", "Bracket");
        from.spec.sheet = SheetSize::A2;
        from.spec.portrait = true;
        from.spec.company = "ACME".into();
        from.spec.number = "P-1".into();
        let row = |a: &str, b: &str| (a.to_string(), b.to_string());
        from.spec.fields = vec![row("MATERIAL", "STEEL"), row("FINISH", "PAINT")];
        from.spec.general = "±0.2".into();
        from.spec.omit = vec![ViewKind::Iso, ViewKind::Right];
        from.notes = vec![DrawingNote { at: NoteAt::Sheet, offset: [50.0, 50.0], kind: AnnotationKind::Note { text: "ONLY HERE".into() } }];
        let t = Template::of("Shop", &from);
        assert_eq!((t.spec.number.as_str(), t.spec.title.as_str()), ("", "Untitled"));
        let t: Template = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        let mut to = Drawing::new("Two", "Lid");
        to.spec.number = "P-2".into();
        to.spec.fields = vec![row("SHIFT", ""), row("CHECKED", "KL"), row("FINISH", "RAW")];
        to.spec.details = vec![DetailDef { name: 'A', of: ViewKind::Right, at: [0.0; 2], radius: 5.0, factor: 2.0 }];
        t.apply(&mut to);
        assert!(to.spec.portrait);
        assert_eq!(t.spec.fields, vec![row("MATERIAL", ""), row("FINISH", "")]);
        assert_eq!(to.spec.fields, vec![row("MATERIAL", ""), row("FINISH", "RAW"), row("CHECKED", "KL")]);
        assert_eq!((to.spec.sheet, to.spec.company.as_str(), to.spec.general.as_str()), (SheetSize::A2, "ACME", "±0.2"));
        assert_eq!((to.name.as_str(), to.spec.title.as_str(), to.spec.number.as_str(), to.notes.len(), to.spec.details.len()), ("Two", "Lid", "P-2", 0, 1));
        // the right view carries the detail, so it stays
        assert_eq!(to.spec.omit, vec![ViewKind::Iso]);
        to.check().unwrap();
        // the columns of a parts list: each once, nine at most
        use construct_drawing::Column;
        let with = |c: Vec<Column>| { let mut d = to.clone(); d.spec.columns = c; d.check() };
        let own = |n: &str| Column::Property(n.into());
        with(vec![Column::Item, own("Vendor"), own("Material"), Column::Material]).unwrap();
        assert!(with(vec![own("Vendor"), Column::Item, own("vendor")]).is_err());
        assert!(with((0..10).map(|i| own(&i.to_string())).collect()).is_err());
        for s in standards() {
            let mut d = Drawing::new("x", "y");
            s.apply(&mut d);
            d.check().unwrap();
        }
    }

    #[test]
    fn tables_are_whole_and_stand_on_the_sheet() {
        let t = |at, rows: &[&[&str]]| {
            let mut d = Drawing::new("a", "b");
            let rows = rows.iter().map(|r| r.iter().map(|c| c.to_string()).collect()).collect();
            d.notes = vec![DrawingNote { at, offset: [50.0, 50.0], kind: AnnotationKind::Table { rows } }];
            d.check().is_ok()
        };
        assert!(t(NoteAt::Sheet, &[&["A", "B"], &["1", ""]]) && t(NoteAt::Sheet, &[&["A"]]));
        assert!(!t(NoteAt::Sheet, &[&["A", "B"], &["1"]]) && !t(NoteAt::Sheet, &[]) && !t(NoteAt::Sheet, &[&[]]));
        assert!(!t(NoteAt::Sheet, &[&["A"][..]; 61]) && !t(NoteAt::Sheet, &[&["A"; 13]]));
        let edge = EdgeRef { body: crate::BodyId(crate::FeatureId(1), 0), name: "e".into(), hint: None };
        assert!(!t(NoteAt::Point(ViewKind::Front, PointRef::End(edge.clone(), false)), &[&["A"]]));
        // one of holes measures from a point
        let holes = |at| {
            let mut d = Drawing::new("a", "b");
            d.notes = vec![DrawingNote { at, offset: [50.0, 50.0], kind: AnnotationKind::Holes }];
            d.check().is_ok()
        };
        assert!(holes(NoteAt::Point(ViewKind::Top, PointRef::End(edge.clone(), false))));
        assert!(!holes(NoteAt::Sheet) && !holes(NoteAt::Edge(ViewKind::Top, edge, 0.5)));
    }
}
