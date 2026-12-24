//! Sizes, tolerances and notes that stand on the model itself. They are tied to named faces
//! and edges, so they follow the design, and a size is always the model's own.

use crate::engine::{Engine, Scene};
use crate::measure::{self, Pick, Size};
use crate::{BodyId, Document, EdgeRef, FaceRef, FeatureId, Hint};
use construct_drawing::{AnnotationKind, Characteristic, MaterialCondition, Tolerance};
use construct_geom::{StepNotes, StepOn, SurfaceKind};
use glam::DVec3;
use serde::{Deserialize, Serialize};

/// One of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Callout {
    /// Its number, by which named views know it; 0 where it has none yet.
    #[serde(default)]
    pub id: u32,
    /// What it stands on: two for a distance or an angle between them, else one.
    pub on: Vec<Spot>,
    pub says: Says,
    /// From where it points to its text, in mm of the model.
    pub offset: DVec3,
}

/// A place on a face or an edge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub on: On,
    /// How far across the box round it, 0 to 1 each way: so that it stays where it was on a
    /// face that grows.
    pub at: DVec3,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum On {
    Face(FaceRef),
    Edge(EdgeRef),
}

impl On {
    pub fn body(&self) -> BodyId {
        match self {
            On::Face(f) => f.body,
            On::Edge(e) => e.body,
        }
    }

