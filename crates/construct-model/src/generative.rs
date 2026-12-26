//! Studies that make a shape: the wishes for the lightest shape of a part, and places to join by a
//! part that is not there yet. Run on demand; not part of the timeline.
use crate::{BodyId, FaceRef, FeatureId};
use serde::{Deserialize, Serialize};

fn first(way: &u32) -> bool {
    *way == 0
}

fn no(b: &bool) -> bool {
    !b
}

/// How strong, how thick and how made. All numbers are expressions; empty ones are not asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    /// The yield stress over the highest stress allowed. Not asked for where the strongest part is.
    pub safety: String,
    /// The strongest part that weighs no more than this (g), or than this share of its full room (%), in the place of the
    /// lightest that is safe.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub weighs: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fills: String,
    /// Smallest and largest thickness.
    pub member: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub thickest: String,
    /// How far the loaded places may move, and the lowest natural frequency (Hz).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub moves: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub above: String,
    /// Alike on both sides of the middle, across x, y and z.
    pub mirror: [bool; 3],
    pub made: Made,
    /// Steps it may take at most.
    pub steps: u32,
}

impl Default for Wishes {
    fn default() -> Self {
        Wishes { safety: "2".into(), weighs: String::new(), fills: String::new(), member: String::new(), thickest: String::new(), moves: String::new(), above: String::new(), mirror: [false; 3], made: Made::Unset, steps: 150 }
    }
}

/// One of the six ways along the axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Way {
    /// 0 x, 1 y, 2 z.
    pub axis: u8,
    /// Towards the high end.
    pub up: bool,
}

/// How a part will be made. It is always asked for: nothing is worked out before one is chosen and its numbers are given.
/// Those are diameters, and angles from the bed.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(from = "MadeFile")]
pub enum Made {
    /// Not chosen yet.
    #[default]
    Unset,
    /// No limit of any machine.
    Unrestricted,
    /// Milled from one side with one outline all the way through, by a tool of this diameter.
    Flat { from: Way, tool: String },
    /// Milled on three axes: from these sides.
    Milled { from: Vec<Way>, tool: String },
    /// Milled on four axes: from any side round one of them.
    Turned { axis: u8, tool: String },
    /// Milled on five axes: from any side.
    AnySide { tool: String },
    /// Printed standing this way up. No wall lower than this angle from the bed (0 lies flat on it, 90 stands upright), and
    /// how strong it is across its layers, in % of the material's strength; empty where that is not known.
    Printed { up: Way, lowest: String, across: String },
    /// Cut from a sheet through this axis by a laser, a jet or a plasma that takes this wide a cut.
    Sheet { axis: u8, cut: String },
    /// Cast or moulded in two halves that open along this axis.
    Mould { axis: u8 },
}

