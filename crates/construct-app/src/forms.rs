//! Free-form shapes: while a Form is open the view shows its cage, whose points, edges and faces
//! are picked, dragged and changed, and the toolbar has the tools for it. The smooth body follows.

use super::*;
use construct_form::{Cage, Edge, SHARP, edge};
use glam::{DMat3, DQuat};
use std::collections::BTreeSet;

/// What is picked of the cage.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Picked {
    pub points: BTreeSet<u32>,
    pub edges: BTreeSet<Edge>,
    pub faces: BTreeSet<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    Point(u32),
    Edge(Edge),
    Face(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Grip {
    #[default]
    Move,
    Turn,
    Scale,
}

/// The shape a form begins with, or that is added.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    kind: &'static str,
    size: [f64; 3],
    cuts: [u32; 3],
    closed: bool,
}

const SHAPES: [(&str, Shape); 5] = [
    ("Box", Shape { kind: "form_box", size: [20.0; 3], cuts: [2; 3], closed: true }),
    ("Plane", Shape { kind: "form_plane", size: [20.0, 20.0, 0.0], cuts: [2, 2, 0], closed: false }),
    ("Cylinder", Shape { kind: "form_cylinder", size: [10.0, 20.0, 0.0], cuts: [8, 2, 0], closed: true }),
    ("Ball", Shape { kind: "form_ball", size: [10.0, 0.0, 0.0], cuts: [2, 0, 0], closed: true }),
    ("Ring", Shape { kind: "form_ring", size: [20.0, 5.0, 0.0], cuts: [8, 6, 0], closed: true }),
];

/// The tools that want a curve of a sketch.
const FROM_SKETCH: [&str; 5] = ["form_pipe", "form_draw", "form_turn", "form_sweep", "form_loft"];

impl Shape {
    fn cage(&self) -> Cage {
        let ([a, b, c], n) = (self.size, self.cuts);
        match self.kind {
            "form_plane" => Cage::plane([a, b], [n[0], n[1]]),
            "form_cylinder" => Cage::cylinder(a, b, n[0], n[1], self.closed),
            "form_ball" => Cage::ball(a, n[0]),
            "form_ring" => Cage::torus(a, b.min(a * 0.999), n[0], n[1]),
            _ => Cage::block(DVec3::new(a, b, c), n),
        }
    }
}

pub(super) struct FormUi {
    pub picked: Picked,
    /// 0 anything, 1 points, 2 edges, 3 faces.
    want: u8,
    grip: Grip,
    /// Points this near to what is moved come along, less the further away.
    soft: f64,
    /// Where changes happen besides.
    alike: Option<Alike>,
    /// About which axis and how often a form goes round.
    round: (usize, u32),
    slide: f64,
    bevel: f64,
    back: Vec<(Cage, Picked)>,
    ahead: Vec<(Cage, Picked)>,
    /// A tool that waits for what it is to work on.
    pub pending: Option<&'static str>,
    /// What was clicked for the tool that wants several lines: a sketch, its curves.
    lines: Vec<PathRef>,
    /// Faces along the path of a sweep, and whether a loft comes back to its first line.
    path: u32,
    back_round: bool,
    /// Its button was clicked.
    pub make: bool,
    shape: Shape,
    /// Where on its plane it begins.
    at: [f64; 2],
    /// Nothing was changed yet: the shape can still be another.
    fresh: bool,
    out: f64,
    cut: f64,
    sharp: f64,
    rows: u32,
    wall: f64,
    /// For what is made from a sketch: faces along the line and across it, how far it is drawn,
    /// how far it is turned and about which axis, how thick a pipe is, and closed ends.
    line: (u32, u32),
    high: f64,
    angle: f64,
    about: usize,
    pipe: f64,
    ends: bool,
    by: [f64; 3],
    turn: (usize, f64),
    scale: f64,
    /// While dragging: the cage as it was, which handle, and how far it is.
    moving: Option<(Cage, String, f64)>,
    free: Option<DVec3>,
    /// Something was being typed in the frame before.
    pub typing: bool,
    /// How the cage hangs together, kept while its faces and creases are the same.
    known: std::cell::RefCell<Option<std::rc::Rc<Known>>>,
}

struct Known {
    faces: Vec<Vec<u32>>,
    creases: Vec<(Edge, f64)>,
    links: construct_form::Links,
    /// The first said of an edge, as `Cage::crease` has it.
    sharp: std::collections::HashMap<Edge, f64>,
    closed: bool,
}

impl Default for FormUi {
    fn default() -> Self {
        FormUi { picked: Picked::default(), want: 0, grip: Grip::Move, soft: 0.0, alike: None, round: (2, 6), slide: 0.3, bevel: 0.25, back: vec![], ahead: vec![], pending: None, lines: vec![], path: 8, back_round: false, make: false, shape: SHAPES[0].1, at: [0.0; 2], fresh: true, out: 5.0, cut: 0.5, sharp: SHARP, rows: 1, wall: 2.0, line: (8, 2), high: 20.0, angle: 360.0, about: 2, pipe: 3.0, ends: true, by: [0.0; 3], turn: (2, 0.0), scale: 1.0, moving: None, free: None, typing: false, known: Default::default() }
    }
}

impl FormUi {
    /// How a cage hangs together. Where its points are does not matter to it.
    fn known(&self, c: &Cage) -> std::rc::Rc<Known> {
        let mut kept = self.known.borrow_mut();
        if let Some(k) = kept.as_ref().filter(|k| k.faces == c.faces && k.creases == c.creases) {
            return k.clone();
        }
        let links = c.links();
        let closed = links.edges.values().all(|f| f.len() == 2);
        let k = std::rc::Rc::new(Known { closed, links, sharp: c.creases.iter().rev().copied().collect(), faces: c.faces.clone(), creases: c.creases.clone() });
        *kept = Some(k.clone());
        k
    }

    /// The shape as the form begins with it.
    fn begun(&self) -> Cage {
        let mut c = self.shape.cage();
        c.points.iter_mut().for_each(|p| *p += DVec3::new(self.at[0], self.at[1], 0.0));
        c
    }

    /// Escape: first the waiting tool, then the selection. Whether it was used up; work that was
    /// done is not dropped by it.
    pub fn escape(&mut self) -> bool {
        if self.pending.take().is_some() {
            return true;
        }
        if !self.picked.is_empty() {
            self.picked = Picked::default();
            return true;
        }
        !self.back.is_empty()
    }
}

impl Picked {
    fn is_empty(&self) -> bool {
        self.points.is_empty() && self.edges.is_empty() && self.faces.is_empty()
    }

    fn toggle(&mut self, p: Part, more: bool) {
        let had = match p {
            Part::Point(p) => self.points.contains(&p),
            Part::Edge(e) => self.edges.contains(&e),
            Part::Face(f) => self.faces.contains(&f),
        };
        if !more {
            *self = Picked::default();
        }
        match (p, had) {
            (Part::Point(p), false) => drop(self.points.insert(p)),
            (Part::Edge(e), false) => drop(self.edges.insert(e)),
            (Part::Face(f), false) => drop(self.faces.insert(f)),
            (Part::Point(p), _) => drop(self.points.remove(&p)),
            (Part::Edge(e), _) => drop(self.edges.remove(&e)),
            (Part::Face(f), _) => drop(self.faces.remove(&f)),
        }
    }

    /// Every point of what is picked.
    fn all_points(&self, c: &Cage) -> BTreeSet<u32> {
        let faces = self.faces.iter().filter_map(|f| c.faces.get(*f as usize)).flatten();
        self.points.iter().chain(self.edges.iter().flatten()).chain(faces).copied().filter(|p| (*p as usize) < c.points.len()).collect()
    }

    /// The edges picked, and those of the faces picked.
    fn all_edges(&self, c: &Cage) -> BTreeSet<Edge> {
        let of = |f: &u32| c.faces.get(*f as usize).into_iter().flat_map(|f| (0..f.len()).map(|i| edge(f[i], f[(i + 1) % f.len()]))).collect::<Vec<_>>();
        self.edges.iter().copied().chain(self.faces.iter().flat_map(of)).collect()
    }

    /// The same wherever the form is alike, as far as it is there.
    fn with_image(&self, c: &Cage, alike: Option<Alike>) -> Picked {
        let Some(alike) = alike else { return self.clone() };
        let mut all = self.clone();
        let sets: std::collections::HashMap<BTreeSet<u32>, u32> = if self.faces.is_empty() { Default::default() } else { c.faces.iter().zip(0..).map(|(f, k)| (f.iter().copied().collect(), k)).collect() };
        for m in alike.maps() {
            let to = images(c, &m);
            all.points.extend(self.points.iter().filter_map(|p| to[*p as usize]));
            all.edges.extend(self.edges.iter().filter_map(|e| Some(edge(to[e[0] as usize]?, to[e[1] as usize]?))));
            all.faces.extend(self.faces.iter().filter_map(|f| c.faces[*f as usize].iter().map(|p| to[*p as usize]).collect::<Option<BTreeSet<u32>>>().and_then(|s| sets.get(&s).copied())));
        }
        all
    }

    /// The edges picked and those alike, each from the end that is alike as well.
    fn directed(&self, c: &Cage, alike: Option<Alike>) -> Vec<(u32, u32)> {
        let mut all: Vec<(u32, u32)> = self.edges.iter().map(|e| (e[0], e[1])).collect();
        for m in alike.into_iter().flat_map(Alike::maps) {
            let to = images(c, &m);
            all.extend(self.edges.iter().filter_map(|e| Some((to[e[0] as usize]?, to[e[1] as usize]?))));
        }
        let mut seen = BTreeSet::new();
        all.retain(|(a, b)| seen.insert(edge(*a, *b)));
        all
    }
}

