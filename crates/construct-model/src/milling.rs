//! Milling setups: how a part is held and what is cut out of it, in what order. Kept with the
//! design, beside the timeline.
//!
//! Lengths of the design are expressions; an empty one is nothing. Speeds are numbers.

use crate::{AlignOn, BodyId, FaceRef, OriginAxis};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The part held one way on the machine, for one program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MillSetup {
    /// Its own whatever it is called and wherever it stands in the list: `Stock::LeftBy` goes
    /// by it.
    pub id: u32,
    pub name: String,
    /// What is made; none: all visible solids that no setup has for its stock or to hold the part.
    pub bodies: Vec<BodyId>,
    /// What the cutter keeps clear of, rapid moves too: clamps, a vice.
    pub fixtures: Vec<BodyId>,
    pub stock: Stock,
    pub up: Up,
    /// How far X is turned about the way up.
    pub turned: String,
    pub zero: Zero,
    /// The coordinate system of the machine that zero is set in: 54 to 59, for G54 to G59.
    pub wcs: u8,
    /// How far over the stock rapid moves go.
    pub clearance: String,
    pub operations: Vec<MillOperation>,
    /// What was last written from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub written: Option<Written>,
    /// As it was in the file, where this version cannot read it: it is kept, and written back so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread: Option<serde_json::Value>,
}

/// The programs written from a setup, to tell when the design has changed since.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Written {
    /// The names of the files, without their folder.
    pub files: Vec<String>,
    /// What [`mark`] gave then.
    pub mark: String,
}

/// What there is before the first cut.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Stock {
    /// A box round the part: that much more at the sides, over it and under it.
    Around {
        #[serde(default)]
        side: String,
        #[serde(default)]
        above: String,
        #[serde(default)]
        below: String,
    },
    /// A box of a given size as the setup sees it, and on which side it is flush with the part.
    Box {
        size: [String; 3],
        #[serde(default)]
        at: [Side; 3],
    },
    /// A round bar that stands along the way up, about the middle of the part.
    Cylinder {
        diameter: String,
        height: String,
        #[serde(default)]
        at: Side,
    },
    Body(BodyId),
    /// What another setup, an earlier one, leaves.
    LeftBy(u32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Low,
    #[default]
    Middle,
    High,
}

/// Which way of the design is up on the machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Up {
    Along {
        axis: OriginAxis,
        #[serde(default)]
        against: bool,
    },
    /// The way a flat face looks.
    Face(FaceRef),
}

/// Where X0 Y0 Z0 is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Zero {
    /// A corner of the stock's box, or the middle of an edge, of a side or of it all, as the
    /// setup sees it.
    Stock([Side; 3]),
    Part([Side; 3]),
    /// A point of the design.
    Point(AlignOn),
    /// The design's own origin.
    Origin,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MillOperation {
    pub id: u32,
    pub name: String,
    /// Left out of the program.
    pub off: bool,
    /// As it was in the library when it was chosen.
    pub cutter: Cutter,
    /// Turns a minute.
    pub rpm: f64,
    /// In mm a minute, along and straight down.
    pub feed: f64,
    pub plunge: f64,
    pub kind: MillKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cutter {
    pub name: String,
    pub shape: CutterShape,
    /// Lengths in mm.
    pub diameter: f64,
    pub flutes: u32,
    pub flute_length: f64,
    /// How far it stands out of its holder; 0 where that is not known.
    pub stickout: f64,
    /// Its place in the machine's changer.
    pub number: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CutterShape {
    #[default]
    Flat,
    Ball,
    Drill,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MillKind {
    Clear(Clear),
    Walls(Walls),
    Drill(Drill),
    Finish(Finish),
}

/// Takes away what is round the part and in it, level by level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clear {
    /// Keeps the load on the cutter even: it is never in material over a larger angle than a cut
    /// of this stepover along a straight wall has.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub even: bool,
    /// How far one round is from the next, as a share of the cutter's diameter.
    pub stepover: f64,
    pub stepdown: String,
    /// What stays on the walls.
    pub leave: String,
    /// How deep to go at most, as a height over zero; empty: to the bottom of the part.
    pub bottom: String,
}

/// Goes round along the part's walls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Walls {
    pub stepdown: String,
    pub leave: String,
    pub bottom: String,
    /// Bridges that hold the part in the stock round it: how many on each way round, none for 0.
    #[serde(skip_serializing_if = "none")]
    pub tabs: u32,
    /// How wide at the narrowest, and how high from the bottom of the cut.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tab_width: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tab_height: String,
}

fn none(n: &u32) -> bool {
    *n == 0
}

/// Drills the round holes that stand upright.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Drill {
    /// Of up to this diameter; empty: of the drill's own.
    pub largest: String,
    /// How deep it goes at once.
    pub peck: String,
}