/// The same as it stands in files, also those of version 0.1.0 with their radii and their angles from the way up.
#[derive(Deserialize)]
enum MadeFile {
    Unset,
    #[serde(alias = "Any")]
    Unrestricted,
    Flat { from: Way, #[serde(default)] tool: String },
    Milled { from: Vec<Way>, #[serde(default)] tool: String, #[serde(default)] radius: String },
    Turned { axis: u8, #[serde(default)] tool: String },
    AnySide { #[serde(default)] tool: String },
    Printed { up: Way, #[serde(default)] lowest: String, #[serde(default)] overhang: String, #[serde(default)] across: String },
    #[serde(alias = "Plate")]
    Sheet { axis: u8, #[serde(default)] cut: String },
    Mould { axis: u8 },
}

/// An expression turned into another: worked out where it is a number with or without a unit, and else written round it.
fn turned(t: &str, by: impl Fn(f64) -> f64, or: impl Fn(&str) -> String) -> String {
    let t = t.trim();
    let end = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
    match t[..end].parse::<f64>() {
        _ if t.is_empty() => String::new(),
        Ok(v) if t[end..].trim().chars().all(char::is_alphabetic) => format!("{}{}", by(v), &t[end..]),
        _ => or(t),
    }
}

impl From<MadeFile> for Made {
    fn from(m: MadeFile) -> Made {
        match m {
            MadeFile::Unset => Made::Unset,
            MadeFile::Unrestricted => Made::Unrestricted,
            MadeFile::Flat { from, tool } => Made::Flat { from, tool },
            MadeFile::Milled { from, tool, radius } => Made::Milled { from, tool: if tool.is_empty() { turned(&radius, |r| 2.0 * r, |r| format!("2 * ({r})")) } else { tool } },
            MadeFile::Turned { axis, tool } => Made::Turned { axis, tool },
            MadeFile::AnySide { tool } => Made::AnySide { tool },
            MadeFile::Printed { up, lowest, overhang, across } => Made::Printed { up, lowest: if lowest.is_empty() { turned(&overhang, |a| 90.0 - a, |a| format!("90 deg - ({a})")) } else { lowest }, across },
            MadeFile::Sheet { axis, cut } => Made::Sheet { axis, cut },
            MadeFile::Mould { axis } => Made::Mould { axis },
        }
    }
}

impl Made {
    pub fn expressions(&mut self) -> Vec<&mut String> {
        match self {
            Made::Printed { lowest, across, .. } => vec![lowest, across],
            Made::Flat { tool, .. } | Made::Milled { tool, .. } | Made::Turned { tool, .. } | Made::AnySide { tool } => vec![tool],
            Made::Sheet { cut, .. } => vec![cut],
            Made::Unset | Made::Unrestricted | Made::Mould { .. } => vec![],
        }
    }

    /// What has to be said of it yet before anything can be worked out.
    pub fn missing(&self) -> Option<&'static str> {
        let none = |t: &str| t.trim().is_empty();
        match self {
            Made::Unset => Some("choose how it will be made"),
            Made::Milled { from, .. } if from.is_empty() => Some("choose a side the tool comes from"),
            Made::Flat { tool, .. } | Made::Milled { tool, .. } | Made::Turned { tool, .. } | Made::AnySide { tool } if none(tool) => Some("enter the diameter of the tool"),
            Made::Printed { lowest, .. } if none(lowest) => Some("enter the lowest angle from the bed that prints without supports"),
            Made::Sheet { cut, .. } if none(cut) => Some("enter the width of the cut"),
            _ => None,
        }
    }
}

/// The wishes for the lightest shape of the first stress study's part.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LightestStudy {
    pub wishes: Wishes,
    /// Bodies where all stays solid, and where nothing may be.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub solid: Vec<BodyId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub empty: Vec<BodyId>,
    /// It has to hold in all stress studies, not only in the first.
    #[serde(skip_serializing_if = "no")]
    pub all: bool,
    /// The yield stress at the temperatures of the studies that have one (MPa); empty for the material's own.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub yields: String,
}

/// Where a point is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum JoinPoint {
    At([String; 3]),
    /// A construction point.
    Point(FeatureId),
    /// The middle of a face: of the ring or disc for a round one.
    Face(FaceRef),
}

/// The material round a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Pad {
    Ball { radius: String },
    /// A disc about an axis, with a hole for a bolt; the hole's radius may be empty for none.
    Disc { axis: u8, radius: String, thickness: String, hole: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum JoinSpot {
    /// Becomes part of the result as it is.
    Body(BodyId),
    /// The new part lies against these.
    Faces(Vec<FaceRef>),
    Point { at: JoinPoint, pad: Pad },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoinPlace {
    pub name: String,
    pub spot: JoinSpot,
}

/// What happens at one place in one load case. Empty amounts are none.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JoinAct {
    /// By its number in the study.
    pub place: usize,
    /// Held along x, y and z.
    pub hold: [bool; 3],
    /// A force (N), and where it acts when that is not the middle of the place.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<[String; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[String; 3]>,
    /// A moment (N·mm).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moment: Option<[String; 3]>,
    /// A pressure (MPa), for places that are faces.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pressure: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JoinLoads {
    pub name: String,
    pub acts: Vec<JoinAct>,
    /// The part's own weight, by this acceleration (m/s²).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gravity: Option<[String; 3]>,
    /// How much warmer all of it is than when it was joined (K), and the yield stress at that temperature (MPa) if it is
    /// known; empty for the material's own.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rise: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub yields: String,
}

/// A body the new part stays clear of, and by how much.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoinClear {
    pub body: BodyId,
    #[serde(default)]
    pub distance: String,
}

/// An area nothing of the new part may enter. It is said in the study alone: no body of the design is needed for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoinArea {
    pub name: String,
    /// Its middle.
    pub at: [String; 3],
    pub shape: AreaShape,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AreaShape {
    /// So long along x, y and z.
    Box { size: [String; 3] },
    /// Along x (0), y (1) or z (2).
    Cylinder { axis: u8, radius: String, length: String },
    Ball { radius: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum JoinRoom {
    /// Round all places, with this margin; empty for one that fits their size.
    Round(String),
    Body(BodyId),
}

impl Default for JoinRoom {
    fn default() -> Self {
        JoinRoom::Round(String::new())
    }
}

/// Places to join by a new part.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JoinStudy {
    pub name: String,
    pub places: Vec<JoinPlace>,
    /// For a print: places that are bodies are printed along with the new part, which then has to hold them up. Else they are
    /// parts that exist already.
    #[serde(skip_serializing_if = "no")]
    pub places_too: bool,
    /// Nobody said what holds and pushes the places: a sensible connection is wanted. Loads are made up then that push and turn
    /// every place every way, and how strong it is for real ones is not known.
    #[serde(skip_serializing_if = "no")]
    pub unloaded: bool,
    pub cases: Vec<JoinLoads>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clear: Vec<JoinClear>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<JoinArea>,
    pub room: JoinRoom,
    /// From the library or the design's own; empty for steel.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub material: String,
    /// Size of the cells; empty for one that fits the room and the smallest thickness.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cell: String,
    pub wishes: Wishes,
    /// What to try beside what is set above.
    #[serde(skip_serializing_if = "Tries::is_empty")]
    pub tries: Tries,
}

impl Wishes {
    /// Whether the strongest part for a weight is asked for, and not the lightest that is safe.
    pub fn strongest(&self) -> bool {
        !self.weighs.trim().is_empty() || !self.fills.trim().is_empty()
    }

    pub fn expressions(&mut self) -> Vec<&mut String> {
        let mut t = vec![&mut self.safety, &mut self.weighs, &mut self.fills, &mut self.member, &mut self.thickest, &mut self.moves, &mut self.above];
        t.extend(self.made.expressions());
        t
    }
}

impl JoinStudy {
    /// Every expression in it.
    pub fn expressions(&mut self) -> Vec<&mut String> {
        let mut t = vec![&mut self.cell];
        t.extend(self.wishes.expressions());
        for p in &mut self.places {
            if let JoinSpot::Point { at, pad } = &mut p.spot {
                if let JoinPoint::At(at) = at {
                    t.extend(at);
                }
                match pad {
                    Pad::Ball { radius } => t.push(radius),
                    Pad::Disc { radius, thickness, hole, .. } => t.extend([radius, thickness, hole]),
                }
            }
        }
        for c in &mut self.cases {
            for a in &mut c.acts {
                t.extend([&mut a.force, &mut a.at, &mut a.moment].into_iter().flatten().flatten());
                t.push(&mut a.pressure);
            }
            t.extend(c.gravity.iter_mut().flatten());
            t.extend([&mut c.rise, &mut c.yields]);
        }
        t.extend(self.clear.iter_mut().map(|c| &mut c.distance));
        for a in &mut self.areas {
            t.extend(&mut a.at);
            match &mut a.shape {
                AreaShape::Box { size } => t.extend(size),
                AreaShape::Cylinder { radius, length, .. } => t.extend([radius, length]),
                AreaShape::Ball { radius } => t.push(radius),
            }
        }
        if let JoinRoom::Round(m) = &mut self.room {
            t.push(m);
        }
        t.extend(&mut self.tries.members);
        t.extend(&mut self.tries.fills);
        t.extend(self.tries.made.iter_mut().flat_map(Made::expressions));
        t
    }

    /// A load case to be shown: none of a join without loads, though it may keep some from before.
    pub fn case(&self, i: usize) -> Option<&JoinLoads> {
        self.cases.get(i).filter(|_| !self.unloaded)
    }

    /// What is wrong with it by itself. What is only missing is no fault: a study is saved while it
    /// is being made.
    pub fn check(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("a study needs a name".into());
        }
        if let Some(a) = self.cases.iter().flat_map(|c| &c.acts).find(|a| a.place >= self.places.len()) {
            return Err(format!("{}: there is no place number {}", self.name, a.place + 1));
        }
        let axis = |a: u8| if a > 2 { Err(format!("{}: an axis is x, y or z", self.name)) } else { Ok(()) };
        for p in &self.places {
            if let JoinSpot::Point { pad: Pad::Disc { axis: a, .. }, .. } = &p.spot {
                axis(*a)?;
            }
        }
        let all = std::iter::once(&self.wishes.made).chain(&self.tries.made);
        for made in all {
            Wishes { made: made.clone(), ..Default::default() }.check().map_err(|e| format!("{}: {e}", self.name))?;
        }
        Ok(())
    }
}

impl Wishes {
    pub fn check(&self) -> Result<(), String> {
        let ok = match &self.made {
            Made::Unset | Made::Unrestricted | Made::AnySide { .. } => true,
            Made::Printed { up, .. } | Made::Flat { from: up, .. } => up.axis < 3,
            Made::Milled { from, .. } => from.iter().all(|w| w.axis < 3),
            Made::Turned { axis, .. } | Made::Sheet { axis, .. } | Made::Mould { axis } => *axis < 3,
        };
        if ok { Ok(()) } else { Err("an axis is x, y or z".into()) }
    }
}

/// Materials, ways of making and smallest thicknesses to work a study out for, every one with every
/// other. Where one is empty, what the study itself says is used.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Tries {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub made: Vec<Made>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    /// Shares of the full room, for joins without loads.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<String>,
}

impl Tries {
    pub fn is_empty(&self) -> bool {
        *self == Tries::default()
    }
}

impl JoinStudy {
    /// The study once for each combination of what is to be tried, no two alike.
    pub fn variants(&self) -> Vec<JoinStudy> {
        fn or<T: Clone>(v: &[T], one: &T) -> Vec<T> {
            if v.is_empty() { vec![one.clone()] } else { v.to_vec() }
        }
        // without loads there is no best one: thick members and few, thin ones and many, heavier and lighter are shown to choose from
        let or_two = |v: &[String], one: &String, by: f64| match v {
            [] if self.unloaded && !one.trim().is_empty() => vec![one.clone(), turned(one, |v| (v * by * 100.0).round() / 100.0, |e| format!("{by} * ({e})"))],
            v => or(v, one),
        };
        let mut out: Vec<JoinStudy> = Vec::new();
        for material in or(&self.tries.materials, &self.material) {
            for made in or(&self.tries.made, &self.wishes.made) {
                for fills in if self.unloaded { or_two(&self.tries.fills, &self.wishes.fills, 0.55) } else { vec![self.wishes.fills.clone()] } {
                    for member in or_two(&self.tries.members, &self.wishes.member, 0.6) {
                        let wishes = Wishes { made: made.clone(), member, fills: fills.clone(), ..self.wishes.clone() };
                        let one = JoinStudy { material: material.clone(), wishes, tries: Tries::default(), ..self.clone() };
                        if !out.contains(&one) {
                            out.push(one);
                        }
                    }
                }
            }
        }
        out
    }
}

/// What a study of the finished shape gave for one load case. A figure is missing where the shape
/// does not carry the case.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CaseFigures {
    pub name: String,
    /// Highest stress (MPa), the yield stress over it, and the largest movement (mm).
    pub stress: Option<f64>,
    pub safety: Option<f64>,
    pub movement: Option<f64>,
    /// The lowest natural frequency (Hz), where one was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency: Option<f64>,
    /// How much warmer it was (K), and the highest stress of that alone (MPa).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rise: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heat_alone: Option<f64>,
}

/// Which cells of a box are filled, written short: lengths of empty and full runs in turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellShape {
    pub origin: [f64; 3],
    pub cell: f64,
    pub dims: [usize; 3],
    runs: String,
    /// How full the cells near the surface were, from 0 to 1, two characters each: what a smooth
    /// surface is made from.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    near: String,
}

