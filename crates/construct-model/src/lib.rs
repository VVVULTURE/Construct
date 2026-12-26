//! The parametric document.
//!
//! A [`Document`] is pure data: parameters, an ordered timeline of [`Feature`]s and a rollback
//! marker. It never holds kernel geometry. The [`engine::Engine`] replays the timeline through a
//! [`construct_geom::KernelSession`] to produce a [`engine::Scene`]. Every change to a document
//! goes through a [`command::Command`], which is what undo, scripting and the CLI share.
//!
//! Persistent references to faces and edges are names derived from operation lineage
//! (see [`naming`]), never kernel handles, so they survive recompute.

pub mod generative;
pub mod asm;
pub mod boss;
pub mod callout;
pub mod command;
pub mod component;
pub mod decal;
pub mod drawing;
pub mod engine;
pub mod loft;
pub mod look;
pub mod graded;
pub mod plastic;
pub mod rules;
pub mod material;
pub mod measure;
pub mod animation;
pub mod mechanism;
pub mod motion;
pub mod rendering;
pub mod views;
pub mod sheetmetal;
pub mod naming;
pub mod snap;
pub mod thread;
mod plain;
mod wall;

pub use boss::{Boss, BossHole, BossRibs};
pub use component::Component;
pub use motion::MotionStudy;
pub use snap::Snap;
use construct_geom::BoolOp;
pub use construct_geom::Meeting;
use construct_params::{LengthUnit, ParamTable};
use construct_sketch::Sketch2d;
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub use construct_geom as geom;
pub use construct_params as params;
pub use construct_sketch as sketch;

/// The number of the build, which the releases are counted by. None for one built by hand.
pub const BUILD: Option<&str> = option_env!("CONSTRUCT_BUILD");

/// The version as the releases are named: 0.1.0.245, or 0.1.0 for one built by hand.
pub fn version() -> String {
    BUILD.map_or(env!("CARGO_PKG_VERSION").into(), |b| format!("{}.{b}", env!("CARGO_PKG_VERSION")))
}

/// The newest document format this build knows. Readers accept this and older; what is written is
/// what the design needs, see [`Document::format_needed`].
pub const FORMAT_VERSION: u32 = 10;

/// The newest rules a step can be made under. A step keeps those it was made under for good, so that no design comes out
/// otherwise than when it was drawn; only what is made anew goes by the newest. Set where a step enters a design, in
/// `Command::AddFeature` and `Command::Bake`, and read in the engine.
///
/// - 0: as up to 0.1.0.245. Nothing is written in the file.
/// - 1, [`NO_MARKS`]: a tool that only touches a face leaves no outline of itself on it (`KernelSession::without_marks`).
/// - 2, [`ROUNDS_STAY`]: a round beside a face that Replace Face puts higher goes along whole.
/// - 3, [`OPENINGS_FOLLOW`]: where Shell opens a part of a flat face, the opening follows the walls that lean beside it.
/// - 4, [`ROUND_THE_SIDE`]: a curve that Split Face carries past the side of a bent face cuts front and back. Before, it was one or
///   both by the last digits, and so by the computer.
///
/// Which steps they say something of: the first [`FeatureKind::cuts_or_joins`], the others the kinds they name. A step gets no higher number than says something of its
/// kind ([`FeatureKind::rules`]), as versions that do not know the number refuse the whole design.
pub const RULES: u32 = ROUND_THE_SIDE;
pub const NO_MARKS: u32 = 1;
pub const ROUNDS_STAY: u32 = 2;
pub const OPENINGS_FOLLOW: u32 = 3;
pub const ROUND_THE_SIDE: u32 = 4;

/// How many times a mistake was mended that had given steps a wrong shape without a word. Such a step comes out right in
/// every design, also in those made before. In one saved before the mend it warns, for what stands on it may have to be
/// looked at. A design is always saved with the newest number, so that this is said once.
///
/// - 1, after 0.1.0.245: cuts through corners, curves that turn back, hollow bodies turned inside out (Split Face).
/// - 2, after 0.1.0.260: rings divided by a plane or where they turn away.
pub const MENDS: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FeatureId(pub u32);

impl std::fmt::Display for FeatureId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "f{}", self.0)
    }
}

/// A body's identity: the feature that created it and its index among that feature's bodies.
/// A body keeps its id while later features join to it, cut it, fillet it and so on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BodyId(pub FeatureId, pub u32);

impl std::fmt::Display for BodyId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.0, self.1)
    }
}

impl std::str::FromStr for BodyId {
    type Err = String;
    /// Parses the `f2.0` form that `Display` writes.
    fn from_str(t: &str) -> Result<Self, String> {
        let bad = || format!("not a body id: {t:?}");
        let (f, i) = t.strip_prefix('f').and_then(|r| r.split_once('.')).ok_or_else(bad)?;
        Ok(BodyId(FeatureId(f.parse().map_err(|_| bad())?), i.parse().map_err(|_| bad())?))
    }
}

/// Maps keyed by body, written with `f2.0` string keys (JSON object keys must be strings).
mod body_map {
    use super::BodyId;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::collections::BTreeMap;

    pub fn serialize<V: Serialize, S: Serializer>(m: &BTreeMap<BodyId, V>, s: S) -> Result<S::Ok, S::Error> {
        let keyed: BTreeMap<String, &V> = m.iter().map(|(k, v)| (k.to_string(), v)).collect();
        keyed.serialize(s)
    }

    pub fn deserialize<'de, V: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<BodyId, V>, D::Error> {
        let keyed: BTreeMap<String, V> = BTreeMap::deserialize(d)?;
        keyed.into_iter().map(|(k, v)| k.parse().map(|b| (b, v)).map_err(serde::de::Error::custom)).collect()
    }
}

/// A geometric hint recorded when a reference was picked, used to repair it when the name no
/// longer matches exactly.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hint {
    pub point: DVec3,
    /// Face normal, or edge direction (unsigned) for edges.
    pub dir: DVec3,
    /// How many pieces its face or edge was in, itself among them (see `naming::pieces`), as the
    /// numbers of pieces mean others once there are more or fewer; 0 where that is not known.
    #[serde(default, skip_serializing_if = "no_pieces")]
    pub of: u32,
}

fn no_pieces(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FaceRef {
    pub body: BodyId,
    pub name: String,
    pub hint: Option<Hint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeRef {
    pub body: BodyId,
    pub name: String,
    pub hint: Option<Hint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OriginPlane {
    XY,
    XZ,
    YZ,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PlaneRef {
    Origin(OriginPlane),
    /// A planar face.
    Face(FaceRef),
    /// A construction plane feature.
    Construction(FeatureId),
    /// A copy a pattern of a construction plane makes, by its number (the original is 1).
    Copy(FeatureId, u32),
    /// Where one was once: what it was on may be gone, or elsewhere.
    Fixed(construct_geom::Frame3),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OriginAxis {
    X,
    Y,
    Z,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AxisRef {
    Origin(OriginAxis),
    /// A line of a sketch, in the sketch's plane.
    SketchLine {
        sketch: FeatureId,
        curve: u32,
    },
    /// A straight edge, or the axis of a circular edge.
    Edge(EdgeRef),
    /// A construction axis feature.
    Construction(FeatureId),
    /// A copy a pattern of a construction axis makes, by its number (the original is 1).
    Copy(FeatureId, u32),
}

/// Geometry an assembly constraint refers to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeoRef {
    /// A planar face (its plane) or a cylindrical/conical face (its axis).
    Face(FaceRef),
    /// A circular edge (its axis) or a straight edge (its line).
    Edge(EdgeRef),
    Plane(PlaneRef),
    Axis(AxisRef),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AsmKind {
    /// Faces against each other, `value` apart.
    Mate,
    /// Faces facing the same way, `value` apart.
    Flush,
    /// Axes in line.
    Concentric,
    /// `value` between the normals or axes.
    Angle,
    Parallel,
}

impl AsmKind {
    pub const ALL: [AsmKind; 5] = [AsmKind::Mate, AsmKind::Flush, AsmKind::Concentric, AsmKind::Angle, AsmKind::Parallel];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsmConstraint {
    pub kind: AsmKind,
    /// On the moving body.
    pub a: GeoRef,
    /// Fixed: another body, or the origin and construction geometry.
    pub b: GeoRef,
    /// Gap (Mate, Flush) or angle (Angle); empty means zero.
    #[serde(default)]
    pub value: String,
}

/// How a sketch's curves are carried onto a face.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum CurveWay {
    /// Square to the sketch.
    #[default]
    Normal,
    /// Along an axis or edge, either way.
    Along(AxisRef),
    /// Each point to the nearest one on the face.
    Closest,
}

/// What splits faces, other than sketch curves.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FaceCutter {
    Plane(PlaneRef),
    /// A surface or a solid, where it crosses them.
    Body(BodyId),
    /// One face; with `extend` a flat one goes on past its edges.
    Face { face: FaceRef, extend: bool },
}

/// What a Trim cuts with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SplitTool {
    /// A surface right across the body, or a solid.
    Body(BodyId),
    /// One face of another body. Flat and closed round faces go on past their edges.
    Face(FaceRef),
    /// An origin or construction plane, without end.
    Plane(PlaneRef),
}

/// How a patch meets one edge in a way of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeMeeting {
    pub edge: EdgeRef,
    pub how: Meeting,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub flip: bool,
}

/// A patch's meeting, also as the yes or no of older designs.
fn meeting<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Meeting, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either {
        Tangent(bool),
        How(Meeting),
    }
    Ok(match Either::deserialize(d)? {
        Either::Tangent(false) => Meeting::Touch,
        Either::Tangent(true) => Meeting::Tangent,
        Either::How(m) => m,
    })
}

/// Which way a ruled surface leaves its edges.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum RuledWay {
    /// On from the edges' faces.
    #[default]
    Tangent,
    /// Square to the edges' faces.
    Normal,
    /// Along an axis or edge.
    Along(AxisRef),
}

/// Which openings Untrim fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UntrimLoops {
    #[default]
    All,
    /// Only the holes.
    Inside,
    /// Only the outer edge.
    Outside,
    /// Only the openings the picked edges go round, whichever kind they are.
    Picked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TrimTool {
    /// Removes the part on the plane's normal side.
    Plane(PlaneRef),
    /// Removes the part inside a solid body, or on the side a surface's normals point to.
    Body(BodyId),
}

/// A named variant of the design: applying it sets these parameters and suppresses or
/// restores these features.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Configuration {
    pub name: String,
    /// Parameter name → expression.
    #[serde(default)]
    pub params: Vec<(String, String)>,
    /// Feature → suppressed.
    #[serde(default)]
    pub suppressed: Vec<(FeatureId, bool)>,
    /// Materials and appearances of the bodies that had any; `None` in configurations from
    /// before they were kept, which leave them alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub styles: Option<Vec<BodyStyle>>,
    /// The angle and offset of the joints, as they are typed there: blank is at rest, or going along in a closed chain. Joints
    /// that are not in it stay as they are, as do those that follow another.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joints: Vec<(FeatureId, [String; 2])>,
}

impl Configuration {
    /// The design's parameters with those of this one put in, all of them together.
    pub fn table(&self, doc: &Document) -> Result<ParamTable, String> {
        let mut table = doc.params.clone();
        for (pn, expr) in &self.params {
            let Some(q) = table.params.iter_mut().find(|q| q.name == *pn) else {
                return Err(format!("configuration {}: parameter {pn} no longer exists", self.name));
            };
            q.expr.clone_from(expr);
        }
        Ok(table)
    }
}

/// A selection kept by a name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectionSet {
    pub name: String,
    pub of: Vec<Chosen>,
}

/// One thing of a selection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Chosen {
    Face(FaceRef),
    Edge(EdgeRef),
    Body(BodyId),
    /// A sketch, plane, axis, point or joint.
    Feature(FeatureId),
}

impl Chosen {
    pub fn body(&self) -> Option<BodyId> {
        match self {
            Chosen::Face(f) => Some(f.body),
            Chosen::Edge(e) => Some(e.body),
            Chosen::Body(b) => Some(*b),
            Chosen::Feature(_) => None,
        }
    }
}

/// What a configuration keeps of a body besides its shape; a blank is "none of its own".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BodyStyle {
    pub body: BodyId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgb: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<look::Surface>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// Appearances of single faces, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub faces: BTreeMap<String, look::Look>,
}

impl BodyStyle {
    /// Its appearance; whether there is such a material is for the design to say.
    pub fn check(&self) -> Result<(), String> {
        self.faces.values().try_for_each(look::Look::check)?;
        // the same limits as a whole appearance
        look::Look {
            rgb: self.rgb.unwrap_or_default(),
            surface: self.finish.unwrap_or(look::Surface { metal: 0.0, roughness: 0.0, clear: 0.0 }),
            texture: self.texture.clone().unwrap_or_else(|| "None".into()),
        }
        .check()
    }
}

/// Something the user wants known about a body: a vendor, a finish, a part number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Property {
    pub name: String,
    #[serde(default)]
    pub value: String,
    /// Shown in the bill of materials.
    #[serde(default = "yes")]
    pub listed: bool,
}

impl Default for Property {
    fn default() -> Self {
        Property { name: String::new(), value: String::new(), listed: true }
    }
}

fn yes() -> bool {
    true
}

/// A row of the parts list for something that is not modelled: a screw, glue, packaging.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtraPart {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material: String,
    #[serde(default = "one")]
    pub qty: u32,
    /// Of one, grams; none: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass_g: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<Property>,
}

fn one() -> u32 {
    1
}

impl Default for ExtraPart {
    fn default() -> Self {
        ExtraPart { name: String::new(), material: String::new(), qty: 1, mass_g: None, properties: vec![] }
    }
}

impl ExtraPart {
    pub const MOST: u32 = 1_000_000;

    /// Without the spaces around its texts.
    pub fn tidy(mut self) -> Self {
        for t in [&mut self.name, &mut self.material].into_iter().chain(self.properties.iter_mut().flat_map(|p| [&mut p.name, &mut p.value])) {
            *t = t.trim().into();
        }
        self
    }
}

pub fn check_extra_parts(all: &[ExtraPart]) -> Result<(), String> {
    for p in all {
        let name = p.name.trim();
        if name.is_empty() {
            return Err("a part needs a name".into());
        }
        if p.name.chars().chain(p.material.chars()).any(char::is_control) {
            return Err(format!("part '{}' must be one line of text", name.replace(char::is_control, " ")));
        }
        if !(1..=ExtraPart::MOST).contains(&p.qty) {
            return Err(format!("{name}: the quantity must be from 1 to {}", ExtraPart::MOST));
        }
        if p.mass_g.is_some_and(|m| !m.is_finite() || m < 0.0) {
            return Err(format!("{name}: the mass cannot be less than nothing"));
        }
        check_properties(&p.properties).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

/// An analysis kept with the design, to be shown again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedAnalysis {
    pub name: String,
    pub kind: AnalysisKind,
}

/// Lengths in mm, angles in degrees.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AnalysisKind {
    Zebra,
    /// Along one of the axes, either way.
    Draft { pull: glam::DVec3, threshold: f64 },
    CurvatureMap { radius: f64 },
    EnvironmentMap,
    MinimumRadius { largest: f64, smallest: f64, sharp: bool },
    Accessibility { from: glam::DVec3 },
    /// By the design's plastic rule, for a mould that opens along an axis both ways.
    DesignAdvice { pull: glam::DVec3 },
    /// The tallest tooth in percent of the model's size.
    CurvatureComb { edges: Vec<(BodyId, String)>, teeth: u32, tallest: f64 },
    Isocurves { faces: Vec<(BodyId, String)>, lines: u32, u: bool, v: bool, combs: bool, teeth: u32, tallest: f64 },
}

impl AnalysisKind {
    pub fn title(&self) -> &'static str {
        match self {
            AnalysisKind::Zebra => "Zebra",
            AnalysisKind::Draft { .. } => "Draft",
            AnalysisKind::CurvatureMap { .. } => "Curvature Map",
            AnalysisKind::EnvironmentMap => "Environment Map",
            AnalysisKind::MinimumRadius { .. } => "Minimum Radius",
            AnalysisKind::Accessibility { .. } => "Accessibility",
            AnalysisKind::DesignAdvice { .. } => "Design Advice",
            AnalysisKind::CurvatureComb { .. } => "Curvature Comb",
            AnalysisKind::Isocurves { .. } => "Isocurves",
        }
    }

    fn check(&self) -> Result<(), &'static str> {
        let combs = |teeth: u32, tallest: f64| if (2..=100).contains(&teeth) && (0.1..=100.0).contains(&tallest) { Ok(()) } else { Err("a comb has 2 to 100 teeth, the tallest 0.1 to 100 percent of the model's size") };
        let size = |r: f64| (0.001..=1e5).contains(&r);
        match self {
            AnalysisKind::Zebra | AnalysisKind::EnvironmentMap => Ok(()),
            AnalysisKind::Draft { pull, .. } | AnalysisKind::DesignAdvice { pull } if !glam::DVec3::AXES.iter().any(|a| *pull == *a || *pull == -*a) => Err("the pull direction must be along an axis"),
            AnalysisKind::Draft { threshold, .. } if !(0.0..=45.0).contains(threshold) => Err("the threshold must be from 0 to 45 degrees"),
            AnalysisKind::Draft { .. } | AnalysisKind::DesignAdvice { .. } => Ok(()),
            AnalysisKind::CurvatureMap { radius } => if (0.01..=1e5).contains(radius) { Ok(()) } else { Err("the reference radius must be from 0.01 to 100000 mm") },
            AnalysisKind::MinimumRadius { largest, smallest, .. } => if size(*largest) && size(*smallest) && smallest <= largest { Ok(()) } else { Err("tool radii must be from 0.001 to 100000 mm, the smallest not over the largest") },
            AnalysisKind::Accessibility { from } => if (from.length() - 1.0).abs() < 1e-6 { Ok(()) } else { Err("the direction must have a length of 1") },
            AnalysisKind::CurvatureComb { edges, teeth, tallest } => if edges.is_empty() { Err("there are no edges") } else { combs(*teeth, *tallest) },
            AnalysisKind::Isocurves { faces, .. } if faces.is_empty() => Err("there are no faces"),
            AnalysisKind::Isocurves { lines, u, v, .. } if !(1..=20).contains(lines) || !(*u || *v) => Err("there must be 1 to 20 lines, along u, v or both"),
            AnalysisKind::Isocurves { teeth, tallest, .. } => combs(*teeth, *tallest),
        }
    }
}