/// Goes over the part in lines, following its height.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Finish {
    pub stepover: String,
    pub along_y: bool,
    pub tolerance: String,
    /// What is steeper than this angle is done in level rounds instead, as far apart in height as
    /// the lines are from each other; empty: lines everywhere.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub steep: String,
}

impl Default for MillSetup {
    fn default() -> Self {
        MillSetup {
            id: 0,
            name: String::new(),
            bodies: vec![],
            fixtures: vec![],
            stock: Stock::default(),
            up: Up::default(),
            turned: String::new(),
            zero: Zero::default(),
            wcs: 54,
            clearance: "5 mm".into(),
            operations: vec![],
            written: None,
            unread: None,
        }
    }
}
impl Default for Stock {
    fn default() -> Self {
        Stock::Around { side: "5 mm".into(), above: "0 mm".into(), below: "0 mm".into() }
    }
}
impl Default for Up {
    fn default() -> Self {
        Up::Along { axis: OriginAxis::Z, against: false }
    }
}
impl Default for Zero {
    /// A corner that can be felt for on the machine.
    fn default() -> Self {
        Zero::Stock([Side::Low, Side::Low, Side::High])
    }
}
impl Default for MillOperation {
    fn default() -> Self {
        MillOperation { id: 0, name: String::new(), off: false, cutter: Cutter::default(), rpm: 12000.0, feed: 800.0, plunge: 200.0, kind: MillKind::default() }
    }
}
impl Default for Cutter {
    fn default() -> Self {
        Cutter { name: String::new(), shape: CutterShape::Flat, diameter: 6.0, flutes: 2, flute_length: 20.0, stickout: 0.0, number: 1 }
    }
}
impl Default for MillKind {
    fn default() -> Self {
        MillKind::Clear(Clear::default())
    }
}
impl Default for Clear {
    fn default() -> Self {
        Clear { even: false, stepover: 0.4, stepdown: "2 mm".into(), leave: "0.3 mm".into(), bottom: String::new() }
    }
}
impl Default for Walls {
    fn default() -> Self {
        Walls { stepdown: "2 mm".into(), leave: String::new(), bottom: String::new(), tabs: 0, tab_width: String::new(), tab_height: String::new() }
    }
}
impl Default for Drill {
    fn default() -> Self {
        Drill { largest: String::new(), peck: "2 mm".into() }
    }
}
impl Default for Finish {
    fn default() -> Self {
        Finish { stepover: "0.5 mm".into(), along_y: false, tolerance: "0.005 mm".into(), steep: String::new() }
    }
}

impl MillKind {
    pub fn title(&self) -> &'static str {
        match self {
            MillKind::Clear(_) => "Clear",
            MillKind::Walls(_) => "Walls",
            MillKind::Drill(_) => "Drill",
            MillKind::Finish(_) => "Finish",
        }
    }

    /// Whether a cutter of that shape can do it.
    pub fn takes(&self, shape: CutterShape) -> bool {
        match self {
            MillKind::Clear(_) | MillKind::Walls(_) => shape == CutterShape::Flat,
            MillKind::Drill(_) => shape == CutterShape::Drill,
            MillKind::Finish(_) => shape != CutterShape::Drill,
        }
    }
}

impl MillSetup {
    /// All that may name a parameter.
    pub fn expressions(&mut self) -> Vec<&mut String> {
        let mut t = vec![&mut self.turned, &mut self.clearance];
        match &mut self.stock {
            Stock::Around { side, above, below } => t.extend([side, above, below]),
            Stock::Box { size, .. } => t.extend(size),
            Stock::Cylinder { diameter, height, .. } => t.extend([diameter, height]),
            Stock::Body(_) | Stock::LeftBy(_) => {}
        }
        if let Zero::Point(AlignOn::Place { place }) = &mut self.zero {
            t.extend(place);
        }
        for o in &mut self.operations {
            match &mut o.kind {
                MillKind::Clear(c) => t.extend([&mut c.stepdown, &mut c.leave, &mut c.bottom]),
                MillKind::Walls(w) => t.extend([&mut w.stepdown, &mut w.leave, &mut w.bottom, &mut w.tab_width, &mut w.tab_height]),
                MillKind::Drill(d) => t.extend([&mut d.largest, &mut d.peck]),
                MillKind::Finish(f) => t.extend([&mut f.stepover, &mut f.tolerance, &mut f.steep]),
            }
        }
        t
    }

    fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() || self.name.chars().any(char::is_control) {
            return Err("a milling setup needs a name of one line".into());
        }
        if self.unread.is_some() {
            // kept as it is, whatever is in it
            return Ok(());
        }
        let name = self.name.trim();
        if !(54..=59).contains(&self.wcs) {
            return Err(format!("{name}: the machine's coordinate systems are G54 to G59, not G{}", self.wcs));
        }
        if let Some(b) = self.fixtures.iter().find(|b| self.bodies.contains(b)) {
            return Err(format!("{name}: body {b} cannot be both the part and what holds it"));
        }
        if let Some(t) = self.clone().expressions().into_iter().find(|t| !t.trim().is_empty() && construct_params::Expr::parse(t).is_err()) {
            return Err(format!("{name}: '{t}' cannot be read"));
        }
        for (i, o) in self.operations.iter().enumerate() {
            let what = format!("{name}, {}", o.name.trim());
            if o.name.trim().is_empty() || o.name.chars().any(char::is_control) {
                return Err(format!("{name}: an operation needs a name of one line"));
            }
            if self.operations[..i].iter().any(|b| b.id == o.id) {
                return Err(format!("{what}: another operation has its number {}", o.id));
            }
            let c = &o.cutter;
            if !o.kind.takes(c.shape) {
                return Err(format!("{what}: that cannot be done with a {}", c.shape.label()));
            }
            // (0 is allowed where it means not known)
            let sizes = [("the cutter's diameter", c.diameter, 1e-3), ("its flutes' length", c.flute_length, 1e-3), ("its length out of the holder", c.stickout, 0.0), ("the spindle speed", o.rpm, 1.0), ("the feed", o.feed, 1e-3), ("the plunge feed", o.plunge, 1e-3)];
            if let Some((t, v, _)) = sizes.into_iter().find(|(_, v, least)| !(v.is_finite() && *v >= *least && *v <= 1e6)) {
                return Err(format!("{what}: {t} cannot be {v}"));
            }
            if c.flutes == 0 {
                return Err(format!("{what}: a cutter has at least one flute"));
            }
            if let MillKind::Clear(k) = &o.kind
                && !(k.stepover > 0.0 && k.stepover <= 1.0)
            {
                return Err(format!("{what}: the stepover is more than 0 and at most the whole cutter, not {}", k.stepover));
            }
        }
        Ok(())
    }
}

impl CutterShape {
    pub fn label(self) -> &'static str {
        match self {
            CutterShape::Flat => "flat end mill",
            CutterShape::Ball => "ball end mill",
            CutterShape::Drill => "drill",
        }
    }
}

/// Each setup is whole, the only one of its name and number, and starts from one before it at
/// most.
pub fn check(all: &[MillSetup]) -> Result<(), String> {
    for (i, s) in all.iter().enumerate() {
        s.check()?;
        let (name, before) = (s.name.trim(), &all[..i]);
        if before.iter().any(|b| b.name.trim().to_lowercase() == name.to_lowercase()) {
            return Err(format!("there are two milling setups called '{name}'"));
        }
        if before.iter().any(|b| b.id == s.id) {
            return Err(format!("{name}: another setup has its number {}", s.id));
        }
        if let Stock::LeftBy(of) = s.stock
            && s.unread.is_none()
            && !before.iter().any(|b| b.id == of)
        {
            return Err(match all.iter().find(|b| b.id == of) {
                Some(b) if b.id != s.id => format!("{name} starts from what {} leaves, so it has to come after it", b.name.trim()),
                Some(_) => format!("{name} cannot start from what it leaves itself"),
                None => format!("{name} starts from what another setup leaves, and that is not there"),
            });
        }
    }
    Ok(())
}

