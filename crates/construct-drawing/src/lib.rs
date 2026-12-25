//! Technical drawings: views laid out on a sheet with a border, title block and overall
//! dimensions, written as SVG, DXF (R12) or PDF. Pure 2D: the views' curves come from the
//! kernel's hidden-line projection, so a drawing is regenerated from the model every time and
//! always matches it.
//!
//! Sheet coordinates are millimetres with the origin at the sheet's lower-left corner, y up.

use construct_geom::ViewCurve;
use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

pub mod pdf;
pub mod fits;
mod logo;
pub mod sheet;

pub use logo::Logo;
pub use sheet::{DetailDef, Dim, DimDir, DimShape, Placed, SectionDef, Tolerance, ViewData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SheetSize {
    A4,
    A3,
    A2,
    A1,
    Letter,
    Tabloid,
}

impl SheetSize {
    /// Landscape width and height in mm.
    pub fn mm(self) -> DVec2 {
        match self {
            SheetSize::A4 => DVec2::new(297.0, 210.0),
            SheetSize::A3 => DVec2::new(420.0, 297.0),
            SheetSize::A2 => DVec2::new(594.0, 420.0),
            SheetSize::A1 => DVec2::new(841.0, 594.0),
            SheetSize::Letter => DVec2::new(279.4, 215.9),
            SheetSize::Tabloid => DVec2::new(431.8, 279.4),
        }
    }
    pub fn parse(s: &str) -> Option<SheetSize> {
        Some(match s.to_ascii_lowercase().as_str() {
            "a4" => SheetSize::A4,
            "a3" => SheetSize::A3,
            "a2" => SheetSize::A2,
            "a1" => SheetSize::A1,
            "letter" => SheetSize::Letter,
            "tabloid" | "b" => SheetSize::Tabloid,
            _ => return None,
        })
    }
}

/// Where the top and side views go relative to the front view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Projection {
    /// ANSI: top view above the front, right view to its right.
    ThirdAngle,
    /// ISO: top view below the front, right view to its left.
    FirstAngle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewKind {
    Front,
    Top,
    Right,
    Iso,
    /// The section of this name.
    Section(char),
    /// The detail of this name.
    Detail(char),
    /// The view from a direction of its own, by its number in `Spec::named`.
    Named(u8),
}

impl ViewKind {
    pub fn label(self) -> String {
        match self {
            ViewKind::Front => "FRONT".into(),
            ViewKind::Top => "TOP".into(),
            ViewKind::Right => "RIGHT".into(),
            ViewKind::Iso => "ISOMETRIC".into(),
            ViewKind::Section(n) => format!("SECTION {n}-{n}"),
            ViewKind::Detail(n) => format!("DETAIL {n}"),
            // `Spec::title_of` knows its name
            ViewKind::Named(n) => format!("NAMED VIEW {n}"),
        }
    }
    /// Shows the part from anywhere: lengths are not true, and nothing is measured in it.
    pub fn is_pictorial(self) -> bool {
        matches!(self, ViewKind::Iso | ViewKind::Named(_))
    }
    /// (toward the eye, up) in model space, Z up, of a standard view; `sheet::axes` knows the
    /// others.
    pub fn camera(self) -> (glam::DVec3, glam::DVec3) {
        use glam::DVec3;
        match self {
            ViewKind::Front => (-DVec3::Y, DVec3::Z),
            ViewKind::Top => (DVec3::Z, DVec3::Y),
            ViewKind::Right => (DVec3::X, DVec3::Z),
            _ => (DVec3::new(1.0, -1.0, 1.0).normalize(), DVec3::Z),
        }
    }
}

/// A view from a direction of its own, as a named view of the design had it when this was made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NamedDef {
    pub id: u8,
    pub title: String,
    /// Where it is seen from: degrees round Z from +X, and above the XY plane.
    pub azimuth: f64,
    pub elevation: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    pub sheet: SheetSize,
    /// The sheet stands upright.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub portrait: bool,
    pub projection: Projection,
    /// Whose text heights, arrowheads and line widths the sheet has.
    #[serde(default, skip_serializing_if = "Standard::is_plain")]
    pub standard: Standard,
    /// Model-to-sheet scale (sheet mm per model mm); `None` picks a standard scale that fits.
    pub scale: Option<f64>,
    pub show_hidden: bool,
    pub dimensions: bool,
    pub title: String,
    pub drawn_by: String,
    pub date: String,
    /// Extra rows of the title block, drawn when filled in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub company: String,
    /// A picture at the top left of the title block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<Logo>,
    /// Rows of the title block the user named, two side by side: what it is, and what it says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<(String, String)>,
    /// The drawing or part number.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub number: String,
    /// What applies where no tolerance is given, e.g. "±0.1 UNLESS NOTED".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub general: String,
    /// Rows of the parts list, drawn above the title block.
    #[serde(default)]
    pub parts: Vec<PartRow>,
    /// The sheet has the parts list and no views: it reads down from the top, its heading first.
    #[serde(skip)]
    pub list_alone: bool,
    /// Item balloons, at model points.
    #[serde(default)]
    pub balloons: Vec<Balloon>,
    /// Exploded isometric view: each part moved away from the assembly's centre by this
    /// times its distance (0 = not exploded).
    #[serde(default)]
    pub explode: f64,
    /// GD&T frames, datum symbols, surface texture, weld symbols and notes.
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<SectionDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub details: Vec<DetailDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub named: Vec<NamedDef>,
    /// Stretches of a long part left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breaks: Vec<sheet::Break>,
    /// Dimensions, worked out from the model they are tied to each time.
    #[serde(skip)]
    pub dims: Vec<Dim>,
    /// Symbols and notes, worked out from the model they are tied to each time.
    #[serde(skip)]
    pub marks: Vec<sheet::Mark>,
    /// The revision table in the top right corner.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<Revision>,
    /// Views moved by hand: where their centre is on the sheet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placed: Vec<(ViewKind, [f64; 2])>,
    /// Standard views left off the sheet (the front view stays).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omit: Vec<ViewKind>,
    /// What dimensions are written in: mm, cm, m, in or ft.
    #[serde(default = "mm")]
    pub unit: String,
    /// Most decimal places in a dimension.
    #[serde(default = "three")]
    pub decimals: u8,
    /// The columns of the parts list; none for the usual ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Column>,
    /// Numbers have a decimal comma: sizes, hole tables, masses and scales, not what the user typed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub comma: bool,
    /// Centre lines through round features, and marks at the centres of those seen end on.
    #[serde(default)]
    pub centres: bool,
    /// With them, a circle through equal holes that stand evenly round one centre.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bolt_circles: bool,
    /// The round features, worked out from the model each time.
    #[serde(skip)]
    pub rounds: Vec<sheet::Round>,
    /// The holes a hole table lists, worked out from the model each time.
    #[serde(skip)]
    pub holes: Vec<sheet::Hole>,
}

impl Spec {
    /// Width and height of the sheet in mm.
    pub fn size(&self) -> DVec2 {
        let s = self.sheet.mm();
        if self.portrait { DVec2::new(s.y, s.x) } else { s }
    }
}

fn mm() -> String {
    "mm".into()
}

fn three() -> u8 {
    3
}

/// The millimetres in a unit a drawing can be written in.
pub fn unit_mm(unit: &str) -> Option<f64> {
    Some(match unit {
        "mm" => 1.0,
        "cm" => 10.0,
        "m" => 1000.0,
        "in" => 25.4,
        "ft" => 304.8,
        _ => return None,
    })
}

/// A row of the revision table.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub rev: String,
    pub what: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub by: String,
}

/// What comes after a revision: numbers count on, and letters go from Z to AA. I, O and Q,
/// which are read as something else, are left out. Nothing for what is neither.
pub fn next_rev(last: Option<&str>) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHJKLMNPRSTUVWXYZ";
    let Some(last) = last.map(|l| l.trim().to_ascii_uppercase()) else { return "A".into() };
    if let Ok(n) = last.parse::<u32>() {
        return n.checked_add(1).map(|n| format!("{n:0w$}", w = last.len())).unwrap_or_default();
    }
    if last.is_empty() || !last.bytes().all(|b| b.is_ascii_uppercase()) {
        return String::new();
    }
    let mut all = last.into_bytes();
    for i in (0..all.len()).rev() {
        if let Some(n) = LETTERS.iter().find(|l| **l > all[i]) {
            all[i] = *n;
            return String::from_utf8(all).unwrap_or_default();
        }
        all[i] = b'A';
    }
    all.insert(0, b'A');
    String::from_utf8(all).unwrap_or_default()
}

/// A drawing annotation with a leader to a model point in one view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Annotation {
    pub view: ViewKind,
    /// The model point the leader points at.
    pub at: glam::DVec3,
    /// Where the symbol sits from that point, in sheet mm (zero: 12 mm up and right).
    #[serde(default)]
    pub offset: [f64; 2],
    pub kind: AnnotationKind,
}

