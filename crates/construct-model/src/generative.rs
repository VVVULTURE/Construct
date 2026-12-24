//! Studies that make a shape: the wishes for the lightest shape of a part, and places to join by a
//! part that is not there yet. Run on demand; not part of the timeline.
use crate::{BodyId, FaceRef, FeatureId};
use serde::{Deserialize, Serialize};

fn no(b: &bool) -> bool {
    !b
}

/// How strong, how thick and how made. All numbers are expressions; empty ones are not asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    /// The yield stress over the highest stress allowed.
    pub safety: String,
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
        Wishes { safety: "2".into(), member: String::new(), thickest: String::new(), moves: String::new(), above: String::new(), mirror: [false; 3], made: Made::Any, steps: 150 }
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

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum Made {
    #[default]
    Any,
    /// Printed in a direction, with overhangs up to an angle from it.
    Printed { up: Way, overhang: String },
    /// Milled by straight tools of this smallest radius from these sides.
    Milled { from: Vec<Way>, radius: String },
    /// Cut from a plate along an axis.
    Plate { axis: u8 },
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
}

/// A body the new part stays clear of, and by how much.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JoinClear {
    pub body: BodyId,
    #[serde(default)]
    pub distance: String,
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
    pub cases: Vec<JoinLoads>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub clear: Vec<JoinClear>,
    pub room: JoinRoom,
    /// From the library or the design's own; empty for steel.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub material: String,
    /// Size of the cells; empty for one that fits the room and the smallest thickness.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cell: String,
    pub wishes: Wishes,
}

impl Wishes {
    pub fn expressions(&mut self) -> Vec<&mut String> {
        let mut t = vec![&mut self.safety, &mut self.member, &mut self.thickest, &mut self.moves, &mut self.above];
        match &mut self.made {
            Made::Printed { overhang, .. } => t.push(overhang),
            Made::Milled { radius, .. } => t.push(radius),
            Made::Any | Made::Plate { .. } => {}
        }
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
        }
        t.extend(self.clear.iter_mut().map(|c| &mut c.distance));
        if let JoinRoom::Round(m) = &mut self.room {
            t.push(m);
        }
        t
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
        self.wishes.check().map_err(|e| format!("{}: {e}", self.name))
    }
}

impl Wishes {
    pub fn check(&self) -> Result<(), String> {
        let ok = match &self.made {
            Made::Any => true,
            Made::Printed { up, .. } => up.axis < 3,
            Made::Milled { from, .. } => from.iter().all(|w| w.axis < 3),
            Made::Plate { axis } => *axis < 3,
        };
        if ok { Ok(()) } else { Err("an axis is x, y or z".into()) }
    }
}