/// Stands for all that a setup's programs are made from: the setup and those it starts from, and
/// the design as far as it shapes bodies. While it stays the same, the programs are still right;
/// it may change though they are, such as with a feature the part does not use.
pub fn mark(doc: &crate::Document, id: u32) -> String {
    let mut chain = Vec::new();
    let mut next = Some(id);
    while let Some(s) = next.and_then(|n| doc.mill_setups.iter().find(|s| s.id == n)).filter(|s| chain.iter().all(|c: &MillSetup| c.id != s.id)) {
        next = if let Stock::LeftBy(of) = s.stock { Some(of) } else { None };
        chain.push(MillSetup { written: None, ..s.clone() });
    }
    // names change no shape
    let features: Vec<_> = doc.features.iter().map(|f| (f.id, f.suppressed, &f.kind)).collect();
    // with no bodies named, it is those on show, and none that has a part in a setup
    let shown = chain.iter().any(|s| s.bodies.is_empty()).then(|| (&doc.hidden_bodies, doc.mill_setups.iter().map(|s| (&s.fixtures, if let Stock::Body(b) = s.stock { Some(b) } else { None })).collect::<Vec<_>>()));
    let all = serde_json::to_vec(&(chain, &doc.params, features, doc.rollback, shown)).expect("a design can be written");
    // FNV-1a: the same in every version and on every machine
    let sum = all.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{sum:016x}")
}

/// A number no setup has.
pub fn free_id(all: &[MillSetup]) -> u32 {
    all.iter().map(|s| s.id).max().unwrap_or(0).saturating_add(1)
}

/// The first of "Setup 1", "Setup 2" … that there is not.
pub fn free_name(all: &[MillSetup]) -> String {
    (1..).map(|n| format!("Setup {n}")).find(|n| !all.iter().any(|s| s.name.trim().eq_ignore_ascii_case(n))).expect("there are more numbers than setups")
}

/// From a file. What this version cannot read is kept as it is, and does not keep the design from
/// opening: no program can be made from it, and it is written back unchanged.
pub(crate) fn from_file<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<MillSetup>, D::Error> {
    let serde_json::Value::Array(list) = serde_json::Value::deserialize(d)? else { return Ok(vec![]) };
    let mut all: Vec<MillSetup> = vec![];
    for v in list {
        let read = serde_json::from_value::<MillSetup>(v.clone()).ok().filter(|s| {
            all.push(s.clone());
            let good = check(&all).is_ok();
            all.pop();
            good
        });
        let s = read.unwrap_or_else(|| {
            let called = v.get("name").and_then(|n| n.as_str()).map(|n| n.replace(char::is_control, " ")).filter(|n| !n.trim().is_empty() && !all.iter().any(|s| s.name.trim().to_lowercase() == n.trim().to_lowercase()));
            let id = v.get("id").and_then(|n| n.as_u64()).and_then(|n| u32::try_from(n).ok()).filter(|n| !all.iter().any(|s| s.id == *n));
            MillSetup { id: id.unwrap_or_else(|| free_id(&all)), name: called.unwrap_or_else(|| free_name(&all)), unread: Some(v), ..Default::default() }
        });
        all.push(s);
    }
    Ok(all)
}