/// The digits of [`CellShape::near`].
const DIGITS: &[u8; 64] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-_";

impl CellShape {
    pub fn new(origin: [f64; 3], cell: f64, dims: [usize; 3], full: &[bool]) -> CellShape {
        let mut lengths = Vec::new();
        let (mut now, mut n) = (false, 0usize);
        for f in full {
            if *f != now {
                lengths.push(n);
                (now, n) = (*f, 0);
            }
            n += 1;
        }
        lengths.push(n);
        CellShape { origin, cell, dims, runs: lengths.iter().map(|l| format!("{l:x}")).collect::<Vec<_>>().join(" "), near: String::new() }
    }

    /// Which cells are within three of one of the other kind.
    fn by_surface(&self, cells: &[bool]) -> Vec<bool> {
        let n = self.dims;
        let step = [1, n[0], n[0] * n[1]];
        let at = |e: usize, a: usize| e / step[a] % n[a];
        let mut out: Vec<bool> = (0..cells.len()).map(|e| (0..3).any(|a| (at(e, a) > 0 && cells[e - step[a]] != cells[e]) || (at(e, a) + 1 < n[a] && cells[e + step[a]] != cells[e]))).collect();
        for a in 0..3 {
            let from = out.clone();
            (0..out.len()).for_each(|e| out[e] = (at(e, a).saturating_sub(3)..(at(e, a) + 4).min(n[a])).any(|i| from[e - at(e, a) * step[a] + i * step[a]]));
        }
        out
    }