trait With {
    fn with(&mut self, more: &Cage) -> Picked;
}

impl With for Cage {
    /// Puts another cage beside what is there, and picks it.
    fn with(&mut self, more: &Cage) -> Picked {
        let (n, f) = (self.points.len() as u32, self.faces.len() as u32);
        self.points.extend(&more.points);
        self.creases.extend(more.creases.iter().map(|(e, s)| ([e[0] + n, e[1] + n], *s)));
        self.faces.extend(more.faces.iter().map(|r| r.iter().map(|p| p + n).collect::<Vec<_>>()));
        Picked { faces: (f..self.faces.len() as u32).collect(), ..Default::default() }
    }
}

/// What of a form is alike, so that a change in one place is made in the others too.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Alike {
    /// Both sides of the plane through the origin square to an axis.
    Both(usize),
    /// So many places round an axis through the origin.
    Round(usize, u32),
}

impl Alike {
    /// The turns or the image that take one place to each of the others.
    fn maps(self) -> Vec<DMat3> {
        match self {
            Alike::Both(axis) => vec![DMat3::from_diagonal({ let mut d = DVec3::ONE; d[axis] = -1.0; d })],
            Alike::Round(axis, n) => (1..n).map(|i| DMat3::from_axis_angle(DVec3::AXES[axis], std::f64::consts::TAU * f64::from(i) / f64::from(n))).collect(),
        }
    }
}

/// The point that is where a map takes each one. Of several in one place, as when faces begin to
/// be drawn out, the first goes with the first there.
fn images(c: &Cage, map: &DMat3) -> Vec<Option<u32>> {
    const NEAR: f64 = 1e-4;
    let cell = |p: DVec3| (p / NEAR).to_array().map(|v| v.floor() as i64);
    let mut at: std::collections::HashMap<[i64; 3], Vec<u32>> = std::collections::HashMap::with_capacity(c.points.len());
    c.points.iter().zip(0..).for_each(|(p, k)| at.entry(cell(*p)).or_default().push(k));
    let there = |q: DVec3| -> Vec<u32> {
        let k = cell(q);
        let mut all: Vec<u32> = (0..27).filter_map(|d| at.get(&[k[0] + d % 3 - 1, k[1] + d / 3 % 3 - 1, k[2] + d / 9 - 1])).flatten().copied().filter(|j| c.points[*j as usize].distance(q) <= NEAR).collect();
        all.sort_unstable();
        all
    };
    (0..c.points.len())
        .map(|j| {
            let p = c.points[j];
            let to = there(*map * p);
            if to.len() < 2 {
                return to.first().copied();
            }
            let rank = there(p).iter().position(|k| *k as usize == j)?;
            to.get(rank).copied()
        })
        .collect()
}

/// The cage with some points taken along by a change of place: wholly those picked, partly those
/// within `soft` of them, and the same wherever it is alike.
fn carried(c: &Cage, points: &BTreeSet<u32>, soft: f64, alike: Option<Alike>, to: impl Fn(DVec3) -> DVec3) -> Cage {
    let mut much = vec![0.0f64; c.points.len()];
    for (k, m) in much.iter_mut().enumerate() {
        *m = if points.contains(&(k as u32)) {
            1.0
        } else if soft > 0.0 {
            let d = points.iter().map(|p| c.points[*p as usize].distance(c.points[k])).fold(f64::INFINITY, f64::min) / soft;
            if d < 1.0 { let s = 1.0 - d; s * s * (3.0 - 2.0 * s) } else { 0.0 }
        } else {
            0.0
        };
    }
    let mut out = c.clone();
    for (k, m) in much.iter().enumerate().filter(|(_, m)| **m > 0.0) {
        out.points[k] = c.points[k].lerp(to(c.points[k]), *m);
    }
    everywhere(c, &mut out, &much, alike);
    out
}

/// Makes a move of points the same wherever the form is alike. `much` says how much each was
/// moved: of those that belong together the one moved most says where to.
fn everywhere(was: &Cage, out: &mut Cage, much: &[f64], alike: Option<Alike>) {
    let Some(alike) = alike else { return };
    let maps: Vec<(DMat3, Vec<Option<u32>>)> = alike.maps().into_iter().map(|m| { let to = images(was, &m); (m, to) }).collect();
    let moved = out.points.clone();
    // of two moved as much, the one before the plane, or the first
    let ahead = |k: usize| match alike {
        Alike::Both(axis) => (much[k], was.points[k][axis], -(k as f64)),
        Alike::Round(..) => (much[k], 0.0, -(k as f64)),
    };
    for j in 0..moved.len() {
        let mut best = (ahead(j), moved[j]);
        let mut own = vec![];
        for (m, to) in &maps {
            match to[j] {
                Some(k) if k as usize == j => own.push(m),
                // it is where this map takes j, so it comes back the other way
                Some(k) if ahead(k as usize) > best.0 => best = (ahead(k as usize), m.transpose() * moved[k as usize]),
                _ => {}
            }
        }
        if best.0.0 > 0.0 {
            // on the plane or the axis it stays there
            out.points[j] = (best.1 + own.iter().map(|m| **m * best.1).sum::<DVec3>()) / (1 + own.len()) as f64;
        }
    }
}

impl App {
    pub(super) fn form_open(&self) -> bool {
        matches!(self.dialog, Some(Dialog { kind: FeatureKind::Form { .. }, .. }))
    }

    /// Where the open form's cage is laid out from.
    fn form_frame(&self) -> Option<construct_geom::Frame3> {
        match &self.dialog.as_ref()?.kind {
            FeatureKind::Form { plane: PlaneRef::Face(f), .. } => {
                // where the face is now, else where it was clicked
                let b = self.scene.as_ref()?.body(f.body);
                let now = b.and_then(|b| {
                    let k = b.face_names.iter().position(|n| *n == f.name)?;
                    let t = b.mesh.tri_face.iter().position(|t| *t as usize == k)?;
                    let q = [0, 1, 2].map(|i| glam::Vec3::from(b.mesh.positions[b.mesh.indices[3 * t + i] as usize]).as_dvec3());
                    Some((q[0], (q[1] - q[0]).cross(q[2] - q[0]).try_normalize()?))
                });
                let (p, n) = now.or(f.hint.map(|h| (h.point, h.dir)))?;
                Some(construct_model::engine::face_frame(p, n))
            }
            FeatureKind::Form { plane, .. } => self.frame_of(plane),
            _ => None,
        }
    }

    fn form_cage(&self) -> Option<&Cage> {
        match &self.dialog.as_ref()?.kind {
            FeatureKind::Form { cage, .. } => Some(cage),
            _ => None,
        }
    }

    /// Makes a change to the cage one step of the form's own undo.
    fn form_change(&mut self, f: impl FnOnce(&mut Cage, &FormUi) -> Result<Picked, String>) -> bool {
        let Some(was) = self.form_cage().cloned() else { return false };
        let mut now = was.clone();
        match f(&mut now, &self.form).and_then(|p| now.check().map(|()| p)) {
            Ok(p) => {
                let had = std::mem::replace(&mut self.form.picked, p);
                self.form.back.push((was, had));
                self.form.ahead.clear();
                self.form.fresh = false;
                self.form_put(now);
                true
            }
            Err(e) => {
                self.error(e);
                false
            }
        }
    }

    fn form_put(&mut self, c: Cage) {
        if let Some(Dialog { kind: FeatureKind::Form { cage, .. }, .. }) = &mut self.dialog {
            *cage = c;
            self.want += 1;
        }
    }

    /// Undo and redo inside the form. Whether there was anything.
    pub(super) fn form_step(&mut self, on: bool) -> bool {
        let from = if on { &mut self.form.ahead } else { &mut self.form.back };
        let Some((c, p)) = from.pop() else { return false };
        let Some(now) = self.form_cage().cloned() else { return false };
        let had = (now, std::mem::replace(&mut self.form.picked, p));
        if on { self.form.back.push(had) } else { self.form.ahead.push(had) };
        self.form_put(c);
        true
    }

    /// Opens the Form tools on a new shape.
    pub(super) fn new_form(&mut self, plane: PlaneRef, op: BodyOp, targets: Vec<BodyId>) {
        let at = match &plane {
            PlaneRef::Face(FaceRef { hint: Some(h), .. }) => construct_model::engine::face_frame(h.point, h.dir).to_local(h.point),
            _ => DVec2::ZERO,
        };
        self.form = FormUi { at: [at.x, at.y].map(snap_length), ..Default::default() };
        let cage = self.form.begun();
        self.open_dialog(FeatureKind::Form { cage, plane, op, targets }, Field::None);
    }

    pub(super) fn edit_form(&mut self) {
        self.form = FormUi { fresh: false, ..Default::default() };
    }