pub(crate) fn to_file<S: Serializer>(all: &[MillSetup], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(all.iter().map(|x| x.unread.clone().unwrap_or_else(|| serde_json::to_value(x).expect("a setup can be written"))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{Command, History};
    use crate::{Document, FeatureId};

    /// One that uses all there is.
    fn setups() -> Vec<MillSetup> {
        let op = |id, name: &str, shape, kind| MillOperation { id, name: name.into(), cutter: Cutter { shape, ..Default::default() }, kind, ..Default::default() };
        let first = MillSetup {
            id: 1,
            name: "Top".into(),
            bodies: vec![BodyId(FeatureId(1), 0)],
            fixtures: vec![BodyId(FeatureId(2), 0)],
            stock: Stock::Box { size: ["wide + 10 mm", "40 mm", "20 mm"].map(String::from), at: [Side::Middle, Side::Low, Side::High] },
            zero: Zero::Point(AlignOn::Place { place: ["wide", "0", "0"].map(String::from) }),
            operations: vec![
                op(1, "Clear", CutterShape::Flat, MillKind::Clear(Clear { stepdown: "wide / 8".into(), ..Default::default() })),
                op(2, "Walls", CutterShape::Flat, MillKind::Walls(Walls::default())),
                op(3, "Holes", CutterShape::Drill, MillKind::Drill(Drill::default())),
                MillOperation { off: true, ..op(4, "Over it", CutterShape::Ball, MillKind::Finish(Finish::default())) },
            ],
            ..Default::default()
        };
        let second = MillSetup { id: 2, name: "Bottom".into(), stock: Stock::LeftBy(1), up: Up::Along { axis: OriginAxis::Z, against: true }, turned: "90 deg".into(), wcs: 55, zero: Zero::Part([Side::Middle; 3]), ..Default::default() };
        vec![first, second]
    }

    fn design() -> (Document, History) {
        let (mut doc, mut h) = (Document::new("x"), History::new());
        h.apply(&mut doc, &Command::SetParam { name: "wide".into(), expr: "16 mm".into(), comment: String::new() }).unwrap();
        (doc, h)
    }

    #[test]
    fn setups_are_kept_and_undone() {
        let (mut doc, mut h) = design();
        let without = doc.to_json();
        assert!(!without.contains("mill") && doc.format_needed() == 1);
        h.apply(&mut doc, &Command::SetMillSetups { setups: setups() }).unwrap();
        // a version that does not know them must not open it and drop them
        assert_eq!(doc.format_needed(), 2);
        let read = Document::from_json(&doc.to_json()).unwrap();
        assert_eq!((read.mill_setups.clone(), read == doc), (setups(), true));
        h.undo(&mut doc).unwrap();
        assert_eq!(doc.to_json(), without);
    }

    #[test]
    fn a_setup_says_only_what_differs() {
        let (doc, _) = design();
        let text = doc.to_json();
        let with = |s: &str| Document::from_json(&text.replacen('{', &format!("{{\"mill_setups\": {s},"), 1)).unwrap().mill_setups;
        let read = with(r#"[{"id": 7, "name": "Top", "operations": [{"id": 1, "name": "Holes", "cutter": {"shape": "Drill"}, "kind": {"Drill": {}}}]}]"#);
        let op = MillOperation { id: 1, name: "Holes".into(), cutter: Cutter { shape: CutterShape::Drill, ..Default::default() }, kind: MillKind::Drill(Drill::default()), ..Default::default() };
        assert_eq!(read, [MillSetup { id: 7, name: "Top".into(), operations: vec![op], ..Default::default() }]);
        assert_eq!((read[0].wcs, read[0].up.clone()), (54, Up::Along { axis: OriginAxis::Z, against: false }));
    }

    #[test]
    fn what_cannot_be_read_is_kept() {
        let (doc, _) = design();
        let text = doc.to_json();
        for (bad, name) in [
            (r#"{"id": 3, "name": "Laser", "stock": {"Air": 3}, "power": 9}"#, "Laser"),
            (r#"{"id": 1, "name": "Same number"}"#, "Same number"),
            (r#"{"id": 4, "name": "Top"}"#, "Setup 1"),
            (r#"{"id": 5, "name": "Late", "stock": {"LeftBy": 9}}"#, "Late"),
            (r#"{"id": 6, "name": "Far", "wcs": 77}"#, "Far"),
            ("17", "Setup 1"),
        ] {
            let mut doc = Document::from_json(&text.replacen('{', &format!("{{\"mill_setups\": [{{\"id\": 1, \"name\": \"Top\"}}, {bad}],"), 1)).unwrap();
            let raw: serde_json::Value = serde_json::from_str(bad).unwrap();
            assert_eq!((doc.mill_setups.len(), doc.mill_setups[1].name.as_str(), doc.mill_setups[1].unread.as_ref()), (2, name, Some(&raw)), "{bad}");
            // written back as it was, also once the others were changed
            let mut all = doc.mill_setups.clone();
            all[0].name = "First".into();
            History::new().apply(&mut doc, &Command::SetMillSetups { setups: all }).unwrap();
            let v: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
            assert_eq!(v["mill_setups"][1], raw);
        }
    }

    #[test]
    fn parameters_know_the_setups_that_use_them() {
        let (mut doc, mut h) = design();
        h.apply(&mut doc, &Command::SetMillSetups { setups: setups() }).unwrap();
        let e = h.apply(&mut doc, &Command::RemoveParam { name: "wide".into() }).unwrap_err().to_string();
        assert!(e.contains("Top"), "{e}");
        h.apply(&mut doc, &Command::RenameParam { from: "wide".into(), to: "broad".into() }).unwrap();
        let left: Vec<String> = doc.mill_setups.iter_mut().flat_map(|s| s.expressions()).filter(|t| t.contains("wide") || t.contains("broad")).map(|t| t.clone()).collect();
        assert_eq!(left, ["broad + 10 mm", "broad", "broad / 8"]);
    }

    #[test]
    fn the_mark_tells_what_changes_a_program() {
        let (mut doc, mut h) = design();
        h.apply(&mut doc, &Command::SetMillSetups { setups: setups() }).unwrap();
        let (first, second) = (mark(&doc, 1), mark(&doc, 2));
        assert_ne!(first, second);
        // that programs were written, and the name of a feature, change nothing
        let mut all = setups();
        all[0].written = Some(Written { files: vec!["a.nc".into()], mark: first.clone() });
        h.apply(&mut doc, &Command::SetMillSetups { setups: all.clone() }).unwrap();
        assert_eq!((mark(&doc, 1), Document::from_json(&doc.to_json()).map(|d| mark(&d, 1)).unwrap()), (first.clone(), first.clone()));
        // the first changes both, the second only itself
        all[1].turned = "0 deg".into();
        h.apply(&mut doc, &Command::SetMillSetups { setups: all.clone() }).unwrap();
        assert!(mark(&doc, 1) == first && mark(&doc, 2) != second);
        all = setups();
        all[0].operations[0].feed = 500.0;
        h.apply(&mut doc, &Command::SetMillSetups { setups: all }).unwrap();
        assert!(mark(&doc, 1) != first && mark(&doc, 2) != second);
        h.undo(&mut doc).unwrap();
        h.undo(&mut doc).unwrap();
        // and so does a parameter
        h.apply(&mut doc, &Command::SetParam { name: "wide".into(), expr: "17 mm".into(), comment: String::new() }).unwrap();
        assert!(mark(&doc, 1) != first);
    }

    #[test]
    fn an_even_load_is_written_only_when_it_is_wanted() {
        // what was written before there was such a thing reads and writes as it did, and its mark stays
        let plain = serde_json::to_string(&Clear::default()).unwrap();
        assert!(!plain.contains("even"), "{plain}");
        assert!(!serde_json::from_str::<Clear>(&plain).unwrap().even);
        let even = Clear { even: true, ..Default::default() };
        assert_eq!(serde_json::from_str::<Clear>(&serde_json::to_string(&even).unwrap()).unwrap(), even);
        // and so with rounds on steep places
        let plain = serde_json::to_string(&Finish::default()).unwrap();
        assert!(!plain.contains("steep") && serde_json::from_str::<Finish>(&plain).unwrap().steep.is_empty(), "{plain}");
        let steep = Finish { steep: "45 deg".into(), ..Default::default() };
        assert_eq!(serde_json::from_str::<Finish>(&serde_json::to_string(&steep).unwrap()).unwrap(), steep);
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let (mut doc, mut h) = design();
        let mut refused = |why: &str, change: &dyn Fn(&mut Vec<MillSetup>)| {
            let mut all = setups();
            change(&mut all);
            let e = h.apply(&mut doc, &Command::SetMillSetups { setups: all }).unwrap_err().to_string();
            assert!(e.contains(why), "{e}, not {why}");
            assert!(doc.mill_setups.is_empty());
        };
        refused("needs a name", &|a| a[0].name = " ".into());
        refused("two milling setups called 'top'", &|a| a[1].name = "top".into());
        refused("has its number 1", &|a| a[1].id = 1);
        refused("has to come after it", &|a| a.swap(0, 1));
        refused("leaves itself", &|a| a[1].stock = Stock::LeftBy(2));
        refused("that is not there", &|a| a[1].stock = Stock::LeftBy(9));
        refused("G54 to G59, not G60", &|a| a[0].wcs = 60);
        refused("both the part and what holds it", &|a| a[0].fixtures = a[0].bodies.clone());
        refused("'3 +' cannot be read", &|a| a[0].turned = "3 +".into());
        refused("another operation has its number", &|a| a[0].operations[1].id = 1);
        refused("Holes: that cannot be done with a flat end mill", &|a| a[0].operations[2].cutter.shape = CutterShape::Flat);
        refused("Clear: that cannot be done with a ball", &|a| a[0].operations[0].cutter.shape = CutterShape::Ball);
        refused("diameter cannot be 0", &|a| a[0].operations[0].cutter.diameter = 0.0);
        refused("feed cannot be NaN", &|a| a[0].operations[0].feed = f64::NAN);
        refused("stepover is more than 0", &|a| a[0].operations[0].kind = MillKind::Clear(Clear { stepover: 1.5, ..Default::default() }));
    }
}