    /// Keeps how full each cell was as well, where that matters: near the surface.
    pub fn with_field(mut self, field: &[f32]) -> CellShape {
        let Some(cells) = self.cells().filter(|c| c.len() == field.len()) else { return self };
        self.near = self.by_surface(&cells).iter().zip(field).filter(|n| *n.0).flat_map(|(_, v)| { let v = (v.clamp(0.0, 1.0) * 4095.0).round() as usize; [DIGITS[v / 64] as char, DIGITS[v % 64] as char] }).collect();
        self
    }

    /// How full the cells were, those further from the surface quite; none when that was not kept or
    /// is damaged.
    pub fn field(&self) -> Option<Vec<f32>> {
        let cells = self.cells()?;
        let near = self.by_surface(&cells);
        let digits = self.near.bytes().map(|b| DIGITS.iter().position(|d| *d == b)).collect::<Option<Vec<_>>>()?;
        if digits.len() != 2 * near.iter().filter(|n| **n).count() || (digits.is_empty() && !cells.is_empty()) {
            return None;
        }
        let mut kept = digits.chunks_exact(2).map(|d| (d[0] * 64 + d[1]) as f32 / 4095.0);
        Some(near.iter().zip(&cells).map(|(n, c)| if *n { kept.next().unwrap_or(0.0) } else { *c as u8 as f32 }).collect())
    }