    pub fn pick(&self) -> Pick {
        match self {
            On::Face(f) => Pick::Face(f.clone()),
            On::Edge(e) => Pick::Edge(e.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Says {
    /// A size of the model, worked out each time.
    Size {
        of: SizeOf,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        prefix: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        suffix: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tolerance: Option<Tolerance>,
    },
    /// A note, a tolerance frame, a datum, a surface texture or a weld, as on a drawing.
    Symbol(AnnotationKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SizeOf {
    Diameter,
    Radius,
    /// Of an edge.
    Length,
    /// Square across between two; where they are not parallel, the shortest way.
    Distance,
    Angle,
}

impl SizeOf {
    pub const ALL: [(SizeOf, &'static str); 5] = [(SizeOf::Diameter, "Diameter"), (SizeOf::Radius, "Radius"), (SizeOf::Length, "Length"), (SizeOf::Distance, "Distance"), (SizeOf::Angle, "Angle")];

    /// How many things it is a size of.
    pub fn takes(self) -> usize {
        if matches!(self, SizeOf::Distance | SizeOf::Angle) { 2 } else { 1 }
    }
}

/// Where one stands in the design as it is now.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The place on each thing it stands on.
    pub tips: Vec<DVec3>,
    /// Out of the first of them.
    pub out: DVec3,
    /// In mm or degrees, of a size.
    pub value: Option<f64>,
    /// The two ends of a distance.
    pub span: Option<[DVec3; 2]>,
}

/// The annotations of a file that was read, for the design it came into.
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub feature: FeatureId,
    pub callouts: Vec<Callout>,
    /// Those that could not be taken over, with why.
    pub left: Vec<String>,
}

/// Gives each a number of its own. One without that is where the same was before keeps that
/// one's; the others get such as were never there, also not in a view.
pub(crate) fn number(all: &mut [Callout], before: &[Callout], views: &[crate::views::NamedView]) {
    let seen = views.iter().flat_map(|v| v.shows.iter().flatten().copied());
    let mut last = all.iter().chain(before).map(|c| c.id).chain(seen).max().unwrap_or(0);
    for i in 0..all.len() {
        let taken = |id: u32, all: &[Callout]| id == 0 || all.iter().enumerate().any(|(k, c)| k != i && c.id == id);
        if all[i].id == 0 || taken(all[i].id, &all[..i]) {
            let same = before.get(i).filter(|b| Callout { id: 0, ..(*b).clone() } == Callout { id: 0, ..all[i].clone() }).map(|b| b.id);
            all[i].id = same.filter(|id| !taken(*id, all)).unwrap_or_else(|| {
                last = last.saturating_add(1);
                last
            });
        }
    }
}

/// What is wrong with them, if anything is.
pub fn check(all: &[Callout]) -> Result<(), String> {
    for (i, c) in all.iter().enumerate() {
        let bad = |s: &str| Err(format!("annotation {}: {s}", i + 1));
        let takes = match &c.says {
            Says::Size { of, prefix, suffix, .. } => {
                if [prefix, suffix].iter().any(|t| t.chars().any(char::is_control)) {
                    return bad("the words before and after a size are on one line");
                }
                of.takes()
            }
            Says::Symbol(AnnotationKind::Table { .. } | AnnotationKind::Holes | AnnotationKind::Revision { .. }) => return bad("tables and revisions belong on a drawing"),
            Says::Symbol(_) => 1,
        };
        if c.on.len() != takes {
            return bad(if takes == 2 { "it needs two faces or edges" } else { "it needs one face or edge" });
        }
        if !c.offset.is_finite() || c.on.iter().any(|s| !(s.at.cmpge(DVec3::ZERO).all() && s.at.cmple(DVec3::ONE).all())) {
            return bad("it is nowhere on the model");
        }
    }
    Ok(())
}

fn v(p: [f32; 3]) -> DVec3 {
    DVec3::from_array(p.map(f64::from))
}

fn nearest_on_triangle(p: DVec3, [a, b, c]: [DVec3; 3]) -> DVec3 {
    let n = (b - a).cross(c - a);
    let nn = n.length_squared();
    if nn > 0.0 {
        let q = p - n * ((p - a).dot(n) / nn);
        let inside = [(a, b), (b, c), (c, a)].iter().all(|(s, t)| (*t - *s).cross(q - *s).dot(n) >= 0.0);
        if inside {
            return q;
        }
    }
    [(a, b), (b, c), (c, a)].map(|(s, t)| nearest_on_line(p, s, t)).into_iter().min_by(|x, y| x.distance(p).total_cmp(&y.distance(p))).unwrap_or(a)
}

fn nearest_on_line(p: DVec3, a: DVec3, b: DVec3) -> DVec3 {
    let d = b - a;
    a + d * ((p - a).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0)
}

/// The box round some places, and what of it `p` is across; the middle where it has no width.
fn share(p: DVec3, lo: DVec3, hi: DVec3) -> DVec3 {
    let d = hi - lo;
    DVec3::from_array([0, 1, 2].map(|i| if d[i] > 1e-9 { ((p[i] - lo[i]) / d[i]).clamp(0.0, 1.0) } else { 0.5 }))
}

fn round(all: impl Iterator<Item = DVec3>) -> Option<(DVec3, DVec3)> {
    let b = all.fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |b, p| (b.0.min(p), b.1.max(p)));
    b.0.is_finite().then_some(b)
}

impl Scene {
    /// The spot of a place on a face (`face` true) or an edge of a body, by its number there.
    pub fn spot(&self, body: BodyId, face: bool, i: usize, p: DVec3, on: On) -> Option<Spot> {
        let m = &self.body(body)?.mesh;
        let (lo, hi) = if face { round(face_triangles(m, i).flatten())? } else { round(m.edges.get(i)?.1.iter().map(|p| v(*p)))? };
        Some(Spot { on, at: share(p, lo, hi) })
    }

    /// Where a spot is on the face or edge of this number, and the way out of it.
    fn tip(&self, s: &Spot, i: usize) -> Option<(DVec3, DVec3)> {
        let m = &self.body(s.on.body())?.mesh;
        if let On::Face(_) = s.on {
            let (lo, hi) = round(face_triangles(m, i).flatten())?;
            let p = lo + (hi - lo) * s.at;
            let best = face_triangles(m, i).map(|t| (nearest_on_triangle(p, t), t)).min_by(|a, b| a.0.distance(p).total_cmp(&b.0.distance(p)))?;
            let [a, b, c] = best.1;
            Some((best.0, (b - a).cross(c - a).normalize_or(DVec3::Z)))
        } else {
            let line = &m.edges.get(i)?.1;
            let (lo, hi) = round(line.iter().map(|p| v(*p)))?;
            let p = lo + (hi - lo) * s.at;
            let q = line.windows(2).map(|w| nearest_on_line(p, v(w[0]), v(w[1]))).min_by(|a, b| a.distance(p).total_cmp(&b.distance(p)))?;
            let mid = round(m.positions.iter().map(|p| v(*p)))?;
            Some((q, (q - (mid.0 + mid.1) / 2.0).normalize_or(DVec3::Z)))
        }
    }
}

fn face_triangles(m: &construct_geom::BodyMesh, face: usize) -> impl Iterator<Item = [DVec3; 3]> + '_ {
    m.indices.chunks_exact(3).zip(&m.tri_face).filter(move |t| *t.1 as usize == face).map(|(t, _)| [0, 1, 2].map(|k| v(m.positions[t[k] as usize])))
}

/// What a distance is measured from: a flat face, a line that runs on, or a point.
enum From {
    Flat(DVec3, DVec3),
    Line(DVec3, DVec3),
    Point(DVec3),
}

fn from(s: &Size) -> Option<From> {
    match s {
        Size::Edge(e) if e.circle.is_none() => (e.kind == construct_geom::CurveKind::Line).then(|| (e.end - e.start).try_normalize()).flatten().map(|d| From::Line(e.start, d)),
        Size::Edge(e) => e.circle.map(|c| From::Point(c.0)),
        Size::Face(f) => match (f.kind, f.axis) {
            (SurfaceKind::Plane, _) => Some(From::Flat(f.point, f.normal.try_normalize()?)),
            (SurfaceKind::Cylinder | SurfaceKind::Cone | SurfaceKind::Torus, Some(a)) => Some(From::Line(a.0, a.1.try_normalize()?)),
            (SurfaceKind::Sphere, Some(a)) => Some(From::Point(a.0)),
            _ => None,
        },
        _ => None,
    }
}

/// The two ends of the way square across from one to the other, beginning near `tip`; none
/// where they are not parallel.
fn across(a: &From, b: &From, tip: DVec3, other: DVec3) -> Option<[DVec3; 2]> {
    let onto = |p: DVec3, o: DVec3, n: DVec3| p + n * (o - p).dot(n);
    let along = |p: DVec3, o: DVec3, d: DVec3| o + d * (p - o).dot(d);
    Some(match (a, b) {
        (From::Flat(p, n), From::Flat(q, m)) => {
            let from = onto(tip, *p, *n);
            (n.cross(*m).length() < 1e-9).then(|| [from, onto(from, *q, *n)])?
        }
        (From::Line(p, d), From::Flat(q, n)) => {
            let from = along(tip, *p, *d);
            (d.dot(*n).abs() < 1e-9).then(|| [from, onto(from, *q, *n)])?
        }
        (From::Point(p), From::Flat(q, n)) => [*p, onto(*p, *q, *n)],
        (From::Line(p, d), From::Line(q, e)) => {
            let from = along(tip, *p, *d);
            (d.cross(*e).length() < 1e-9).then(|| [from, along(from, *q, *d)])?
        }
        (From::Point(p), From::Line(q, d)) => [*p, along(*p, *q, *d)],
        (From::Point(p), From::Point(q)) => [*p, *q],
        (From::Flat(..), _) | (From::Line(..), From::Point(_)) => {
            let [x, y] = across(b, a, other, tip)?;
            [y, x]
        }
    })
}

/// What STEP calls a geometric tolerance.
const KINDS: [(&str, Characteristic); 15] = [
    ("straightness", Characteristic::Straightness),
    ("flatness", Characteristic::Flatness),
    ("roundness", Characteristic::Circularity),
    ("cylindricity", Characteristic::Cylindricity),
    ("line_profile", Characteristic::ProfileOfLine),
    ("surface_profile", Characteristic::ProfileOfSurface),
    ("angularity", Characteristic::Angularity),
    ("perpendicularity", Characteristic::Perpendicularity),
    ("parallelism", Characteristic::Parallelism),
    ("position", Characteristic::Position),
    ("concentricity", Characteristic::Concentricity),
    // (one sign stands for both)
    ("coaxiality", Characteristic::Concentricity),
    ("symmetry", Characteristic::Symmetry),
    ("circular_runout", Characteristic::CircularRunout),
    ("total_runout", Characteristic::TotalRunout),
];

/// What a geometric tolerance is called in STEP.
pub fn step_kind(c: Characteristic) -> &'static str {
    KINDS.iter().find(|k| k.1 == c).map_or("", |k| k.0)
}

/// So many faces of one feature are tried for a size.
const MANY: usize = 8;

/// A figure without needless zeros.
fn figure(v: f64) -> String {
    let t = format!("{v:.6}");
    t.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl Engine {
    /// The annotations of a file on the design it was read into. A size is taken over only where
    /// the model measures what the file says.
    pub(crate) fn offer(&mut self, doc: &Document, feature: FeatureId, notes: StepNotes, mut left: Vec<String>, scene: &Scene) -> Offered {
        // the face or edge by its name here
        let mut names: Vec<(StepOn, On)> = vec![];
        for b in scene.bodies.iter().filter(|b| b.id.0 == feature) {
            for (h, name) in self.face_names(b.id) {
                let hint = self.kernel().face_sample(h).ok().map(|(point, dir)| Hint { point, dir, of: 0 });
                names.push((StepOn::Face(h), On::Face(FaceRef { body: b.id, name, hint })));
            }
            for (h, name) in self.edge_names(b.id) {
                let hint = self.kernel().edge_info(h).ok().map(|e| Hint { point: e.mid, dir: (e.end - e.start).normalize_or_zero(), of: 0 });
                names.push((StepOn::Edge(h), On::Edge(EdgeRef { body: b.id, name, hint })));
            }
        }
        let spot = |on: &StepOn| names.iter().find(|n| n.0 == *on).map(|n| Spot { on: n.1.clone(), at: DVec3::splat(0.5) }).ok_or("the face or edge it was on is not there".to_string());
        let mut callouts: Vec<Callout> = vec![];
        // out from the part, and not all to one place
        let size = scene.bodies.iter().filter(|b| b.id.0 == feature).flat_map(|b| b.mesh.positions.iter()).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |b, p| (b.0.min(v(*p)), b.1.max(v(*p))));
        let long = if size.0.is_finite() { (size.1 - size.0).length() } else { 100.0 };
        let mut add = |on: Vec<Spot>, says: Says| {
            let n = match on.first().map(|s| &s.on) {
                Some(On::Face(FaceRef { hint: Some(h), .. })) => h.dir,
                _ => DVec3::Z,
            };
            let turn = callouts.len() as f64 * 2.4;
            let side = n.any_orthonormal_vector();
            let offset = (n + (side * turn.cos() + n.cross(side) * turn.sin()) * 0.7) * long * 0.15;
            callouts.push(Callout { id: 0, on, says, offset });
        };
        for d in notes.datums {
            match spot(&d.on) {
                Ok(on) => add(vec![on], Says::Symbol(AnnotationKind::Datum { letter: d.letter })),
                Err(e) => left.push(format!("datum {}: {e}", d.letter)),
            }
        }
        for t in notes.tolerances {
            let kind = KINDS.iter().find(|k| k.0 == t.kind).map(|k| k.1).ok_or(format!("a tolerance called {} is not known here", t.kind));
            match kind.and_then(|k| Ok((k, spot(&t.on)?))) {
                Ok((characteristic, on)) => add(
                    vec![on],
                    Says::Symbol(AnnotationKind::FeatureControl {
                        characteristic,
                        tolerance: figure(t.size / doc.units.factor()),
                        diameter: t.round,
                        condition: t.condition.map(|c| if c.starts_with("max") { MaterialCondition::Mmc } else { MaterialCondition::Lmc }),
                        datums: t.datums,
                    }),
                ),
                Err(e) => left.push(format!("{}: {e}", t.kind.replace('_', " "))),
            }
        }
        for s in notes.sizes {
            let what = if s.what.is_empty() { "a size".to_string() } else { s.what.clone() };
            let own = |v: f64| if s.angle { v.to_degrees() } else { v };
            let of: &[SizeOf] = match s.angle {
                true => &[SizeOf::Angle],
                _ if s.on.len() > 1 => &[SizeOf::Distance],
                _ if s.what.contains("radius") => &[SizeOf::Radius],
                _ if s.what.contains("diameter") => &[SizeOf::Diameter],
                // (the depth of a hole may be the same figure as its diameter)
                _ if s.what.contains("thickness") => &[SizeOf::Distance],
                _ if s.what.contains("length") => &[SizeOf::Length, SizeOf::Distance],
                _ => &[SizeOf::Length, SizeOf::Diameter, SizeOf::Radius, SizeOf::Distance],
            };
            let tolerance = match (s.class, s.bounds) {
                (Some(class), _) => Some(Tolerance::Fit { class, figures: false }),
                (_, Some((u, l))) => Some(if (u + l).abs() < 1e-9 { Tolerance::Equal(own(u)) } else { Tolerance::Deviations { upper: own(u), lower: own(l) } }),
                _ => None,
            };
            let groups = match s.on.iter().map(|g| g.iter().map(&spot).collect::<Result<Vec<_>, _>>()).collect::<Result<Vec<_>, _>>() {
                Ok(g) => g,
                Err(e) => {
                    left.push(format!("{what}: {e}"));
                    continue;
                }
            };
            // of several faces, those between which it is; two of one feature for a thickness
            let single = || groups.iter().take(1).flat_map(|g| g.iter().take(MANY)).map(|a| vec![a.clone()]);
            let pairs: Vec<Vec<Spot>> = match &groups[..] {
                [a, b] => a.iter().take(MANY).flat_map(|a| b.iter().take(MANY).map(move |b| vec![a.clone(), b.clone()])).collect(),
                [one] => one.iter().take(MANY).enumerate().flat_map(|(i, a)| one.iter().take(MANY).skip(i + 1).map(move |b| vec![a.clone(), b.clone()])).collect(),
                _ => vec![],
            };
            let near = if s.angle { 1e-2 } else { s.about.max(6e-3) };
            let mut why = None;
            let mut found = None;
            'found: for of in of {
                let all: Vec<Vec<Spot>> = if of.takes() == 2 { pairs.clone() } else { single().collect() };
                for on in all {
                    let round = |sign: &str| if s.aside { sign.to_string() } else { String::new() };
                    let says = Says::Size { of: *of, prefix: round("("), suffix: round(")"), tolerance: tolerance.clone() };
                    match self.callout_value(&Callout { id: 0, on: on.clone(), says: says.clone(), offset: DVec3::ZERO }) {
                        Ok(v) if (v - own(s.value)).abs() < near => {
                            found = Some((on, says));
                            break 'found;
                        }
                        // the nearest of what it might have been
                        Ok(v) if why.as_ref().is_none_or(|w: &(f64, String)| (v - own(s.value)).abs() < w.0) => why = Some(((v - own(s.value)).abs(), format!("the file says {}, the model measures {}", figure(own(s.value)), figure(v)))),
                        Err(e) if why.is_none() => why = Some((f64::INFINITY, e)),
                        _ => {}
                    }
                }
            }
            match found {
                Some((on, says)) => add(on, says),
                None => left.push(format!("{what}: {}", why.map_or("it is not on two things".into(), |w| w.1))),
            }
        }
        Offered { feature, callouts, left }
    }

    /// What the edges of a face, or an edge itself, are called now.
    pub fn callout_edges(&mut self, on: &On) -> Result<Vec<String>, String> {
        let body = on.body();
        let names = self.edge_names(body);
        let all = match on {
            On::Edge(e) => vec![self.find_edge(e)?],
            On::Face(f) => {
                let (Some(b), h) = (self.body_handle(body), self.find_face(f)?) else { return Ok(vec![]) };
                let map = self.kernel().edge_face_map(b).map_err(|e| e.to_string())?;
                map.into_iter().filter(|x| x.1.contains(&h)).map(|x| x.0).collect()
            }
        };
        Ok(all.iter().filter_map(|e| names.get(e).cloned()).collect())
    }

    /// Where each of the design's annotations stands and what it says, or why it cannot.
    pub(crate) fn place_callouts(&mut self, all: &[Callout], scene: &Scene) -> Vec<Result<Placed, String>> {
        all.iter().map(|c| self.place_callout(c, scene)).collect()
    }

    fn place_callout(&mut self, c: &Callout, scene: &Scene) -> Result<Placed, String> {
        let (mut tips, mut outs) = (vec![], vec![]);
        for s in &c.on {
            let body = scene.body(s.on.body()).ok_or("the body it stood on is gone")?;
            let i = match &s.on {
                On::Face(f) if self.body_handle(f.body).is_none() => body.face_names.iter().position(|n| *n == f.name).ok_or("the face it stood on is gone")?,
                On::Face(f) => {
                    let h = self.find_face(f)?;
                    body.mesh.faces.iter().position(|x| *x == h).ok_or("the face it stood on is not drawn")?
                }
                On::Edge(e) => {
                    let h = self.find_edge(e)?;
                    body.mesh.edges.iter().position(|x| x.0 == h).ok_or("the edge it stood on is not drawn")?
                }
            };
            let (tip, out) = scene.tip(s, i).ok_or("what it stood on has no size")?;
            tips.push(tip);
            outs.push(out);
        }
        let mut p = Placed { out: *outs.first().ok_or("it stands on nothing")?, tips, value: None, span: None };
        if let Says::Size { .. } = c.says {
            let (value, span) = self.size_of_callout(c, &p.tips)?;
            (p.value, p.span) = (Some(value), span);
        }
        Ok(p)
    }

    /// What a size is, in mm or degrees.
    pub fn callout_value(&mut self, c: &Callout) -> Result<f64, String> {
        // (from where a distance is taken changes its ends, not itself)
        self.size_of_callout(c, &[DVec3::ZERO; 2]).map(|v| v.0)
    }

    /// The face or edge it stands on.
    pub fn callout_shape(&mut self, on: &On) -> Result<StepOn, String> {
        Ok(match on {
            On::Face(f) => StepOn::Face(self.find_face(f)?),
            On::Edge(e) => StepOn::Edge(self.find_edge(e)?),
        })
    }

    /// The size, and the two ends of a distance.
    fn size_of_callout(&mut self, c: &Callout, tips: &[DVec3]) -> Result<(f64, Option<[DVec3; 2]>), String> {
        let Says::Size { of, .. } = &c.says else { return Err("it is no size".into()) };
        let sizes = c.on.iter().map(|s| Ok(self.measure(&[s.on.pick()])?.sizes.remove(0))).collect::<Result<Vec<Size>, String>>()?;
        let round = |s: &Size| match s {
            Size::Edge(e) => e.circle.map(|c| c.2),
            Size::Face(f) if matches!(f.kind, SurfaceKind::Cylinder | SurfaceKind::Sphere) => f.axis.map(|a| a.2),
            _ => None,
        };
        let mut span = None;
        let value = match (of, &sizes[..]) {
            (SizeOf::Diameter, [s]) => 2.0 * round(s).ok_or("it is not round, so it has no diameter")?,
            (SizeOf::Radius, [s]) => round(s).ok_or("it is not round, so it has no radius")?,
            (SizeOf::Length, [Size::Edge(e)]) => e.length,
            (SizeOf::Length, _) => return Err("a length is of an edge".into()),
            (SizeOf::Angle, [a, b]) => measure::angle(a, b).ok_or("an angle is between straight edges and flat faces")?,
            (SizeOf::Distance, [a, b]) => {
                let ends = from(a).zip(from(b)).and_then(|(a, b)| across(&a, &b, tips[0], tips[1]));
                let [x, y] = match ends {
                    Some(e) => e,
                    None => {
                        let g = self.measure(&[c.on[0].on.pick(), c.on[1].on.pick()])?.gap.ok_or("there is no way between them")?;
                        [g.1, g.2]
                    }
                };
                span = Some([x, y]);
                x.distance(y)
            }
            _ => return Err("it needs two faces or edges".into()),
        };
        Ok((value, span))
    }
}