/// Geometric characteristics (ASME Y14.5 / ISO 1101).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Characteristic {
    Straightness,
    Flatness,
    Circularity,
    Cylindricity,
    ProfileOfLine,
    ProfileOfSurface,
    Angularity,
    Perpendicularity,
    Parallelism,
    Position,
    Concentricity,
    Symmetry,
    CircularRunout,
    TotalRunout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaterialCondition {
    Mmc,
    Lmc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Removal {
    /// Any process.
    Any,
    /// Material removal required (bar over the symbol).
    Required,
    /// Material removal prohibited (circle in the symbol).
    Prohibited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WeldKind {
    Fillet,
    SquareGroove,
    VGroove,
    BevelGroove,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnnotationKind {
    /// A feature control frame: symbol, tolerance (with Ø for a diametral zone and an
    /// optional material condition), then datum references.
    FeatureControl { characteristic: Characteristic, tolerance: String, #[serde(default)] diameter: bool, #[serde(default)] condition: Option<MaterialCondition>, #[serde(default)] datums: Vec<String> },
    /// A datum feature symbol: a filled triangle on the feature, the letter in a box.
    Datum { letter: String },
    /// Surface texture: the check symbol with its roughness (e.g. "Ra 1.6").
    SurfaceTexture { roughness: String, removal: Removal },
    /// A weld symbol: reference line, arrow, the weld on the arrow side, the other side, or both.
    Weld { kind: WeldKind, size: String, #[serde(default)] arrow_side: bool, #[serde(default)] other_side: bool, #[serde(default)] all_around: bool },
    Note { text: String },
    /// What a revision changed is here: its letter in a circle, without a leader.
    Revision { rev: String },
    /// A table of one's own: rows of cells, the first row its heading.
    Table { rows: Vec<Vec<String>> },
    /// A table of the round holes that open toward its view, worked out from the model each
    /// time, with where each is from the corner or centre it stands on.
    Holes,
}

/// The most rows and columns a table may have.
pub const TABLE: (usize, usize) = (60, 12);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartRow {
    pub item: u32,
    pub name: String,
    pub material: String,
    pub qty: u32,
    /// Mass of one, in grams.
    pub mass_g: Option<f64>,
    /// Whether that is not exact.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub about: bool,
    /// More about it, each a column of the list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<(String, String)>,
}

/// A column of the parts list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Column {
    Item,
    Name,
    Material,
    Quantity,
    Mass,
    /// A property of the parts, by its name in any case.
    Property(String),
}

impl Column {
    pub const OWN: [Column; 5] = [Column::Item, Column::Name, Column::Material, Column::Quantity, Column::Mass];

    pub fn heading(&self) -> String {
        match self {
            Column::Item => "ITEM".into(),
            Column::Name => "NAME".into(),
            Column::Material => "MATERIAL".into(),
            Column::Quantity => "QTY".into(),
            Column::Mass => "MASS g".into(),
            Column::Property(n) => n.to_uppercase(),
        }
    }

    /// Whether both are the same column; properties are told apart as in a parts list.
    pub fn same(&self, o: &Column) -> bool {
        match (self, o) {
            (Column::Property(a), Column::Property(b)) => a.to_lowercase() == b.to_lowercase(),
            _ => self == o,
        }
    }

    fn cell(&self, spec: &Spec, p: &PartRow) -> String {
        match self {
            Column::Item => p.item.to_string(),
            Column::Name => p.name.clone(),
            Column::Material => p.material.clone(),
            Column::Quantity => p.qty.to_string(),
            Column::Mass => p.mass_g.map(|m| pointed(spec, &format!("{}{m:.1}", if p.about { "about " } else { "" }))).unwrap_or_default(),
            Column::Property(n) => property(&p.properties, n).to_string(),
        }
    }
}

/// The most columns a parts list may have.
pub const COLUMNS: usize = Column::OWN.len() + PROPERTY_COLUMNS;

/// The columns of the parts list from left to right: those chosen, or item, name, material,
/// the first properties, quantity and mass.
pub fn columns(chosen: &[Column], parts: &[PartRow]) -> Vec<Column> {
    if !chosen.is_empty() {
        return chosen.to_vec();
    }
    let mut all = Column::OWN.to_vec();
    let more = property_names(parts.iter().map(|p| &p.properties[..]));
    all.splice(3..3, more.into_iter().take(PROPERTY_COLUMNS).map(|n| Column::Property(n.into())));
    all
}

/// How many of `rows` rows of a parts list a sheet takes that has nothing but the list.
pub fn rows_alone(spec: &Spec, rows: usize) -> usize {
    // how high a row is does not hang on what it says
    let row = PartRow { item: 0, name: String::new(), material: String::new(), qty: 0, mass_g: None, about: false, properties: vec![] };
    let mut sheet = Spec { list_alone: true, ..spec.clone() };
    let mut takes = |n: usize| {
        sheet.parts.resize(n, row.clone());
        !Tables::ways(&sheet).is_empty()
    };
    // of rows a millimetre high there would be so many
    let (mut lo, mut hi) = (0, rows.min(spec.size().x as usize / TITLE_W as usize * spec.size().y as usize) + 1);
    while hi - lo > 1 {
        let n = (lo + hi) / 2;
        if takes(n) { lo = n } else { hi = n }
    }
    lo
}

/// How wide each column is; together as wide as the title block.
fn column_widths(chosen: &[Column], columns: &[Column]) -> Vec<f64> {
    if chosen.is_empty() && columns.len() == Column::OWN.len() {
        return vec![14.0, 62.0, 50.0, 14.0, 30.0];
    }
    // figures need so much, and words share what is left, a name half as much again
    let fixed = |c: &Column| match c { Column::Item | Column::Quantity => 11.0, Column::Mass => 22.0, _ => 0.0 };
    let share = |c: &Column| match c { Column::Name => 1.5, Column::Material | Column::Property(_) => 1.0, _ => 0.0 };
    let (figures, shares) = (columns.iter().map(fixed).sum::<f64>(), columns.iter().map(share).sum::<f64>());
    columns.iter().map(|c| if shares == 0.0 { fixed(c) * TITLE_W / figures } else { fixed(c) + share(c) * ((TITLE_W - figures) / shares) }).collect()
}

/// The most columns of properties a parts list has unless they are chosen.
pub const PROPERTY_COLUMNS: usize = 4;

/// The names of the properties parts have, each once, in the order they come.
pub fn property_names<'a>(rows: impl Iterator<Item = &'a [(String, String)]>) -> Vec<&'a str> {
    let mut names: Vec<&str> = Vec::new();
    for (n, _) in rows.flatten() {
        if !names.iter().any(|x| x.to_lowercase() == n.to_lowercase()) {
            names.push(n);
        }
    }
    names
}

/// What a part has under a property's name, whatever the case it was typed in.
pub fn property<'a>(of: &'a [(String, String)], name: &str) -> &'a str {
    of.iter().find(|(x, _)| x.to_lowercase() == name.to_lowercase()).map_or("", |p| &p.1)
}

fn iso() -> ViewKind {
    ViewKind::Iso
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Balloon {
    /// Its place in the list it is from.
    #[serde(default)]
    pub id: usize,
    pub item: u32,
    #[serde(default = "iso")]
    pub view: ViewKind,
    /// The model point the leader points at.
    pub at: glam::DVec3,
    /// From there to its middle, in sheet mm; outward from the view when not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f64; 2]>,
}

impl ViewKind {
    /// Where a model point lands in this view's own 2D coordinates (as the projected curves).
    pub fn project(self, p: glam::DVec3) -> DVec2 {
        let (eye, up) = self.camera();
        let eye = eye.normalize();
        let right = up.cross(eye).normalize();
        let y = eye.cross(right);
        DVec2::new(p.dot(right), p.dot(y))
    }
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            sheet: SheetSize::A3,
            portrait: false,
            projection: Projection::ThirdAngle,
            standard: Standard::Plain,
            scale: None,
            show_hidden: true,
            dimensions: true,
            title: "Untitled".into(),
            drawn_by: String::new(),
            date: String::new(),
            parts: Vec::new(),
            balloons: Vec::new(),
            company: String::new(),
            logo: None,
            fields: vec![],
            number: String::new(),
            general: String::new(),
            annotations: Vec::new(),
            marks: Vec::new(),
            revisions: Vec::new(),
            explode: 0.0,
            list_alone: false,
            sections: Vec::new(),
            named: Vec::new(),
            details: Vec::new(),
            breaks: vec![],
            dims: Vec::new(),
            placed: Vec::new(),
            omit: Vec::new(),
            unit: mm(),
            decimals: 3,
            columns: vec![],
            comma: false,
            centres: true,
            bolt_circles: false,
            rounds: Vec::new(),
            holes: Vec::new(),
        }
    }
}