    /// The cells again; none when the text is damaged, whatever sizes it names.
    pub fn cells(&self) -> Option<Vec<bool>> {
        let count = self.dims.iter().try_fold(1usize, |a, b| a.checked_mul(*b)).filter(|c| *c <= 100_000_000)?;
        let lengths = self.runs.split(' ').map(|l| usize::from_str_radix(l, 16).ok()).collect::<Option<Vec<_>>>()?;
        if lengths.iter().try_fold(0usize, |a, b| a.checked_add(*b)) != Some(count) {
            return None;
        }
        Some(lengths.iter().enumerate().flat_map(|(i, l)| std::iter::repeat_n(i % 2 == 1, *l)).collect())
    }
}

/// How the smooth part of an outcome was made, and what else is known of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Smoothed {
    /// How much fuller than its cells (mm).
    pub fuller: f64,
    /// Where the stress was too high: places (mm) that were made thicker, and by how much (mm).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thicker: Vec<[f64; 4]>,
    /// The furthest its surface is from theirs (mm).
    pub off: f64,
    /// The least safety by a study with cells half as large.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finer: Option<f64>,
    /// Whether that study keeps all that was asked for as well.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finer_holds: Option<bool>,
    /// What its figures come from and how far they go, in words. Up to version 0.1.0.253 nothing was said; they came from cubes.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub judge: String,
}

/// How far it can be said that an outcome holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    No,
    /// It is whole and can be made, but nobody said what it has to carry.
    Unknown,
    /// With the cells it was found with, but not with cells half as large.
    CoarseOnly,
    /// With the cells it was found with; finer ones were not tried.
    CoarseTried,
    Holds,
}

impl Verdict {
    pub fn new(holds: bool, finer: Option<bool>) -> Verdict {
        match (holds, finer) {
            (false, _) => Verdict::No,
            (true, Some(false)) => Verdict::CoarseOnly,
            (true, None) => Verdict::CoarseTried,
            (true, Some(true)) => Verdict::Holds,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Verdict::No => "limits not met",
            Verdict::Unknown => "strength not known: no loads were given",
            Verdict::CoarseOnly => "holds with coarse cells only",
            Verdict::CoarseTried => "holds with coarse cells, finer ones not tried",
            Verdict::Holds => "holds",
        }
    }
}