/// Every kept analysis has a name of its own and settings that can be shown.
pub fn check_analyses(all: &[SavedAnalysis]) -> Result<(), String> {
    for (i, a) in all.iter().enumerate() {
        if a.name.trim().is_empty() || a.name.chars().any(char::is_control) {
            return Err("an analysis needs a name of one line".into());
        }
        if all[..i].iter().any(|b| b.name.trim().to_lowercase() == a.name.trim().to_lowercase()) {
            return Err(format!("there are two analyses called '{}'", a.name.trim()));
        }
        a.kind.check().map_err(|e| format!("{}: {e}", a.name.trim()))?;
    }
    Ok(())
}

/// Every property has a name of its own, and both texts are one line.
pub fn check_properties(p: &[Property]) -> Result<(), String> {
    for (i, a) in p.iter().enumerate() {
        if a.name.trim().is_empty() {
            return Err("a property needs a name".into());
        }
        if a.name.chars().chain(a.value.chars()).any(char::is_control) {
            return Err(format!("property '{}' must be one line of text", a.name.trim()));
        }
        if p[..i].iter().any(|b| b.name.trim().to_lowercase() == a.name.trim().to_lowercase()) {
            return Err(format!("there are two properties called '{}'", a.name.trim()));
        }
    }
    Ok(())
}

/// Turned about an axis through the origin, then moved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Placed {
    pub translate: [String; 3],
    pub axis: OriginAxis,
    pub angle: String,
}

impl Default for Placed {
    fn default() -> Self {
        let no = || "0".to_string();
        Placed { translate: [no(), no(), no()], axis: OriginAxis::Z, angle: no() }
    }
}

/// A parameter of a derived design, and what it is called here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedParam {
    pub from: String,
    pub to: String,
}

impl FeatureKind {
    /// The newest rules that say something of such a step, see [`RULES`].
    pub fn rules(&self) -> u32 {
        match self {
            // (what a script makes goes by the rules of the step it runs in)
            FeatureKind::SplitFace { sketch: Some(_), by: None, .. } | FeatureKind::Custom { .. } => ROUND_THE_SIDE,
            FeatureKind::Shell { .. } => OPENINGS_FOLLOW,
            FeatureKind::ReplaceFace { .. } => ROUNDS_STAY,
            _ => NO_MARKS,
        }
    }

    /// Whether it cuts, joins or parts bodies with the kernel's boolean, which the rules it was made under have a say in (see
    /// [`RULES`]); where it only makes a body of its own it does not. Every kind has to be in one of the lists, and the
    /// engine checks in builds with assertions that no other comes to a boolean.
    pub fn cuts_or_joins(&self) -> bool {
        use FeatureKind as K;
        match self {
            K::Combine { .. } | K::FeaturePattern { .. } | K::FeatureMirror { .. } | K::Hole { .. }
            | K::ReplaceFace { .. } | K::Loft { .. } | K::BoundaryFill { .. } | K::SilhouetteSplit { .. }
            | K::Split { .. } | K::Lip { .. } | K::GeometricPattern { .. } | K::Snap { .. } | K::Boss { .. }
            | K::Rest { .. } | K::Emboss { .. } | K::Trim { .. } | K::EdgeFlange { .. } | K::JoinByBend { .. }
            | K::CornerClosure { .. } | K::Rip { .. } | K::Bend { .. } | K::Custom { .. } => true,
            K::Form { op, .. } | K::Primitive { op, .. } | K::Extrude { op, .. } | K::Revolve { op, .. } | K::Sweep { op, .. }
            | K::Coil { op, .. } | K::ContourFlange { op, .. } | K::Pipe { op, .. } | K::Thicken { op, .. } | K::Text { op, .. } => *op != BodyOp::NewBody,
            K::Sketch { .. } | K::ConstructionPlane { .. } | K::ConstructionPlaneBy { .. }
            | K::ConstructionAxis { .. } | K::ConstructionPoint { .. } | K::ConstructionPattern { .. }
            | K::SurfacePrimitive { .. } | K::Fillet { .. } | K::Chamfer { .. } | K::Shell { .. } | K::Move { .. }
            | K::ComponentOrigin { .. } | K::Occurrence { .. } | K::OccurrencePattern { .. } | K::Mirror { .. }
            | K::Align { .. } | K::SplitFace { .. } | K::Extend { .. } | K::Pattern { .. } | K::MeshEdit { .. }
            | K::SurfaceLoft { .. } | K::SurfaceSweep { .. } | K::Draft { .. } | K::Thread { .. }
            | K::PressPull { .. } | K::MoveFaces { .. } | K::DeleteFace { .. } | K::SurfaceExtrude { .. }
            | K::SurfaceRevolve { .. } | K::Patch { .. } | K::Stitch { .. } | K::Repair { .. }
            | K::BoundaryPatch { .. } | K::Blend { .. } | K::Ruled { .. } | K::Untrim { .. } | K::Constrain { .. }
            | K::Unstitch { .. } | K::ReverseNormal { .. } | K::Rib { .. } | K::Joint { .. } | K::CloseLoop { .. }
            | K::OffsetSurface { .. } | K::OffsetBody { .. } | K::Unfold { .. } | K::MeshToBrep { .. }
            | K::Scale { .. } | K::Derive { .. } | K::Insert { .. } | K::Base { .. } | K::Around { .. } | K::ImportStep { .. }
            | K::ImportMesh { .. } => false,
        }
    }
}

/// A derived document as embedded: the document and its own embedded files.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DerivedSource {
    pub document: Document,
    #[serde(default)]
    pub attachments: BTreeMap<String, Vec<u8>>,
}

/// What a mesh edit does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum MeshOp {
    /// Weld, drop degenerate and duplicate triangles, and orient consistently outward.
    Repair,
    /// Close each hole with a fan of triangles.
    FillHoles,
    /// Taubin smoothing: passes and factor (0..1).
    Smooth { iterations: String, factor: String },
    /// Fewer triangles by merging vertices on a grid of this size.
    Reduce { cell: String },
    /// Fewer triangles where they are not needed, until it is as far off as `off` anywhere or
    /// `left` triangles are left; the other is empty.
    Simplify {
        #[serde(default)]
        off: String,
        #[serde(default)]
        left: String,
    },
    /// Split the mesh into face groups at edges sharper than this angle.
    FaceGroups { angle: String },
    /// Make one group of these (numbered as in their names, g1, g2, ...); it takes the lowest
    /// number and the others keep theirs.
    CombineGroups { groups: Vec<u32> },
    /// Take these groups' triangles out of the mesh, leaving holes.
    DeleteGroups { groups: Vec<u32> },
    /// Cut along a plane moved `offset` along its normal; `cap` closes the cut with a flat face.
    /// Keeping both sides makes the side below a body of its own.
    PlaneCut { plane: PlaneRef, offset: String, keep: KeepSide, cap: bool },
    /// Fill the part with the walls of a repeating surface, under a solid skin. Takes a solid as
    /// well, which becomes a mesh. `detail` is the finest size made; empty takes half of the
    /// thinnest wall.
    Lattice {
        surface: LatticeSurface,
        cell: String,
        wall: String,
        skin: String,
        detail: String,
        /// See [`FeatureKind::large_mut`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        large: Option<bool>,
    },
}

/// The repeating surface whose walls a lattice is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum LatticeSurface {
    #[default]
    Gyroid,
    SchwarzP,
    Diamond,
}

/// Which side of a cutting plane stays; above is where its normal points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeepSide {
    Above,
    Below,
    Both,
}

/// A linear static stress study of one body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StressStudy {
    pub name: String,
    pub body: BodyId,
    /// Mesh cell size (expression).
    pub cell: String,
    /// Material from `material::LIBRARY`; empty uses the body's material, else steel.
    #[serde(default)]
    pub material: String,
    pub fixed: Vec<FaceRef>,
    /// Faces held in some directions only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sliding: Vec<SlidingFaces>,
    pub loads: Vec<StudyLoad>,
    /// A uniform temperature rise (K) over the stress-free state; empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub delta_t: String,
    /// Thermal stress from a thermal study's temperatures (by name), over this stress-free
    /// temperature (°C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal: Option<(String, String)>,
    /// What the part is divided into.
    #[serde(default, skip_serializing_if = "StudyElements::is_auto")]
    pub elements: StudyElements,
    /// What it takes into account beyond small movements of a springy material.
    #[serde(default, skip_serializing_if = "Beyond::is_none")]
    pub beyond: Beyond,
    /// What happens in time, in the place of a load that rests on the part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<StudyEvent>,
}

/// What happens to a part in time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudyEvent {
    pub what: Happens,
    /// How long to look (ms); empty for as long as it takes to see it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub look: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Happens {
    /// The loads are there all at once and stay.
    Sudden,
    /// They come and go again within so many ms, the most half way.
    Blow { lasts: String },
    /// The part falls on a hard floor from so high (a length), this way down. Supports and loads do not count.
    Falls { height: String, down: [String; 3] },
}

/// What a stress study takes into account beyond small movements of a material that springs back.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Beyond {
    /// The part's change of shape while it moves.
    #[serde(default)]
    pub large: bool,
    /// The material yields above its yield strength.
    #[serde(default)]
    pub yields: bool,
    /// By how much the yield stress rises for a plastic strain of 1 (MPa); empty for not at all.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rise: String,
    /// The load is taken off again, to see what stays.
    #[serde(default)]
    pub let_go: bool,
}

impl Beyond {
    pub fn is_none(&self) -> bool {
        !self.large && !self.yields
    }
}

/// The elements a stress study is made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StudyElements {
    /// Those that follow the surface where the part can be filled with them, else cubes. The result says which.
    #[default]
    Auto,
    Cubes,
    Surface,
}

impl StudyElements {
    pub fn is_auto(&self) -> bool {
        *self == StudyElements::Auto
    }
}

/// Faces that cannot move along some of X, Y and Z, and slide freely along the others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlidingFaces {
    pub faces: Vec<FaceRef>,
    /// Held along X, Y, Z.
    pub hold: [bool; 3],
}

/// A steady-state thermal study of one body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThermalStudyDef {
    pub name: String,
    pub body: BodyId,
    pub cell: String,
    #[serde(default)]
    pub material: String,
    pub loads: Vec<ThermalLoadDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ThermalLoadDef {
    /// Faces held at a temperature (°C).
    Temperature { faces: Vec<FaceRef>, celsius: String },
    /// Heat flowing in (W), spread over the faces.
    HeatFlow { faces: Vec<FaceRef>, watts: String },
    /// Convection to surroundings: coefficient W/(m²·K), ambient °C.
    Convection { faces: Vec<FaceRef>, coefficient: String, ambient: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StudyLoad {
    /// A total force (N) spread over the faces.
    Force { faces: Vec<FaceRef>, force: [String; 3] },
    /// A pressure (MPa) pushing into the faces.
    Pressure { faces: Vec<FaceRef>, pressure: String },
    /// The part's own weight: gravity or another steady acceleration (m/s²).
    Gravity { acceleration: [String; 3] },
    /// A force (N) acting at a point off the part, carried by the faces as if by a stiff arm.
    Remote { faces: Vec<FaceRef>, force: [String; 3], at: [String; 3] },
    /// A force (N, shared by the faces by their area) or a pressure (MPa) square to each face: it pushes into the face where
    /// the amount is above 0 and pulls where it is below. Then the way it goes is turned about the X, the Y and the Z axis of
    /// the design, in that order; blank is not at all.
    Square {
        faces: Vec<FaceRef>,
        amount: String,
        #[serde(default)]
        pressure: bool,
        #[serde(default)]
        turn: [String; 3],
    },
}

impl StudyLoad {
    /// The faces it acts on; none for a load on the whole part.
    pub fn faces(&self) -> &[FaceRef] {
        match self {
            StudyLoad::Force { faces, .. } | StudyLoad::Pressure { faces, .. } | StudyLoad::Remote { faces, .. } | StudyLoad::Square { faces, .. } => faces,
            StudyLoad::Gravity { .. } => &[],
        }
    }
    pub fn faces_mut(&mut self) -> Option<&mut Vec<FaceRef>> {
        match self {
            StudyLoad::Force { faces, .. } | StudyLoad::Pressure { faces, .. } | StudyLoad::Remote { faces, .. } | StudyLoad::Square { faces, .. } => Some(faces),
            StudyLoad::Gravity { .. } => None,
        }
    }
}

/// Where a joint attaches: a frame on a body (or in space).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum JointOrigin {
    /// The centroid of a planar face, z along its outward normal.
    Face(FaceRef),
    /// The centre of a circular edge, z along its axis pointing out of the material.
    Circle(EdgeRef),
    /// A point in space, z up.
    Point([String; 3]),
    /// Anything else Align can land on: a corner, the middle of an edge, a round face, the centre
    /// of a ball, a construction point, a point of a sketch. Where that has no direction of its
    /// own, z is up, and down on the moving body, so that a body put on a point stays upright.
    On(AlignOn),
    /// The origin of a component, by its feature: z as the component has it, the other way round
    /// on the moving one, so that the two components come to stand alike.
    Origin(FeatureId),
}

impl JointOrigin {
    /// The body it is on, if it is on one.
    pub fn body(&self) -> Option<BodyId> {
        match self {
            JointOrigin::Face(f) => Some(f.body),
            JointOrigin::Circle(e) => Some(e.body),
            JointOrigin::On(on) => on.body(),
            JointOrigin::Point(_) | JointOrigin::Origin(_) => None,
        }
    }
    pub fn texts(&self) -> &[String] {
        match self {
            JointOrigin::Point(p) => p,
            JointOrigin::On(on) => on.texts(),
            _ => &[],
        }
    }
    pub fn texts_mut(&mut self) -> &mut [String] {
        match self {
            JointOrigin::Point(p) => p,
            JointOrigin::On(on) => on.texts_mut(),
            _ => &mut [],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum JointKind {
    #[default]
    Rigid,
    /// Turns about the joint's z: `angle` is its motion.
    Revolute,
    /// Slides along z: `offset` is its motion.
    Slider,
    /// Turns and slides about/along z.
    Cylindrical,
    /// Slides in the xy plane and turns about z.
    Planar,
    /// Turns about the joint point.
    Ball,
    /// A pin in a slot: turns about z, and its `offset` is how far it is along the slot.
    PinSlot,
}

/// Lowest and highest joint motion; empty strings leave that end free.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct JointLimits {
    #[serde(default)]
    pub angle: [String; 2],
    #[serde(default)]
    pub offset: [String; 2],
    /// Where the joint sits when its motion values are left blank: the angle and the offset.
    /// Blank ones are nothing, or the nearest limit.
    #[serde(default, skip_serializing_if = "JointLimits::blank")]
    pub rest: [String; 2],
    /// Stop where the moving bodies first touch another solid on the way from rest to the
    /// joint's values.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub contact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum JointMotion {
    /// The turn about the joint's axis.
    Angle,
    /// The slide along it.
    Offset,
}

/// Couples a joint to an earlier one, as gears, a belt or a rack do: each time that joint has
/// moved `moves` from its rest, this one has moved `by` from its own place.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JointLink {
    pub joint: FeatureId,
    pub of: JointMotion,
    pub moves: String,
    /// Which motion of this joint follows.
    pub motion: JointMotion,
    /// Negative to go the other way.
    pub by: String,
}

impl JointLimits {
    pub fn is_empty(&self) -> bool {
        !self.contact && self.angle.iter().chain(&self.offset).chain(&self.rest).all(|s| s.trim().is_empty())
    }

    fn blank(v: &[String; 2]) -> bool {
        v.iter().all(|s| s.trim().is_empty())
    }
}

impl JointKind {
    pub const ALL: [JointKind; 7] = [JointKind::Rigid, JointKind::Revolute, JointKind::Slider, JointKind::Cylindrical, JointKind::Planar, JointKind::Ball, JointKind::PinSlot];

    pub fn label(self) -> &'static str {
        match self {
            JointKind::Rigid => "Rigid",
            JointKind::Revolute => "Revolute",
            JointKind::Slider => "Slider",
            JointKind::Cylindrical => "Cylindrical",
            JointKind::Planar => "Planar",
            JointKind::Ball => "Ball",
            JointKind::PinSlot => "Pin-slot",
        }
    }
}

/// Geometry projected into a sketch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProjectRef {
    Edge(EdgeRef),
    /// Every edge bounding the face.
    Face(FaceRef),
    /// Where a mesh body crosses the plane at `offset` from the sketch's, as lines, arcs and
    /// circles that pass within `tolerance` of it.
    MeshSection { body: BodyId, offset: String, tolerance: String },
    /// All of a sketch of the design that a Derive holds, by its number there.
    Derived { derive: FeatureId, sketch: FeatureId },
}