/// Whose text heights, arrowheads and line widths a sheet has, and how its sizes are written.
///
/// ISO: widths of ISO 128-24:2014 table 2, group 0.5; heights from the series of ISO 3098-0:1997
/// 5.3; sizes above their line, read from the bottom or the right, ISO 129-1:2018 4.1.1 and
/// ISO 129:1985 figure 17.
/// ASME: Y14.2M-1992 (R1998) as told by Planchard, Drawing and Detailing with SolidWorks 2012
/// (SDC), pages 5-20 to 5-22: lines of 0.3 and 0.6 mm, arrowheads three times as long as wide,
/// letters of 3 mm or more and those of sections 6 mm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Standard {
    /// As sheets were before there was a choice.
    #[default]
    Plain,
    Iso,
    Asme,
}

impl Standard {
    fn is_plain(&self) -> bool {
        *self == Standard::Plain
    }
    /// The height of words drawn `h` high on a plain sheet.
    fn height(self, h: f64) -> f64 {
        match self {
            Standard::Plain => h,
            Standard::Iso => [1.8, 2.5, 3.5, 5.0, 7.0].into_iter().min_by(|a, b| (a - h).abs().total_cmp(&(b - h).abs())).unwrap_or(h),
            Standard::Asme => h.max(3.0),
        }
    }
    /// The height of the letters of sections and details and of the names under views.
    fn letters(self) -> f64 {
        if self == Standard::Asme { 6.0 } else { 3.5 }
    }
    /// Half an arrowhead's width, for a length of one.
    fn arrow(self) -> f64 {
        if self == Standard::Asme { 1.0 / 6.0 } else { 0.24 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pen {
    /// Visible outlines, 0.5 mm; 0.6 by ASME.
    Visible,
    /// Hidden lines, 0.25 mm dashed; this and the next two 0.3 by ASME.
    Hidden,
    /// Dimensions, leaders, hatching, 0.25 mm.
    Thin,
    /// Centre lines, 0.25 mm; their dashes are drawn one by one.
    Centre,
    /// Sheet border and title block, 0.7 mm.
    Frame,
}

impl Pen {
    pub fn width(self, standard: Standard) -> f64 {
        match self {
            Pen::Visible if standard == Standard::Asme => 0.6,
            Pen::Hidden | Pen::Thin | Pen::Centre if standard == Standard::Asme => 0.3,
            Pen::Visible => 0.5,
            Pen::Hidden | Pen::Thin | Pen::Centre => 0.25,
            Pen::Frame => 0.7,
        }
    }
    pub fn layer(self) -> &'static str {
        match self {
            Pen::Visible => "VISIBLE",
            Pen::Hidden => "HIDDEN",
            Pen::Thin => "DIMENSION",
            Pen::Centre => "CENTER",
            Pen::Frame => "FRAME",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Line { pts: Vec<DVec2>, pen: Pen },
    /// A filled triangle (arrowheads).
    Fill { pts: Vec<DVec2> },
    /// A picture between two corners. A DXF cannot hold one.
    Image { lo: DVec2, hi: DVec2, logo: Logo },
    /// `turn`: how far its line is turned to the left, in radians.
    Text { at: DVec2, height: f64, text: String, anchor: Anchor, turn: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub size: DVec2,
    pub scale: f64,
    pub standard: Standard,
    pub items: Vec<Item>,
    /// Where each view lies.
    pub views: Vec<Placed>,
    /// Where the text of each placed dimension is.
    pub dims: Vec<sheet::DimBox>,
    /// Where each placed symbol or note is.
    pub marks: Vec<sheet::DimBox>,
    /// Where the balloons are, by the place each has in its list.
    pub balloons: Vec<sheet::DimBox>,
}

fn circle(c: DVec2, r: f64, a0: f64, a1: f64, n: usize) -> Vec<DVec2> {
    (0..=n).map(|i| c + DVec2::from_angle(a0 + (a1 - a0) * i as f64 / n as f64) * r).collect()
}

fn arrowhead(items: &mut Vec<Item>, standard: Standard, tip: DVec2, from: DVec2) {
    arrowhead_sized(items, tip, from, 2.5, standard.arrow());
}

fn arrowhead_sized(items: &mut Vec<Item>, tip: DVec2, from: DVec2, len: f64, half: f64) {
    let d = (tip - from).normalize_or(DVec2::X);
    let n = d.perp();
    items.push(Item::Fill { pts: vec![tip, tip - d * len + n * len * half, tip - d * len - n * len * half] });
}

/// The characteristic's symbol drawn in lines in a cell centred on `c` (half-size `h`).
pub fn characteristic_symbol(ch: Characteristic, c: DVec2, h: f64) -> Vec<Item> {
    use std::f64::consts::{PI, TAU};
    let l = |pts: Vec<DVec2>| Item::Line { pts, pen: Pen::Thin };
    let v = |x: f64, y: f64| c + DVec2::new(x, y) * h;
    let mut o = Vec::new();
    match ch {
        Characteristic::Straightness => o.push(l(vec![v(-0.9, 0.0), v(0.9, 0.0)])),
        Characteristic::Flatness => o.push(l(vec![v(-0.9, -0.45), v(0.5, -0.45), v(0.9, 0.45), v(-0.5, 0.45), v(-0.9, -0.45)])),
        Characteristic::Circularity => o.push(l(circle(c, 0.75 * h, 0.0, TAU, 32))),
        Characteristic::Cylindricity => {
            o.push(l(circle(c, 0.55 * h, 0.0, TAU, 32)));
            o.push(l(vec![v(-0.85, -0.75), v(-0.15, 0.75)]));
            o.push(l(vec![v(0.15, -0.75), v(0.85, 0.75)]));
        }
        Characteristic::ProfileOfLine => o.push(l(circle(v(0.0, -0.4), 0.8 * h, 0.0, PI, 24))),
        Characteristic::ProfileOfSurface => {
            let mut p = circle(v(0.0, -0.4), 0.8 * h, 0.0, PI, 24);
            p.push(p[0]);
            o.push(l(p));
        }
        Characteristic::Angularity => o.push(l(vec![v(0.9, -0.7), v(-0.9, -0.7), v(0.7, 0.45)])),
        Characteristic::Perpendicularity => {
            o.push(l(vec![v(-0.9, -0.75), v(0.9, -0.75)]));
            o.push(l(vec![v(0.0, -0.75), v(0.0, 0.85)]));
        }
        Characteristic::Parallelism => {
            o.push(l(vec![v(-0.75, -0.75), v(-0.15, 0.75)]));
            o.push(l(vec![v(0.15, -0.75), v(0.75, 0.75)]));
        }
        Characteristic::Position => {
            o.push(l(circle(c, 0.55 * h, 0.0, TAU, 32)));
            o.push(l(vec![v(-0.9, 0.0), v(0.9, 0.0)]));
            o.push(l(vec![v(0.0, -0.9), v(0.0, 0.9)]));
        }
        Characteristic::Concentricity => {
            o.push(l(circle(c, 0.4 * h, 0.0, TAU, 24)));
            o.push(l(circle(c, 0.8 * h, 0.0, TAU, 32)));
        }
        Characteristic::Symmetry => {
            o.push(l(vec![v(-0.9, 0.0), v(0.9, 0.0)]));
            o.push(l(vec![v(-0.55, 0.45), v(0.55, 0.45)]));
            o.push(l(vec![v(-0.55, -0.45), v(0.55, -0.45)]));
        }
        Characteristic::CircularRunout => {
            o.push(l(vec![v(-0.5, -0.8), v(0.35, 0.65)]));
            arrowhead_sized(&mut o, v(0.5, 0.9), v(-0.5, -0.8), 0.5 * h, 0.24);
        }
        Characteristic::TotalRunout => {
            o.push(l(vec![v(-0.9, -0.8), v(0.5, -0.8)]));
            o.push(l(vec![v(-0.9, -0.8), v(-0.45, 0.55)]));
            o.push(l(vec![v(0.1, -0.8), v(0.55, 0.55)]));
            arrowhead_sized(&mut o, v(-0.35, 0.85), v(-0.9, -0.8), 0.5 * h, 0.24);
            arrowhead_sized(&mut o, v(0.65, 0.85), v(0.1, -0.8), 0.5 * h, 0.24);
        }
    }
    o
}

/// Draws an annotation with its leader from the model point `at` to `to`.
/// Lines of a note standing on `at`, the last one lowest.
fn note_lines(items: &mut Vec<Item>, at: DVec2, text: &str) {
    for (i, l) in text.lines().rev().enumerate() {
        items.push(Item::Text { at: at + DVec2::new(0.0, i as f64 * 5.0), height: 3.5, text: l.into(), anchor: Anchor::Start, turn: 0.0 });
    }
}

/// A table hanging down from its top left corner, each column as wide as its longest words.
fn table_lines(items: &mut Vec<Item>, at: DVec2, rows: &[Vec<String>]) {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let wide = |c: usize| rows.iter().filter_map(|r| r.get(c)).map(|t| t.chars().count()).max().unwrap_or(0);
    let mut x = vec![at.x];
    for c in 0..cols {
        x.push(x[c] + (wide(c) as f64 * 3.0 * 0.6 + 3.0).max(10.0));
    }
    let y = |r: usize| at.y - ROW * r as f64;
    let (right, low) = (x[cols], y(rows.len()));
    for r in 1..rows.len() {
        items.push(Item::Line { pts: vec![DVec2::new(at.x, y(r)), DVec2::new(right, y(r))], pen: if r == 1 { Pen::Frame } else { Pen::Thin } });
    }
    for x in &x[1..cols.max(1)] {
        items.push(Item::Line { pts: vec![DVec2::new(*x, low), DVec2::new(*x, at.y)], pen: Pen::Thin });
    }
    items.push(Item::Line { pts: vec![at, DVec2::new(right, at.y), DVec2::new(right, low), DVec2::new(at.x, low), at], pen: Pen::Frame });
    for (r, cells) in rows.iter().enumerate() {
        for (c, t) in cells.iter().enumerate().filter(|(_, t)| !t.is_empty()) {
            items.push(Item::Text { at: DVec2::new(x[c] + 1.5, y(r + 1) + 1.8), height: 3.0, text: t.clone(), anchor: Anchor::Start, turn: 0.0 });
        }
    }
}

/// A revision's letter in a circle about `c`, as large as it needs.
fn revision_mark(items: &mut Vec<Item>, c: DVec2, rev: &str) {
    const TH: f64 = 3.5;
    let rad = (rev.chars().count() as f64 * TH * 0.3 + 1.0).max(TH);
    items.push(Item::Line { pts: circle(c, rad, 0.0, std::f64::consts::TAU, 32), pen: Pen::Thin });
    items.push(Item::Text { at: c - DVec2::new(0.0, TH * 0.36), height: TH, text: rev.into(), anchor: Anchor::Middle, turn: 0.0 });
}

/// `left`: a frame or words begin at `to` and go to the left from there, else to the right.
fn annotate(items: &mut Vec<Item>, standard: Standard, at: DVec2, to: DVec2, left: bool, kind: &AnnotationKind) {
    const TH: f64 = 3.5; // text height
    const CW: f64 = TH * 0.6; // about a character's width
    let thin = |pts: Vec<DVec2>| Item::Line { pts, pen: Pen::Thin };
    let rect = |lo: DVec2, hi: DVec2| thin(vec![lo, DVec2::new(hi.x, lo.y), hi, DVec2::new(lo.x, hi.y), lo]);
    let text = |at: DVec2, s: String, anchor: Anchor| Item::Text { at, height: TH, text: s, anchor, turn: 0.0 };
    match kind {
        AnnotationKind::FeatureControl { characteristic, tolerance, diameter, condition, datums } => {
            let hgt = 7.0;
            let tol = format!("{}{}", if *diameter { "Ø" } else { "" }, tolerance);
            let tol_w = tol.chars().count() as f64 * CW + 3.0 + if condition.is_some() { 5.0 } else { 0.0 };
            let mut widths = vec![hgt, tol_w];
            widths.extend(datums.iter().map(|d| (d.chars().count() as f64 * CW + 3.0).max(hgt)));
            let total: f64 = widths.iter().sum();
            let lo = DVec2::new(if left { to.x - total } else { to.x }, to.y - hgt / 2.0);
            items.push(rect(lo, lo + DVec2::new(total, hgt)));
            let mut x = lo.x;
            for w in &widths[..widths.len() - 1] {
                x += w;
                items.push(thin(vec![DVec2::new(x, lo.y), DVec2::new(x, lo.y + hgt)]));
            }
            items.extend(characteristic_symbol(*characteristic, lo + DVec2::splat(hgt / 2.0), hgt * 0.35));
            let ty = lo.y + hgt / 2.0 - TH * 0.35;
            items.push(text(DVec2::new(lo.x + hgt + 1.5, ty), tol.clone(), Anchor::Start));
            if let Some(m) = condition {
                let c = DVec2::new(lo.x + hgt + tol_w - 3.5, lo.y + hgt / 2.0);
                items.push(thin(circle(c, 2.1, 0.0, std::f64::consts::TAU, 24)));
                items.push(Item::Text { at: c - DVec2::new(0.0, 1.0), height: 2.6, text: if *m == MaterialCondition::Mmc { "M".into() } else { "L".into() }, anchor: Anchor::Middle, turn: 0.0 });
            }
            let mut x = lo.x + hgt + tol_w;
            for (d, w) in datums.iter().zip(&widths[2..]) {
                items.push(text(DVec2::new(x + w / 2.0, ty), d.clone(), Anchor::Middle));
                x += w;
            }
            // leader from the frame's near end to the feature
            items.push(thin(vec![DVec2::new(to.x, to.y), at]));
            arrowhead(items, standard, at, to);
        }
        AnnotationKind::Datum { letter } => {
            let s = 7.0;
            let lo = to - DVec2::new(s / 2.0, 0.0);
            items.push(rect(lo, lo + DVec2::splat(s)));
            items.push(text(DVec2::new(to.x, lo.y + s / 2.0 - TH * 0.35), letter.clone(), Anchor::Middle));
            items.push(thin(vec![to, at]));
            // the filled datum triangle standing on the feature
            let d = (to - at).normalize_or(DVec2::Y);
            let n = d.perp();
            items.push(Item::Fill { pts: vec![at + n * 1.8, at - n * 1.8, at + d * 3.0] });
        }
        AnnotationKind::SurfaceTexture { roughness, removal } => {
            // the symbol's point sits on the leader's end; short leg 60° left, long leg 60° right
            let p = to;
            let short = p + DVec2::new(-2.5, 4.33);
            let long = p + DVec2::new(5.0, 8.66);
            items.push(thin(vec![short, p, long]));
            match removal {
                Removal::Any => {}
                Removal::Required => items.push(thin(vec![short, DVec2::new(p.x + 2.5, short.y)])),
                Removal::Prohibited => items.push(thin(circle(p + DVec2::new(0.0, 1.9), 1.4, 0.0, std::f64::consts::TAU, 20))),
            }
            items.push(thin(vec![long, long + DVec2::new(roughness.chars().count() as f64 * CW + 2.0, 0.0)]));
            items.push(text(long + DVec2::new(1.0, 1.0), roughness.clone(), Anchor::Start));
            items.push(thin(vec![p, at]));
            arrowhead(items, standard, at, p);
        }
        AnnotationKind::Weld { kind, size, arrow_side, other_side, all_around } => {
            let len = 24.0;
            items.push(thin(vec![to, to + DVec2::new(len, 0.0)]));
            // tail
            items.push(thin(vec![to + DVec2::new(len, 0.0), to + DVec2::new(len + 3.0, 3.0)]));
            items.push(thin(vec![to + DVec2::new(len, 0.0), to + DVec2::new(len + 3.0, -3.0)]));
            items.push(thin(vec![to, at]));
            arrowhead(items, standard, at, to);
            if *all_around {
                items.push(thin(circle(to, 1.6, 0.0, std::f64::consts::TAU, 20)));
            }
            let sides: Vec<f64> = [(*arrow_side || !*other_side, -1.0), (*other_side, 1.0)].iter().filter(|(on, _)| *on).map(|(_, s)| *s).collect();
            let cx = to.x + 10.0;
            for sd in sides {
                let y = to.y;
                let q = |dx: f64, dy: f64| DVec2::new(cx + dx, y + dy * sd);
                match kind {
                    WeldKind::Fillet => items.push(thin(vec![q(0.0, 0.0), q(0.0, 4.0), q(4.0, 0.0)])),
                    WeldKind::SquareGroove => {
                        items.push(thin(vec![q(0.0, 0.0), q(0.0, 4.0)]));
                        items.push(thin(vec![q(2.0, 0.0), q(2.0, 4.0)]));
                    }
                    WeldKind::VGroove => items.push(thin(vec![q(-2.3, 4.0), q(0.0, 0.0), q(2.3, 4.0)])),
                    WeldKind::BevelGroove => items.push(thin(vec![q(0.0, 4.0), q(0.0, 0.0), q(4.0, 4.0)])),
                }
                if !size.is_empty() {
                    items.push(text(DVec2::new(cx - 1.5, y + if sd < 0.0 { -1.6 - TH } else { 1.2 }), size.clone(), Anchor::End));
                }
            }
        }
        AnnotationKind::Revision { rev } => revision_mark(items, to, rev),
        AnnotationKind::Table { rows } => table_lines(items, to, rows),
        // its rows are known only with the model: the heading stands for it until then
        AnnotationKind::Holes => table_lines(items, to, &[sheet::HOLES.map(String::from).to_vec()]),
        AnnotationKind::Note { text: t } => {
            items.push(thin(vec![to, at]));
            arrowhead(items, standard, at, to);
            let w = t.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f64 * CW + 2.0;
            let x = if left { to.x - w } else { to.x };
            items.push(thin(vec![DVec2::new(x, to.y), DVec2::new(x + w, to.y)]));
            note_lines(items, DVec2::new(x + 1.0, to.y + 1.0), t);
        }
    }
}

/// Standard drawing scales, largest first.
pub const SCALES: [f64; 17] = [10.0, 5.0, 4.0, 2.0, 1.0, 0.5, 0.4, 0.25, 0.2, 0.1, 0.05, 0.04, 0.025, 0.02, 0.01, 0.005, 0.002];

pub fn scale_label(k: f64) -> String {
    if k >= 1.0 {
        format!("{}:1", trim(k))
    } else {
        format!("1:{}", trim(1.0 / k))
    }
}

fn trim(v: f64) -> String {
    trim_to(v, 3)
}

/// A number with at most this many places, without trailing zeros.
/// The points between two figures as the sheet has them.
pub(crate) fn pointed(spec: &Spec, text: &str) -> String {
    if !spec.comma {
        return text.into();
    }
    let c: Vec<char> = text.chars().collect();
    let figure = |i: Option<usize>| i.and_then(|i| c.get(i)).is_some_and(char::is_ascii_digit);
    c.iter().enumerate().map(|(i, x)| if *x == '.' && figure(i.checked_sub(1)) && figure(Some(i + 1)) { ',' } else { *x }).collect()
}

pub(crate) fn trim_to(v: f64, places: u8) -> String {
    let s = format!("{v:.*}", places.min(9) as usize);
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

fn bounds(curves: &[ViewCurve]) -> Option<(DVec2, DVec2)> {
    let mut it = curves.iter().flat_map(|c| c.points.iter().copied());
    let first = it.next()?;
    Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

const MARGIN: f64 = 10.0;
const TITLE_ROW: f64 = 32.0 / 3.0;

/// Where the title block's rows start, from its foot up, and its top: three rows, then the
/// general tolerance, the user's own and the owner where filled in. A logo takes two.
fn title_rows(spec: &Spec) -> Vec<f64> {
    let logo = spec.logo.as_ref().is_some_and(|l| !l.is_empty());
    let owner = logo || !(spec.company.is_empty() && spec.number.is_empty());
    let rows = 3 + usize::from(!spec.general.is_empty()) + spec.fields.len().div_ceil(2) + usize::from(owner);
    let mut at: Vec<f64> = (0..=rows).map(|i| TITLE_ROW * i as f64).collect();
    if logo {
        at[rows] += TITLE_ROW;
    }
    at
}

fn title_h(spec: &Spec) -> f64 {
    title_rows(spec).last().copied().unwrap_or(0.0)
}

/// Text cut to a width with an ellipsis, at about 0.6 of its height a character.
fn fitted(t: &str, width: f64, height: f64) -> String {
    let max = (width / (height * 0.6)) as usize;
    if t.chars().count() > max { t.chars().take(max.saturating_sub(1)).collect::<String>() + "…" } else { t.to_string() }
}
const TITLE_W: f64 = 170.0;
/// The width of the logo's cell.
const LOGO_W: f64 = 46.0;
const GAP: f64 = 25.0;
/// Height of a row of the parts list.
const ROW: f64 = 6.0;
const REV_W: f64 = 140.0;

/// How the parts list and the revisions stand: in how many columns side by side, the first
/// at the right edge, and whether the views keep to the left of them or between them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Tables {
    parts: usize,
    revs: usize,
    pub(crate) aside: bool,
}

type Box2 = (DVec2, DVec2);

impl Tables {
    /// Every way the tables fit inside the frame, the plainest first: one column each.
    pub(crate) fn ways(spec: &Spec) -> Vec<Tables> {
        let inner = spec.size() - 2.0 * MARGIN;
        let most = |rows: usize, w: f64| rows.clamp(1, ((inner.x / w) as usize).max(1));
        let mut all = Vec::new();
        for aside in [false, true] {
            for parts in 1..=most(spec.parts.len(), TITLE_W) {
                for revs in 1..=most(spec.revisions.len(), REV_W) {
                    let t = Tables { parts, revs, aside };
                    let (list, revisions) = (t.parts(spec), t.revisions(spec));
                    // one that stands alone ends above the title block, wherever that is
                    let above = list.iter().all(|c| !spec.list_alone || c.0.0.y >= MARGIN + title_h(spec) - 1e-9);
                    let inside = above && list.iter().all(|c| c.0.1.y <= spec.size().y - MARGIN) && revisions.iter().all(|c| c.0.0.y >= MARGIN);
                    // under the revisions are the title block and the list
                    let block = (DVec2::new(spec.size().x - MARGIN - TITLE_W, MARGIN), DVec2::new(spec.size().x - MARGIN, MARGIN + title_h(spec)));
                    let clear = |a: &Box2| revisions.iter().all(|(b, _)| a.1.x <= b.0.x || b.1.x <= a.0.x || a.1.y <= b.0.y || b.1.y <= a.0.y);
                    if inside && clear(&block) && list.iter().all(|c| clear(&c.0)) {
                        all.push(t);
                    }
                }
            }
        }
        all
    }

    /// One column each and no more than half the height inside the frame, title block
    /// included: too short to be worth another way.
    pub(crate) fn short(spec: &Spec) -> bool {
        let rows = |n: usize| if n == 0 { 0.0 } else { ROW * (n + 1) as f64 };
        title_h(spec) + rows(spec.parts.len()) + rows(spec.revisions.len()) <= (spec.size().y - 2.0 * MARGIN) / 2.0
    }

    /// The columns of the parts list: where each stands, its header included, and its rows.
    pub(crate) fn parts<'a>(&self, spec: &'a Spec) -> Vec<(Box2, &'a [PartRow])> {
        let (x, y) = (spec.size().x - MARGIN, MARGIN + title_h(spec));
        let each = spec.parts.len().div_ceil(self.parts).max(1);
        if spec.list_alone {
            // from the left, under the revisions
            let top = self.revisions(spec).iter().map(|c| c.0.0.y).fold(spec.size().y - MARGIN, f64::min);
            return spec.parts.chunks(each).enumerate().map(|(i, c)| {
                let x = MARGIN + TITLE_W * i as f64;
                ((DVec2::new(x, top - ROW * (c.len() + 1) as f64), DVec2::new(x + TITLE_W, top)), c)
            }).collect();
        }
        spec.parts.chunks(each).enumerate().map(|(i, c)| {
            let x = x - TITLE_W * i as f64;
            ((DVec2::new(x - TITLE_W, y), DVec2::new(x, y + ROW * (c.len() + 1) as f64)), c)
        }).collect()
    }

    /// The columns of the revisions, hanging from the top.
    pub(crate) fn revisions<'a>(&self, spec: &'a Spec) -> Vec<(Box2, &'a [Revision])> {
        let hi = spec.size() - MARGIN;
        let each = spec.revisions.len().div_ceil(self.revs).max(1);
        spec.revisions.chunks(each).enumerate().map(|(i, c)| {
            let x = hi.x - REV_W * i as f64;
            ((DVec2::new(x - REV_W, hi.y - ROW * (c.len() + 1) as f64), DVec2::new(x, hi.y)), c)
        }).collect()
    }

    /// Where the title block and the tables stand.
    pub(crate) fn boxes(&self, spec: &Spec) -> Vec<Box2> {
        let x = spec.size().x - MARGIN;
        let title = (DVec2::new(x - TITLE_W, MARGIN), DVec2::new(x, MARGIN + title_h(spec)));
        [title].into_iter().chain(self.parts(spec).into_iter().map(|c| c.0)).chain(self.revisions(spec).into_iter().map(|c| c.0)).collect()
    }

    /// What is left for the views, inside the frame.
    pub(crate) fn free(&self, spec: &Spec) -> Box2 {
        let (mut lo, mut hi) = (DVec2::splat(MARGIN), spec.size() - MARGIN);
        if self.aside {
            hi.x = self.boxes(spec).iter().map(|b| b.0.x).fold(hi.x, f64::min);
        } else {
            lo.y = self.parts(spec).iter().map(|c| c.0.1.y).fold(MARGIN + title_h(spec), f64::max);
            hi.y = self.revisions(spec).iter().map(|c| c.0.0.y).fold(hi.y, f64::min);
        }
        (lo, hi)
    }
}

/// Lays out views (model-space curves, mm) on the sheet.
pub fn layout(views: &[(ViewKind, Vec<ViewCurve>)], spec: &Spec) -> Result<Page, String> {
    let views: Vec<ViewData> = views.iter().map(|(kind, curves)| ViewData { kind: *kind, curves: curves.clone(), cut: vec![] }).collect();
    Ok(sheet::compose(&views, spec)?.0)
}

/// The sheet's border, title block and parts list.
fn frame(spec: &Spec, k: f64, tables: &Tables) -> Vec<Item> {
    let size = spec.size();
    let mut items = Vec::new();
    // frame and title block
    let rect = |lo: DVec2, hi: DVec2, pen: Pen| Item::Line { pts: vec![lo, DVec2::new(hi.x, lo.y), hi, DVec2::new(lo.x, hi.y), lo], pen };
    items.push(rect(DVec2::splat(MARGIN), size - DVec2::splat(MARGIN), Pen::Frame));
    let tb_lo = DVec2::new(size.x - MARGIN - TITLE_W, MARGIN);
    let tb_hi = DVec2::new(size.x - MARGIN, MARGIN + title_h(spec));
    items.push(rect(tb_lo, tb_hi, Pen::Frame));
    let row = TITLE_ROW;
    let rows = title_rows(spec);
    for y in &rows[1..rows.len() - 1] {
        let y = MARGIN + y;
        items.push(Item::Line { pts: vec![DVec2::new(tb_lo.x, y), DVec2::new(tb_hi.x, y)], pen: Pen::Thin });
    }
    let split = tb_lo.x + TITLE_W * 0.6;
    items.push(Item::Line { pts: vec![DVec2::new(split, MARGIN), DVec2::new(split, MARGIN + 2.0 * row)], pen: Pen::Thin });
    let text = |items: &mut Vec<Item>, at: DVec2, h: f64, s: String| items.push(Item::Text { at, height: h, text: s, anchor: Anchor::Start, turn: 0.0 });
    text(&mut items, DVec2::new(tb_lo.x + 3.0, MARGIN + 2.0 * row + 3.0), 5.0, fitted(&spec.title, TITLE_W - 6.0, 5.0));
    text(&mut items, DVec2::new(tb_lo.x + 3.0, MARGIN + row + 3.5), 3.0, format!("DRAWN {}", spec.drawn_by));
    text(&mut items, DVec2::new(tb_lo.x + 3.0, MARGIN + 3.5), 3.0, format!("DATE {}", spec.date));
    text(&mut items, DVec2::new(split + 3.0, MARGIN + row + 3.5), 3.0, if spec.list_alone { "PARTS LIST".into() } else { format!("SCALE {}", pointed(spec, &scale_label(k))) });
    if !spec.list_alone {
        text(&mut items, DVec2::new(split + 3.0, MARGIN + 3.5), 3.0, format!("UNITS {}  {}", spec.unit, match spec.projection {
            Projection::ThirdAngle => "3RD ANGLE",
            Projection::FirstAngle => "1ST ANGLE",
        }));
    }
    let mut y = MARGIN + 3.0 * row;
    if !spec.general.is_empty() {
        text(&mut items, DVec2::new(tb_lo.x + 3.0, y + 3.5), 3.0, format!("TOLERANCES {}", fitted(&spec.general, TITLE_W - 26.0, 3.0)));
        y += row;
    }
    // the first on top
    for pair in spec.fields.chunks(2).rev() {
        items.push(Item::Line { pts: vec![DVec2::new(split, y), DVec2::new(split, y + row)], pen: Pen::Thin });
        for ((name, says), (x, w)) in pair.iter().zip([(tb_lo.x, TITLE_W * 0.6), (split, TITLE_W * 0.4)]) {
            text(&mut items, DVec2::new(x + 3.0, y + 3.5), 3.0, fitted(format!("{name} {says}").trim(), w - 6.0, 3.0));
        }
        y += row;
    }
    let logo = spec.logo.as_ref().filter(|l| !l.is_empty());
    if logo.is_some() || !(spec.company.is_empty() && spec.number.is_empty()) {
        let top = tb_hi.y;
        items.push(Item::Line { pts: vec![DVec2::new(split, y), DVec2::new(split, top)], pen: Pen::Thin });
        let mut x = tb_lo.x;
        if let Some(l) = logo {
            let cell = DVec2::new(LOGO_W, top - y);
            let (w, h) = l.size();
            let size = DVec2::new(f64::from(w), f64::from(h));
            let half = size * ((cell - 3.0) / size).min_element() / 2.0;
            let mid = DVec2::new(x, y) + cell / 2.0;
            items.push(Item::Image { lo: mid - half, hi: mid + half, logo: l.clone() });
            x += LOGO_W;
            items.push(Item::Line { pts: vec![DVec2::new(x, y), DVec2::new(x, top)], pen: Pen::Thin });
            y += row / 2.0;
        }
        text(&mut items, DVec2::new(x + 3.0, y + 3.0), 5.0, fitted(&spec.company, split - x - 6.0, 5.0));
        text(&mut items, DVec2::new(split + 3.0, y + 3.5), 3.0, format!("NO. {}", fitted(&spec.number, TITLE_W * 0.4 - 14.0, 3.0)));
    }
    // revisions: a table hanging from the top right corner, newest lowest
    if !spec.revisions.is_empty() {
        let widths = [12.0, 80.0, 26.0, 22.0];
        for (at, some) in tables.revisions(spec) {
            let (x0, x1, top) = (at.0.x, at.1.x, at.1.y);
            let rows = some.len() + 1;
            let low = top - ROW * rows as f64;
            items.push(rect(DVec2::new(x0, low), DVec2::new(x1, top), Pen::Frame));
            for i in 1..rows {
                let y = top - ROW * i as f64;
                items.push(Item::Line { pts: vec![DVec2::new(x0, y), DVec2::new(x1, y)], pen: Pen::Thin });
            }
            let mut x = x0;
            for (c, w) in widths.into_iter().enumerate() {
                if c > 0 {
                    items.push(Item::Line { pts: vec![DVec2::new(x, low), DVec2::new(x, top)], pen: Pen::Thin });
                }
                for r in 0..rows {
                    let t = match r.checked_sub(1).map(|i| &some[i]) {
                        None => ["REV", "DESCRIPTION", "DATE", "BY"][c],
                        Some(v) => [&v.rev, &v.what, &v.date, &v.by][c],
                    };
                    let max = ((w - 3.0) / (3.0 * 0.6)) as usize;
                    let t = if t.chars().count() > max { t.chars().take(max.saturating_sub(1)).collect::<String>() + "…" } else { t.to_string() };
                    items.push(Item::Text { at: DVec2::new(x + 1.5, top - ROW * (r + 1) as f64 + 1.8), height: 3.0, text: t, anchor: Anchor::Start, turn: 0.0 });
                }
                x += w;
            }
        }
    }
    // the parts list: a table above the title block, header at the bottom, items reading up; one
    // that stands alone has its header at the top
    if !spec.parts.is_empty() {
        let columns = columns(&spec.columns, &spec.parts);
        let widths = column_widths(&spec.columns, &columns);
        for (at, some) in tables.parts(spec) {
            let (x0, y0, x1, top) = (at.0.x, at.0.y, at.1.x, at.1.y);
            items.push(rect(at.0, at.1, Pen::Frame));
            for i in 1..some.len() + 1 {
                let y = y0 + ROW * i as f64;
                items.push(Item::Line { pts: vec![DVec2::new(x0, y), DVec2::new(x1, y)], pen: Pen::Thin });
            }
            let mut x = x0;
            for w in &widths[..widths.len() - 1] {
                x += w;
                items.push(Item::Line { pts: vec![DVec2::new(x, y0), DVec2::new(x, top)], pen: Pen::Thin });
            }
            let row_text = |items: &mut Vec<Item>, r: usize, cells: Vec<String>| {
                let mut x = x0;
                for (c, w) in cells.into_iter().zip(&widths) {
                    // keep text inside its cell: about 0.6 × height per character
                    let max = ((w - 3.0) / (3.0 * 0.6)) as usize;
                    let c = if c.chars().count() > max { c.chars().take(max.saturating_sub(1)).collect::<String>() + "…" } else { c };
                    let y = if spec.list_alone { top - ROW * (r + 1) as f64 } else { y0 + ROW * r as f64 };
                    items.push(Item::Text { at: DVec2::new(x + 1.5, y + 1.8), height: 3.0, text: c, anchor: Anchor::Start, turn: 0.0 });
                    x += w;
                }
            };
            row_text(&mut items, 0, columns.iter().map(Column::heading).collect());
            for (i, p) in some.iter().enumerate() {
                row_text(&mut items, i + 1, columns.iter().map(|c| c.cell(spec, p)).collect());
            }
        }
    }
    items
}

/// A linear dimension between two sheet points along x (`horizontal`) or y, offset by `off`
/// (negative: below / left).
#[allow(clippy::too_many_arguments)]
fn dimension(items: &mut Vec<Item>, standard: Standard, a: DVec2, b: DVec2, off: f64, label: String, horizontal: bool) {
    let n = if horizontal { DVec2::new(0.0, off) } else { DVec2::new(off, 0.0) };
    let (da, db) = (a + n, b + n);
    let gap = n.normalize_or_zero() * 1.5;
    let over = n.normalize_or_zero() * 2.0;
    items.push(Item::Line { pts: vec![a + gap, da + over], pen: Pen::Thin });
    items.push(Item::Line { pts: vec![b + gap, db + over], pen: Pen::Thin });
    let u = (db - da).normalize_or_zero();
    // ISO 129-1:2018 5.3: where space is limited the arrowheads stand outside, reversed; ISO
    // 129:1985 4.4.2 b): and the value above the line's extension beyond one of them
    let long = label.chars().count() as f64 * 3.5 * 0.6;
    let iso = standard == Standard::Iso;
    let (beyond, reversed) = (iso && long + 2.0 > da.distance(db), iso && da.distance(db) <= 7.0);
    let start = if reversed { 4.0 } else { 1.5 };
    let (from, to) = (if reversed { da - u * 6.0 } else { da }, if beyond { db + u * (start + long) } else if reversed { db + u * 6.0 } else { db });
    items.push(Item::Line { pts: vec![from, to], pen: Pen::Thin });
    let w = DVec2::new(-u.y, u.x);
    for (tip, dirn) in [(da, u), (db, -u)] {
        let half = if standard == Standard::Asme { 0.5 } else { 0.8 };
        let dirn = if reversed { -dirn } else { dirn };
        items.push(Item::Fill { pts: vec![tip, tip + dirn * 3.0 + w * half, tip + dirn * 3.0 - w * half] });
    }
    let mid = if beyond { db + u * (start + long / 2.0) } else { (da + db) / 2.0 };
    let at = if horizontal { mid + DVec2::new(0.0, 1.0) } else { mid + DVec2::new(-1.0, 0.0) };
    // ISO: along the line, to be read from the right
    let turn = if !horizontal && standard == Standard::Iso { std::f64::consts::FRAC_PI_2 } else { 0.0 };
    items.push(Item::Text { at, height: 3.5, text: label, anchor: if horizontal || turn != 0.0 { Anchor::Middle } else { Anchor::End }, turn });
}

fn esc_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// SVG with mm units, y flipped so the sheet reads upright.
pub fn to_svg(page: &Page) -> String {
    let (w, h) = (page.size.x, page.size.y);
    let mut o = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">\n<rect width=\"{w}\" height=\"{h}\" fill=\"white\"/>\n<g fill=\"none\" stroke=\"black\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n"
    );
    let y = |v: f64| h - v;
    for it in &page.items {
        match it {
            Item::Line { pts, pen } if pts.len() >= 2 => {
                let d: Vec<String> = pts.iter().map(|p| format!("{:.3},{:.3}", p.x, y(p.y))).collect();
                let dash = if *pen == Pen::Hidden { " stroke-dasharray=\"2,1\"" } else { "" };
                let _ = writeln!(o, "<polyline points=\"{}\" stroke-width=\"{}\"{dash}/>", d.join(" "), pen.width(page.standard));
            }
            Item::Fill { pts } => {
                let d: Vec<String> = pts.iter().map(|p| format!("{:.3},{:.3}", p.x, y(p.y))).collect();
                let _ = writeln!(o, "<polygon points=\"{}\" fill=\"black\" stroke=\"none\"/>", d.join(" "));
            }
            Item::Image { lo, hi, logo } => {
                let _ = writeln!(o, "<image x=\"{:.3}\" y=\"{:.3}\" width=\"{:.3}\" height=\"{:.3}\" href=\"data:image/png;base64,{}\"/>", lo.x, y(hi.y), hi.x - lo.x, hi.y - lo.y, logo.base64());
            }
            Item::Text { at, height, text, anchor, turn } => {
                let a = match anchor {
                    Anchor::Start => "start",
                    Anchor::Middle => "middle",
                    Anchor::End => "end",
                };
                let turned = if *turn == 0.0 { String::new() } else { format!(" transform=\"rotate({:.3} {:.3} {:.3})\"", -turn.to_degrees(), at.x, y(at.y)) };
                let _ = writeln!(
                    o,
                    "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"Arial, Helvetica, sans-serif\" font-size=\"{height}\" text-anchor=\"{a}\" fill=\"black\" stroke=\"none\"{turned}>{}</text>",
                    at.x,
                    y(at.y),
                    esc_xml(text)
                );
            }
            _ => {}
        }
    }
    o += "</g>\n</svg>\n";
    o
}

/// AutoCAD R12 ASCII DXF, mm, layers VISIBLE / HIDDEN (dashed) / CENTER / DIMENSION / FRAME.
pub fn to_dxf(page: &Page) -> String {
    let mut o = String::new();
    let mut g = |code: i32, v: &str| {
        let _ = writeln!(o, "{code:>3}\n{v}");
    };
    g(0, "SECTION");
    g(2, "HEADER");
    g(9, "$ACADVER");
    g(1, "AC1009");
    g(9, "$EXTMIN");
    g(10, "0.0");
    g(20, "0.0");
    g(9, "$EXTMAX");
    g(10, &format!("{:.3}", page.size.x));
    g(20, &format!("{:.3}", page.size.y));
    g(0, "ENDSEC");
    g(0, "SECTION");
    g(2, "TABLES");
    g(0, "TABLE");
    g(2, "LTYPE");
    g(70, "2");
    g(0, "LTYPE");
    g(2, "CONTINUOUS");
    g(70, "0");
    g(3, "Solid line");
    g(72, "65");
    g(73, "0");
    g(40, "0.0");
    g(0, "LTYPE");
    g(2, "DASHED");
    g(70, "0");
    g(3, "__ __ __");
    g(72, "65");
    g(73, "2");
    g(40, "3.0");
    g(49, "2.0");
    g(49, "-1.0");
    g(0, "ENDTAB");
    g(0, "TABLE");
    g(2, "LAYER");
    g(70, "5");
    for (name, lt, col) in [("CENTER", "CONTINUOUS", "1"), ("VISIBLE", "CONTINUOUS", "7"), ("HIDDEN", "DASHED", "8"), ("DIMENSION", "CONTINUOUS", "3"), ("FRAME", "CONTINUOUS", "7")] {
        g(0, "LAYER");
        g(2, name);
        g(70, "0");
        g(62, col);
        g(6, lt);
    }
    g(0, "ENDTAB");
    g(0, "ENDSEC");
    g(0, "SECTION");
    g(2, "ENTITIES");
    for it in &page.items {
        match it {
            Item::Line { pts, pen } => {
                for w in pts.windows(2) {
                    g(0, "LINE");
                    g(8, pen.layer());
                    g(10, &format!("{:.4}", w[0].x));
                    g(20, &format!("{:.4}", w[0].y));
                    g(30, "0.0");
                    g(11, &format!("{:.4}", w[1].x));
                    g(21, &format!("{:.4}", w[1].y));
                    g(31, "0.0");
                }
            }
            Item::Fill { pts } if pts.len() == 3 => {
                g(0, "SOLID");
                g(8, "DIMENSION");
                for (i, p) in [pts[0], pts[1], pts[2], pts[2]].iter().enumerate() {
                    g(10 + i as i32, &format!("{:.4}", p.x));
                    g(20 + i as i32, &format!("{:.4}", p.y));
                    g(30 + i as i32, "0.0");
                }
            }
            Item::Text { at, height, text, anchor, turn } => {
                g(0, "TEXT");
                g(8, "DIMENSION");
                g(10, &format!("{:.4}", at.x));
                g(20, &format!("{:.4}", at.y));
                g(30, "0.0");
                g(40, &format!("{height}"));
                // R12 writes these three as codes
                g(1, &text.replace(['\n', '\r'], " ").replace('Ø', "%%c").replace('°', "%%d").replace('±', "%%p").replace('×', "x"));
                if *turn != 0.0 {
                    g(50, &format!("{:.4}", turn.to_degrees()));
                }
                let h = match anchor {
                    Anchor::Start => 0,
                    Anchor::Middle => 1,
                    Anchor::End => 2,
                };
                if h != 0 {
                    g(72, &h.to_string());
                    g(11, &format!("{:.4}", at.x));
                    g(21, &format!("{:.4}", at.y));
                    g(31, "0.0");
                }
            }
            _ => {}
        }
    }
    g(0, "ENDSEC");
    g(0, "EOF");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64, hidden: bool) -> Vec<ViewCurve> {
        vec![ViewCurve { points: vec![DVec2::ZERO, DVec2::new(w, 0.0), DVec2::new(w, h), DVec2::new(0.0, h), DVec2::ZERO], hidden }]
    }

    fn views() -> Vec<(ViewKind, Vec<ViewCurve>)> {
        vec![
            (ViewKind::Front, rect(100.0, 30.0, false)),
            (ViewKind::Top, [rect(100.0, 60.0, false), rect(10.0, 60.0, true)].concat()),
            (ViewKind::Right, rect(60.0, 30.0, false)),
            (ViewKind::Iso, rect(120.0, 80.0, false)),
        ]
    }

    #[test]
    fn annotations_point_at_their_features() {
        let corner = glam::DVec3::new(100.0, 0.0, 30.0);
        let kinds = vec![
            AnnotationKind::FeatureControl { characteristic: Characteristic::Position, tolerance: "0.05".into(), diameter: true, condition: Some(MaterialCondition::Mmc), datums: vec!["A".into(), "B".into(), "C".into()] },
            AnnotationKind::Datum { letter: "A".into() },
            AnnotationKind::SurfaceTexture { roughness: "Ra 1.6".into(), removal: Removal::Required },
            AnnotationKind::Weld { kind: WeldKind::Fillet, size: "5".into(), arrow_side: true, other_side: true, all_around: true },
            AnnotationKind::Note { text: "BREAK SHARP EDGES".into() },
        ];
        let spec = Spec { annotations: kinds.iter().map(|k| Annotation { view: ViewKind::Front, at: corner, offset: [0.0, 0.0], kind: k.clone() }).collect(), ..Default::default() };
        let page = layout(&views(), &spec).unwrap();
        let plain = layout(&views(), &Spec::default()).unwrap();
        // where the front view's top-right corner landed: its outline is the first visible
        // rectangle 100 model mm wide
        let k = page.scale;
        let outline = page
            .items
            .iter()
            .find_map(|i| match i {
                Item::Line { pts, pen: Pen::Visible } if pts.len() == 5 && ((pts[1].x - pts[0].x) - 100.0 * k).abs() < 1e-9 && ((pts[2].y - pts[1].y) - 30.0 * k).abs() < 1e-9 => Some(pts.clone()),
                _ => None,
            })
            .unwrap();
        let tip = outline[2];
        // every annotation's leader reaches the corner: an arrowhead or datum triangle there
        let fills_at_tip = page.items.iter().filter(|i| matches!(i, Item::Fill { pts } if (pts[0] - tip).length() < 1e-9 || pts.iter().any(|p| (*p - tip).length() < 2.0))).count();
        assert!(fills_at_tip >= 5, "{fills_at_tip}");
        let texts: Vec<&str> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
        for t in ["Ø0.05", "M", "A", "B", "C", "Ra 1.6", "5", "BREAK SHARP EDGES"] {
            assert!(texts.contains(&t), "{t} missing from {texts:?}");
        }
        assert!(page.items.len() > plain.items.len() + 20);
        // the frame: symbol cell 7 wide, tolerance cell, three datum cells, as one rectangle
        let frame = page.items.iter().find_map(|i| match i {
            Item::Line { pts, pen: Pen::Thin } if pts.len() == 5 && (pts[2].y - pts[0].y - 7.0).abs() < 1e-9 && pts[1].x - pts[0].x > 30.0 => Some(pts[1].x - pts[0].x),
            _ => None,
        });
        let want = 7.0 + (5.0 * 2.1 + 3.0 + 5.0) + 3.0 * 7.0;
        assert!(frame.is_some_and(|w| (w - want).abs() < 1e-9), "{frame:?} vs {want}");
        let svg = to_svg(&page);
        assert!(svg.contains("Ø0.05") && svg.contains("Ra 1.6"));
        assert!(to_dxf(&page).contains("BREAK SHARP EDGES"));
        // every characteristic draws something, inside its cell
        let all = [
            Characteristic::Straightness, Characteristic::Flatness, Characteristic::Circularity, Characteristic::Cylindricity, Characteristic::ProfileOfLine, Characteristic::ProfileOfSurface, Characteristic::Angularity,
            Characteristic::Perpendicularity, Characteristic::Parallelism, Characteristic::Position, Characteristic::Concentricity, Characteristic::Symmetry, Characteristic::CircularRunout, Characteristic::TotalRunout,
        ];
        let mut shapes = std::collections::BTreeSet::new();
        for ch in all {
            let items = characteristic_symbol(ch, DVec2::ZERO, 2.0);
            assert!(!items.is_empty());
            for i in &items {
                let pts = match i {
                    Item::Line { pts, .. } | Item::Fill { pts } => pts,
                    Item::Text { .. } | Item::Image { .. } => unreachable!(),
                };
                assert!(pts.iter().all(|p| p.x.abs() <= 2.0 + 1e-9 && p.y.abs() <= 2.0 + 1e-9), "{ch:?} leaves its cell");
            }
            shapes.insert(format!("{items:?}"));
        }
        assert_eq!(shapes.len(), all.len(), "two characteristics draw the same");
        // a view with nothing in it cannot be annotated
        let mut v = views();
        v.retain(|(k, _)| *k != ViewKind::Right);
        let bad = Spec { annotations: vec![Annotation { view: ViewKind::Right, at: corner, offset: [0.0, 0.0], kind: AnnotationKind::Datum { letter: "B".into() } }], ..Default::default() };
        assert!(layout(&v, &bad).is_err());
    }

    #[test]
    fn layout_scales_aligns_and_dimensions() {
        let page = layout(&views(), &Spec::default()).unwrap();
        assert!(page.scale == 1.0, "A3 fits 1:1, got {}", page.scale);
        // everything is on the sheet, inside the border
        for it in &page.items {
            if let Item::Line { pts, .. } = it {
                for p in pts {
                    assert!(p.x >= MARGIN - 1e-9 && p.y >= MARGIN - 1e-9 && p.x <= page.size.x - MARGIN + 1e-9 && p.y <= page.size.y - MARGIN + 1e-9, "{p}");
                }
            }
        }
        // overall dimensions show model values
        let texts: Vec<&str> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
        for v in ["100", "30", "60", "SCALE 1:1", "FRONT", "TOP", "RIGHT"] {
            assert!(texts.contains(&v) || texts.iter().any(|t| t.contains(v)), "{v} missing from {texts:?}");
        }
        // third angle: top view above front, aligned in x
        let visible: Vec<&Vec<DVec2>> = page.items.iter().filter_map(|i| if let Item::Line { pts, pen: Pen::Visible } = i { Some(pts) } else { None }).collect();
        let (f, t) = (visible[0], visible[1]);
        assert!((f[0].x - t[0].x).abs() < 1e-9 && t[0].y > f[2].y);
        assert!(page.items.iter().any(|i| matches!(i, Item::Line { pen: Pen::Hidden, .. })));
        // a small sheet forces a smaller standard scale
        let small = layout(&views(), &Spec { sheet: SheetSize::A4, ..Spec::default() }).unwrap();
        assert!(small.scale < 1.0 && SCALES.contains(&small.scale));
        // first angle flips the top view below the front
        let fa = layout(&views(), &Spec { projection: Projection::FirstAngle, ..Spec::default() }).unwrap();
        let v: Vec<&Vec<DVec2>> = fa.items.iter().filter_map(|i| if let Item::Line { pts, pen: Pen::Visible } = i { Some(pts) } else { None }).collect();
        assert!(v[1][2].y < v[0][0].y);
    }

    #[test]
    fn writers_are_well_formed() {
        // a parts list and a balloon: the table sits on the title block, the balloon's leader
        // starts at the projected point
        let spec = Spec {
            parts: vec![PartRow { item: 1, name: "Bracket".into(), material: "Steel".into(), qty: 2, mass_g: Some(12.5), about: false, properties: vec![] }],
            balloons: vec![Balloon { id: 0, item: 1, view: ViewKind::Iso, at: glam::DVec3::ZERO, offset: None }],
            ..Spec::default()
        };
        let pl = layout(&views(), &spec).unwrap();
        let texts: Vec<&str> = pl.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
        for t in ["ITEM", "Bracket", "Steel", "2", "12.5", "1"] {
            assert!(texts.contains(&t), "{t} missing: {texts:?}");
        }
        let iso = ViewKind::Iso.project(glam::DVec3::new(1.0, -1.0, 1.0));
        assert!(iso.length() < 1e-12, "the eye direction projects to the view centre: {iso}");
        assert!((ViewKind::Front.project(glam::DVec3::new(3.0, 7.0, 5.0)) - DVec2::new(3.0, 5.0)).length() < 1e-12);
        let page = layout(&views(), &Spec { title: "Bracket <A&B>".into(), ..Spec::default() }).unwrap();
        let svg = to_svg(&page);
        assert!(svg.starts_with("<?xml") && svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("Bracket &lt;A&amp;B&gt;") && svg.contains("stroke-dasharray"));
        let dxf = to_dxf(&page);
        let lines: Vec<&str> = dxf.lines().collect();
        assert_eq!(lines.len() % 2, 0, "DXF is code/value pairs");
        for pair in lines.chunks(2) {
            assert!(pair[0].trim().parse::<i32>().is_ok(), "bad group code {:?}", pair[0]);
        }
        assert_eq!(lines[lines.len() - 1], "EOF");
        assert!(dxf.contains("HIDDEN") && dxf.contains("DASHED"));
        let pdf = pdf::to_pdf(&page);
        pdf::check(&pdf).unwrap();
    }
}