/// One answer to a study, kept with the design.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct JoinOutcome {
    /// The name of the study, and what was tried of it.
    pub study: String,
    pub material: String,
    pub wishes: Wishes,
    /// The loads were made up, as none were given: its strength is not known.
    #[serde(skip_serializing_if = "no")]
    pub unloaded: bool,
    /// Stands for all it was worked out from; another one means that it is out of date.
    pub stamp: String,
    /// Why there is no shape; empty when there is one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub failed: String,
    /// All that was asked for is kept, by a study of the finished shape.
    pub holds: bool,
    pub settled: bool,
    pub steps: usize,
    /// How long it took (s).
    pub seconds: f64,
    /// With the places (g, mm³).
    pub mass: f64,
    pub volume: f64,
    /// Separate pieces it is in.
    pub pieces: usize,
    /// Its thinnest member (mm), to about a cell.
    pub thinnest: f64,
    /// Cells that hang free when it is printed upwards along z at 45°.
    pub hanging: usize,
    pub cases: Vec<CaseFigures>,
    /// The finished part measured against the way it is made, in words, and whether some of it misses that.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub process: Vec<String>,
    #[serde(skip_serializing_if = "no")]
    pub process_off: bool,
    /// Which way its smooth shape is made from its cells: 0 as up to version 0.1.0.245, 1 between that and the next release, 2 in 0.1.0.253, 3 since. Its figures are of the shape it had.
    #[serde(skip_serializing_if = "first")]
    pub smoothing: u32,
    /// It is printed, and something of it hangs in the air.
    #[serde(skip_serializing_if = "no")]
    pub supports: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shape: Option<CellShape>,
    /// When there is one, mass, volume, `holds` and the cases are those of the smooth part, and else
    /// those of the cells.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smooth: Option<Smoothed>,
}

impl JoinOutcome {
    /// How sure it is that it holds, and beside that whether it needs supports in the printer.
    pub fn result(&self) -> String {
        format!("{}{}", self.verdict().words(), if self.supports { ", NEEDS SUPPORTS" } else { "" })
    }

    /// What was asked for beside the limits all have: how strong or how light, and how warm it was. With what the
    /// temperature alone does.
    pub fn asked(&self) -> String {
        let w = &self.wishes;
        if self.unloaded {
            return format!("no loads were given: {} % of its full room, stiff every way", w.fills.trim());
        }
        let mut out = if !w.weighs.trim().is_empty() {
            format!("the strongest of no more than {} g", w.weighs.trim())
        } else if !w.fills.trim().is_empty() {
            format!("the strongest of no more than {} % of its full room", w.fills.trim())
        } else {
            format!("the lightest with a safety of {}", w.safety.trim())
        };
        for c in &self.cases {
            if let Some(t) = c.rise {
                out += &format!("; {} {} K {}", c.name, t.abs(), if t < 0.0 { "colder" } else { "warmer" });
                if let Some(h) = c.heat_alone {
                    out += &format!(", which alone makes {h:.1} MPa");
                }
            }
        }
        out
    }

    pub fn verdict(&self) -> Verdict {
        if self.unloaded {
            return if self.holds { Verdict::Unknown } else { Verdict::No };
        }
        Verdict::new(self.holds, self.smooth.as_ref().and_then(|s| s.finer_holds))
    }

    /// The least safety and the largest movement over all cases.
    ///
    /// None where the loads were made up: nobody is to take such a figure for the strength of the part.
    pub fn worst(&self) -> Option<(f64, f64)> {
        if self.unloaded {
            return None;
        }
        let v = self.cases.iter().map(|c| c.safety.zip(c.movement)).collect::<Option<Vec<_>>>()?;
        v.into_iter().reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Whether this one is as good as another in weight, safety and movement, and better in one. One that
    /// holds less surely beats none.
    pub fn beats(&self, other: &JoinOutcome) -> bool {
        let (Some(a), Some(b)) = (self.worst(), other.worst()) else { return false };
        let good = self.holds && other.holds && self.verdict() >= other.verdict() && self.mass <= other.mass && a.0 >= b.0 && a.1 <= b.1;
        good && (self.mass < other.mass || a.0 > b.0 || a.1 < b.1)
    }
}