/// How a construction axis is defined.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AxisDef {
    TwoPoints([String; 3], [String; 3]),
    /// A copy of another axis (an edge, a cylinder's axis through its circular edge, a sketch line).
    Along(AxisRef),
    /// Where two planes meet.
    PlanesIntersect(PlaneRef, PlaneRef),
    /// The axis of a cylindrical, conical, spherical or toroidal face.
    ThroughFace(FaceRef),
    /// Square to a flat face, through its centre.
    NormalToFace(FaceRef),
    /// Through two points, picked or typed.
    Points(AlignOn, AlignOn),
}

/// Where a construction point is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PointDef {
    /// A corner, a point of a sketch or one of given coordinates; the middle or an end of a
    /// straight edge; the centre of a circular edge, of a flat face, or of a ball or ring.
    On(AlignOn),
    /// Where two lines meet.
    Axes(AxisRef, AxisRef),
    /// Where three planes meet.
    Planes(PlaneRef, PlaneRef, PlaneRef),
    /// Where a line goes through a plane.
    Through(AxisRef, PlaneRef),
    /// This far along a sketch path (0 = its start, 1 = its end).
    AlongPath { path: PathRef, at: String },
}

/// More ways to place a construction plane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PlaneDef {
    ThreePoints([String; 3], [String; 3], [String; 3]),
    /// Through three points, picked or typed.
    Points(AlignOn, AlignOn, AlignOn),
    /// A plane through `axis`, turned `angle` from `reference` (which must contain the axis
    /// direction... or be any plane: the angle is measured from its projection).
    AtAngle { axis: AxisRef, reference: PlaneRef, angle: String },
    /// Halfway between two parallel planes (or the bisector of two meeting ones).
    Midplane(PlaneRef, PlaneRef),
    /// Tangent to a cylindrical face, `angle` round its axis from the side facing along
    /// `reference`'s normal.
    Tangent { face: FaceRef, reference: PlaneRef, angle: String },
    /// Square to a sketch path at `at` (0 = its start, 1 = its end) of the way along it.
    AlongPath { path: PathRef, at: String },
}

/// What a solid feature does with its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BodyOp {
    NewBody,
    Join,
    Cut,
    Intersect,
}

impl BodyOp {
    pub fn bool_op(self) -> Option<BoolOp> {
        match self {
            BodyOp::NewBody => None,
            BodyOp::Join => Some(BoolOp::Union),
            BodyOp::Cut => Some(BoolOp::Subtract),
            BodyOp::Intersect => Some(BoolOp::Intersect),
        }
    }
    pub const ALL: [BodyOp; 4] = [
        BodyOp::NewBody,
        BodyOp::Join,
        BodyOp::Cut,
        BodyOp::Intersect,
    ];
    pub fn label(self) -> &'static str {
        match self {
            BodyOp::NewBody => "New body",
            BodyOp::Join => "Join",
            BodyOp::Cut => "Cut",
            BodyOp::Intersect => "Intersect",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Extent {
    /// One side, along the plane normal (negative values go the other way).
    Distance(String),
    /// Centred on the sketch plane; the value is the total length.
    Symmetric(String),
    /// Two independent distances: along the normal and against it.
    TwoSides(String, String),
    /// Until the profile meets a face (of any body), along the normal or against it.
    ToFace { face: FaceRef, reverse: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PrimitiveKind {
    Box {
        x: String,
        y: String,
        z: String,
    },
    Cylinder {
        radius: String,
        height: String,
    },
    Sphere {
        radius: String,
    },
    Cone {
        r1: String,
        r2: String,
        height: String,
    },
    Torus {
        major: String,
        minor: String,
    },
}

/// The wall of a thin extrude.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wall {
    pub thickness: String,
    #[serde(default)]
    pub side: WallSide,
}

/// Where a wall lies beside the curve it follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum WallSide {
    /// In the profile's material; the left of an open line.
    #[default]
    Inside,
    Outside,
    Centre,
}

fn unsaid(v: &[String; 2]) -> bool {
    v.iter().all(|s| s.trim().is_empty())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HoleKind {
    Simple,
    Counterbore { diameter: String, depth: String },
    Countersink { diameter: String, angle: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HoleDepth {
    Distance(String),
    ThroughAll,
}

fn neither(on: &[bool; 2]) -> bool {
    *on == [false; 2]
}

/// One loft profile: a region of a sketch (`None`: the sketch's only region), or a flat face.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoftSection {
    /// 0 with a face.
    pub sketch: FeatureId,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face: Option<FaceRef>,
}

impl LoftSection {
    pub fn of(sketch: FeatureId, profile: Option<String>) -> LoftSection {
        LoftSection { sketch, profile, face: None }
    }
    pub fn on(face: FaceRef) -> LoftSection {
        LoftSection { sketch: FeatureId(0), profile: None, face: Some(face) }
    }
}

/// Curves of a sketch joined end to end, or edges of bodies that are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PathRef {
    pub sketch: FeatureId,
    pub curves: Vec<u32>,
    /// Straight and round edges in one plane, in the place of the sketch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<EdgeRef>,
}

impl PathRef {
    /// Along edges, in any order.
    pub fn along(edges: Vec<EdgeRef>) -> PathRef {
        PathRef { sketch: FeatureId(0), curves: vec![], edges }
    }

    /// The features it is made from.
    pub fn from(&self) -> Vec<FeatureId> {
        if self.edges.is_empty() { vec![self.sketch] } else { self.edges.iter().map(|e| e.body.0).collect() }
    }
}

/// How the skin of a loft runs between its profiles, besides through them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoftWay {
    /// From the last profile back to the first.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// Square to the first and to the last profile there, with this weight (1 is usual); none:
    /// as it comes.
    pub ends: [Option<String>; 2],
    /// With an end's weight, where its profile is a face: on from the faces beside that one,
    /// without a crease, instead of square to it.
    #[serde(skip_serializing_if = "neither")]
    pub on: [bool; 2],
    /// Curves the skin follows; each crosses every profile's outline.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rails: Vec<PathRef>,
    /// A path the profiles are carried along.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub centre: Option<PathRef>,
}

/// How a swept profile is carried along its path, where not simply square to it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SweepWay {
    /// Turned by this from the start of the path to its end.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub twist: String,
    /// How large it is at the end, of what it is at the start.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub scale: String,
    /// Only so far along the path.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub distance: String,
    /// Kept as it stands instead of square to the path.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub parallel: bool,
    /// A curve beside the path it stays turned to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guide: Option<PathRef>,
    /// It grows and shrinks with the distance to the guide.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub grow: bool,
}

/// What a fillet is beyond one radius for all its edges.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RoundHow {
    /// What the size of the first edges means.
    #[serde(default, skip_serializing_if = "plain")]
    pub kind: RoundKind,
    /// More edges, with sizes of their own.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sets: Vec<RoundSet>,
    /// Full rounds instead: faces that give way to a round between both sides of them. The edges and
    /// their size count for nothing then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub full: Vec<FaceRef>,
    /// Those between the other two sides.
    #[serde(default, skip_serializing_if = "plain")]
    pub other: bool,
    /// Where rounds meet, the ball rolls through the corner instead of being set back from it.
    #[serde(default, skip_serializing_if = "plain")]
    pub rolling: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoundSet {
    pub edges: Vec<EdgeRef>,
    pub size: String,
    #[serde(default, skip_serializing_if = "plain")]
    pub kind: RoundKind,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum RoundKind {
    /// The radius.
    #[default]
    Radius,
    /// How far from each other the round leaves the two faces.
    Chord,
    /// So far back on one face, and by `second` on the other; `flip` swaps the two. An ellipse, or
    /// with `rho` (0 to 1) a conic: 0.5 a parabola, nearer 1 the sharper.
    Sides {
        second: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        rho: String,
        #[serde(default, skip_serializing_if = "plain")]
        flip: bool,
    },
}

impl RoundHow {
    pub fn kinds(&self) -> impl Iterator<Item = &RoundKind> {
        std::iter::once(&self.kind).chain(self.sets.iter().map(|s| &s.kind))
    }
}

fn plain<T: Default + PartialEq>(t: &T) -> bool {
    *t == T::default()
}

/// The other way a linear pattern runs: whole rows are repeated along it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternRows {
    pub axis: AxisRef,
    pub count: String,
    pub spacing: String,
    #[serde(default, skip_serializing_if = "Spread::is_plain")]
    pub spread: Spread,
}

/// How a run of copies lies along its direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spread {
    /// Copies go to both sides of the original in turn: one step ahead, one back, two ahead...
    #[serde(default)]
    pub both: bool,
    /// The spacing is the length of the whole run, from its first copy to its last.
    #[serde(default)]
    pub whole: bool,
}

impl Spread {
    fn is_plain(&self) -> bool {
        *self == Self::default()
    }

    /// Steps from the original to copy `i`, the original being 0.
    pub fn steps(&self, i: usize) -> f64 {
        match i % 2 {
            _ if !self.both => i as f64,
            1 => i.div_ceil(2) as f64,
            _ => -((i / 2) as f64),
        }
    }

    /// The length of a step in a run of `n`.
    pub fn step(&self, spacing: f64, n: usize) -> f64 {
        if self.whole { spacing / (n.max(2) - 1) as f64 } else { spacing }
    }
}

/// Where a run of copies lies on its path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PathRun {
    /// The original's place on the path, from 0 (its start, also when empty) to 1 (its end).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub start: String,
    /// Towards the path's start.
    #[serde(default)]
    pub flip: bool,
    /// Copies go to both sides of the original in turn.
    #[serde(default)]
    pub both: bool,
    /// The distance is from each copy to the next, not from the first to the last.
    #[serde(default)]
    pub gaps: bool,
}

impl PathRun {
    fn is_plain(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PatternKind {
    Linear {
        axis: AxisRef,
        count: String,
        spacing: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        second: Option<PatternRows>,
        #[serde(default, skip_serializing_if = "Spread::is_plain")]
        spread: Spread,
    },
    Circular {
        axis: AxisRef,
        count: String,
        angle: String,
        /// As `Spread::both`, about the axis.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        both: bool,
    },
    /// Copies spaced evenly along a sketch path by arc length, `distance` from the path's
    /// start to the last copy (empty: the whole path). With `orient`, each copy turns with
    /// the path's tangent in the sketch plane; otherwise it keeps its orientation.
    Path {
        path: PathRef,
        count: String,
        #[serde(default)]
        distance: String,
        #[serde(default)]
        orient: bool,
        #[serde(default, skip_serializing_if = "PathRun::is_plain")]
        run: PathRun,
    },
    /// One copy, the original's mirror image in a plane.
    Mirror { plane: PlaneRef },
}

impl PatternKind {
    /// How many there are with the original; none where a count is no whole number.
    pub fn total(&self, ev: &construct_params::Evaluated) -> Option<usize> {
        let n = |t: &str| ev.eval_field(t, construct_params::Dim::NONE).ok().filter(|v| *v >= 0.5 && (v - v.round()).abs() < 1e-9).map(|v| v.round() as usize);
        match self {
            PatternKind::Linear { count, second, .. } => Some(n(count)? * second.as_ref().map_or(Some(1), |r| n(&r.count))?),
            PatternKind::Circular { count, .. } | PatternKind::Path { count, .. } => n(count),
            PatternKind::Mirror { .. } => Some(2),
        }
    }
}

/// Where along an edge Align takes hold of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EdgeSpot {
    #[default]
    Middle,
    Start,
    End,
}

/// What a sheet is ripped along.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RipAlong {
    /// This wall or bend is taken out whole.
    Face(FaceRef),
    /// A slot beside this edge, between two walls or a wall and its bend.
    Edge(EdgeRef),
    /// A slot from one outer edge of a face to another.
    Points { from: RipPoint, to: RipPoint },
}