    /// One of the form's tools: at once when enough is picked, else it waits for the clicks.
    pub(super) fn form_tool(&mut self, k: &'static str) {
        if let Some((_, s)) = SHAPES.iter().find(|s| s.1.kind == k) {
            self.form.shape = *s;
            return self.form_shape(if self.form.fresh { self.form.begun() } else { s.cage() });
        }
        self.form.lines.clear();
        if FROM_SKETCH.contains(&k) {
            self.form.pending = Some(k);
            return self.info("Click a curve of a sketch: what is joined to it comes along");
        }
        let Some(c) = self.form_cage() else { return };
        let p = &self.form.picked;
        let edges = p.all_edges(c).len();
        let (enough, ask) = match k {
            "form_extrude" | "form_subdivide" => (!p.faces.is_empty(), "Click the faces, then the tool again; or one face"),
            "form_insert" => (!p.edges.is_empty(), "Click the edge to cut across"),
            "form_slide" | "form_bevel" => (!p.edges.is_empty(), "Click the edges, then the tool again; or one edge"),
            "form_point" => (!p.edges.is_empty() || p.points.len() >= 2, "Click an edge for a point on it, or two points of a face to join"),
            "form_bridge" => (p.faces.len() == 2, "Click the two faces to join"),
            "form_fill" => (!p.edges.is_empty(), "Click an edge at the opening"),
            "form_weld" => (p.all_points(c).len() >= 2, "Click the points to make one"),
            "form_crease" | "form_uncrease" => (edges > 0, "Click an edge, or a face for all of its edges"),
            "form_flatten" => (p.all_points(c).len() >= 4, "Click four points or more to lay on one plane"),
            "form_smooth" => (!p.is_empty(), "Click what to even out"),
            "form_delete" => (!p.is_empty(), "Click what to take out"),
            _ => (true, ""),
        };
        if enough {
            self.form.pending = None;
            self.form_do(k);
        } else {
            self.form.pending = Some(k);
            self.info(ask);
        }
    }

    fn form_shape(&mut self, mut add: Cage) {
        if self.form.fresh {
            return self.form_put(add);
        }
        self.form_change(|c, _| {
            // beside what is there
            let right = c.points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
            let left = add.points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            add.points.iter_mut().for_each(|p| p.x += right - left + 10.0);
            Ok(c.with(&add))
        });
    }

    /// A pipe along a sketch's line, or a skin drawn or turned from it, where the sketch lies.
    fn form_from_sketch(&mut self, k: &str, sketch: FeatureId, curve: u32) {
        let made = (|| {
            let fr = self.form_frame().ok_or("the form's plane is not known")?;
            let s = self.scene.as_ref().and_then(|s| s.sketches.get(&sketch)).ok_or("the sketch is not there")?;
            let ids = paths::joined(&s.sketch, curve);
            let pieces = self.form_pieces(&fr, &PathRef { sketch, curves: ids, edges: vec![] })?;
            let ui = &self.form;
            let line = construct_form::Line::along(&pieces, ui.line.0)?;
            let away = s.frame.z();
            match k {
                "form_pipe" => {
                    let mut at = line.places.clone();
                    if line.round {
                        at.push(at[0]);
                    }
                    Cage::pipe(&at, ui.pipe, 8)
                }
                "form_draw" => Cage::drawn(&line, DVec3::new(away.dot(fr.x), away.dot(fr.y), away.dot(fr.z())) * ui.high, ui.line.1, ui.ends),
                _ => Cage::turned(&line, DVec3::ZERO, DVec3::AXES[ui.about], ui.angle.to_radians(), ui.line.1.max(if ui.angle.abs() > 359.999 { 8 } else { 1 }), ui.ends),
            }
        })();
        self.form_made(made);
    }

    /// The curves of a sketch in the form's own places, each a piece.
    fn form_pieces(&self, fr: &construct_geom::Frame3, of: &PathRef) -> Result<Vec<Vec<DVec3>>, String> {
        let s = self.scene.as_ref().and_then(|s| s.sketches.get(&of.sketch)).ok_or("the sketch is not there")?;
        let ids = if of.curves.is_empty() { s.sketch.curves.iter().filter(|c| !c.construction).map(|c| c.id).collect() } else { of.curves.clone() };
        let own = |p: [f64; 2]| {
            let d = s.frame.to_world(DVec2::from(p)) - fr.origin;
            DVec3::new(d.dot(fr.x), d.dot(fr.y), d.dot(fr.z()))
        };
        Ok(s.sketch
            .chain(&ids)?
            .iter()
            .map(|g| {
                let mut p: Vec<DVec3> = g.sample(1440).into_iter().map(own).collect();
                // a circle is given without its end
                if g.is_closed() && p[0].distance(p[p.len() - 1]) > 1e-9 {
                    p.push(p[0]);
                }
                p
            })
            .collect())
    }

    /// A click for a tool that wants several lines: one more, or one out again. A sweep goes on
    /// by itself with the second.
    fn form_line(&mut self, k: &'static str, sketch: FeatureId, curve: u32) {
        let Some(s) = self.scene.as_ref().and_then(|s| s.sketches.get(&sketch)) else { return };
        let line = PathRef { sketch, curves: paths::joined(&s.sketch, curve), edges: vec![] };
        match self.form.lines.iter().position(|l| *l == line) {
            Some(i) => drop(self.form.lines.remove(i)),
            None => self.form.lines.push(line),
        }
        match (k, self.form.lines.len()) {
            ("form_sweep", 2) => self.form_over_lines(k),
            ("form_sweep", _) => self.info("Click the line to carry it along"),
            (_, n) if n < 2 => self.info("Click the next line, in their order"),
            (_, n) => self.info(format!("{n} lines: click the next one, or Make it, in the form's panel")),
        }
    }

    /// A line carried along another, or a skin through several.
    pub(super) fn form_over_lines(&mut self, k: &str) {
        let made = (|| {
            let fr = self.form_frame().ok_or("the form's plane is not known")?;
            let all: Vec<Vec<Vec<DVec3>>> = self.form.lines.iter().map(|l| self.form_pieces(&fr, l)).collect::<Result<_, _>>()?;
            let ui = &self.form;
            if k == "form_sweep" {
                let [line, path] = &all[..] else { return Err("a sweep takes a line and a path".to_string()) };
                Cage::swept(&construct_form::Line::along(line, ui.line.0)?, &construct_form::Line::along(path, ui.path)?, ui.ends)
            } else {
                Cage::lofted(&construct_form::Line::alike(&all, ui.line.0)?, ui.line.1, ui.back_round, ui.ends)
            }
        })();
        self.form.pending = None;
        self.form.lines.clear();
        self.form_made(made);
    }

    /// The curves clicked so far, to be shown.
    pub(super) fn form_line_parts(&self) -> &[PathRef] {
        if matches!(self.dialog, Some(Dialog { kind: FeatureKind::Form { .. }, .. })) { &self.form.lines } else { &[] }
    }

    /// Puts what came out of sketches into the form.
    fn form_made(&mut self, made: Result<Cage, String>) {
        match made {
            Err(e) => self.error(e),
            Ok(c) if self.form.fresh => {
                self.form.fresh = false;
                self.form_put(c);
            }
            Ok(c) => {
                self.form_change(|all, _| Ok(all.with(&c)));
            }
        }
    }

    fn form_do(&mut self, k: &'static str) {
        self.form_change(|c, ui| {
            let p = ui.picked.with_image(c, ui.alike);
            let keep = ui.picked.clone();
            let none = Picked::default();
            match k {
                "form_extrude" => c.extrude(&p.faces, DVec3::ZERO, ui.out).map(|()| keep),
                "form_subdivide" => {
                    let before = c.faces.len() as u32;
                    c.subdivide(&p.faces)?;
                    Ok(Picked { faces: p.faces.iter().copied().chain(before..c.faces.len() as u32).collect(), ..none })
                }
                "form_insert" => {
                    let mut made = BTreeSet::new();
                    for (a, b) in ui.picked.directed(c, ui.alike) {
                        // one across the same faces is cut by the line of the first
                        let e = edge(a, b);
                        if c.links().edges.contains_key(&e) {
                            made.extend(c.insert_edge(e, if e[0] == a { ui.cut } else { 1.0 - ui.cut })?);
                        }
                    }
                    let l = c.links();
                    Ok(Picked { edges: l.edges.into_keys().filter(|e| e.iter().all(|p| made.contains(p))).collect(), ..none })
                }
                "form_bridge" => {
                    let f: Vec<u32> = ui.picked.faces.iter().copied().collect();
                    c.bridge(f[0], f[1], ui.rows).map(|()| none)
                }
                "form_fill" => {
                    for e in &p.edges {
                        if c.rim(*e).is_some() || p.edges.len() == 1 {
                            c.fill(*e)?;
                        }
                    }
                    Ok(none)
                }
                "form_weld" => c.weld(&ui.picked.all_points(c)).map(|()| none),
                "form_crease" => c.set_crease(&p.all_edges(c), ui.sharp).map(|()| keep),
                "form_uncrease" => c.set_crease(&p.all_edges(c), 0.0).map(|()| keep),
                "form_flatten" => c.flatten(&ui.picked.all_points(c), None).map(|()| keep),
                "form_smooth" => c.smooth(&p.all_points(c), 0.5).map(|()| keep),
                "form_thicken" => c.thicken(ui.wall).map(|()| none),
                "form_mirror" => {
                    let axis = if let Some(Alike::Both(a)) = ui.alike { a } else { 0 };
                    c.mirror(DVec3::ZERO, DVec3::AXES[axis], 1e-4).map(|()| none)
                }
                "form_round" => c.repeat_round(DVec3::ZERO, DVec3::AXES[ui.round.0], ui.round.1, 1e-4).map(|()| none),
                "form_slide" => {
                    let was = c.clone();
                    c.slide(&ui.picked.edges, ui.slide)?;
                    let mut much = vec![0.0; was.points.len()];
                    ui.picked.edges.iter().flatten().for_each(|p| much[*p as usize] = 1.0);
                    everywhere(&was, c, &much, ui.alike);
                    Ok(keep)
                }
                "form_bevel" => {
                    let before = c.faces.len() as u32;
                    c.bevel(&p.edges, ui.bevel)?;
                    Ok(Picked { faces: (before..c.faces.len() as u32).collect(), ..none })
                }
                "form_point" if !p.edges.is_empty() => {
                    let edges = ui.picked.directed(c, ui.alike);
                    Ok(Picked { points: c.insert_points(&edges, ui.cut)?, ..none })
                }
                "form_point" => c.connect(&p.points).map(|()| none),
                "form_interpolate" => c.interpolate().map(|()| keep),
                "form_delete" if !p.faces.is_empty() => c.delete_faces(&p.faces).map(|()| none),
                "form_delete" if !p.edges.is_empty() => c.delete_edges(&p.edges).map(|()| none),
                "form_delete" => c.delete_points(&p.points).map(|()| none),
                _ => Err("no such tool".into()),
            }
        });
    }