impl RipAlong {
    pub fn body(&self) -> BodyId {
        match self {
            RipAlong::Face(f) => f.body,
            RipAlong::Edge(e) | RipAlong::Points { from: RipPoint { edge: e, .. }, .. } => e.body,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RipPoint {
    pub edge: EdgeRef,
    /// How far along the edge from its start; empty: its middle.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub at: String,
}

/// Where the slot of a rip lies beside its line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RipSide {
    #[default]
    Centre,
    Side1,
    Side2,
}

/// What Align moves, or moves onto: a flat face (its middle and normal), a round face (the
/// middle of its axis), a straight edge (a point of it and its direction) or a circular edge
/// (its centre and axis).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AlignOn {
    Face(FaceRef),
    Edge {
        edge: EdgeRef,
        #[serde(default)]
        at: EdgeSpot,
    },
    /// Only to land on: the plane's origin and normal.
    Plane { plane: PlaneRef },
    /// Only to land on: a point of the axis and its direction.
    Axis { axis: AxisRef },
    /// The corner where an edge starts or ends. Points have no direction, so a body is only
    /// slid from or to one, never turned.
    Corner {
        corner: EdgeRef,
        #[serde(default)]
        end: bool,
    },
    /// Only to land on: a point of a sketch, or with none its plane.
    Sketch {
        sketch: FeatureId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        point: Option<u32>,
    },
    /// Only to land on: a point given by its coordinates.
    Place { place: [String; 3] },
    /// Only to land on: a construction point.
    Spot { spot: FeatureId },
}

/// Holes into a flat face, square to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HolePlace {
    pub face: FaceRef,
    pub at: HoleAt,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum HoleAt {
    /// One hole, so far along the face from two straight edges. Measured from an edge of the face
    /// to the side the face lies on there, from any other edge towards the middle of the face;
    /// negative is the other side.
    FromEdges(Vec<FromEdge>),
    /// A hole over each of these points, wherever above or below the face they are.
    Over(Vec<AlignOn>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FromEdge {
    pub edge: EdgeRef,
    pub distance: String,
}

impl HolePlace {
    pub fn texts(&self) -> Vec<&String> {
        match &self.at {
            HoleAt::FromEdges(v) => v.iter().map(|e| &e.distance).collect(),
            HoleAt::Over(v) => v.iter().flat_map(|o| o.texts()).collect(),
        }
    }
    pub fn texts_mut(&mut self) -> Vec<&mut String> {
        match &mut self.at {
            HoleAt::FromEdges(v) => v.iter_mut().map(|e| &mut e.distance).collect(),
            HoleAt::Over(v) => v.iter_mut().flat_map(|o| o.texts_mut()).collect(),
        }
    }
}

fn no_feature() -> FeatureId {
    FeatureId(0)
}

impl AlignOn {
    /// The body it is on; none for a plane or axis of the design.
    pub fn body(&self) -> Option<BodyId> {
        match self {
            AlignOn::Face(f) => Some(f.body),
            AlignOn::Edge { edge, .. } => Some(edge.body),
            AlignOn::Plane { plane: PlaneRef::Face(f) } => Some(f.body),
            AlignOn::Axis { axis: AxisRef::Edge(e) } => Some(e.body),
            AlignOn::Corner { corner, .. } => Some(corner.body),
            AlignOn::Plane { .. } | AlignOn::Axis { .. } | AlignOn::Sketch { .. } | AlignOn::Place { .. } | AlignOn::Spot { .. } => None,
        }
    }
    /// Its expressions.
    pub fn texts(&self) -> &[String] {
        if let AlignOn::Place { place } = self { place } else { &[] }
    }
    pub fn texts_mut(&mut self) -> &mut [String] {
        if let AlignOn::Place { place } = self { place } else { &mut [] }
    }
    /// Is it a point, which has no direction to turn a body by?
    pub fn is_point(&self) -> bool {
        matches!(self, AlignOn::Corner { .. } | AlignOn::Sketch { point: Some(_), .. } | AlignOn::Place { .. } | AlignOn::Spot { .. })
    }
    pub fn name(&self) -> &str {
        match self {
            AlignOn::Face(f) => &f.name,
            AlignOn::Edge { edge, .. } => &edge.name,
            AlignOn::Plane { .. } => "plane",
            AlignOn::Axis { .. } => "axis",
            AlignOn::Corner { corner, .. } => &corner.name,
            AlignOn::Sketch { .. } => "sketch",
            AlignOn::Place { .. } | AlignOn::Spot { .. } => "point",
        }
    }
}

/// How a chamfer is sized (Fusion's chamfer types).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChamferType {
    #[default]
    Equal,
    TwoDistances,
    DistanceAngle,
}

impl ChamferType {
    pub fn is_equal(&self) -> bool {
        *self == ChamferType::Equal
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FeatureKind {
    Sketch {
        plane: PlaneRef,
        sketch: Sketch2d,
        /// Body edges and face outlines projected into the sketch, recomputed with the model.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        projected: Vec<ProjectRef>,
    },
    ConstructionPlane {
        base: PlaneRef,
        offset: String,
    },
    ConstructionPlaneBy {
        def: PlaneDef,
    },
    ConstructionAxis {
        def: AxisDef,
    },
    ConstructionPoint {
        def: PointDef,
    },
    /// Copies of a construction plane or axis. A copy keeps its number whatever else is left
    /// out (`skip`) or added after it.
    ConstructionPattern {
        of: FeatureId,
        kind: PatternKind,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<u32>,
    },
    /// A free-form shape: the smooth surface of a cage, laid out from a plane. A closed one is a
    /// solid, an open one a surface body; each part that hangs together is a body of its own.
    Form {
        cage: construct_form::Cage,
        plane: PlaneRef,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// The sides of a primitive as a surface body: a box, cylinder or cone has no ends.
    SurfacePrimitive {
        kind: PrimitiveKind,
        plane: PlaneRef,
        origin: [String; 3],
    },
    Primitive {
        kind: PrimitiveKind,
        plane: PlaneRef,
        origin: [String; 3],
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    Extrude {
        sketch: FeatureId,
        /// Region keys; empty means every region of the sketch.
        #[serde(default)]
        profiles: Vec<String>,
        extent: Extent,
        op: BodyOp,
        /// Bodies a Join/Cut/Intersect acts on; empty means the default (see ARCHITECTURE.md).
        #[serde(default)]
        targets: Vec<BodyId>,
        /// Draft on the side walls; positive leans them inward away from the sketch plane.
        /// Empty means none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        taper: String,
        /// Flat faces used as the profiles instead of a sketch (which is then ignored).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FaceRef>,
        /// Makes a wall along the profiles instead of filling them, or along the open lines of
        /// a sketch that has no closed profile.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        wall: Option<Wall>,
    },
    Revolve {
        sketch: FeatureId,
        #[serde(default)]
        profiles: Vec<String>,
        axis: AxisRef,
        angle: String,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
        /// Flat faces used as the profiles instead of a sketch (which is then ignored).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        faces: Vec<FaceRef>,
    },
    Fillet {
        edges: Vec<EdgeRef>,
        radius: String,
        /// Variable radius: the radius at the end of each edge (empty: constant radius).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        radius_end: String,
        #[serde(default, skip_serializing_if = "plain")]
        how: RoundHow,
    },
    Chamfer {
        edges: Vec<EdgeRef>,
        distance: String,
        /// Equal distance, two distances, or a distance and an angle.
        #[serde(default, skip_serializing_if = "ChamferType::is_equal")]
        kind: ChamferType,
        /// The second distance or the angle (empty for an equal chamfer).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        second: String,
        /// Measure the first distance along each edge's other face.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
    },
    Shell {
        body: BodyId,
        open_faces: Vec<FaceRef>,
        thickness: String,
    },
    Combine {
        target: BodyId,
        tools: Vec<BodyId>,
        op: BodyOp,
        keep_tools: bool,
    },
    Move {
        bodies: Vec<BodyId>,
        translate: [String; 3],
        axis: OriginAxis,
        angle: String,
    },
    /// The origin of a component: where `base` has its own, moved along it (x, y, and away from
    /// it) and turned about its normal. Its planes are the copies 1 (xy), 2 (xz) and 3 (yz) of
    /// this feature, its axes the copies 1 to 3 (x, y, z). They go along whenever the whole
    /// component is moved.
    ComponentOrigin {
        base: PlaneRef,
        translate: [String; 3],
        angle: String,
    },
    /// The same bodies once more, turned about an axis through the origin and then moved.
    /// The copies follow whatever is done to the originals, before this or after it, and are
    /// moved on their own.
    Occurrence {
        bodies: Vec<BodyId>,
        translate: [String; 3],
        axis: OriginAxis,
        angle: String,
    },
    /// The same bodies placed in a pattern, every copy following the originals as an
    /// Occurrence does. Where they are whole components, each copy is a component of its own.
    OccurrencePattern {
        bodies: Vec<BodyId>,
        kind: PatternKind,
        /// Copies left out, the original being 1.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<u32>,
    },
    Mirror {
        bodies: Vec<BodyId>,
        plane: PlaneRef,
        join: bool,
        /// How far apart the edges of joined surfaces may be to be sewn together; empty:
        /// 0.01 mm. Solids are joined whatever this says.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        gap: String,
    },
    /// Align: moves a body so its face or edge `from` lands on the face or edge `to` (of another
    /// body): their points together, directions opposed (mated) or the same way (`flush`), then
    /// `offset` apart along the target's normal and turned `angle` about it. The target may also
    /// be a plane or axis of the design.
    Align {
        body: BodyId,
        /// Bodies that go along with it, keeping their places to it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        with: Vec<BodyId>,
        from: AlignOn,
        to: AlignOn,
        #[serde(default)]
        flush: bool,
        /// Slides only: the points meet and the body is not turned.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        slide: bool,
        #[serde(default)]
        offset: String,
        #[serde(default)]
        angle: String,
    },
    /// Split Face: cuts faces along a sketch's curves (all of them when `curves` is empty), or
    /// where a plane, a face or a body crosses them. The body stays one body.
    SplitFace {
        faces: Vec<FaceRef>,
        #[serde(default)]
        sketch: Option<FeatureId>,
        #[serde(default)]
        curves: Vec<u32>,
        /// How the curves get onto the faces.
        #[serde(default)]
        way: CurveWay,
        /// What cuts instead of the sketch.
        #[serde(default)]
        by: Option<FaceCutter>,
    },
    /// Silhouette Split: cuts a body where its round faces turn away from a direction, as the
    /// parting line of a mould would run.
    SilhouetteSplit {
        body: BodyId,
        along: AxisRef,
        /// Only its faces; else it becomes two bodies, for which the line must lie in one plane.
        #[serde(default)]
        faces_only: bool,
    },
    /// Surface Extend: grows a surface body's faces past free edges by `distance` along the
    /// surface; `natural` continues each surface as itself, else it runs on along its tangent.
    Extend {
        edges: Vec<EdgeRef>,
        distance: String,
        #[serde(default)]
        natural: bool,
    },
    Pattern {
        bodies: Vec<BodyId>,
        kind: PatternKind,
        join: bool,
        /// Copies left out, numbered along the pattern with the original as 1.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<u32>,
    },
    /// Repeats what an earlier feature did to a body (the material it added and removed)
    /// along a linear or circular pattern.
    FeaturePattern {
        feature: FeatureId,
        body: BodyId,
        kind: PatternKind,
        /// Faces of `body` to repeat in place of what `feature` did (which is then not used):
        /// the pocket, hole or boss they form.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        faces: Option<Vec<FaceRef>>,
        /// More features to repeat along with `feature`, in the order of the timeline.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<FeatureId>,
        /// Copies left out, numbered along the pattern with the original as 1.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        skip: Vec<u32>,
    },
    /// Edits an imported mesh body in place.
    MeshEdit {
        body: BodyId,
        op: MeshOp,
    },
    /// A surface lofted through sketch curve chains, one per section, in order.
    SurfaceLoft {
        /// (sketch, curves; empty = all of the sketch's curves)
        sections: Vec<(FeatureId, Vec<u32>)>,
        ruled: bool,
        /// From the last section back to the first.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        closed: bool,
        /// Curves the surface follows; each crosses every section.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rails: Vec<PathRef>,
    },
    /// A surface swept from a profile chain along a path chain.
    SurfaceSweep {
        sketch: FeatureId,
        curves: Vec<u32>,
        path_sketch: FeatureId,
        path_curves: Vec<u32>,
    },
    /// Mirrors what an earlier feature did to a body across a plane.
    FeatureMirror {
        feature: FeatureId,
        body: BodyId,
        plane: PlaneRef,
        /// Faces of `body` to repeat in place of what `feature` did (which is then not used):
        /// the pocket, hole or boss they form.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        faces: Option<Vec<FaceRef>>,
        /// More features to mirror along with `feature`, in the order of the timeline.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<FeatureId>,
    },
    /// Snap hooks on `body`, standing on the sketch plane at sketch points.
    Snap {
        sketch: FeatureId,
        /// Sketch point ids; empty means every point not used by a curve.
        #[serde(default)]
        points: Vec<u32>,
        body: BodyId,
        shape: Snap,
        /// Against the sketch plane's normal.
        #[serde(default)]
        flip: bool,
        /// The body to cut the room for the hooks from.
        #[serde(default)]
        mate: Option<BodyId>,
    },
    /// A lip raised along the edge of a flat rim, with the groove it goes into cut in the body
    /// that sits on the rim; or just such a groove, cut into the rim itself.
    Lip {
        face: FaceRef,
        /// Along the rim's outside edge instead of the edge of its opening.
        #[serde(default)]
        outside: bool,
        /// Cut the groove for a lip of this size into the rim, instead of raising one.
        #[serde(default)]
        groove: bool,
        /// Of the lip.
        width: String,
        height: String,
        /// How much wider and deeper than the lip the groove is.
        gap: String,
        /// The body that takes the groove for this lip.
        #[serde(default)]
        mate: Option<BodyId>,
    },
    /// Posts for screws or pins on `body`, standing on the sketch plane at sketch points.
    Boss {
        sketch: FeatureId,
        /// Sketch point ids; empty means every point not used by a curve.
        #[serde(default)]
        points: Vec<u32>,
        body: BodyId,
        shape: Boss,
        /// Against the sketch plane's normal.
        #[serde(default)]
        flip: bool,
    },
    /// A flat landing across a thin wall of `body`, joined to it by walls round the profile.
    Rest {
        sketch: FeatureId,
        /// Region keys; empty means all of them.
        #[serde(default)]
        profiles: Vec<String>,
        body: BodyId,
        /// Of the landing and of the walls.
        thickness: String,
        /// Which side of the profile the walls are on.
        #[serde(default)]
        side: WallSide,
        /// The top of the landing above the sketch plane; empty: on it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        offset: String,
        /// The outside of the part is on the other side of the sketch, against its normal.
        #[serde(default)]
        flip: bool,
        /// How far the walls lean out, away from the landing, so that it comes out of a mould;
        /// empty: straight up.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        draft: String,
    },
    /// Sketch profiles raised on faces of a body, flat or curved, or sunk into them. A profile
    /// goes straight from its sketch to the first place where it meets the faces.
    Emboss {
        sketch: FeatureId,
        /// Region keys; empty means all of them.
        #[serde(default)]
        profiles: Vec<String>,
        /// Of one body.
        faces: Vec<FaceRef>,
        /// Square to the faces; negative sinks the profiles in.
        depth: String,
        /// The faces lie on the other side of the sketch, against its normal.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// Moves the profiles in the sketch's x and y; empty: not at all.
        #[serde(default, skip_serializing_if = "unsaid")]
        shift: [String; 2],
        /// Turns them about their middle; empty: not at all.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        turn: String,
        /// Lays the profiles round a cylinder in their true size, in the place of straight on.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        wrap: bool,
    },
    /// Geometric Pattern: like objects laid out over a flat face, their size going from one to
    /// another across it. See [`graded`].
    GeometricPattern {
        face: FaceRef,
        #[serde(default)]
        object: graded::PatternObject,
        #[serde(default)]
        layout: graded::PatternLayout,
        spacing: String,
        /// How many spokes a radial one has; empty for 12.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        spokes: String,
        /// The first and the second size.
        sizes: [String; 2],
        #[serde(default)]
        grade: graded::PatternGrade,
        /// How the size goes from the first to the second: 1, or empty, evenly.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        spread: String,
        /// Turns the pattern about its middle; empty: not at all.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        angle: String,
        /// Moves it from the middle of the face; empty: not at all.
        #[serde(default, skip_serializing_if = "unsaid")]
        offset: [String; 2],
        /// Each object turned to the middle.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        facing: bool,
        /// Nothing nearer to the rim than this; empty: up to the rim.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        margin: String,
        /// Also objects that run over the rim.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        over: bool,
        /// How high they stand, or how deep they go; empty goes through all of the body.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        depth: String,
        op: BodyOp,
    },
    /// Holes at sketch points, drilled against the sketch plane's normal.
    Hole {
        /// Not looked at when `place` says where the holes go.
        #[serde(default = "no_feature")]
        sketch: FeatureId,
        /// Where they go without a sketch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<HolePlace>,
        /// Sketch point ids; empty means every point not used by a curve.
        #[serde(default)]
        points: Vec<u32>,
        kind: HoleKind,
        diameter: String,
        depth: HoleDepth,
        /// Drill-point angle; empty or "0" means a flat bottom.
        #[serde(default)]
        tip_angle: String,
        #[serde(default)]
        targets: Vec<BodyId>,
        /// The thread to tap in it, such as "M6" or "M8x1"; empty: none. It is written on
        /// drawings, not modelled (the Thread feature does that).
        #[serde(default, skip_serializing_if = "String::is_empty")]
        thread: String,
    },
    /// Tilts faces about a neutral plane so they open along its normal (or against it).
    Draft {
        faces: Vec<FaceRef>,
        plane: PlaneRef,
        angle: String,
        #[serde(default)]
        flip: bool,
    },
    /// A solid through two or more profiles, in order.
    Loft {
        sections: Vec<LoftSection>,
        #[serde(default)]
        ruled: bool,
        #[serde(default, skip_serializing_if = "plain")]
        way: LoftWay,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// A profile swept along a path of sketch curves.
    Sweep {
        sketch: FeatureId,
        #[serde(default)]
        profiles: Vec<String>,
        path: PathRef,
        #[serde(default, skip_serializing_if = "plain")]
        way: SweepWay,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// A profile swept along a helix about an axis in its sketch plane (springs, coils).
    Coil {
        sketch: FeatureId,
        #[serde(default)]
        profiles: Vec<String>,
        axis: AxisRef,
        pitch: String,
        turns: String,
        #[serde(default)]
        left_handed: bool,
        /// How far its windings lean outwards, as on a cone; blank: not at all.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        taper: String,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// A modelled ISO metric thread cut into a cylindrical face.
    Thread {
        face: FaceRef,
        pitch: String,
        #[serde(default)]
        left_handed: bool,
    },
    /// Moves faces along their normals, growing or shrinking the body (press-pull, offset face).
    PressPull {
        faces: Vec<FaceRef>,
        distance: String,
    },
    /// Moves faces of a solid as one piece: turned about an axis through their middle, then
    /// moved. What is beside them follows.
    MoveFaces {
        faces: Vec<FaceRef>,
        translate: [String; 3],
        axis: OriginAxis,
        angle: String,
    },
    /// Removes faces and heals the body (delete face, defeature).
    DeleteFace {
        faces: Vec<FaceRef>,
    },
    /// Solids from the regions (cells) that tool bodies and planes enclose: the tools' insides,
    /// cut apart where tools overlap and where planes cross them, and the empty pockets the tools
    /// and planes close off between them. Cells are numbered by centroid (x, then y, then z);
    /// `cells` keeps those numbers (from 1; empty keeps them all). New Body makes a body of
    /// each kept cell; Join, Cut and Intersect apply them together to `targets`.
    BoundaryFill {
        tools: Vec<BodyId>,
        #[serde(default)]
        planes: Vec<PlaneRef>,
        #[serde(default)]
        cells: Vec<usize>,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
        #[serde(default)]
        remove_tools: bool,
    },
    /// Puts a flat face of a solid on another surface: its neighbours are extended or cut back
    /// to meet it.
    ReplaceFace {
        face: FaceRef,
        /// A surface body, or a face of any body. It must reach past the sides of the solid;
        /// flat and closed round faces go on past their edges.
        with: SplitTool,
        /// More faces that go onto it too, one after the other.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<FaceRef>,
    },
    /// Splits a body in two; the piece on the normal side of what cuts it keeps the id (cut by
    /// a solid: the piece outside it).
    Split {
        body: BodyId,
        plane: PlaneRef,
        /// Cuts with a body or a face instead of the plane.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool: Option<SplitTool>,
    },
    /// A surface (sheet body) swept from sketch curves along the sketch normal.
    SurfaceExtrude {
        sketch: FeatureId,
        /// Curve ids in the sketch; empty means every curve.
        #[serde(default)]
        curves: Vec<u32>,
        distance: String,
        #[serde(default)]
        symmetric: bool,
    },
    /// A surface swept from sketch curves about an axis in the sketch plane.
    SurfaceRevolve {
        sketch: FeatureId,
        #[serde(default)]
        curves: Vec<u32>,
        axis: AxisRef,
        angle: String,
    },
    /// Flat surfaces filling closed sketch profiles.
    Patch {
        sketch: FeatureId,
        #[serde(default)]
        profiles: Vec<String>,
    },
    /// Sews surfaces (and solids' faces) along edges that meet within `tolerance` into one
    /// body; a closed result becomes a solid. The first body keeps the result.
    Stitch {
        bodies: Vec<BodyId>,
        tolerance: String,
    },
    /// Mends damaged bodies (Repair): faces put right, sewn where their edges meet within
    /// `gap`, and with `close` flat openings covered. Surfaces taken together become one body,
    /// a solid where the skin closes. The first body keeps the result.
    Repair {
        bodies: Vec<BodyId>,
        gap: String,
        close: bool,
    },
    /// A surface filling a closed loop of model edges (Patch over a boundary).
    BoundaryPatch {
        edges: Vec<EdgeRef>,
        /// How it meets the edges' faces; older designs say only whether it is tangent.
        #[serde(default, alias = "tangent", deserialize_with = "meeting")]
        meet: Meeting,
        /// At an edge of two faces, meet the other one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// Edges that are met in a way of their own.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        own: Vec<EdgeMeeting>,
        /// Sketches whose curves and loose points the patch passes through.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        through: Vec<FeatureId>,
    },
    /// A smooth surface from one run of edges to another, each side going on from the faces
    /// beside it as asked; the weight says how strongly it holds to their way (1 is usual).
    Blend {
        from: Vec<EdgeRef>,
        to: Vec<EdgeRef>,
        meet: [Meeting; 2],
        /// At edges of two faces, meet the other one.
        #[serde(default)]
        flip: [bool; 2],
        /// Empty for 1.
        #[serde(default)]
        weight: [String; 2],
    },
    /// A surface of straight lines standing on edges, set against the edges' faces or one way
    /// all along.
    Ruled {
        edges: Vec<EdgeRef>,
        #[serde(default)]
        way: RuledWay,
        distance: String,
        /// Leaned by this about the edges; empty for none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        angle: String,
        /// At edges of two faces, measured from the other one.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        flip: bool,
        /// Run strips on to a mitre at open corners, instead of rounding them.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mitred: bool,
        /// Join it to the surface it stands on.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        join: bool,
        /// Stands on curves of this sketch, not on edges: tangent is then square to the sketch's plane, and normal in it; `flip`
        /// is the other way.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sketch: Option<FeatureId>,
        /// Which curves; all of them when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        curves: Vec<u32>,
    },
    /// Faces of a surface made whole again: openings in them filled.
    Untrim {
        faces: Vec<FaceRef>,
        #[serde(default)]
        what: UntrimLoops,
        /// An edge of each opening to fill, where they are picked.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        edges: Vec<EdgeRef>,
        /// How far past the rectangle round its old outside a face goes; empty for none.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        distance: String,
    },
    /// Cuts a surface back with a plane or another body.
    Trim {
        body: BodyId,
        tool: TrimTool,
        /// Keep the other side: below the plane, or inside the body.
        #[serde(default)]
        flip: bool,
    },
    /// Places a body so that assembly constraints between its geometry and fixed geometry hold.
    Constrain {
        moving: BodyId,
        constraints: Vec<AsmConstraint>,
    },
    /// Breaks a body into one surface body per face.
    Unstitch {
        body: BodyId,
    },
    /// Turns a body's faces round (surface normal direction).
    ReverseNormal {
        body: BodyId,
    },
    /// A thin wall grown from an open chain of sketch curves until it meets the body (Rib).
    Rib {
        body: BodyId,
        sketch: FeatureId,
        curves: Vec<u32>,
        thickness: String,
        /// Grow against the sketch plane's normal instead of in the plane.
        #[serde(default)]
        flip: bool,
        /// Web: every separate chain of curves in the sketch becomes its own rib (a network
        /// of thin walls) instead of the curves making one chain.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        web: bool,
    },
    /// A tube swept along sketch curves (Pipe): round, optionally hollow.
    /// Places a body by joining a frame on it to a frame on another body (or in space), then
    /// sets the joint's motion values. Faces mate (normals opposed) unless `flip`.
    Joint {
        moving: BodyId,
        on_moving: JointOrigin,
        target: JointOrigin,
        kind: JointKind,
        /// Turn about the joint's z (revolute, cylindrical, planar, ball; a fixed turn for rigid).
        angle: String,
        /// Move along the joint's z (slider, cylindrical; a fixed gap for rigid).
        offset: String,
        /// Planar joints: slide in the joint's x and y.
        #[serde(default)]
        slide: [String; 2],
        /// Ball joints: tilt about the joint's x after turning about z.
        #[serde(default)]
        tilt: String,
        #[serde(default)]
        flip: bool,
        /// Motion limits; a motion beyond one is held at it.
        #[serde(default, skip_serializing_if = "JointLimits::is_empty")]
        limits: JointLimits,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link: Option<JointLink>,
        /// The body stays where it was made, and `target` only says what it turns about and
        /// slides along from there; `on_moving` is not used. `flip` turns that axis round.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        as_built: bool,
        /// Pin-slot: a straight edge the slot runs along, the joint's own x without one. It
        /// runs towards +x, +y or +z, whichever it is nearest.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        along: Option<EdgeRef>,
    },
    /// Joins the two ends of a chain of joints, so that they work as one mechanism: joints with a value drive it, those
    /// left blank go along ([`mechanism`]).
    CloseLoop {
        a: JointOrigin,
        b: JointOrigin,
        /// One of those [`mechanism::closes`] knows. It holds whichever way the two axes point.
        kind: JointKind,
    },
    /// A solid from faces thickened along their normals.
    Thicken {
        faces: Vec<FaceRef>,
        thickness: String,
        #[serde(default)]
        symmetric: bool,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// A new surface standing off faces by a distance along their normals.
    OffsetSurface {
        faces: Vec<FaceRef>,
        /// Negative goes into the body, or behind the surface.
        distance: String,
    },
    /// Grows or shrinks a whole body by a distance.
    OffsetBody {
        body: BodyId,
        distance: String,
        /// Round the edges that open up (else the faces run on and corners stay sharp).
        #[serde(default)]
        rounded: bool,
    },
    /// Single-stroke text extruded from a plane: embossed (join) or engraved (cut).
    Text {
        plane: PlaneRef,
        text: String,
        /// Start of the baseline, in the plane's x/y.
        position: [String; 2],
        height: String,
        stroke: String,
        depth: String,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    Pipe {
        path: PathRef,
        diameter: String,
        /// Wall thickness; empty means solid.
        #[serde(default)]
        wall: String,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// Sheet metal: an open chain of sketch lines becomes a sheet of `thickness` with bends of
    /// inner radius `bend_radius` at its corners, extruded `width` from the sketch plane.
    ContourFlange {
        sketch: FeatureId,
        #[serde(default)]
        curves: Vec<u32>,
        thickness: String,
        bend_radius: String,
        width: String,
        /// Put the thickness on the right of the chain instead of the left.
        #[serde(default)]
        flip: bool,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// Sheet metal: lays a bent sheet flat about a planar face (its flat pattern), bends
    /// straightened at the neutral radius r + k·t.
    Unfold {
        face: FaceRef,
        k_factor: String,
    },
    /// Sheet metal: bends a flat sheet along a sketch line on one of its faces. The side of
    /// the line away from the sketch's left (or right, with `flip`) swings up out of the face
    /// (a positive angle) or down (negative) about a bend of inner radius `bend_radius`; the
    /// flat length the bend takes is the bend allowance (r + k·t)·angle.
    Bend {
        face: FaceRef,
        sketch: FeatureId,
        line: u32,
        angle: String,
        bend_radius: String,
        k_factor: String,
        #[serde(default)]
        flip: bool,
    },
    /// Sheet metal: a flange of `length` (flat, past the bend) along a straight edge of a flat
    /// sheet, bent by `angle` (positive: out of the larger face at the edge) with inner radius
    /// `bend_radius`. The sheet may have flanges already.
    EdgeFlange {
        edge: EdgeRef,
        /// More edges that get the same flange, one after the other.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<EdgeRef>,
        length: String,
        angle: String,
        bend_radius: String,
        k_factor: String,
        /// How far it is set in from the edge's two ends; empty: not at all.
        #[serde(default, skip_serializing_if = "unsaid")]
        insets: [String; 2],
        /// Width and depth of the slot cut in the sheet beside an end that is set in, so the
        /// bend does not tear it; empty: the sheet's thickness, 0: no slot.
        #[serde(default, skip_serializing_if = "unsaid")]
        relief: [String; 2],
    },
    /// Sheet metal: joins two flat sheets of one thickness by a bend where their planes meet.
    /// Both are extended or cut back to the bend, and the second becomes part of the first.
    JoinByBend {
        /// The straight end of each sheet that goes to the bend.
        a: EdgeRef,
        b: EdgeRef,
        bend_radius: String,
    },
    /// Sheet metal: closes the corner between two flanges, whose flat parts run on (or are cut
    /// back) until they meet.
    CornerClosure {
        /// The upright end of each flange at the corner.
        a: EdgeRef,
        b: EdgeRef,
        /// Between the two flanges.
        gap: String,
        /// How much of the second one's thickness the first covers, 0 to 1; empty: both end
        /// alike, the gap between their inner edges.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        overlap: String,
        /// The second covers the first.
        #[serde(default)]
        flip: bool,
        /// How far the corner of the sheet and the ends of both bends are cut back, so they do
        /// not tear; empty: not at all.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        relief: String,
    },
    /// Sheet metal: opens a closed sheet, so that it can be laid flat.
    Rip {
        along: RipAlong,
        /// Width of the slot (not used for a face).
        gap: String,
        #[serde(default)]
        side: RipSide,
    },
    /// Turns a closed mesh body into a solid: a flat face per triangle, faces on one plane
    /// merged when `merge_planar` (so a mesh of a machined part gets its flat faces back).
    MeshToBrep {
        body: BodyId,
        #[serde(default)]
        merge_planar: bool,
        /// Corners that a file has rounded are first put into the planes of their faces, which
        /// otherwise stay triangles where they are not square to an axis. Not in designs made
        /// before it could, whose later steps are on what they have.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        level: bool,
        /// See [`FeatureKind::large_mut`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        large: Option<bool>,
    },
    /// Scale of bodies about a point: uniform by `factor`, or non-uniform by `xyz` along the
    /// world axes when it is set (circles become ellipses, so faces turn into exact NURBS).
    Scale {
        bodies: Vec<BodyId>,
        factor: String,
        point: [String; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        xyz: Option<[String; 3]>,
    },
    /// Bodies of another Construct document, embedded as a copy (`attachment` holds a
    /// [`DerivedSource`]) and recomputed with it; `bodies` names the solids to bring (all when
    /// empty). `source` is where the copy came from, for updating it.
    Derive {
        attachment: String,
        #[serde(default)]
        bodies: Vec<String>,
        #[serde(default)]
        source: String,
        /// Where they are put; as in their own design without it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Placed>,
        /// Parameters brought along. They are parameters of this design whose values are
        /// written again when the copy is brought up to date.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        params: Vec<DerivedParam>,
        /// No bodies come, only what steps after it take of its sketches, planes, axes and points: a sketch as
        /// [`ProjectRef::Derived`], the others as [`PlaneRef::Copy`] and [`AxisRef::Copy`] of the Derive, by the number of the step
        /// in its own design.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_bodies: bool,
    },
    /// Another Construct design as a part of this one: an embedded copy (a [`DerivedSource`])
    /// worked out with it, all its visible bodies, standing on a plane, as a rule that of its
    /// component's origin. A body has a number that follows from the one it has in its own
    /// design ([`inserted`]) and its faces are called as there, so what is built on them holds
    /// when the copy is brought up to date.
    Insert {
        attachment: String,
        #[serde(default)]
        source: String,
        on: PlaneRef,
    },
    /// What a script makes of these values, worked out anew when one changes. The script is part
    /// of the design; it runs only where that was allowed (see [`engine::Scripts`]).
    Custom {
        name: String,
        script: String,
        /// Its inputs by name: expressions, or plain words.
        #[serde(default)]
        values: Vec<(String, String)>,
        on: PlaneRef,
        op: BodyOp,
        #[serde(default)]
        targets: Vec<BodyId>,
    },
    /// Bodies as features that are no longer there have made them, exactly. They keep the
    /// numbers they had, and their faces the names.
    Base {
        attachment: String,
        bodies: Vec<BaseBody>,
    },
    /// A body of a design this one is used in, as it stands to this one: exactly, and kept here, so that nothing else is needed to
    /// open it. It is there to be measured from: sketches, planes, axes and points can take its faces and edges. It is no body
    /// of this design; nothing changes, counts or exports it.
    Around {
        attachment: String,
        /// The names of its faces, in the order they are in the file.
        faces: Vec<String>,
        /// What it is called there, which body it is, and the file of that design.
        called: String,
        of: BodyId,
        design: String,
    },
    /// A STEP file embedded in the document; bodies come in as dumb solids.
    ImportStep {
        attachment: String,
    },
    /// A triangle mesh (STL/OBJ/3MF) embedded in the document, shown and exported as is.
    ImportMesh {
        attachment: String,
    },
}

/// More triangles than this a new Mesh to B-Rep only comes to when it is allowed.
pub const MOST_UNASKED: usize = 100_000;

/// The same for a Lattice, by its estimate.
pub const MOST_LATTICE: usize = 3_000_000;

/// Above this many triangles a mesh still converts to a solid, with a warning that it is slow.
pub const MANY_TRIANGLES: usize = 200_000;

/// Roughly the memory converting that many triangles takes: 3.1 GB was measured for 300 000
/// and 10.7 GB for a million.
pub fn solid_memory_gb(triangles: usize) -> f64 {
    triangles as f64 * 10.7e-6
}

/// The number an inserted design's body has among those of the feature that inserts it: worked
/// out from its own, so that it stays the same whatever comes or goes beside it.
pub fn inserted(b: BodyId) -> u32 {
    let (f, n) = (b.0.0, b.1);
    if f < 5000 && n < 1000 {
        return f * 1000 + n;
    }
    // of a pattern or of a design inserted there: one of five million others
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for v in f.to_le_bytes().into_iter().chain(n.to_le_bytes()) {
        h = (h ^ u64::from(v)).wrapping_mul(0x100_0000_01b3);
    }
    5_000_000 + (h % 4_999_999) as u32
}

impl FeatureKind {
    pub fn type_name(&self) -> &'static str {
        match self {
            FeatureKind::Sketch { .. } => "Sketch",
            FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionPlaneBy { .. } => "Plane",
            FeatureKind::ConstructionAxis { .. } => "Axis",
            FeatureKind::ConstructionPoint { .. } => "Point",
            FeatureKind::ConstructionPattern { kind: PatternKind::Mirror { .. }, .. } => "Construction Mirror",
            FeatureKind::ConstructionPattern { .. } => "Construction Pattern",
            FeatureKind::Primitive { kind, .. } | FeatureKind::SurfacePrimitive { kind, .. } => match kind {
                PrimitiveKind::Box { .. } => "Box",
                PrimitiveKind::Cylinder { .. } => "Cylinder",
                PrimitiveKind::Sphere { .. } => "Sphere",
                PrimitiveKind::Cone { .. } => "Cone",
                PrimitiveKind::Torus { .. } => "Torus",
            },
            FeatureKind::Form { .. } => "Form",
            FeatureKind::Extrude { .. } => "Extrude",
            FeatureKind::Revolve { .. } => "Revolve",
            FeatureKind::Fillet { .. } => "Fillet",
            FeatureKind::Chamfer { .. } => "Chamfer",
            FeatureKind::Extend { .. } => "Extend",
            FeatureKind::SplitFace { .. } => "Split Face",
            FeatureKind::SilhouetteSplit { .. } => "Silhouette Split",
            FeatureKind::Align { .. } => "Align",
            FeatureKind::Shell { .. } => "Shell",
            FeatureKind::Combine { .. } => "Combine",
            FeatureKind::Move { .. } => "Move",
            FeatureKind::Occurrence { .. } => "Copy",
            FeatureKind::ComponentOrigin { .. } => "Origin",
            FeatureKind::Mirror { .. } => "Mirror",
            FeatureKind::Pattern { .. } => "Pattern",
            FeatureKind::OccurrencePattern { kind: PatternKind::Mirror { .. }, .. } => "Component Mirror",
            FeatureKind::OccurrencePattern { .. } => "Component Pattern",
            FeatureKind::FeaturePattern { faces: Some(_), .. } => "Face Pattern",
            FeatureKind::FeaturePattern { .. } => "Feature Pattern",
            FeatureKind::FeatureMirror { faces: Some(_), .. } => "Face Mirror",
            FeatureKind::FeatureMirror { .. } => "Feature Mirror",
            FeatureKind::SurfaceLoft { .. } => "Surface Loft",
            FeatureKind::MeshEdit { op: MeshOp::Lattice { .. }, .. } => "Lattice",
            FeatureKind::MeshEdit { .. } => "Mesh Edit",
            FeatureKind::SurfaceSweep { .. } => "Surface Sweep",
            FeatureKind::Boss { .. } => "Boss",
            FeatureKind::Rest { .. } => "Rest",
            FeatureKind::Emboss { .. } => "Emboss",
            FeatureKind::Snap { .. } => "Snap Fit",
            FeatureKind::Lip { .. } => "Lip",
            FeatureKind::GeometricPattern { .. } => "Geometric Pattern",
            FeatureKind::Hole { .. } => "Hole",
            FeatureKind::Draft { .. } => "Draft",
            FeatureKind::Loft { .. } => "Loft",
            FeatureKind::Sweep { .. } => "Sweep",
            FeatureKind::Coil { .. } => "Coil",
            FeatureKind::Thread { .. } => "Thread",
            FeatureKind::PressPull { .. } => "Press Pull",
            FeatureKind::MoveFaces { .. } => "Move Faces",
            FeatureKind::DeleteFace { .. } => "Delete Face",
            FeatureKind::ReplaceFace { .. } => "Replace Face",
            FeatureKind::Split { .. } => "Split Body",
            FeatureKind::BoundaryFill { .. } => "Boundary Fill",
            FeatureKind::Scale { .. } => "Scale",
            FeatureKind::Rib { .. } => "Rib",
            FeatureKind::SurfaceExtrude { .. } => "Surface Extrude",
            FeatureKind::SurfaceRevolve { .. } => "Surface Revolve",
            FeatureKind::Patch { .. } => "Patch",
            FeatureKind::Stitch { .. } => "Stitch",
            FeatureKind::Repair { .. } => "Repair",
            FeatureKind::ReverseNormal { .. } => "Reverse Normal",
            FeatureKind::BoundaryPatch { .. } => "Boundary Patch",
            FeatureKind::Trim { .. } => "Trim",
            FeatureKind::Untrim { .. } => "Untrim",
            FeatureKind::Blend { .. } => "Blend",
            FeatureKind::Ruled { .. } => "Ruled",
            FeatureKind::Unstitch { .. } => "Unstitch",
            FeatureKind::Constrain { .. } => "Constrain",
            FeatureKind::ContourFlange { .. } => "Contour Flange",
            FeatureKind::Unfold { .. } => "Unfold",
            FeatureKind::Bend { .. } => "Bend",
            FeatureKind::EdgeFlange { .. } => "Edge Flange",
            FeatureKind::Rip { .. } => "Rip",
            FeatureKind::JoinByBend { .. } => "Join by Bend",
            FeatureKind::CornerClosure { .. } => "Corner Closure",
            FeatureKind::Pipe { .. } => "Pipe",
            FeatureKind::Thicken { .. } => "Thicken",
            FeatureKind::Joint { .. } => "Joint",
            FeatureKind::CloseLoop { .. } => "Close Loop",
            FeatureKind::OffsetBody { .. } => "Offset body",
            FeatureKind::OffsetSurface { .. } => "Offset Surface",
            FeatureKind::Text { .. } => "Text",
            FeatureKind::Base { .. } => "Base",
            FeatureKind::Around { .. } => "Around",
            FeatureKind::ImportStep { .. } => "Import STEP",
            FeatureKind::Derive { .. } => "Derive",
            FeatureKind::Insert { .. } => "Design",
            FeatureKind::Custom { .. } => "Custom",
            FeatureKind::MeshToBrep { .. } => "Mesh to B-Rep",
            FeatureKind::ImportMesh { .. } => "Import mesh",
        }
    }

    /// Every expression the feature evaluates (including sketch dimensions).
    pub fn expressions(&self) -> Vec<&str> {
        let mut v: Vec<&str> = Vec::new();
        // a blank sheet metal field takes the design's rule
        fn said<const N: usize>(t: [&String; N]) -> impl Iterator<Item = &str> {
            t.into_iter().map(String::as_str).filter(|s| !s.trim().is_empty())
        }
        match self {
            FeatureKind::Sketch { sketch, projected, .. } => {
                for p in projected {
                    if let ProjectRef::MeshSection { offset, tolerance, .. } = p {
                        v.extend([offset.as_str(), tolerance]);
                    }
                }
                v.extend(
                    sketch
                        .constraints
                        .iter()
                        .filter_map(|c| c.kind.value_text()),
                );
            }
            FeatureKind::ConstructionPlane { offset, .. } => v.push(offset),
            FeatureKind::ConstructionPlaneBy { def } => match def {
                PlaneDef::ThreePoints(a, b, c) => v.extend(a.iter().chain(b).chain(c).map(|s| s.as_str())),
                PlaneDef::AtAngle { angle, .. } | PlaneDef::Tangent { angle, .. } => v.push(angle),
                PlaneDef::AlongPath { at, .. } => v.push(at),
                PlaneDef::Points(a, b, c) => v.extend([a, b, c].into_iter().flat_map(|o| o.texts()).map(|s| s.as_str())),
                PlaneDef::Midplane(..) => {}
            },
            FeatureKind::ConstructionAxis { def } => match def {
                AxisDef::TwoPoints(a, b) => v.extend(a.iter().chain(b).map(|s| s.as_str())),
                AxisDef::Points(a, b) => v.extend([a, b].into_iter().flat_map(|o| o.texts()).map(|s| s.as_str())),
                _ => {}
            },
            FeatureKind::ConstructionPoint { def } => match def {
                PointDef::On(o) => v.extend(o.texts().iter().map(|s| s.as_str())),
                PointDef::AlongPath { at, .. } => v.push(at),
                _ => {}
            },
            FeatureKind::Primitive { kind, origin, .. } | FeatureKind::SurfacePrimitive { kind, origin, .. } => {
                match kind {
                    PrimitiveKind::Box { x, y, z } => v.extend([x.as_str(), y, z]),
                    PrimitiveKind::Cylinder { radius, height } => {
                        v.extend([radius.as_str(), height])
                    }
                    PrimitiveKind::Sphere { radius } => v.push(radius),
                    PrimitiveKind::Cone { r1, r2, height } => v.extend([r1.as_str(), r2, height]),
                    PrimitiveKind::Torus { major, minor } => v.extend([major.as_str(), minor]),
                }
                v.extend(origin.iter().map(|s| s.as_str()));
            }
            FeatureKind::Extrude { extent, taper, wall, .. } => {
                v.extend(wall.iter().map(|w| w.thickness.as_str()));
                match extent {
                    Extent::Distance(d) | Extent::Symmetric(d) => v.push(d),
                    Extent::TwoSides(a, b) => v.extend([a.as_str(), b]),
                    Extent::ToFace { .. } => {}
                }
                if !taper.is_empty() {
                    v.push(taper);
                }
            }
            FeatureKind::Hole { place, kind, diameter, depth, tip_angle, .. } => {
                v.extend(place.iter().flat_map(|p| p.texts()).map(String::as_str));
                v.push(diameter);
                match kind {
                    HoleKind::Simple => {}
                    HoleKind::Counterbore { diameter, depth } => v.extend([diameter.as_str(), depth]),
                    HoleKind::Countersink { diameter, angle } => v.extend([diameter.as_str(), angle]),
                }
                if let HoleDepth::Distance(d) = depth {
                    v.push(d);
                }
                if !tip_angle.is_empty() {
                    v.push(tip_angle);
                }
            }
            FeatureKind::Draft { angle, .. } => v.push(angle),
            FeatureKind::Boss { shape, .. } => v.extend(shape.texts()),
            FeatureKind::Emboss { depth, shift, turn, .. } => {
                v.push(depth);
                v.extend(shift.iter().chain([turn]).map(|s| s.as_str()).filter(|s| !s.trim().is_empty()));
            }
            FeatureKind::Rest { thickness, offset, draft, .. } => {
                v.push(thickness);
                v.extend([offset.as_str(), draft].into_iter().filter(|s| !s.is_empty()));
            }
            FeatureKind::Snap { shape, .. } => v.extend(shape.texts()),
            FeatureKind::Lip { width, height, gap, .. } => v.extend([width.as_str(), height, gap]),
            // words are inputs too
            FeatureKind::Custom { values, .. } => v.extend(values.iter().map(|x| x.1.as_str()).filter(|t| construct_params::Expr::parse(t).is_ok())),
            FeatureKind::GeometricPattern { spacing, spokes, sizes: [a, b], spread, angle, offset: [x, y], margin, depth, .. } => v.extend(said([spacing, a, b, spokes, spread, angle, x, y, margin, depth])),
            FeatureKind::Rib { thickness, .. } => v.push(thickness),
            FeatureKind::SurfaceExtrude { distance, .. } => v.push(distance),
            FeatureKind::SurfaceRevolve { angle, .. } => v.push(angle),
            FeatureKind::Stitch { tolerance, .. } => v.push(tolerance),
            FeatureKind::Repair { gap, .. } => v.push(gap),
            FeatureKind::Constrain { constraints, .. } => v.extend(constraints.iter().map(|c| c.value.as_str()).filter(|t| !t.trim().is_empty())),
            FeatureKind::Patch { .. }
            | FeatureKind::ReverseNormal { .. }
            | FeatureKind::BoundaryPatch { .. }
            | FeatureKind::Trim { .. }
            | FeatureKind::Unstitch { .. } => {}
            FeatureKind::ContourFlange { thickness, bend_radius, width, .. } => v.extend(said([thickness, bend_radius, width])),
            FeatureKind::Unfold { k_factor, .. } => v.extend(said([k_factor])),
            FeatureKind::Bend { angle, bend_radius, k_factor, .. } => v.extend(said([angle, bend_radius, k_factor])),
            FeatureKind::EdgeFlange { length, angle, bend_radius, k_factor, insets: [a, b], relief: [w, d], .. } => v.extend(said([length, angle, bend_radius, k_factor, a, b, w, d])),
            FeatureKind::Rip { along: RipAlong::Face(_), .. } => {}
            FeatureKind::JoinByBend { bend_radius, .. } => v.extend(said([bend_radius])),
            FeatureKind::CornerClosure { gap, overlap, relief, .. } => v.extend(said([gap, overlap, relief])),
            FeatureKind::Rip { along: RipAlong::Edge(_), gap, .. } => v.push(gap),
            FeatureKind::Rip { along: RipAlong::Points { from, to }, gap, .. } => {
                v.push(gap);
                v.extend([from, to].into_iter().map(|p| p.at.as_str()).filter(|s| !s.trim().is_empty()));
            }
            FeatureKind::Thicken { thickness, .. } => v.push(thickness),
            FeatureKind::Joint { on_moving, target, angle, offset, slide, tilt, limits, link, .. } => {
                v.extend(link.iter().flat_map(|l| [l.moves.as_str(), l.by.as_str()]));
                v.extend(limits.angle.iter().chain(&limits.offset).chain(&limits.rest).map(|s| s.as_str()).filter(|s| !s.trim().is_empty()));
                for o in [on_moving, target] {
                    v.extend(o.texts().iter().map(|s| s.as_str()));
                }
                // the motion values are optional: empty means at rest
                v.extend([angle.as_str(), offset.as_str(), slide[0].as_str(), slide[1].as_str(), tilt.as_str()].into_iter().filter(|e| !e.trim().is_empty()));
            }
            FeatureKind::CloseLoop { a, b, .. } => v.extend([a, b].into_iter().flat_map(|o| o.texts()).map(|s| s.as_str())),
            FeatureKind::OffsetBody { distance, .. } | FeatureKind::OffsetSurface { distance, .. } => v.push(distance),
            FeatureKind::Text { position, height, stroke, depth, .. } => {
                v.extend(position.iter().map(|s| s.as_str()));
                v.extend([height.as_str(), stroke.as_str(), depth.as_str()]);
            }
            FeatureKind::Pipe { diameter, wall, .. } => {
                v.push(diameter);
                if !wall.is_empty() {
                    v.push(wall);
                }
            }
            FeatureKind::Coil { pitch, turns, taper, .. } => {
                v.extend([pitch.as_str(), turns]);
                v.extend(Some(taper.as_str()).filter(|t| !t.trim().is_empty()));
            }
            FeatureKind::Loft { way, .. } => v.extend(way.ends.iter().flatten().map(|s| s.as_str())),
            FeatureKind::Sweep { way, .. } => v.extend([&way.twist, &way.scale, &way.distance].into_iter().map(|s| s.as_str()).filter(|t| !t.trim().is_empty())),
            FeatureKind::Thread { pitch, .. } => v.push(pitch),
            FeatureKind::PressPull { distance, .. } => v.push(distance),
            FeatureKind::Scale { factor, point, xyz, .. } => {
                v.push(factor);
                v.extend(point.iter().map(|s| s.as_str()));
                v.extend(xyz.iter().flatten().map(|s| s.as_str()));
            }
            FeatureKind::DeleteFace { .. } | FeatureKind::ReplaceFace { .. } | FeatureKind::Split { .. } | FeatureKind::SilhouetteSplit { .. } | FeatureKind::BoundaryFill { .. } => {}
            FeatureKind::Revolve { angle, .. } => v.push(angle),
            FeatureKind::Fillet { radius, radius_end, how, .. } => {
                v.push(radius);
                v.extend(said([radius_end]));
                v.extend(how.sets.iter().map(|s| s.size.as_str()));
                for k in how.kinds() {
                    if let RoundKind::Sides { second, rho, .. } = k {
                        v.push(second);
                        v.extend(said([rho]));
                    }
                }
            }
            FeatureKind::Extend { distance, .. } => v.push(distance),
            FeatureKind::Untrim { distance, .. } => v.extend(said([distance])),
            FeatureKind::Blend { weight, .. } => v.extend(said([&weight[0], &weight[1]])),
            FeatureKind::Ruled { distance, angle, .. } => {
                v.push(distance);
                v.extend(said([angle]));
            }
            FeatureKind::SplitFace { .. } => {}
            FeatureKind::Align { from, to, offset, angle, .. } => {
                v.extend([from, to].into_iter().flat_map(|o| o.texts()).map(|s| s.as_str()));
                for t in [offset, angle] {
                    if !t.trim().is_empty() {
                        v.push(t);
                    }
                }
            }
            FeatureKind::Chamfer { distance, second, .. } => {
                v.push(distance);
                if !second.trim().is_empty() {
                    v.push(second);
                }
            }
            FeatureKind::Shell { thickness, .. } => v.push(thickness),
            FeatureKind::MoveFaces { translate, angle, .. } | FeatureKind::Move { translate, angle, .. } | FeatureKind::Occurrence { translate, angle, .. } | FeatureKind::ComponentOrigin { translate, angle, .. } | FeatureKind::Derive { place: Some(Placed { translate, angle, .. }), .. } => {
                v.extend(translate.iter().map(|s| s.as_str()));
                v.push(angle);
            }
            FeatureKind::MeshEdit { op: MeshOp::Smooth { iterations, factor }, .. } => v.extend([iterations.as_str(), factor]),
            FeatureKind::MeshEdit { op: MeshOp::Reduce { cell }, .. } => v.push(cell),
            FeatureKind::MeshEdit { op: MeshOp::Simplify { off, left }, .. } => v.extend(said([off, left])),
            FeatureKind::MeshEdit { op: MeshOp::FaceGroups { angle }, .. } => v.push(angle),
            FeatureKind::MeshEdit { op: MeshOp::PlaneCut { offset, .. }, .. } => v.push(offset),
            FeatureKind::MeshEdit { op: MeshOp::Lattice { cell, wall, skin, detail, .. }, .. } => {
                v.extend([cell.as_str(), wall, skin]);
                if !detail.trim().is_empty() {
                    v.push(detail);
                }
            }
            FeatureKind::Pattern { kind, .. } | FeatureKind::OccurrencePattern { kind, .. } | FeatureKind::ConstructionPattern { kind, .. } | FeatureKind::FeaturePattern { kind, .. } => match kind {
                PatternKind::Linear { count, spacing, second, .. } => {
                    v.extend([count.as_str(), spacing]);
                    v.extend(second.iter().flat_map(|s| [s.count.as_str(), &s.spacing]));
                }
                PatternKind::Circular { count, angle, .. } => v.extend([count.as_str(), angle]),
                PatternKind::Path { count, distance, run, .. } => {
                    v.push(count);
                    if !run.start.trim().is_empty() {
                        v.push(&run.start);
                    }
                    if !distance.trim().is_empty() {
                        v.push(distance);
                    }
                }
                PatternKind::Mirror { .. } => {}
            },
            FeatureKind::Mirror { gap, .. } => {
                if !gap.trim().is_empty() {
                    v.push(gap);
                }
            }
            FeatureKind::Combine { .. }
            | FeatureKind::Form { .. }
            | FeatureKind::FeatureMirror { .. }
            | FeatureKind::SurfaceLoft { .. }
            | FeatureKind::SurfaceSweep { .. }
            | FeatureKind::MeshEdit { op: MeshOp::Repair | MeshOp::FillHoles | MeshOp::CombineGroups { .. } | MeshOp::DeleteGroups { .. }, .. }
            | FeatureKind::Base { .. }
            | FeatureKind::Around { .. }
            | FeatureKind::ImportStep { .. }
            | FeatureKind::Derive { .. }
            | FeatureKind::Insert { .. }
            | FeatureKind::MeshToBrep { .. }
            | FeatureKind::ImportMesh { .. } => {}
        }
        v
    }

    /// For the steps that may come to more triangles than a computer copes with: whether more than
    /// [`MOST_UNASKED`] or [`MOST_LATTICE`] are allowed. Nothing said is a step from before there was a limit, which is
    /// made as it always was; one that is added has it said.
    pub fn large_mut(&mut self) -> Option<&mut Option<bool>> {
        match self {
            FeatureKind::MeshToBrep { large, .. } | FeatureKind::MeshEdit { op: MeshOp::Lattice { large, .. }, .. } => Some(large),
            _ => None,
        }
    }

    /// Whether it is one of those and allowed to.
    pub fn is_large(&self) -> bool {
        matches!(self, FeatureKind::MeshToBrep { large: Some(true), .. } | FeatureKind::MeshEdit { op: MeshOp::Lattice { large: Some(true), .. }, .. })
    }

    /// A sketch, or a plane, axis, point or origin: what has no body.
    pub fn is_reference(&self) -> bool {
        matches!(self, FeatureKind::Sketch { .. } | FeatureKind::ConstructionPlane { .. } | FeatureKind::ConstructionPlaneBy { .. } | FeatureKind::ConstructionAxis { .. } | FeatureKind::ConstructionPoint { .. } | FeatureKind::ConstructionPattern { .. } | FeatureKind::ComponentOrigin { .. } | FeatureKind::Around { .. })
    }

    /// For a feature that holds a copy of another design: the embedded file, and where it came
    /// from.
    pub fn external(&self) -> Option<(&str, &str)> {
        match self {
            FeatureKind::Derive { attachment, source, .. } | FeatureKind::Insert { attachment, source, .. } => Some((attachment, source)),
            _ => None,
        }
    }

    /// Features this one reads from.
    pub fn depends_on(&self) -> BTreeSet<FeatureId> {
        let mut d = BTreeSet::new();
        let plane = |p: &PlaneRef, d: &mut BTreeSet<FeatureId>| match p {
            PlaneRef::Origin(_) | PlaneRef::Fixed(_) => {}
            PlaneRef::Face(f) => {
                d.insert(f.body.0);
            }
            PlaneRef::Construction(id) | PlaneRef::Copy(id, _) => {
                d.insert(*id);
            }
        };
        let axis = |a: &AxisRef, d: &mut BTreeSet<FeatureId>| match a {
            AxisRef::Origin(_) => {}
            AxisRef::SketchLine { sketch, .. } => {
                d.insert(*sketch);
            }
            AxisRef::Edge(e) => {
                d.insert(e.body.0);
            }
            AxisRef::Construction(id) | AxisRef::Copy(id, _) => {
                d.insert(*id);
            }
        };
        let on = |o: &AlignOn, d: &mut BTreeSet<FeatureId>| match o {
            AlignOn::Plane { plane: p } => plane(p, d),
            AlignOn::Axis { axis: a } => axis(a, d),
            AlignOn::Sketch { sketch: f, .. } | AlignOn::Spot { spot: f } => drop(d.insert(*f)),
            _ => d.extend(o.body().map(|b| b.0)),
        };
        match self {
            FeatureKind::Sketch { plane: p, projected, .. } => {
                plane(p, &mut d);
                for r in projected {
                    d.insert(match r {
                        ProjectRef::Edge(e) => e.body.0,
                        ProjectRef::Face(f) => f.body.0,
                        ProjectRef::MeshSection { body, .. } => body.0,
                        ProjectRef::Derived { derive, .. } => *derive,
                    });
                }
            }
            FeatureKind::ConstructionPlane { base, .. } | FeatureKind::ComponentOrigin { base, .. } | FeatureKind::Insert { on: base, .. } => plane(base, &mut d),
            FeatureKind::ConstructionPlaneBy { def } => match def {
                PlaneDef::ThreePoints(..) => {}
                PlaneDef::Points(a, b, c) => [a, b, c].into_iter().for_each(|o| on(o, &mut d)),
                PlaneDef::AtAngle { axis: a, reference, .. } => {
                    axis(a, &mut d);
                    plane(reference, &mut d);
                }
                PlaneDef::Midplane(p, q) => {
                    plane(p, &mut d);
                    plane(q, &mut d);
                }
                PlaneDef::Tangent { face, reference, .. } => {
                    d.insert(face.body.0);
                    plane(reference, &mut d);
                }
                PlaneDef::AlongPath { path, .. } => {
                    d.extend(path.from());
                }
            },
            FeatureKind::ConstructionAxis { def } => match def {
                AxisDef::TwoPoints(..) => {}
                AxisDef::Points(a, b) => [a, b].into_iter().for_each(|o| on(o, &mut d)),
                AxisDef::ThroughFace(f) | AxisDef::NormalToFace(f) => {
                    d.insert(f.body.0);
                }
                AxisDef::Along(a) => axis(a, &mut d),
                AxisDef::PlanesIntersect(p, q) => {
                    plane(p, &mut d);
                    plane(q, &mut d);
                }
            },
            FeatureKind::ConstructionPoint { def } => match def {
                PointDef::On(o) => on(o, &mut d),
                PointDef::Axes(a, b) => [a, b].into_iter().for_each(|a| axis(a, &mut d)),
                PointDef::Planes(a, b, c) => [a, b, c].into_iter().for_each(|p| plane(p, &mut d)),
                PointDef::Through(a, p) => {
                    axis(a, &mut d);
                    plane(p, &mut d);
                }
                PointDef::AlongPath { path, .. } => d.extend(path.from()),
            },
            FeatureKind::SurfacePrimitive { plane: p, .. } => plane(p, &mut d),
            FeatureKind::Form { plane: p, targets, .. } | FeatureKind::Primitive { plane: p, targets, .. } | FeatureKind::Custom { on: p, targets, .. } => {
                plane(p, &mut d);
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Extrude {
                sketch, targets, extent, faces, ..
            } => {
                if faces.is_empty() {
                    d.insert(*sketch);
                }
                d.extend(faces.iter().map(|f| f.body.0));
                d.extend(targets.iter().map(|b| b.0));
                if let Extent::ToFace { face, .. } = extent {
                    d.insert(face.body.0);
                }
            }
            FeatureKind::Revolve {
                sketch,
                axis: a,
                targets,
                faces,
                ..
            } => {
                if faces.is_empty() {
                    d.insert(*sketch);
                }
                d.extend(faces.iter().map(|f| f.body.0));
                axis(a, &mut d);
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Align { body, with, from, to, .. } => {
                d.insert(body.0);
                d.extend(with.iter().map(|b| b.0));
                [from, to].into_iter().for_each(|o| on(o, &mut d));
            }
            FeatureKind::SplitFace { faces, sketch, way, by, .. } => {
                d.extend(faces.iter().map(|f| f.body.0));
                match by {
                    Some(FaceCutter::Plane(p)) => plane(p, &mut d),
                    Some(FaceCutter::Body(b)) => drop(d.insert(b.0)),
                    Some(FaceCutter::Face { face, .. }) => drop(d.insert(face.body.0)),
                    None => {
                        d.extend(*sketch);
                        if let CurveWay::Along(a) = way {
                            axis(a, &mut d);
                        }
                    }
                }
            }
            FeatureKind::Fillet { edges, how, .. } => {
                for e in edges.iter().chain(how.sets.iter().flat_map(|s| &s.edges)) {
                    d.insert(e.body.0);
                }
                d.extend(how.full.iter().map(|f| f.body.0));
            }
            FeatureKind::Chamfer { edges, .. } | FeatureKind::Extend { edges, .. } => {
                d.extend(edges.iter().map(|e| e.body.0))
            }
            FeatureKind::Shell {
                body, open_faces, ..
            } => {
                d.insert(body.0);
                d.extend(open_faces.iter().map(|f| f.body.0));
            }
            FeatureKind::Combine { target, tools, .. } => {
                d.insert(target.0);
                d.extend(tools.iter().map(|b| b.0));
            }
            FeatureKind::Move { bodies, .. } | FeatureKind::Occurrence { bodies, .. } => d.extend(bodies.iter().map(|b| b.0)),
            FeatureKind::Mirror {
                bodies, plane: p, ..
            } => {
                d.extend(bodies.iter().map(|b| b.0));
                plane(p, &mut d);
            }
            FeatureKind::Pattern { bodies, kind, .. } | FeatureKind::OccurrencePattern { bodies, kind, .. } => {
                d.extend(bodies.iter().map(|b| b.0));
                if let PatternKind::Linear { second: Some(s), .. } = kind {
                    axis(&s.axis, &mut d);
                }
                match kind {
                    PatternKind::Linear { axis: a, .. } | PatternKind::Circular { axis: a, .. } => {
                        axis(a, &mut d)
                    }
                    PatternKind::Path { path, .. } => {
                        d.extend(path.from());
                    }
                    PatternKind::Mirror { plane: p } => plane(p, &mut d),
                }
            }
            FeatureKind::ConstructionPattern { of, kind, .. } => {
                d.insert(*of);
                match kind {
                    PatternKind::Linear { axis: a, second, .. } => {
                        axis(a, &mut d);
                        if let Some(s) = second {
                            axis(&s.axis, &mut d);
                        }
                    }
                    PatternKind::Circular { axis: a, .. } => axis(a, &mut d),
                    PatternKind::Path { path, .. } => {
                        d.extend(path.from());
                    }
                    PatternKind::Mirror { plane: p } => plane(p, &mut d),
                }
            }
            FeatureKind::Hole { sketch, place, targets, .. } => {
                match place {
                    None => drop(d.insert(*sketch)),
                    Some(p) => {
                        d.insert(p.face.body.0);
                        match &p.at {
                            HoleAt::FromEdges(v) => d.extend(v.iter().map(|e| e.edge.body.0)),
                            HoleAt::Over(v) => v.iter().for_each(|o| on(o, &mut d)),
                        }
                    }
                }
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::SurfaceLoft { sections, rails, .. } => d.extend(sections.iter().map(|s| s.0).chain(rails.iter().flat_map(PathRef::from))),
            FeatureKind::MeshEdit { body, op } => {
                d.insert(body.0);
                if let MeshOp::PlaneCut { plane: p, .. } = op {
                    plane(p, &mut d);
                }
            }
            FeatureKind::SurfaceSweep { sketch, path_sketch, .. } => {
                d.insert(*sketch);
                d.insert(*path_sketch);
            }
            FeatureKind::FeatureMirror { feature, body, plane: p, faces, also } => {
                match faces {
                    Some(f) => d.extend(f.iter().map(|f| f.body.0)),
                    None => {
                        d.insert(*feature);
                        d.extend(also);
                    }
                }
                d.insert(body.0);
                plane(p, &mut d);
            }
            FeatureKind::FeaturePattern { feature, body, kind, faces, also, .. } => {
                match faces {
                    Some(f) => d.extend(f.iter().map(|f| f.body.0)),
                    None => {
                        d.insert(*feature);
                        d.extend(also);
                    }
                }
                d.insert(body.0);
                if let PatternKind::Linear { second: Some(s), .. } = kind {
                    axis(&s.axis, &mut d);
                }
                match kind {
                    PatternKind::Linear { axis: a, .. } | PatternKind::Circular { axis: a, .. } => axis(a, &mut d),
                    PatternKind::Path { path, .. } => {
                        d.extend(path.from());
                    }
                    PatternKind::Mirror { plane: p } => plane(p, &mut d),
                }
            }
            FeatureKind::Draft { faces, plane: p, .. } => {
                d.extend(faces.iter().map(|f| f.body.0));
                plane(p, &mut d);
            }
            FeatureKind::Loft { sections, targets, way, .. } => {
                d.extend(sections.iter().map(|s| s.face.as_ref().map_or(s.sketch, |f| f.body.0)));
                d.extend(way.rails.iter().chain(&way.centre).flat_map(PathRef::from));
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Sweep { sketch, path, targets, way, .. } => {
                d.insert(*sketch);
                d.extend(way.guide.iter().flat_map(PathRef::from));
                d.extend(path.from());
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Coil { sketch, axis: a, targets, .. } => {
                d.insert(*sketch);
                axis(a, &mut d);
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Thread { face, .. } => {
                d.insert(face.body.0);
            }
            FeatureKind::ReplaceFace { face, with, also } => {
                d.extend(also.iter().chain([face]).map(|f| f.body.0));
                match with {
                    SplitTool::Body(b) => drop(d.insert(b.0)),
                    SplitTool::Face(f) => drop(d.insert(f.body.0)),
                    SplitTool::Plane(p) => plane(p, &mut d),
                }
            }
            FeatureKind::MoveFaces { faces, .. } | FeatureKind::PressPull { faces, .. } | FeatureKind::DeleteFace { faces } => d.extend(faces.iter().map(|f| f.body.0)),
            FeatureKind::SilhouetteSplit { body, along, .. } => {
                d.insert(body.0);
                axis(along, &mut d);
            }
            FeatureKind::Split { body, plane: p, tool } => {
                d.insert(body.0);
                match tool {
                    None => plane(p, &mut d),
                    Some(SplitTool::Body(b)) => drop(d.insert(b.0)),
                    Some(SplitTool::Face(f)) => drop(d.insert(f.body.0)),
                    Some(SplitTool::Plane(p)) => plane(p, &mut d),
                }
            }
            FeatureKind::BoundaryFill { tools, planes, targets, .. } => {
                d.extend(tools.iter().chain(targets).map(|b| b.0));
                for p in planes {
                    plane(p, &mut d);
                }
            }
            FeatureKind::Scale { bodies, .. } => d.extend(bodies.iter().map(|b| b.0)),
            FeatureKind::Snap { sketch, body, mate, .. } => {
                d.extend([*sketch, body.0]);
                d.extend(mate.iter().map(|b| b.0));
            }
            FeatureKind::GeometricPattern { face, .. } => {
                d.insert(face.body.0);
            }
            FeatureKind::Lip { face, mate, .. } => {
                d.insert(face.body.0);
                d.extend(mate.iter().map(|b| b.0));
            }
            FeatureKind::Boss { body, sketch, .. } | FeatureKind::Rest { body, sketch, .. } | FeatureKind::Rib { body, sketch, .. } => {
                d.insert(body.0);
                d.insert(*sketch);
            }
            FeatureKind::Emboss { sketch, faces, .. } => {
                d.insert(*sketch);
                d.extend(faces.iter().map(|f| f.body.0));
            }
            FeatureKind::SurfaceExtrude { sketch, .. } | FeatureKind::Patch { sketch, .. } => {
                d.insert(*sketch);
            }
            FeatureKind::SurfaceRevolve { sketch, axis: a, .. } => {
                d.insert(*sketch);
                axis(a, &mut d);
            }
            FeatureKind::Stitch { bodies, .. } | FeatureKind::Repair { bodies, .. } => d.extend(bodies.iter().map(|b| b.0)),
            FeatureKind::ReverseNormal { body } | FeatureKind::Unstitch { body } => {
                d.insert(body.0);
            }
            FeatureKind::BoundaryPatch { edges, through, .. } => {
                d.extend(edges.iter().map(|e| e.body.0));
                d.extend(through);
            }
            FeatureKind::Untrim { faces, .. } => d.extend(faces.iter().map(|f| f.body.0)),
            FeatureKind::Blend { from, to, .. } => d.extend(from.iter().chain(to).map(|e| e.body.0)),
            FeatureKind::Ruled { edges, way, sketch, .. } => {
                match sketch {
                    Some(s) => drop(d.insert(*s)),
                    None => d.extend(edges.iter().map(|e| e.body.0)),
                }
                if let RuledWay::Along(a) = way {
                    axis(a, &mut d);
                }
            }
            FeatureKind::Constrain { moving, constraints } => {
                d.insert(moving.0);
                for c in constraints {
                    for g in [&c.a, &c.b] {
                        match g {
                            GeoRef::Face(f) => {
                                d.insert(f.body.0);
                            }
                            GeoRef::Edge(e) => {
                                d.insert(e.body.0);
                            }
                            GeoRef::Plane(p) => plane(p, &mut d),
                            GeoRef::Axis(a) => axis(a, &mut d),
                        }
                    }
                }
            }
            FeatureKind::Trim { body, tool, .. } => {
                d.insert(body.0);
                match tool {
                    TrimTool::Plane(p) => plane(p, &mut d),
                    TrimTool::Body(b) => {
                        d.insert(b.0);
                    }
                }
            }
            FeatureKind::ContourFlange { sketch, targets, .. } => {
                d.insert(*sketch);
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Unfold { face, .. } => {
                d.insert(face.body.0);
            }
            FeatureKind::Bend { face, sketch, .. } => {
                d.insert(face.body.0);
                d.insert(*sketch);
            }
            FeatureKind::EdgeFlange { edge, also, .. } => {
                d.extend(also.iter().chain([edge]).map(|e| e.body.0));
            }
            FeatureKind::JoinByBend { a, b, .. } | FeatureKind::CornerClosure { a, b, .. } => {
                d.insert(a.body.0);
                d.insert(b.body.0);
            }
            FeatureKind::Rip { along, .. } => {
                d.insert(along.body().0);
                if let RipAlong::Points { to, .. } = along {
                    d.insert(to.edge.body.0);
                }
            }
            FeatureKind::Joint { on_moving: a, target: b, .. } | FeatureKind::CloseLoop { a, b, .. } => {
                if let FeatureKind::Joint { moving, link, along, .. } = self {
                    d.insert(moving.0);
                    d.extend(along.iter().map(|e| e.body.0));
                    d.extend(link.iter().map(|l| l.joint));
                }
                for o in [a, b] {
                    match o {
                        JointOrigin::Face(f) => {
                            d.insert(f.body.0);
                        }
                        JointOrigin::Circle(e) => {
                            d.insert(e.body.0);
                        }
                        JointOrigin::On(o) => on(o, &mut d),
                        JointOrigin::Origin(f) => drop(d.insert(*f)),
                        JointOrigin::Point(_) => {}
                    }
                }
            }
            FeatureKind::Thicken { faces, targets, .. } => {
                d.extend(faces.iter().map(|f| f.body.0));
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::OffsetBody { body, .. } => {
                d.insert(body.0);
            }
            FeatureKind::OffsetSurface { faces, .. } => d.extend(faces.iter().map(|f| f.body.0)),
            FeatureKind::Text { plane: p, targets, .. } => {
                plane(p, &mut d);
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Pipe { path, targets, .. } => {
                d.extend(path.from());
                d.extend(targets.iter().map(|b| b.0));
            }
            FeatureKind::Base { .. } | FeatureKind::Around { .. } | FeatureKind::ImportStep { .. } | FeatureKind::ImportMesh { .. } | FeatureKind::Derive { .. } => {}
            FeatureKind::MeshToBrep { body, .. } => {
                d.insert(body.0);
            }
        }
        d
    }
}

/// One body of a base feature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaseBody {
    pub id: BodyId,
    /// The names of its faces, in the order they are in the file.
    pub faces: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Feature {
    pub id: FeatureId,
    pub name: String,
    #[serde(default)]
    pub suppressed: bool,
    pub kind: FeatureKind,
    /// The origin of the component that was active when this was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<FeatureId>,
    /// The rules it was made under, see [`RULES`].
    #[serde(default, skip_serializing_if = "oldest")]
    pub rules: u32,
    /// The mends the design was last saved under, see [`MENDS`].
    #[serde(default)]
    pub mends: Mends,
}

/// Which mends a step has been through: the newest once it is saved. Two designs that differ in this alone are the same.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(transparent)]
pub struct Mends(pub u32);

impl PartialEq for Mends {
    fn eq(&self, _: &Mends) -> bool {
        true
    }
}

impl Serialize for Mends {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u32(MENDS)
    }
}

fn oldest(n: &u32) -> bool {
    *n == 0
}

/// What to say of a step made under rules this version does not know.
fn newer_rules(f: &Feature) -> Option<String> {
    (f.rules > RULES).then(|| format!("{} was made by a newer Construct (rules {}; this build knows them up to {RULES})", f.name, f.rules))
}

/// Document-level metadata.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub format_version: u32,
    pub meta: Meta,
    pub units: LengthUnit,
    pub params: ParamTable,
    pub features: Vec<Feature>,
    /// Number of active features (the rollback marker); `None` means all.
    #[serde(default)]
    pub rollback: Option<usize>,
    pub next_feature: u32,
    #[serde(default)]
    pub hidden_bodies: BTreeSet<BodyId>,
    /// Sketches not drawn in the viewport.
    #[serde(default)]
    /// Also holds hidden construction planes and axes: all are features by id.
    pub hidden_sketches: BTreeSet<FeatureId>,
    #[serde(default, with = "body_map")]
    pub body_names: BTreeMap<BodyId, String>,
    #[serde(default, with = "body_map")]
    pub body_appearance: BTreeMap<BodyId, [f32; 3]>,
    /// Appearances of single faces, by name, over their body's.
    #[serde(default, with = "body_map", skip_serializing_if = "BTreeMap::is_empty")]
    pub face_looks: BTreeMap<BodyId, BTreeMap<String, look::Look>>,
    /// How it is lit and seen in a render; none until it was changed.
    #[serde(default, deserialize_with = "rendering::from_file", skip_serializing_if = "Option::is_none")]
    pub rendering: Option<rendering::Rendering>,
    /// Pictures all over bodies.
    #[serde(default, with = "body_map", skip_serializing_if = "BTreeMap::is_empty")]
    pub body_pictures: BTreeMap<BodyId, decal::BodyPicture>,
    /// Pictures on faces, each over those before it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decals: Vec<decal::Decal>,
    /// The user's own materials, beside the library's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<material::Material>,
    /// Names of materials: the library's or the design's own.
    #[serde(default, with = "body_map")]
    pub body_materials: BTreeMap<BodyId, String>,
    /// Appearance textures chosen per body (a name from `TEXTURES`), overriding the one the
    /// material brings; absent: the material's.
    #[serde(default, with = "body_map", skip_serializing_if = "BTreeMap::is_empty")]
    pub body_textures: BTreeMap<BodyId, String>,
    /// How bodies given an appearance of their own take light; absent: as their material.
    #[serde(default, with = "body_map", skip_serializing_if = "BTreeMap::is_empty")]
    pub body_finishes: BTreeMap<BodyId, look::Surface>,
    #[serde(default, with = "body_map", skip_serializing_if = "BTreeMap::is_empty")]
    pub body_properties: BTreeMap<BodyId, Vec<Property>>,
    /// Parts that are not modelled, at the end of the parts list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_parts: Vec<ExtraPart>,
    /// Analyses kept to be shown again (not part of the timeline).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub analyses: Vec<SavedAnalysis>,
    /// Views kept to be gone back to (not part of the timeline).
    #[serde(default, deserialize_with = "views::from_file", skip_serializing_if = "Vec::is_empty")]
    pub named_views: Vec<views::NamedView>,
    /// Selections kept by a name (not part of the timeline).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selection_sets: Vec<SelectionSet>,
    /// Sizes, tolerances and notes on the model itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callouts: Vec<callout::Callout>,
    /// Joints moving on their own timing (not part of the timeline).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motions: Vec<MotionStudy>,
    /// What the Animation workspace plays (not part of the timeline).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub storyboards: Vec<animation::Storyboard>,
    /// Stress studies (run on demand; not part of the timeline).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub studies: Vec<StressStudy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thermal_studies: Vec<ThermalStudyDef>,
    /// The wishes for the lightest shape, and places to join by a new part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lightest: Option<generative::LightestStudy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joins: Vec<generative::JoinStudy>,
    /// What came out of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outcomes: Vec<generative::JoinOutcome>,
    /// The design is worked on without its history: what is done to bodies goes into one base
    /// feature.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    /// Drawings of the design (not part of the timeline).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawings: Vec<drawing::Drawing>,
    /// What sheet metal features use where a field is blank; none: the first rule of the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet_rule: Option<sheetmetal::SheetRule>,
    /// Which features are there and which values may be, by the values of parameters.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<rules::Rule>,
    /// What Design Advice asks of a moulded part; none: the first rule of the library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plastic_rule: Option<plastic::PlasticRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Component>,
    /// For features that place a component again: the bodies it was given since.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub late: BTreeMap<FeatureId, Vec<component::Late>>,
    /// Named variants of the design: parameter values and feature suppression.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configurations: Vec<Configuration>,
    /// The configuration last applied, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_configuration: Option<String>,
    /// Embedded files (imports). Stored beside `document.json` in the archive, not inside it.
    #[serde(skip)]
    pub attachments: BTreeMap<String, Vec<u8>>,
    /// Fields of the file this version does not know. They are written back as they are.
    #[serde(flatten)]
    pub unknown: serde_json::Map<String, serde_json::Value>,
}

impl Default for Document {
    fn default() -> Self {
        Document {
            format_version: FORMAT_VERSION,
            meta: Meta {
                name: "Untitled".into(),
                description: String::new(),
            },
            units: LengthUnit::Millimetre,
            params: ParamTable::default(),
            features: Vec::new(),
            rollback: None,
            next_feature: 1,
            hidden_bodies: BTreeSet::new(),
            hidden_sketches: BTreeSet::new(),
            body_names: BTreeMap::new(),
            body_appearance: BTreeMap::new(),
            face_looks: BTreeMap::new(),
            rendering: None,
            body_pictures: BTreeMap::new(),
            decals: vec![],
            materials: Vec::new(),
            body_materials: BTreeMap::new(),
            body_textures: BTreeMap::new(),
            body_finishes: BTreeMap::new(),
            body_properties: BTreeMap::new(),
            extra_parts: Vec::new(),
            motions: Vec::new(),
            storyboards: Vec::new(),
            analyses: Vec::new(),
            named_views: Vec::new(),
            selection_sets: Vec::new(),
            callouts: Vec::new(),
            studies: Vec::new(),
            thermal_studies: Vec::new(),
            lightest: None,
            joins: Vec::new(),
            outcomes: Vec::new(),
            unknown: Default::default(),
            direct: false,
            drawings: Vec::new(),
            sheet_rule: None,
            plastic_rule: None,
            rules: vec![],
            components: Vec::new(),
            late: BTreeMap::new(),
            configurations: Vec::new(),
            active_configuration: None,
            attachments: BTreeMap::new(),
        }
    }
}

impl Document {
    /// A material by name, from the library or the design's own.
    pub fn material(&self, name: &str) -> Option<material::Material> {
        material::by_name(name).or_else(|| self.materials.iter().find(|m| m.name.eq_ignore_ascii_case(name)).cloned())
    }

    pub fn new(name: &str) -> Self {
        Document {
            meta: Meta {
                name: name.into(),
                description: String::new(),
            },
            ..Default::default()
        }
    }
    pub fn feature(&self, id: FeatureId) -> Option<&Feature> {
        self.features.iter().find(|f| f.id == id)
    }
    pub fn feature_mut(&mut self, id: FeatureId) -> Option<&mut Feature> {
        self.features.iter_mut().find(|f| f.id == id)
    }
    pub fn index_of(&self, id: FeatureId) -> Option<usize> {
        self.features.iter().position(|f| f.id == id)
    }
    /// Features before the rollback marker.
    pub fn active(&self) -> &[Feature] {
        let n = self
            .rollback
            .unwrap_or(self.features.len())
            .min(self.features.len());
        &self.features[..n]
    }
    /// The feature that what a feature made is from now: itself, or the base feature that has its
    /// bodies.
    pub fn maker(&self, id: FeatureId) -> FeatureId {
        if self.feature(id).is_some() {
            return id;
        }
        let has = |f: &&Feature| matches!(&f.kind, FeatureKind::Base { bodies, .. } if bodies.iter().any(|b| b.id.0 == id));
        self.features.iter().find(has).map_or(id, |f| f.id)
    }
    /// The features of the design that one reads from.
    pub fn needs(&self, kind: &FeatureKind) -> BTreeSet<FeatureId> {
        kind.depends_on().into_iter().map(|d| self.maker(d)).collect()
    }
    /// Features that (directly or transitively) read from `id`.
    pub fn dependents(&self, id: FeatureId) -> Vec<FeatureId> {
        let mut out: BTreeSet<FeatureId> = BTreeSet::new();
        let mut frontier = vec![id];
        while let Some(x) = frontier.pop() {
            for f in &self.features {
                if !out.contains(&f.id) && self.needs(&f.kind).contains(&x) {
                    out.insert(f.id);
                    frontier.push(f.id);
                }
            }
        }
        self.features
            .iter()
            .filter(|f| out.contains(&f.id))
            .map(|f| f.id)
            .collect()
    }
    /// A fresh name like "Extrude3" for a feature type.
    pub fn next_name(&self, type_name: &str) -> String {
        // "Join by Bend" gives JoinByBend1
        let base: String = type_name.split_whitespace().flat_map(|w| w[..1].to_uppercase().chars().chain(w[1..].chars()).collect::<Vec<_>>()).collect();
        let n = self
            .features
            .iter()
            .filter(|f| f.kind.type_name() == type_name)
            .count()
            + 1;
        let mut k = n;
        loop {
            let name = format!("{base}{k}");
            if !self.features.iter().any(|f| f.name == name) {
                return name;
            }
            k += 1;
        }
    }
    /// The serialisable state of the document, without attachments.
    pub fn to_json(&self) -> String {
        let text = serde_json::to_string_pretty(self).expect("documents always serialise");
        // the version is the first field; to change it there spares a copy of the whole design
        let field = |v: u32| format!("\"format_version\": {v}");
        text.replacen(&field(self.format_version), &field(self.format_needed()), 1)
    }
    pub fn from_json(text: &str) -> Result<Document, String> {
        let probe: serde_json::Value = serde_json::from_str(text)
            .map_err(|e| format!("document.json is not valid JSON: {e}"))?;
        let v = probe
            .get("format_version")
            .and_then(|v| v.as_u64())
            .ok_or("document.json has no format_version")?;
        if v as u32 > FORMAT_VERSION {
            return Err(format!(
                "this document was written by a newer Construct (format {v}; this build reads up to {FORMAT_VERSION})"
            ));
        }
        let read = serde_json::from_value(probe).map_err(|e| format!("document.json does not match the format: {e}")).and_then(|d: Document| d.features.iter().find_map(newer_rules).map_or(Ok(d), Err));
        read
            .map(|mut d: Document| {
                callout::number(&mut d.callouts, &[], &d.named_views);
                Document { format_version: FORMAT_VERSION, ..d }
            })
    }

    /// The format the design has to be written in. Versions that only know an older one refuse to
    /// open a newer one, so it is the newer one just where they would drop something without a word.
    pub fn format_needed(&self) -> u32 {
        // format 1 ends where studies that make shapes, named views, storyboards and annotations begin, and where there is something
        // this version does not know, the milling setups of versions up to 0.1.0.245 too
        let since_2 = !self.joins.is_empty() || !self.outcomes.is_empty() || self.lightest.is_some() || !self.storyboards.is_empty() || !self.named_views.is_empty() || !self.callouts.is_empty() || !self.unknown.is_empty();
        // and format 2 where a view chooses its annotations
        let since_3 = self.named_views.iter().any(|v| v.shows.is_some());
        // and format 3 where a step was made under rules it knows nothing of, or a join is of a kind it does not know: it
        // would take one without loads for one with, and give a kept result another shape than its figures are of
        let since_4 = self.has_rules() || self.joins.iter().any(|j| j.places_too || j.unloaded) || self.outcomes.iter().any(|o| o.unloaded || o.smoothing != 0);
        // and format 4 where a join has areas to keep out of: it would fill them; and where a kept result has a shape it would
        // make otherwise than its figures are of
        let since_5 = self.joins.iter().any(|j| !j.areas.is_empty()) || self.outcomes.iter().any(|o| o.smoothing > 1);
        // and format 5 where one has the even surface that came after
        let since_6 = self.outcomes.iter().any(|o| o.smoothing > 2);
        // and format 6 where a body of the design round it is used, which it cannot read at all
        // or a chain of joints is closed, or a configuration has joints: it would lose them
        let since_7 = self.features.iter().any(|f| matches!(f.kind, FeatureKind::Around { .. } | FeatureKind::CloseLoop { .. })) || self.configurations.iter().any(|c| !c.joints.is_empty());
        // and format 7 where sketches, planes, axes or points of a derived design are used
        let derives: BTreeSet<FeatureId> = self.features.iter().filter(|f| matches!(f.kind, FeatureKind::Derive { .. })).map(|f| f.id).collect();
        let since_8 = self.features.iter().any(|f| match &f.kind {
            FeatureKind::Derive { no_bodies, .. } => *no_bodies,
            FeatureKind::Sketch { projected, .. } if projected.iter().any(|p| matches!(p, ProjectRef::Derived { .. })) => true,
            k if derives.is_empty() || !k.is_reference() => false,
            FeatureKind::ConstructionPlane { base: PlaneRef::Copy(d, _), .. } | FeatureKind::Sketch { plane: PlaneRef::Copy(d, _), .. } => derives.contains(d),
            FeatureKind::ConstructionAxis { def: AxisDef::Along(AxisRef::Copy(d, _)) } => derives.contains(d),
            FeatureKind::ConstructionPoint { def: PointDef::On(AlignOn::Plane { plane: PlaneRef::Copy(d, _) }) } => derives.contains(d),
            _ => false,
        });
        // and format 8 where a ruled surface stands on a sketch: it would find no edges
        let since_9 = self.features.iter().any(|f| matches!(f.kind, FeatureKind::Ruled { sketch: Some(_), .. }));
        // and format 9 where a load stands square to its faces, which it cannot read at all
        let since_10 = self.studies.iter().any(|s| s.loads.iter().any(|l| matches!(l, StudyLoad::Square { .. })));
        if since_10 { 10 } else if since_9 { 9 } else if since_8 { 8 } else if since_7 { 7 } else if since_6 { 6 } else if since_5 { 5 } else if since_4 { 4 } else if since_3 { 3 } else if since_2 { 2 } else { 1 }
    }

    /// Whether a step in it, or in a design within it, comes out otherwise by the rules it was made under than by the oldest.
    fn has_rules(&self) -> bool {
        self.features.iter().any(|f| {
            (f.rules > NO_MARKS || f.rules > 0 && f.kind.cuts_or_joins())
                || match &f.kind {
                    FeatureKind::Insert { attachment, .. } | FeatureKind::Derive { attachment, .. } => self.attachments.get(attachment).is_some_and(|b| rules_within(b)),
                    _ => false,
                }
        })
    }

    /// What to say about fields this version does not know, when it opens a design with some.
    pub fn unknown_note(&self) -> Option<String> {
        if self.unknown.is_empty() {
            return None;
        }
        // (what was in the program once is told by its name)
        let mills = self.unknown.contains_key("mill_setups").then_some("This design has milling setups. Construct makes no programs for machines any more: they are not shown, but they are kept and saved with the design.");
        let names = self.unknown.keys().map(String::as_str).filter(|n| *n != "mill_setups").collect::<Vec<_>>().join(", ");
        if names.is_empty() {
            return mills.map(String::from);
        }
        Some(format!("This design has something this version of Construct does not know ({names}), from a newer one perhaps. It is not shown, but it is kept and saved with the design.{}", mills.map(|m| format!(" {m}")).unwrap_or_default()))
    }
}

/// The same of a [`DerivedSource`] as it is stored. It may be large, so it is read only where there may be some.
fn rules_within(source: &[u8]) -> bool {
    let after = |key: &str, ok: fn(&[u8]) -> bool| source.windows(key.len()).enumerate().any(|(i, w)| w == key.as_bytes() && ok(source[i + key.len()..].trim_ascii_start()));
    let numbers = after("\"rules\":", |b| b.first().is_some_and(|c| (b'1'..=b'9').contains(c)));
    let designs = !after("\"attachments\":", |b| b.strip_prefix(b"{").is_some_and(|b| b.trim_ascii_start().starts_with(b"}")));
    (numbers || designs) && serde_json::from_slice::<DerivedSource>(source).is_ok_and(|s| Document { attachments: s.attachments, ..s.document }.has_rules())
}

/// Appearance textures a body can show (procedural: no image files): "None" is plain.
pub const TEXTURES: [&str; 5] = ["None", "Wood", "Brushed", "Carbon fibre", "Speckle"];