    pub(super) fn form_delete(&mut self) {
        if !self.form.picked.is_empty() {
            self.form_do("form_delete");
        }
    }

    /// What of the cage is under a place in the view: what can be seen before what is behind,
    /// points before edges before faces.
    fn form_at(&self, px: DVec2, size: DVec2) -> Option<Part> {
        let (c, fr) = (self.form_cage()?, self.form_frame()?);
        let at: Vec<DVec3> = c.points.iter().map(|p| fr.to_world(p.truncate()) + fr.z() * p.z).collect();
        let onto = crate::near::Onto { m: self.cam.view_proj(size.x / size.y), size };
        let on: Vec<Option<DVec2>> = at.iter().map(|p| onto.at(*p)).collect();
        let (o, d) = self.cam.ray(px, size);
        let deep = |p: DVec3| (p - o).dot(d) / d.length_squared();
        let want = self.form.want;
        let face = c
            .faces
            .iter()
            .zip(0..)
            .filter_map(|(f, k)| {
                let t = (1..f.len() - 1).filter_map(|i| ray_triangle(o, d, [at[f[0] as usize], at[f[i] as usize], at[f[i + 1] as usize]])).min_by(f64::total_cmp)?;
                Some((t, k))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        // a little behind the front still counts as seen
        let front = face.map_or(f64::INFINITY, |f| f.0 + f64::from(self.model_extent) * 0.01 / d.length());
        let mut found: Vec<(bool, u8, f64, Part)> = vec![];
        if matches!(want, 0 | 1) {
            found.extend(on.iter().zip(&at).zip(0..).filter_map(|((q, p), k)| { let t = deep(*p); (t > 0.0 && (*q)?.distance(px) < 9.0).then_some((t > front, 0, t, Part::Point(k))) }));
        }
        if matches!(want, 0 | 2) {
            for e in self.form.known(c).links.edges.keys().copied() {
                let [a, b] = e.map(|p| on[p as usize]);
                let (Some(a), Some(b)) = (a, b) else { continue };
                let s = ((px - a).dot(b - a) / (b - a).length_squared().max(1e-9)).clamp(0.0, 1.0);
                if a.lerp(b, s).distance(px) < 6.0 {
                    let t = deep(at[e[0] as usize].lerp(at[e[1] as usize], s));
                    found.push((t > front, 1, t, Part::Edge(e)));
                }
            }
        }
        if let (0 | 3, Some((t, k))) = (want, face) {
            found.push((false, 2, t, Part::Face(k)));
        }
        found.into_iter().min_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2))).map(|f| f.3)
    }

    /// A click in the view while a form is open.
    pub(super) fn form_click(&mut self, px: DVec2, size: DVec2, double: bool, more: bool) {
        if let Some(k) = self.form.pending.filter(|k| FROM_SKETCH.contains(k)) {
            let want = pick::SketchWant { points: false, lines: true, all_curves: true, through: true };
            let hidden = |f: FeatureId| self.doc.hidden_sketches.contains(&f);
            let found = self.scene.as_ref().and_then(|s| pick::pick_sketch_part(s, &self.cam, px, size, 8.0, &hidden, want));
            if let Some((sketch, Err(curve), _)) = found {
                if matches!(k, "form_sweep" | "form_loft") {
                    self.form_line(k, sketch, curve);
                } else {
                    self.form.pending = None;
                    self.form_from_sketch(k, sketch, curve);
                }
            }
            return;
        }
        let Some(part) = self.form_at(px, size) else {
            if !more && self.form.pending.is_none() {
                self.form.picked = Picked::default();
            }
            return;
        };
        if let (Part::Edge(e), true, Some(c)) = (part, double, self.form_cage()) {
            // the whole line the edge is part of
            let line = c.line_through(e);
            if !more {
                self.form.picked = Picked::default();
            }
            self.form.picked.edges.extend(line);
        } else {
            self.form.picked.toggle(part, more || self.form.pending.is_some());
        }
        if let Some(k) = self.form.pending {
            self.form_tool(k);
        }
    }

    /// The cage, what is picked and the handles that move it.
    pub(super) fn form_canvas(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let (Some(c), Some(fr)) = (self.form_cage().cloned(), self.form_frame()) else { return };
        let world = |p: DVec3| fr.to_world(p.truncate()) + fr.z() * p.z;
        let cam = self.cam.clone();
        let onto = crate::near::Onto { m: cam.view_proj(size.x / size.y), size };
        let placed: Vec<DVec3> = c.points.iter().map(|p| world(*p)).collect();
        let at: Vec<Option<egui::Pos2>> = placed.iter().map(|p| onto.at(*p).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32))).collect();
        let known = self.form.known(&c);
        let links = &known.links;
        // what looks away is drawn faintly
        let eye = cam.eye();
        let near: Vec<bool> = c.faces.iter().map(|f| {
            let q = |i: usize| placed[f[i % f.len()] as usize];
            let n: DVec3 = (1..f.len() - 1).map(|i| (q(i) - q(0)).cross(q(i + 1) - q(0))).sum();
            n.dot(eye - q(0)) > 0.0
        }).collect();
        let picked = self.form.picked.clone();
        let hover = ui.ctx().pointer_hover_pos().filter(|p| rect.contains(*p) && self.form.moving.is_none()).and_then(|p| self.form_at(DVec2::new(f64::from(p.x - rect.min.x), f64::from(p.y - rect.min.y)), size));
        let (gold, blue, orange) = (Color32::from_rgb(255, 196, 90), Color32::from_rgb(120, 180, 255), Color32::from_rgb(255, 130, 60));
        for (k, f) in c.faces.iter().enumerate() {
            let k = k as u32;
            let on = picked.faces.contains(&k);
            if !on && hover != Some(Part::Face(k)) {
                continue;
            }
            let ring: Vec<egui::Pos2> = f.iter().filter_map(|p| at[*p as usize]).collect();
            if ring.len() == f.len() {
                // cut in triangles: a face need not be convex as it is seen
                let mut m = egui::Mesh::default();
                ring.iter().for_each(|p| m.colored_vertex(*p, gold.gamma_multiply(if on { 0.4 } else { 0.18 })));
                (1..ring.len() as u32 - 1).for_each(|i| m.add_triangle(0, i, i + 1));
                painter.add(egui::Shape::mesh(m));
            }
        }
        for (e, faces) in links.edges.iter() {
            let [Some(a), Some(b)] = e.map(|p| at[p as usize]) else { continue };
            let seen = faces.iter().any(|f| near[*f as usize]);
            let sharp = known.sharp.get(e).copied().unwrap_or(0.0);
            let (col, wide) = if picked.edges.contains(e) { (gold, 3.0) } else if hover == Some(Part::Edge(*e)) { (gold.gamma_multiply(0.7), 2.5) } else if sharp > 0.0 { (orange, 2.0) } else { (blue, 1.2) };
            painter.line_segment([a, b], egui::Stroke::new(wide, if seen { col } else { col.gamma_multiply(0.3) }));
        }
        for (k, q) in at.iter().enumerate() {
            let Some(q) = q else { continue };
            let k = k as u32;
            let on = picked.points.contains(&k);
            let hot = hover == Some(Part::Point(k));
            let seen = links.round[k as usize].iter().any(|f| near[*f as usize]);
            if self.form.want < 2 || on {
                painter.circle_filled(*q, if on || hot { 4.5 } else { 2.8 }, if on || hot { gold } else if seen { blue } else { blue.gamma_multiply(0.3) });
            }
            // for tests and scripts
            if cfg!(test) || self.shot.is_some() {
                self.handle_rects.insert(format!("form-point{k}"), egui::Rect::from_center_size(*q, egui::vec2(8.0, 8.0)));
            }
        }
        if let Some(k) = self.form.pending {
            let what = crate::workspace::tool(k).map_or("", |t| t.tip);
            painter.text(rect.center_top() + egui::vec2(0.0, 18.0), egui::Align2::CENTER_CENTER, format!("{what}  (Esc cancels)"), egui::FontId::proportional(15.0), Color32::from_rgb(255, 220, 120));
        }
        self.form_handles(ui, painter, rect, size, &c, &fr);
        if self.handle_drag.is_none() && self.form.free.is_none() {
            self.form.moving = None;
        }
    }

    fn form_handles(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, c: &Cage, fr: &construct_geom::Frame3) {
        let start = self.form.moving.as_ref().map_or(c, |m| &m.0).clone();
        let points = self.form.picked.all_points(&start);
        if points.is_empty() {
            return;
        }
        let world = |p: DVec3| fr.to_world(p.truncate()) + fr.z() * p.z;
        let mid = |c: &Cage| points.iter().map(|p| c.points[*p as usize]).sum::<DVec3>() / points.len() as f64;
        let (centre, m0) = (mid(c), mid(&start));
        let axes = [("x", DVec3::X, fr.x, Color32::from_rgb(230, 90, 80)), ("y", DVec3::Y, fr.y, Color32::from_rgb(100, 200, 90)), ("z", DVec3::Z, fr.z(), Color32::from_rgb(90, 140, 255))];
        let value = |ui: &FormUi, key: &str, none: f64| ui.moving.as_ref().filter(|m| m.1 == key).map_or(none, |m| m.2);
        match self.form.grip {
            Grip::Move => {
                for (l, own, dir, col) in axes {
                    let key = format!("form-{l}");
                    let v = value(&self.form, &key, 0.0);
                    if let Some(v) = self.linear_handle(ui, painter, rect, size, &key, world(centre), dir, v, col, false) {
                        self.form_drag(ui, &key, v, &points, move |p| p + own * v);
                    }
                }
                let faces = self.form.picked.faces.clone();
                let n = faces.iter().filter_map(|f| start.faces.get(*f as usize)).map(|f| (1..f.len() - 1).map(|i| { let q = |i: usize| start.points[f[i] as usize]; (q(i) - q(0)).cross(q(i + 1) - q(0)) }).sum::<DVec3>().normalize_or_zero()).sum::<DVec3>().normalize_or_zero();
                if n.abs().max_element() < 0.9999 && n != DVec3::ZERO {
                    let v = value(&self.form, "form-n", 0.0);
                    let dir = fr.x * n.x + fr.y * n.y + fr.z() * n.z;
                    if let Some(v) = self.linear_handle(ui, painter, rect, size, "form-n", world(centre), dir, v, Color32::from_rgb(220, 190, 90), false) {
                        self.form_drag(ui, "form-n", v, &points, move |p| p + n * v);
                    }
                }
                self.form_free(ui, painter, rect, size, world(centre), fr, &points);
            }
            Grip::Turn => {
                let per = self.cam.project(world(m0), size).zip(self.cam.project(world(m0) + self.cam.ray(size / 2.0, size).1.any_orthonormal_vector(), size)).map_or(1.0, |(a, b)| a.distance(b).max(1e-6));
                for (i, (l, own, dir, _)) in axes.into_iter().enumerate() {
                    let key = format!("form-turn-{l}");
                    let v = value(&self.form, &key, 0.0);
                    let side = axes[(i + 1) % 3].2 * (70.0 / per);
                    if let Some(v) = self.angle_handle(ui, painter, rect, size, &key, world(m0), dir, side, v) {
                        let q = DQuat::from_axis_angle(own, v.to_radians());
                        self.form_drag(ui, &key, v, &points, move |p| m0 + q * (p - m0));
                    }
                }
            }
            Grip::Scale => {
                for (i, (l, own, dir, col)) in axes.into_iter().enumerate() {
                    let half = points.iter().map(|p| (start.points[*p as usize] - m0)[i].abs()).fold(0.0, f64::max);
                    if half < 1e-6 {
                        continue;
                    }
                    let key = format!("form-scale-{l}");
                    let v = value(&self.form, &key, half);
                    if let Some(v) = self.scaled_handle(ui, painter, rect, size, &key, world(m0) + dir * v, dir, v, col, false, 2.0) {
                        let by = DVec3::ONE + own * (v.max(half * 1e-3) / half - 1.0);
                        self.form_drag(ui, &key, v, &points, move |p| m0 + (p - m0) * by);
                    }
                }
            }
        }
    }

    /// The dot in the middle: across the view, wherever it is dragged.
    #[allow(clippy::too_many_arguments)]
    fn form_free(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2, at: DVec3, fr: &construct_geom::Frame3, points: &BTreeSet<u32>) {
        let Some(q) = self.cam.project(at, size) else { return };
        let q = rect.min + egui::vec2(q.x as f32, q.y as f32);
        let handle = egui::Rect::from_center_size(q, egui::vec2(16.0, 16.0));
        let r = ui.interact(handle, egui::Id::unique(("canvas-handle", "form-free")), egui::Sense::drag()).on_hover_text("Drag across the view");
        self.handle_rects.insert("form-free".into(), handle);
        painter.circle(q, 6.0, if r.hovered() || r.dragged() { Color32::from_rgb(255, 196, 90) } else { Color32::from_gray(220) }, egui::Stroke::new(1.0, Color32::from_rgb(20, 22, 28)));
        let look = self.cam.ray(size / 2.0, size).1.normalize();
        let hit = |cam: &crate::camera::Camera, p: egui::Pos2, on: DVec3| {
            let (o, d) = cam.ray(DVec2::new(f64::from(p.x - rect.min.x), f64::from(p.y - rect.min.y)), size);
            o + d * ((on - o).dot(look) / d.dot(look))
        };
        if r.drag_started() {
            self.form.free = r.interact_pointer_pos().map(|p| hit(&self.cam, p, at));
        } else if r.drag_stopped() {
            self.form.free = None;
        } else if let (true, Some(from), Some(p)) = (r.dragged(), self.form.free, r.interact_pointer_pos()) {
            let d = hit(&self.cam, p, from) - from;
            let own = DVec3::new(d.dot(fr.x), d.dot(fr.y), d.dot(fr.z()));
            self.form_drag(ui, "form-free", d.length(), points, move |p| p + own);
        }
    }

    /// One frame of a drag: the whole of it is one step. With Alt held as it begins, faces are
    /// drawn out of the form instead of moved.
    fn form_drag(&mut self, ui: &egui::Ui, key: &str, value: f64, points: &BTreeSet<u32>, to: impl Fn(DVec3) -> DVec3) {
        if self.form.moving.as_ref().is_none_or(|m| m.1 != key) {
            let Some(mut c) = self.form_cage().cloned() else { return };
            let was = c.clone();
            let faces = self.form.picked.with_image(&c, self.form.alike).faces;
            if ui.input(|i| i.modifiers.alt) && !faces.is_empty() && let Err(e) = c.extrude(&faces, DVec3::ZERO, 0.0) {
                self.error(e);
            }
            self.form.back.push((was, self.form.picked.clone()));
            self.form.ahead.clear();
            self.form.fresh = false;
            self.form.moving = Some((c, key.into(), value));
        }
        let Some((start, _, v)) = &mut self.form.moving else { return };
        *v = value;
        // drawn out, the faces have points of their own
        let own = self.form.picked.all_points(start);
        let points = if own.len() == points.len() { &own } else { points };
        let now = carried(start, points, self.form.soft, self.form.alike, to);
        self.form_put(now);
    }

    /// The tools in the toolbar while a form is open.
    pub(super) fn form_bar(&mut self, ui: &mut egui::Ui) {
        let mut run = None;
        let mut marks = vec![];
        let mut done = None;
        ui.vertical(|ui| {
            let r = ui.add(egui::Button::new(RichText::new("Finish Form").strong().color(Color32::WHITE)).fill(Color32::from_rgb(46, 125, 70)).min_size(egui::vec2(104.0, 26.0)));
            marks.push(("form-finish".into(), r.rect));
            if r.clicked() {
                done = Some(true);
            }
            if ui.button("Cancel").clicked() {
                done = Some(false);
            }
        });
        // clear of the dialog, which is at the right
        let end = ui.ctx().content_rect().right() - 356.0;
        for (group, tools) in crate::workspace::FORM_TOOLS {
            let wide: f32 = tools.iter().map(|k| tool_width(ui, k, self.ui_cfg.icon_labels) + 2.0).sum();
            if ui.cursor().left() + wide > end && ui.cursor().left() > ui.max_rect().left() + 1.0 {
                ui.end_row();
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for k in *tools {
                        let r = tool_button(ui, k, true, self.form.pending == Some(*k), self.ui_cfg.icon_labels);
                        marks.push(((*k).to_string(), r.rect));
                        if r.clicked() {
                            run = Some(*k);
                        }
                    }
                });
                ui.label(RichText::new(*group).size(11.0).strong().color(Color32::from_rgb(170, 178, 192)));
            });
            let (sep, _) = ui.allocate_exact_size(egui::vec2(1.0, 52.0), egui::Sense::hover());
            ui.painter().rect_filled(sep.shrink2(egui::vec2(0.0, 6.0)), 0.0, Color32::from_rgb(52, 56, 64));
        }
        self.mark_handles(marks);
        if let Some(k) = run {
            self.form_tool(k);
        }
        match done {
            Some(true) => self.commit_dialog(),
            Some(false) => {
                if let Some(d) = self.dialog.take() {
                    self.want += 1;
                    self.unmake(&d);
                }
            }
            None => {}
        }
    }
}

/// Where a ray meets a triangle, as a multiple of its length.
fn ray_triangle(o: DVec3, d: DVec3, [a, b, c]: [DVec3; 3]) -> Option<f64> {
    let (e, f) = (b - a, c - a);
    let p = d.cross(f);
    let det = e.dot(p);
    if det.abs() < 1e-300 {
        return None;
    }
    let s = o - a;
    let u = s.dot(p) / det;
    let q = s.cross(e);
    let v = d.dot(q) / det;
    let t = f.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 0.0).then_some(t)
}

/// The form's part of its panel. Whether the cage changed.
pub(super) fn panel(ui: &mut egui::Ui, f: &mut FormUi, cage: &mut Cage, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    // first, where it is seen without scrolling
    if f.pending == Some("form_loft") {
        ui.horizontal(|ui| {
            let r = ui.add_enabled(f.lines.len() > if f.back_round { 2 } else { 1 }, egui::Button::new(format!("Make it of {} lines", f.lines.len())));
            marks.push(("form-loft-make".into(), r.rect));
            f.make |= r.clicked();
            let r = ui.checkbox(&mut f.back_round, "Back to the first");
            marks.push(("form-loft-round".into(), r.rect));
        });
    }
    if f.fresh {
        let mut s = f.shape;
        ui.horizontal(|ui| {
            for (l, k) in SHAPES {
                if ui.selectable_label(s.kind == k.kind, l).clicked() {
                    s = k;
                }
            }
        });
        let rows: &[(&str, usize)] = match s.kind {
            "form_plane" => &[("Length X", 0), ("Length Y", 1)],
            "form_cylinder" => &[("Radius", 0), ("Height", 1)],
            "form_ball" => &[("Radius", 0)],
            "form_ring" => &[("Radius", 0), ("Thickness radius", 1)],
            _ => &[("Length X", 0), ("Length Y", 1), ("Length Z", 2)],
        };
        let cuts: &[(&str, usize, u32)] = match s.kind {
            "form_plane" => &[("Faces along X", 0, 1), ("Faces along Y", 1, 1)],
            "form_cylinder" => &[("Faces round", 0, 3), ("Faces up", 1, 1)],
            "form_ball" => &[("Faces along each side", 0, 1)],
            "form_ring" => &[("Faces round the ring", 0, 3), ("Faces round its section", 1, 3)],
            _ => &[("Faces along X", 0, 1), ("Faces along Y", 1, 1), ("Faces along Z", 2, 1)],
        };
        egui::Grid::new("form-shape").num_columns(2).show(ui, |ui| {
            for (l, i) in rows {
                ui.label(*l);
                marks.push((format!("form-size{i}"), ui.add(egui::DragValue::new(&mut s.size[*i]).range(0.01..=1e5).speed(0.1).suffix(" mm")).rect));
                ui.end_row();
            }
            for (l, i, least) in cuts {
                ui.label(*l);
                marks.push((format!("form-cuts{i}"), ui.add(egui::DragValue::new(&mut s.cuts[*i]).range(*least..=32).speed(0.05)).rect));
                ui.end_row();
            }
        });
        if s.kind == "form_cylinder" {
            ui.checkbox(&mut s.closed, "Closed ends");
        }
        if s != f.shape {
            f.shape = s;
            *cage = f.begun();
            f.picked = Picked::default();
            changed = true;
        }
        ui.label(RichText::new("The shape can be chosen until something of it is changed.").weak().small());
        ui.separator();
    }
    ui.horizontal(|ui| {
        ui.label("Pick");
        for (l, k) in [("All", 0), ("Points", 1), ("Edges", 2), ("Faces", 3)] {
            let r = ui.selectable_label(f.want == k, l);
            marks.push((format!("form-want{k}"), r.rect));
            if r.clicked() {
                f.want = k;
            }
        }
    });
    let p = f.picked.clone();
    ui.horizontal(|ui| {
        ui.label(match (p.points.len(), p.edges.len(), p.faces.len()) {
            (0, 0, 0) => "Nothing picked".to_string(),
            (a, b, c) => [(a, "point"), (b, "edge"), (c, "face")].iter().filter(|x| x.0 > 0).map(|(n, l)| format!("{n} {l}{}", if *n == 1 { "" } else { "s" })).collect::<Vec<_>>().join(", "),
        });
        if ui.small_button("Everything").clicked() {
            f.picked = match f.want {
                1 => Picked { points: (0..cage.points.len() as u32).collect(), ..Default::default() },
                2 => Picked { edges: cage.links().edges.into_keys().collect(), ..Default::default() },
                _ => Picked { faces: (0..cage.faces.len() as u32).collect(), ..Default::default() },
            };
        }
        if ui.small_button("None").clicked() {
            f.picked = Picked::default();
        }
    });
    ui.horizontal(|ui| {
        ui.label("Handles");
        for (l, g) in [("Move", Grip::Move), ("Turn", Grip::Turn), ("Scale", Grip::Scale)] {
            let r = ui.selectable_label(f.grip == g, l);
            marks.push((format!("form-grip-{}", l.to_lowercase()), r.rect));
            if r.clicked() {
                f.grip = g;
            }
        }
    });
    let points = f.picked.all_points(cage);
    let mut now = None;
    if !points.is_empty() {
        let mid = points.iter().map(|p| cage.points[*p as usize]).sum::<DVec3>() / points.len() as f64;
        match f.grip {
            Grip::Move => {
                ui.horizontal(|ui| {
                    for (i, l) in ["X ", "Y ", "Z "].iter().enumerate() {
                        marks.push((format!("form-by{i}"), ui.add(egui::DragValue::new(&mut f.by[i]).speed(0.1).prefix(*l)).rect));
                    }
                    let r = ui.button("Move");
                    marks.push(("form-by-go".into(), r.rect));
                    if r.clicked() {
                        let by = DVec3::from(f.by);
                        now = Some(carried(cage, &points, f.soft, f.alike, |p| p + by));
                    }
                });
            }
            Grip::Turn => {
                ui.horizontal(|ui| {
                    for (i, l) in ["X", "Y", "Z"].iter().enumerate() {
                        ui.selectable_value(&mut f.turn.0, i, *l);
                    }
                    ui.add(egui::DragValue::new(&mut f.turn.1).suffix("°"));
                    if ui.button("Turn").clicked() {
                        let q = DQuat::from_axis_angle([DVec3::X, DVec3::Y, DVec3::Z][f.turn.0], f.turn.1.to_radians());
                        now = Some(carried(cage, &points, f.soft, f.alike, |p| mid + q * (p - mid)));
                    }
                });
            }
            Grip::Scale => {
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut f.scale).range(0.001..=1000.0).speed(0.01).prefix("times "));
                    if ui.button("Scale").clicked() {
                        let s = f.scale;
                        now = Some(carried(cage, &points, f.soft, f.alike, |p| mid + (p - mid) * s));
                    }
                });
            }
        }
    }
    if let Some(c) = now {
        f.back.push((std::mem::replace(cage, c), f.picked.clone()));
        f.ahead.clear();
        f.fresh = false;
        changed = true;
    }
    ui.horizontal(|ui| {
        ui.label("Soft over");
        marks.push(("form-soft".into(), ui.add(egui::DragValue::new(&mut f.soft).range(0.0..=1e5).speed(0.1).suffix(" mm")).on_hover_text("points this near to what is moved come along, less the further away; 0 moves only what is picked").rect));
    });
    ui.horizontal(|ui| {
        ui.label("Both sides of");
        for (l, m) in [("none", None), ("X", Some(Alike::Both(0))), ("Y", Some(Alike::Both(1))), ("Z", Some(Alike::Both(2)))] {
            let r = ui.selectable_label(f.alike == m, l).on_hover_text("what is done on one side of the plane through the origin square to this axis is done on the other too, where the form is alike there");
            marks.push((format!("form-both-{}", l.to_lowercase()), r.rect));
            if r.clicked() {
                f.alike = m;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("Alike round");
        for (i, l) in ["X", "Y", "Z"].iter().enumerate() {
            let on = matches!(f.alike, Some(Alike::Round(a, _)) if a == i);
            let r = ui.selectable_label(on, *l).on_hover_text("what is done in one place is done as often round this axis, where the form is alike there");
            marks.push((format!("form-round-{}", l.to_lowercase()), r.rect));
            if r.clicked() {
                f.round.0 = i;
                f.alike = (!on).then_some(Alike::Round(i, f.round.1));
            }
        }
        let r = ui.add(egui::DragValue::new(&mut f.round.1).range(2..=360).speed(0.05).suffix(" times"));
        marks.push(("form-round-n".into(), r.rect));
        if r.changed() && let Some(Alike::Round(a, _)) = f.alike {
            f.alike = Some(Alike::Round(a, f.round.1));
        }
    });
    egui::CollapsingHeader::new("Tools").default_open(true).show(ui, |ui| {
        egui::Grid::new("form-tools").num_columns(2).show(ui, |ui| {
            let mut row = |ui: &mut egui::Ui, l: &str, key: &str, w: egui::DragValue<'_>| {
                ui.label(l);
                marks.push((key.into(), ui.add(w).rect));
                ui.end_row();
            };
            row(ui, "Extrude by", "form-out", egui::DragValue::new(&mut f.out).speed(0.1).suffix(" mm"));
            row(ui, "Slide Edge by", "form-slide-by", egui::DragValue::new(&mut f.slide).range(-0.95..=0.95).speed(0.005));
            row(ui, "Bevel Edge by", "form-bevel-by", egui::DragValue::new(&mut f.bevel).range(0.01..=0.49).speed(0.003));
            row(ui, "Insert at", "form-cut", egui::DragValue::new(&mut f.cut).range(0.001..=0.999).speed(0.005));
            row(ui, "Bridge rows", "form-rows", egui::DragValue::new(&mut f.rows).range(1..=32).speed(0.05));
            row(ui, "Thicken by", "form-wall", egui::DragValue::new(&mut f.wall).speed(0.1).suffix(" mm"));
            ui.label("Crease");
            ui.horizontal(|ui| {
                let mut soft = f.sharp < SHARP;
                if ui.selectable_label(!soft, "Sharp").clicked() {
                    f.sharp = SHARP;
                    soft = false;
                }
                if ui.selectable_label(soft, "Rounded").clicked() && !soft {
                    f.sharp = 2.0;
                }
                if f.sharp < SHARP {
                    ui.add(egui::DragValue::new(&mut f.sharp).range(0.1..=4.0).speed(0.02));
                }
            });
            ui.end_row();
        });
    });
    // opened by the tools it is for
    let wanted = f.pending.is_some_and(|k| FROM_SKETCH.contains(&k)).then_some(true);
    let r = egui::CollapsingHeader::new("From a sketch").open(wanted).show(ui, |ui| {
        egui::Grid::new("form-sketch").num_columns(2).show(ui, |ui| {
            let mut row = |ui: &mut egui::Ui, l: &str, key: &str, w: egui::DragValue<'_>| {
                ui.label(l);
                marks.push((key.into(), ui.add(w).rect));
                ui.end_row();
            };
            row(ui, "Faces along a line", "form-line", egui::DragValue::new(&mut f.line.0).range(1..=64).speed(0.05));
            row(ui, "Faces along a path", "form-path", egui::DragValue::new(&mut f.path).range(1..=64).speed(0.05));
            row(ui, "Rows of them", "form-line-rows", egui::DragValue::new(&mut f.line.1).range(1..=64).speed(0.05));
            row(ui, "Draw Sketch by", "form-high", egui::DragValue::new(&mut f.high).speed(0.1).suffix(" mm"));
            row(ui, "Turn Sketch by", "form-angle", egui::DragValue::new(&mut f.angle).range(-360.0..=360.0).suffix("°"));
            row(ui, "Pipe radius", "form-pipe-r", egui::DragValue::new(&mut f.pipe).range(0.01..=1e5).speed(0.05).suffix(" mm"));
            ui.label("Turn it about");
            ui.horizontal(|ui| {
                for (i, l) in ["X", "Y", "Z"].iter().enumerate() {
                    ui.selectable_value(&mut f.about, i, *l);
                }
                ui.checkbox(&mut f.ends, "Closed ends");
            });
            ui.end_row();
        });
    });
    marks.push(("form-from-sketch".into(), r.header_response.rect));
    ui.label(RichText::new("Click to pick, Shift for more, double-click an edge for its whole line. Drag the handles to move; hold Alt as you begin to draw faces out. Ctrl+Z steps back inside the form.").weak().small());
    if !f.known(cage).closed {
        ui.label(RichText::new("The form is open: it becomes a surface. Fill Hole or Thicken makes a solid of it.").weak().small());
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    fn volume(r: &mut Run) -> f64 {
        r.shown();
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0, "{:?}", r.a.scene.as_ref().unwrap().status);
        frames(r);
        r.a.scene.as_ref().unwrap().bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).sum()
    }

    fn cage(r: &Run) -> Cage {
        r.a.form_cage().unwrap().clone()
    }

    fn frames(r: &mut Run) {
        for _ in 0..4 {
            r.frame(vec![]);
        }
    }

    /// The point of the cage there, by its number.
    fn point(r: &Run, at: [f64; 3]) -> u32 {
        cage(r).points.iter().position(|p| p.distance(at.into()) < 1e-6).unwrap_or_else(|| panic!("{at:?} in {:?}", cage(r).points)) as u32
    }

    fn drag(r: &mut Run, handle: &str, by: egui::Vec2, held: egui::Modifiers) {
        let at = r.a.handle_rects[handle].center();
        r.drag(at, at + by, held);
        frames(r);
    }

    #[test]
    fn a_form_is_shaped_by_clicks_and_drags() {
        let mut r = Run::new();
        r.a.run_tool("form");
        frames(&mut r);
        let first = volume(&mut r);
        assert!(first > 2000.0 && first < 8000.0, "{first}");
        // a size is typed: Enter ends that and not the form
        r.click("form-size2");
        r.key(egui::Key::A, egui::Modifiers::COMMAND);
        r.frame(vec![egui::Event::Text("30".into())]);
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        frames(&mut r);
        assert!(r.a.form_open() && cage(&r).points.iter().any(|p| p.z == 30.0));
        r.key(egui::Key::Z, egui::Modifiers::COMMAND);
        r.a.dialog = None;
        r.a.run_tool("form");
        assert_eq!(volume(&mut r), first);
        // a point is picked and dragged: one step, however many frames it took
        let top = point(&r, [0.0, 0.0, 20.0]);
        r.click(&format!("form-point{top}"));
        frames(&mut r);
        assert_eq!(r.a.form.picked.points, BTreeSet::from([top]));
        drag(&mut r, "form-z", egui::vec2(0.0, -60.0), egui::Modifiers::NONE);
        let z = cage(&r).points[top as usize].z;
        assert!(z > 21.0 && r.a.form.back.len() == 1, "{z}, {} steps", r.a.form.back.len());
        assert!(cage(&r).points[top as usize].truncate().length() < 1e-9);
        let bump = volume(&mut r);
        assert!(bump > first + 10.0);
        // back and forth inside the form
        r.key(egui::Key::Z, egui::Modifiers::COMMAND);
        assert!((volume(&mut r) - first).abs() < 1e-6 && r.a.form_open());
        r.key(egui::Key::Y, egui::Modifiers::COMMAND);
        assert!((volume(&mut r) - bump).abs() < 1e-6);
        // tool first: it waits for its edge
        r.a.form.picked = Picked::default();
        r.a.form_tool("form_crease");
        assert_eq!(r.a.form.pending, Some("form_crease"));
        r.click("form-want2");
        frames(&mut r);
        let (a, b) = (r.a.handle_rects[&format!("form-point{}", point(&r, [10.0, -10.0, 20.0]))].center(), r.a.handle_rects[&format!("form-point{}", point(&r, [0.0, -10.0, 20.0]))].center());
        r.click_at(a + (b - a) * 0.5);
        frames(&mut r);
        assert_eq!((r.a.form.pending, cage(&r).creases.len()), (None, 1));
        // finished it is one step of the design, and opens again as it was
        let made = cage(&r);
        r.click("form-finish");
        r.shown();
        assert!(r.a.dialog.is_none() && r.a.doc.features.len() == 1);
        let id = r.a.doc.features[0].id;
        r.a.edit_feature(id);
        frames(&mut r);
        assert_eq!(cage(&r), made);
        r.key(egui::Key::Escape, egui::Modifiers::NONE);
        assert!(r.a.dialog.is_none());
    }

    #[test]
    fn faces_are_drawn_out_on_both_sides() {
        let mut r = Run::new();
        r.a.run_tool("form");
        frames(&mut r);
        volume(&mut r);
        r.a.form.alike = Some(Alike::Both(0));
        let c = cage(&r);
        let right = (0..c.faces.len() as u32).find(|f| c.faces[*f as usize].iter().all(|p| c.points[*p as usize].x == 10.0)).unwrap();
        r.a.form.picked.faces.insert(right);
        frames(&mut r);
        drag(&mut r, "form-x", egui::vec2(50.0, 0.0), egui::Modifiers::ALT);
        let now = cage(&r);
        assert_eq!(now.faces.len(), c.faces.len() + 8, "four sides for each of two faces");
        let far = |s: f64| now.points.iter().map(|p| p.x * s).fold(0.0, f64::max);
        assert!((far(1.0) - far(-1.0)).abs() < 1e-9 && far(1.0) != 10.0, "{} {}", far(1.0), far(-1.0));
        assert_eq!(r.a.form.back.len(), 1);
        volume(&mut r);
        // taken out with Delete, it is open and a surface
        r.key(egui::Key::Delete, egui::Modifiers::NONE);
        frames(&mut r);
        assert!(!cage(&r).is_closed() && cage(&r).faces.len() == c.faces.len() + 6);
        r.shown();
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0);
    }

    #[test]
    fn forms_out_of_sketches() {
        let mut r = Run::new();
        let mut s = construct_sketch::Sketch2d::default();
        s.add_polygon(&[[5.0, 0.0], [15.0, 0.0], [15.0, 10.0], [5.0, 10.0]]);
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XZ), sketch: s, projected: vec![] }, index: None });
        r.shown();
        r.a.run_tool("form");
        volume(&mut r);
        // out of the way: the box is still there
        r.click("form_draw");
        frames(&mut r);
        assert_eq!(r.a.form.pending, Some("form_draw"));
        r.click_on(DVec3::new(12.0, 0.0, 0.0));
        // the square of 10 by 10 drawn out by 20 takes the place of the box
        assert!((volume(&mut r) - 2000.0).abs() < 1e-6 && r.a.form.pending.is_none());
        // turned about z the ring comes beside it, as a body of its own
        r.click("form_turn");
        frames(&mut r);
        r.a.form.line.1 = 12;
        r.click_on(DVec3::new(12.0, 0.0, 0.0));
        let v = volume(&mut r) - 2000.0;
        assert!((v / (std::f64::consts::TAU * 1000.0) - 1.0).abs() < 1e-3, "{v}");
        assert_eq!(r.a.scene.as_ref().unwrap().bodies.len(), 2);
        assert!(r.a.form_step(false));
        assert!((volume(&mut r) - 2000.0).abs() < 1e-6);
    }

    /// A square carried along a line with a corner, by two clicks; then a skin through three
    /// lines, by three and a button.
    #[test]
    fn sweeps_and_lofts_by_clicks() {
        let mut r = Run::new();
        let sketch = |r: &mut Run, plane: PlaneRef, draw: &dyn Fn(&mut construct_sketch::Sketch2d)| {
            let mut s = construct_sketch::Sketch2d::default();
            draw(&mut s);
            r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane, sketch: s, projected: vec![] }, index: None });
        };
        let square = |h: f64| move |s: &mut construct_sketch::Sketch2d| { s.add_polygon(&[[-h, -h], [h, -h], [h, h], [-h, h]]); };
        sketch(&mut r, PlaneRef::Origin(OriginPlane::XY), &square(5.0));
        sketch(&mut r, PlaneRef::Origin(OriginPlane::XZ), &|s| {
            let (_, _, b) = s.add_line_xy([0.0, 0.0], [0.0, 30.0]);
            let c = s.add_point(40.0, 30.0);
            s.add_line(b, c);
        });
        r.shown();
        r.a.run_tool("form");
        volume(&mut r);
        r.a.form_tool("form_sweep");
        frames(&mut r);
        r.click_on(DVec3::new(0.0, -5.0, 0.0));
        assert_eq!((r.a.form.pending, r.a.form.lines.len()), (Some("form_sweep"), 1));
        r.click_on(DVec3::new(0.0, 0.0, 12.0));
        let v = volume(&mut r);
        assert!((v - 7000.0).abs() < 1e-4 && r.a.form.pending.is_none() && r.a.form.lines.is_empty(), "{v} {:?} {:?} {:?}", r.a.form.pending, r.a.form.lines, r.a.log.last());

        let mut r = Run::new();
        for (z, h) in [("0", 5.0), ("8", 5.0), ("16", 5.0)] {
            let p = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XY), offset: z.into() }, index: None }).unwrap().feature.unwrap();
            sketch(&mut r, PlaneRef::Construction(p), &square(h));
        }
        r.shown();
        r.a.run_tool("form");
        volume(&mut r);
        r.a.form_tool("form_loft");
        frames(&mut r);
        for z in [0.0, 8.0, 16.0] {
            r.click_on(DVec3::new(2.0, -5.0, z));
            frames(&mut r);
        }
        assert_eq!(r.a.form.lines.len(), 3);
        r.click("form-loft-make");
        frames(&mut r);
        let v = volume(&mut r);
        assert!((v - 1600.0).abs() < 1e-4 && r.a.form.pending.is_none(), "{v} {:?} {:?} {:?}", r.a.form.pending, r.a.log.last(), r.a.handle_rects.get("form-loft-make"));
    }

    #[test]
    fn soft_moves_and_images() {
        let c = Cage::plane([40.0, 40.0], [4, 4]);
        let mid = c.points.iter().position(|p| *p == DVec3::ZERO).unwrap() as u32;
        let up = carried(&c, &BTreeSet::from([mid]), 20.0, None, |p| p + DVec3::Z * 8.0);
        let z = |x: f64, y: f64| up.points[c.points.iter().position(|p| *p == DVec3::new(x, y, 0.0)).unwrap()].z;
        // half way out it is half as much; at 20 and beyond nothing
        assert_eq!((z(0.0, 0.0), z(10.0, 0.0), z(20.0, 0.0), z(20.0, 20.0)), (8.0, 4.0, 0.0, 0.0));
        let side = c.points.iter().position(|p| *p == DVec3::new(10.0, 10.0, 0.0)).unwrap() as u32;
        let both = carried(&c, &BTreeSet::from([side, mid]), 0.0, Some(Alike::Both(0)), |p| p + DVec3::new(3.0, 1.0, 2.0));
        assert!(both.points.contains(&DVec3::new(13.0, 11.0, 2.0)) && both.points.contains(&DVec3::new(-13.0, 11.0, 2.0)));
        // one on the plane stays on it
        assert_eq!(both.points[mid as usize], DVec3::new(0.0, 1.0, 2.0));
        // round an axis: the four corners go out and up, the middle only up
        let round = carried(&c, &BTreeSet::from([side, mid]), 0.0, Some(Alike::Round(2, 4)), |p| p + DVec3::new(3.0, 1.0, 2.0));
        for want in [[13.0, 11.0], [-11.0, 13.0], [-13.0, -11.0], [11.0, -13.0]] {
            assert!(round.points.iter().any(|p| p.distance(DVec3::new(want[0], want[1], 2.0)) < 1e-9), "{want:?}");
        }
        assert!(round.points[mid as usize].distance(DVec3::Z * 2.0) < 1e-9);
        assert_eq!(round.points.iter().filter(|p| p.z != 0.0).count(), 5);
    }

    /// The tools for lines of edges, on one side and wherever the form is alike.
    #[test]
    fn lines_change_alike_in_every_place() {
        let mut r = Run::new();
        r.a.run_tool("form");
        volume(&mut r);
        r.a.form_put(Cage::block(DVec3::new(20.0, 20.0, 30.0), [1, 1, 3]));
        frames(&mut r);
        let up = |c: &Cage, x: f64, y: f64| { let at = |z: f64| c.points.iter().position(|p| p.distance(DVec3::new(x, y, z)) < 1e-9).unwrap() as u32; (at(10.0), at(20.0)) };
        // off the middle, one upright edge and its images are cut at the same height
        for alike in [Alike::Both(0), Alike::Round(2, 4)] {
            let c = cage(&r);
            let (a, b) = up(&c, 10.0, 10.0);
            r.a.form.alike = Some(alike);
            r.a.form.picked = Picked { edges: BTreeSet::from([edge(a, b)]), ..Default::default() };
            r.a.form.cut = if a < b { 0.2 } else { 0.8 };
            r.a.form_tool("form_point");
            let made: Vec<DVec3> = r.a.form.picked.points.iter().map(|p| cage(&r).points[*p as usize]).collect();
            assert_eq!(made.len(), if alike == Alike::Both(0) { 2 } else { 4 });
            assert!(made.iter().all(|p| (p.z - 12.0).abs() < 1e-9), "{made:?}");
            assert!(r.a.form_step(false));
            // moved sideways: the images go the same way round
            let c = cage(&r);
            r.a.form.picked = Picked { edges: BTreeSet::from([edge(a, b)]), ..Default::default() };
            r.a.form.slide = 0.25;
            r.a.form_tool("form_slide");
            let now = cage(&r);
            let moved: Vec<DVec3> = (0..c.points.len()).filter(|k| now.points[*k].distance(c.points[*k]) > 1e-9).map(|k| now.points[k]).collect();
            assert_eq!(moved.len(), if alike == Alike::Both(0) { 4 } else { 8 }, "{moved:?}");
            for m in alike.maps() {
                assert!(moved.iter().all(|p| moved.iter().any(|q| (m * *p).distance(*q) < 1e-9)), "{moved:?}");
            }
            assert!(r.a.form_step(false));
        }
        // a level line round it, beveled by the button: four more faces, and it is still a body
        r.a.form.alike = None;
        let c = cage(&r);
        r.a.form.picked = Picked { edges: c.links().edges.into_keys().filter(|e| e.iter().all(|p| c.points[*p as usize].z == 10.0)).collect(), ..Default::default() };
        frames(&mut r);
        r.a.form_tool("form_bevel");
        assert_eq!((cage(&r).faces.len(), r.a.form.picked.faces.len()), (c.faces.len() + 4, 4));
        let v = volume(&mut r);
        r.a.form_tool("form_interpolate");
        // through its points it is larger than within them
        assert!(volume(&mut r) > v * 1.2);
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0);
    }

    /// What is kept of how a cage hangs together is what it is, after moves, and after changes of
    /// its faces, its creases or both.
    #[test]
    fn what_is_known_of_a_cage_keeps_up_with_it() {
        let f = FormUi::default();
        let same = |c: &Cage, new: bool| {
            let was = f.known.borrow().clone();
            let k = f.known(c);
            assert_eq!(was.is_none_or(|w| !std::rc::Rc::ptr_eq(&w, &k)), new);
            let l = c.links();
            assert!(k.links.edges == l.edges && k.links.round == l.round && k.closed == c.is_closed());
            assert!(l.edges.keys().all(|e| k.sharp.get(e).copied().unwrap_or(0.0) == c.crease(*e)));
        };
        let mut c = Cage::block(DVec3::splat(10.0), [3, 2, 2]);
        same(&c, true);
        c.points.iter_mut().for_each(|p| p.x *= 2.0);
        same(&c, false);
        let e = edge(c.faces[0][0], c.faces[0][1]);
        c.creases.extend([(e, 1.5), (e, 3.0)]);
        same(&c, true);
        assert_eq!(f.known(&c).sharp[&e], 1.5);
        c.faces.pop();
        same(&c, true);
        assert!(!f.known(&c).closed);
        same(&Cage::ball(5.0, 2), true);
    }

    /// Prints what a frame takes with a form of many faces open: at rest, with the pointer moving
    /// over it, and dragging a point; each with egui's own work on what is drawn.
    #[test]
    #[ignore = "a measurement: cargo test -p construct-app large_form -- --ignored --nocapture"]
    fn how_a_large_form_does() {
        for n in [13, 29, 32] {
            let mut r = Run::new();
            r.a.new_form(PlaneRef::Origin(OriginPlane::XY), BodyOp::NewBody, vec![]);
            r.a.form.shape = Shape { kind: "form_ball", size: [10.0, 0.0, 0.0], cuts: [n, 0, 0], closed: true };
            let c = r.a.form.begun();
            r.a.form_put(c);
            let since = Instant::now();
            r.shown();
            let made = since.elapsed().as_secs_f64();
            (r.a.cam.target, r.a.cam.distance) = (DVec3::new(0.0, 0.0, 10.0), 50.0);
            frames(&mut r);
            let time = |r: &mut Run, events: &mut dyn FnMut(usize) -> Vec<egui::Event>| {
                let mut all: Vec<[f64; 2]> = (0..15).map(|i| {
                    let e = events(i);
                    let t = Instant::now();
                    r.frame(e);
                    let app = t.elapsed().as_secs_f64() * 1e3;
                    r.cut();
                    [app, t.elapsed().as_secs_f64() * 1e3 - app]
                }).collect();
                all.sort_by(|a, b| a[0].total_cmp(&b[0]));
                all[7]
            };
            let still = time(&mut r, &mut |_| vec![]);
            let over = time(&mut r, &mut |i| vec![egui::Event::PointerMoved(egui::pos2(600.0 + 5.0 * i as f32, 480.0))]);
            println!("{} faces, body made in {made:.1} s; ms in the app and in egui: at rest {:.1} {:.1}, pointer over it {:.1} {:.1}", cage(&r).faces.len(), still[0], still[1], over[0], over[1]);
        }
    }
}
