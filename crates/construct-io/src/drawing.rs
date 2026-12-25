//! Drawings of a design: what the kernel projects, and dimensions tied to the model's edges.

use crate::{balloons, bom, explode_offsets};
use construct_drawing::{Balloon, Dim, DimDir, DimShape, Page, PartRow, Spec, ViewData, ViewKind, sheet};
use construct_geom::{BodyH, CurveKind, CutBand, EdgeInfo, Frame3, Quality, ViewCurve};
use construct_model::drawing::{DimKind, Drawing, DrawingDim, ListOn, PointRef, NoteAt};
use construct_drawing::sheet::Part;
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::{BodyId, Document, EdgeRef, FeatureKind, Hint};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

/// Views worked out earlier from the same model; empty it when the model changes.
#[derive(Default)]
pub struct Cache {
    views: BTreeMap<String, ViewData>,
    meshes: Option<balloons::Meshes>,
    places: balloons::Places,
}

impl Cache {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// An edge a dimension can hold on to.
#[derive(Debug, Clone)]
pub struct DrawEdge {
    pub body: BodyId,
    pub name: String,
    pub info: EdgeInfo,
    pub line: Vec<DVec3>,
    /// The thread of the hole whose rim it is.
    pub thread: Option<String>,
}

impl DrawEdge {
    pub fn to_ref(&self) -> EdgeRef {
        EdgeRef { body: self.body, name: self.name.clone(), hint: Some(Hint { point: self.info.mid, dir: (self.info.end - self.info.start).normalize_or_zero(), of: 0 }) }
    }
    /// The point this part of the way (0 to 1) along it.
    pub fn along(&self, t: f64) -> DVec3 {
        let total: f64 = self.line.windows(2).map(|w| w[0].distance(w[1])).sum();
        let mut left = total * t.clamp(0.0, 1.0);
        for w in self.line.windows(2) {
            let l = w[0].distance(w[1]);
            if left <= l && l > 0.0 {
                return w[0] + (w[1] - w[0]) * (left / l);
            }
            left -= l;
        }
        self.line.last().copied().unwrap_or(self.info.end)
    }
    pub fn ends(&self) -> [DVec3; 2] {
        [self.info.start, self.info.end]
    }
    pub fn straight(&self) -> bool {
        self.info.kind == CurveKind::Line
    }
}

/// Everything a sheet needs from the model.
#[derive(Debug, Clone, Default)]
pub struct Drawn {
    pub views: Vec<ViewData>,
    pub edges: Vec<DrawEdge>,
    /// The round holes, when a table lists them.
    pub holes: Vec<sheet::Hole>,
    pub parts: Vec<PartRow>,
    pub balloons: Vec<Balloon>,
    /// The bodies each balloon is for.
    pub ballooned: Vec<Vec<BodyId>>,
    /// Items that none of the views with balloons shows.
    pub unseen: Vec<u32>,
    /// The annotations on the model.
    pub model: Vec<crate::taken::ModelNote>,
}

/// Where a section cuts each body, and what it shows.
type Cut = (Vec<Vec<Vec<DVec2>>>, Vec<ViewCurve>);

/// The views a sheet shows, from the visible solids.
pub(crate) fn views(engine: &mut Engine, scene: &Scene, spec: &Spec, offsets: &BTreeMap<BodyId, DVec3>, cache: &mut BTreeMap<String, ViewData>) -> Result<Vec<ViewData>, String> {
    let bodies: Vec<_> = scene.bodies.iter().filter(|b| b.visible).filter_map(|b| if let SceneBodyKind::Solid { h, .. } = b.kind { Some((b.id, h)) } else { None }).collect();
    if bodies.is_empty() {
        return Err("no visible solid bodies to draw".into());
    }
    let hs: Vec<_> = bodies.iter().map(|b| b.1).collect();
    let standard = [ViewKind::Front, ViewKind::Top, ViewKind::Right, ViewKind::Iso].into_iter().filter(|k| *k == ViewKind::Front || !spec.omit.contains(k));
    let bands = |n: char| spec.sections.iter().find(|s| s.name == n).map_or(Ok(vec![]), |s| s.bands(spec));
    let mut out = Vec::new();
    for kind in standard.chain(spec.sections.iter().map(|s| ViewKind::Section(s.name))).chain(spec.named.iter().map(|n| ViewKind::Named(n.id))) {
        let name = spec.title_of(kind);
        let ax = sheet::axes(spec, kind)?;
        let key = match kind {
            ViewKind::Iso => format!("{kind:?} {}", spec.explode),
            ViewKind::Section(n) => format!("{kind:?} {ax:?} {:?} {}", bands(n)?, spec.cuts(kind)),
            _ => format!("{kind:?} {ax:?}"),
        };
        if let Some(v) = cache.get(&key) {
            out.push(v.clone());
            continue;
        }
        let v = if let ViewKind::Section(n) = kind
            && spec.cuts(kind)
        {
            let upright = spec.sections.iter().any(|s| s.name == n && s.upright());
            let (cut, curves) = cut_open(engine, &hs, &ax, upright, &bands(n)?).map_err(|e| format!("{name}: {e}"))?;
            if cut.iter().all(|c| c.is_empty()) {
                return Err(format!("{name}: its line does not cross the part"));
            }
            ViewData { kind, curves, cut }
        } else {
            // the isometric view of an exploded drawing uses moved copies
            let mut set = hs.clone();
            if kind == ViewKind::Iso {
                for (slot, (id, h)) in set.iter_mut().zip(&bodies) {
                    let d = offsets.get(id).copied().unwrap_or_default();
                    if d.length() >= 1e-12 {
                        *slot = engine.kernel().transform(*h, &glam::DMat4::from_translation(d)).map_err(|e| format!("exploded view: {e}"))?.body;
                    }
                }
            }
            let curves = engine.kernel().project_view(&set, ax.eye, ax.up).map_err(|e| format!("{name}: {e}"))?;
            ViewData { kind, curves, cut: vec![] }
        };
        cache.insert(key, v.clone());
        out.push(v);
    }
    Ok(out)
}

/// The bodies cut open, in the view's coordinates. The kernel takes its bands side by side
/// along the plane's x, so that runs along the line, whichever way the view shows that. An
/// aligned section is cut once for each leg, and the second half laid beside the first.
fn cut_open(engine: &mut Engine, hs: &[BodyH], ax: &sheet::Axes, upright: bool, bands: &[CutBand]) -> Result<Cut, String> {
    let along = if upright { ax.up } else { ax.right };
    let (mut cut, mut curves) = match ax.fold {
        // one stretch needs no turning
        None if bands.len() < 2 => {
            let plane = Frame3 { origin: ax.eye * ax.on.dot(ax.eye), x: ax.right, y: ax.up };
            return engine.kernel().section_bodies(hs, &plane, bands).map_err(|e| e.to_string());
        }
        None => {
            let plane = Frame3 { origin: ax.eye * ax.on.dot(ax.eye), x: along, y: ax.eye.cross(along) };
            engine.kernel().section_bodies(hs, &plane, bands).map_err(|e| e.to_string())?
        }
        Some(f) => {
            // past the bend all of it goes, as deep as anything is
            let mut deep = f.at.length();
            for h in hs {
                let (lo, hi) = engine.kernel().bounds(*h).map_err(|e| e.to_string())?;
                deep = deep.max(lo.abs().max(hi.abs()).length());
            }
            let deep = Some(-2.0 * deep - 10.0);
            let (mut cuts, mut lines) = (vec![Vec::new(); hs.len()], Vec::new());
            let bend = f.at.dot(along);
            for half in 0..2 {
                let (way, eye) = (if half == 0 { along } else { f.turn * along }, f.eyes[half]);
                let here = f.at.dot(way);
                let end = f64::INFINITY;
                // the first leg comes to the bend, the second goes on from it
                let bands = if (f.ways[0].dot(along) > 0.0) == (half == 0) { [(-end, here, Some(0.0)), (here, end, deep)] } else { [(-end, here, deep), (here, end, Some(0.0))] };
                let plane = Frame3 { origin: eye * f.at.dot(eye), x: way, y: eye.cross(way) };
                let (cut, curves) = engine.kernel().section_bodies(hs, &plane, &bands).map_err(|e| e.to_string())?;
                let to = DVec2::new(bend - here, 0.0);
                for (all, own) in cuts.iter_mut().zip(cut) {
                    all.extend(own.into_iter().map(|l| l.into_iter().map(|p| p + to).collect::<Vec<_>>()));
                }
                // where the halves meet there is no edge
                lines.extend(curves.into_iter().filter(|c| !c.points.iter().all(|p| (p.x - here).abs() < 1e-5)).map(|c| ViewCurve { points: c.points.into_iter().map(|p| p + to).collect(), ..c }));
            }
            (cuts, lines)
        }
    };
    if upright {
        // back from along the line and square to it
        let turn = |p: &mut DVec2| *p = DVec2::new(-p.y, p.x);
        cut.iter_mut().flatten().flatten().for_each(turn);
        curves.iter_mut().flat_map(|c| &mut c.points).for_each(turn);
    }
    Ok((cut, curves))
}

/// The rows of the parts list and their balloons.
#[derive(Default)]
pub(crate) struct Parts {
    pub parts: Vec<PartRow>,
    pub balloons: Vec<Balloon>,
    pub ballooned: Vec<Vec<BodyId>>,
    pub unseen: Vec<u32>,
}

/// The parts list, and balloons on the views asked for; one points at the part where its view
/// shows it, and there is none where it does not.
pub(crate) fn parts(engine: &mut Engine, scene: &Scene, doc: &Document, spec: &Spec, on: &[ViewKind], offsets: &BTreeMap<BodyId, DVec3>, cache: &mut Cache) -> Result<Parts, String> {
    let rows = bom(scene, doc);
    let mut out = Parts {
        parts: rows.iter().map(|r| PartRow { item: r.item, name: r.name.clone(), material: r.material.clone(), qty: r.qty, mass_g: r.mass_g, about: r.about, properties: r.properties.clone() }).collect(),
        ..Default::default()
    };
    // a part that is not modelled has nothing to point at
    let rows: Vec<_> = rows.iter().filter(|r| !r.bodies.is_empty()).collect();
    // views that are on the sheet, each once
    let there = |v: &ViewKind| match v {
        ViewKind::Section(n) => spec.sections.iter().any(|s| s.name == *n),
        ViewKind::Detail(n) => spec.details.iter().any(|d| d.name == *n),
        ViewKind::Named(n) => spec.named.iter().any(|d| d.id == *n),
        v => *v == ViewKind::Front || !spec.omit.contains(v),
    };
    let mut views: Vec<ViewKind> = Vec::new();
    for v in on {
        if there(v) && !views.contains(v) {
            views.push(*v);
        }
    }
    if views.is_empty() || rows.is_empty() {
        return Ok(out);
    }
    if cache.meshes.is_none() {
        cache.meshes = Some(balloons::meshes(engine, scene)?);
    }
    let meshes = cache.meshes.as_ref().expect("filled above");
    let mut seen = vec![false; rows.len()];
    for view in views {
        let places = match cache.places.entry(balloons::key(spec, view)) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => e.insert(balloons::places(meshes, spec, view, offsets, &rows)?),
        };
        for (i, (r, at)) in rows.iter().zip(places).enumerate() {
            if let Some(at) = at {
                seen[i] = true;
                out.balloons.push(Balloon { id: out.balloons.len(), item: r.item, view, at: *at, offset: None });
                out.ballooned.push(r.bodies.clone());
            }
        }
    }
    out.unseen = rows.iter().zip(seen).filter(|x| !x.1).map(|x| x.0.item).collect();
    Ok(out)
}

/// Works out what a saved drawing shows. `scene` must come from this engine.
pub fn draw(engine: &mut Engine, scene: &Scene, doc: &Document, d: &Drawing, cache: &mut Cache) -> Result<Drawn, String> {
    // the list alone needs nothing of the kernel
    if d.parts_list && d.list == ListOn::Alone {
        let Parts { parts, .. } = parts(engine, scene, doc, &d.spec, &[], &BTreeMap::new(), cache)?;
        return Ok(Drawn { parts, ..Default::default() });
    }
    let offsets = if d.spec.explode != 0.0 { explode_offsets(scene, Some(doc), d.spec.explode) } else { BTreeMap::new() };
    let views = views(engine, scene, &d.spec, &offsets, &mut cache.views)?;
    let edges = edges(engine, scene, Some(doc))?;
    let listed = d.notes.iter().any(|n| n.kind == construct_drawing::AnnotationKind::Holes);
    let holes = if listed { crate::holes::find(engine, scene, &edges)? } else { Vec::new() };
    let Parts { parts, balloons, ballooned, unseen } = if d.parts_list { parts(engine, scene, doc, &d.spec, &d.balloon_views, &offsets, cache)? } else { Parts::default() };
    let model = crate::taken::model_notes(engine, scene, doc, &edges)?;
    Ok(Drawn { views, edges, holes, parts, balloons, ballooned, unseen, model })
}

/// The named edges of the visible solids, with their threads when the design is given.
pub(crate) fn edges(engine: &mut Engine, scene: &Scene, doc: Option<&Document>) -> Result<Vec<DrawEdge>, String> {
    // what the faces of each threaded hole are called, its radius and its thread
    let holes: Vec<(String, f64, String)> = doc
        .map_or(&[][..], |d| d.active())
        .iter()
        .filter_map(|f| {
            let FeatureKind::Hole { diameter, thread, .. } = &f.kind else { return None };
            let t = construct_model::thread::Thread::parse(thread).ok()?;
            let d = scene.params.eval_field(diameter, construct_params::Dim::LENGTH).ok()?;
            Some((format!("{}:s", f.id), d / 2.0, t.label()))
        })
        .collect();
    let mut edges = Vec::new();
    for b in scene.bodies.iter().filter(|b| b.visible) {
        let SceneBodyKind::Solid { h, .. } = b.kind else { continue };
        let names = engine.edge_names(b.id);
        let mesh = engine.kernel().tessellate(h, Quality::default()).map_err(|e| e.to_string())?;
        for (e, line) in mesh.edges {
            let Some(name) = names.get(&e) else { continue };
            let info = engine.kernel().edge_info(e).map_err(|e| e.to_string())?;
            let thread = info.circle.and_then(|(_, _, r)| {
                let of = |own: &str| name.match_indices(own).any(|(i, _)| !name[..i].ends_with(|c: char| c.is_alphanumeric()));
                holes.iter().find(|(own, hole, _)| (hole - r).abs() < 1e-6 && of(own)).map(|h| h.2.clone())
            });
            edges.push(DrawEdge { body: b.id, name: name.clone(), info, thread, line: line.iter().map(|p| DVec3::from(p.map(|v| v as f64))).collect() });
        }
    }
    Ok(edges)
}

/// The round features: whole circles, gathered by the axis they share. Arcs, such as rounded
/// corners, are left out.
pub(crate) fn rounds(edges: &[DrawEdge]) -> Vec<sheet::Round> {
    // each circle once, with how much of it there is
    let mut rims: Vec<(BodyId, DVec3, DVec3, f64, f64)> = Vec::new();
    for e in edges {
        let Some((c, n, r)) = e.info.circle else { continue };
        match rims.iter_mut().find(|x| x.0 == e.body && x.1.distance(c) < 1e-6 && (x.3 - r).abs() < 1e-6 && x.2.cross(n).length() < 1e-6) {
            Some(x) => x.4 += e.info.length,
            None => rims.push((e.body, c, n.normalize(), r, e.info.length)),
        }
    }
    let mut out: Vec<sheet::Round> = Vec::new();
    for (_, c, n, r, l) in rims {
        if l < std::f64::consts::TAU * r * (1.0 - 1e-6) {
            continue;
        }
        let on = c - n * c.dot(n);
        match out.iter_mut().find(|x| x.dir.cross(n).length() < 1e-6 && x.on.distance(on) < 1e-6) {
            Some(x) => x.rims.push((c.dot(x.dir), r)),
            None => out.push(sheet::Round { on, dir: n, rims: vec![(c.dot(n), r)] }),
        }
    }
    out
}

impl Drawn {
    /// The edge a dimension was made on: by name, or the nearest piece of it when a later
    /// feature has split it.
    pub fn find(&self, r: &EdgeRef) -> Option<&DrawEdge> {
        let mut own = self.edges.iter().filter(|e| e.body == r.body);
        own.clone().find(|e| e.name == r.name).or_else(|| {
            let hint = r.hint.as_ref()?.point;
            own.by_ref().filter(|e| construct_model::naming::same_edge(&e.name, &r.name)).min_by(|a, b| a.info.mid.distance(hint).total_cmp(&b.info.mid.distance(hint)))
        })
    }

    /// How much of its circle the body has edges along: a whole rim is often several arcs.
    pub fn round_length(&self, e: &DrawEdge) -> f64 {
        self.rim(e).map(|o| o.info.length).sum()
    }

    /// The arcs that lie on the same circle as a round edge, itself among them.
    pub fn rim<'a>(&'a self, e: &DrawEdge) -> impl Iterator<Item = &'a DrawEdge> + use<'a> {
        let (body, circle) = (e.body, e.info.circle);
        let same = move |o: &&DrawEdge| o.body == body && matches!((circle, o.info.circle), (Some((c, n, r)), Some((c2, n2, r2))) if c.distance(c2) < 1e-6 && (r - r2).abs() < 1e-6 && n.cross(n2).length() < 1e-6);
        self.edges.iter().filter(same)
    }

    /// The two ends of the arc an edge is part of, however many pieces it is in; none when it
    /// goes all the way round.
    pub fn arc_ends(&self, e: &DrawEdge) -> Option<[DVec3; 2]> {
        let mut rest: Vec<&DrawEdge> = self.rim(e).filter(|o| !std::ptr::eq(*o, e)).collect();
        let mut ends = e.ends();
        while ends[0].distance(ends[1]) > 1e-6 {
            // the next piece on from either end
            let next = rest.iter().enumerate().find_map(|(i, o)| {
                let [a, b] = o.ends();
                (0..2).find_map(|k| if a.distance(ends[k]) < 1e-6 { Some((i, k, b)) } else if b.distance(ends[k]) < 1e-6 { Some((i, k, a)) } else { None })
            });
            let Some((i, k, to)) = next else { return Some(ends) };
            rest.swap_remove(i);
            ends[k] = to;
        }
        None
    }

    /// A lasting way to say "this end of this edge".
    pub fn end_ref(&self, i: usize, end: bool) -> PointRef {
        let e = &self.edges[i];
        let p = e.ends()[usize::from(end)];
        let here = |q: DVec3| q.distance(p) < 1e-6;
        let other = e.ends()[usize::from(!end)];
        // an edge that meets this one there and nowhere else
        let meets = self.edges.iter().enumerate().find(|(j, o)| {
            *j != i && o.body == e.body && o.ends().into_iter().any(here) && !o.ends().iter().any(|q| q.distance(other) < 1e-6)
        });
        match meets {
            Some((_, o)) if other.distance(p) > 1e-6 => PointRef::Corner(e.to_ref(), o.to_ref()),
            _ => PointRef::End(e.to_ref(), end),
        }
    }

    pub fn point(&self, r: &PointRef) -> Result<DVec3, String> {
        let get = |e: &EdgeRef| self.find(e).ok_or_else(|| "the edge it was on is gone".to_string());
        match r {
            PointRef::Corner(a, b) => {
                let (a, b) = (get(a)?, get(b)?);
                a.ends().into_iter().find(|p| b.ends().iter().any(|q| q.distance(*p) < 1e-6)).ok_or_else(|| "its two edges no longer meet".into())
            }
            PointRef::Centre(e) => get(e)?.info.circle.map(|c| c.0).ok_or_else(|| "its edge is no longer round".into()),
            PointRef::End(e, end) => Ok(get(e)?.ends()[usize::from(*end)]),
        }
    }

    /// Where a symbol's leader ends now; none for a note standing on the sheet.
    pub fn note_point(&self, at: &NoteAt) -> Result<Option<(ViewKind, DVec3)>, String> {
        Ok(match at {
            NoteAt::Sheet => None,
            NoteAt::Point(v, p) => Some((*v, self.point(p)?)),
            NoteAt::Edge(v, e, t) => Some((*v, self.find(e).ok_or("the edge it was on is gone")?.along(*t))),
        })
    }

    /// A dimension as it measures the model now.
    pub fn resolve(&self, spec: &Spec, id: usize, d: &DrawingDim) -> Result<Dim, String> {
        let line = |e: &EdgeRef| {
            let e = self.find(e).ok_or("the edge it was on is gone")?;
            if e.straight() { Ok(e.ends()) } else { Err("its edge is no longer straight".to_string()) }
        };
        let mut label = None;
        let shape = match &d.kind {
            DimKind::Linear { a, b, dir, jog } => DimShape::Linear { a: self.point(a)?, b: self.point(b)?, dir: *dir, jog: *jog },
            DimKind::Ordinate { origin, at, dir } => DimShape::Ordinate { origin: self.point(origin)?, at: self.point(at)?, dir: *dir },
            DimKind::Between { a, b, jog } => {
                let ax = sheet::axes(spec, d.view)?;
                let (a, b) = (line(a)?, line(b)?);
                // as they are seen; the points on them stay where they are on the model
                let [a0, a1, b0, b1] = ax.unfold_all([a[0], a[1], b[0], b[1]])?;
                let (da, db) = (ax.project(a1 - a0), ax.project(b1 - b0));
                if da.length() < 1e-9 || db.length() < 1e-9 || da.normalize().perp_dot(db.normalize()).abs() > 1e-6 {
                    return Err("its two edges are no longer parallel".into());
                }
                // square across from the middle of one to the other
                let m = (a[0] + a[1]) / 2.0;
                let t = ax.project((a0 + a1) / 2.0 - b0).dot(db) / db.length_squared();
                DimShape::Linear { a: m, b: b[0] + (b[1] - b[0]) * t, dir: DimDir::Aligned, jog: *jog }
            }
            DimKind::Round { edge, diameter, jog } => {
                let e = self.find(edge).ok_or("the edge it was on is gone")?;
                let (centre, axis, radius) = e.info.circle.ok_or("its edge is no longer round")?;
                label = e.thread.clone().filter(|_| *diameter);
                DimShape::Round { centre, axis, radius, diameter: *diameter, jog: *jog }
            }
            DimKind::Arc { edge } => {
                let e = self.find(edge).ok_or("the edge it was on is gone")?;
                let (centre, axis, radius) = e.info.circle.ok_or("its edge is no longer round")?;
                let ends = self.arc_ends(e).ok_or("it is a whole circle now: give its diameter instead")?;
                DimShape::Arc { centre, axis, radius, ends, on: e.along(0.5) }
            }
            DimKind::Chamfer { edge, base } => DimShape::Chamfer { edge: line(edge)?, base: line(base)? },
            DimKind::Angle { a, b } => DimShape::Angle { a: line(a)?, b: line(b)? },
        };
        Ok(Dim { id, view: d.view, shape, offset: DVec2::from(d.offset), prefix: d.prefix.clone(), suffix: d.suffix.clone(), tolerance: d.tolerance.clone(), label })
    }

    /// The finished sheet, and the dimensions that could not be drawn with why.
    pub fn page(&self, d: &Drawing) -> Result<(Page, Vec<(Part, String)>), String> {
        self.page_after(d, &[])
    }

    /// Which rows of the parts list a sheet with the list alone has, after the `before` it of
    /// the design's sheets.
    pub fn rows(&self, spec: &Spec, before: &[Drawing]) -> std::ops::Range<usize> {
        let mut from = 0;
        for b in before.iter().filter(|b| b.parts_list && b.list == ListOn::Alone) {
            from += construct_drawing::rows_alone(&b.spec, self.parts.len() - from);
        }
        from..from + construct_drawing::rows_alone(spec, self.parts.len() - from)
    }

    /// The sheet, where those `before` it may have the first rows of the parts list.
    pub fn page_after(&self, d: &Drawing, before: &[Drawing]) -> Result<(Page, Vec<(Part, String)>), String> {
        let mut spec = d.spec.clone();
        if d.parts_list && d.list == ListOn::Alone {
            let rows = self.rows(&d.spec, before);
            if rows.is_empty() && rows.end < self.parts.len() {
                return Err("no row of the parts list fits on this sheet: take a larger one".into());
            }
            spec.list_alone = true;
            // the same columns on every sheet, whatever the parts on it have
            let all = construct_drawing::columns(&spec.columns, &self.parts);
            if all.len() != construct_drawing::Column::OWN.len() {
                spec.columns = all;
            }
            spec.parts = self.parts[rows].to_vec();
            (spec.sections, spec.details, spec.named, spec.breaks) = Default::default();
        } else if d.list != ListOn::Elsewhere {
            spec.parts = self.parts.clone();
        }
        spec.balloons.clear();
        spec.holes = self.holes.clone();
        for (b, bodies) in self.balloons.iter().zip(&self.ballooned) {
            match d.balloons.iter().find(|m| m.view == b.view && bodies.contains(&m.body)) {
                None => spec.balloons.push(b.clone()),
                Some(m) if m.offset.is_some() => spec.balloons.push(Balloon { offset: m.offset, ..b.clone() }),
                Some(_) => {}
            }
        }
        if spec.centres {
            spec.rounds = rounds(&self.edges);
        }
        let mut faults = Vec::new();
        for (i, x) in d.dims.iter().enumerate() {
            match self.resolve(&spec, i, x) {
                Ok(x) => spec.dims.push(x),
                Err(e) => faults.push((Part::Dim(i), e)),
            }
        }
        for (i, n) in d.notes.iter().enumerate() {
            match self.note_point(&n.at) {
                Ok(at) => spec.marks.push(sheet::Mark { id: i, at, offset: DVec2::from(n.offset), kind: n.kind.clone() }),
                Err(e) => faults.push((Part::Mark(i), e)),
            }
        }
        let mut views = self.views.clone();
        views.extend(spec.details.iter().map(|x| ViewData { kind: ViewKind::Detail(x.name), curves: vec![], cut: vec![] }));
        let (page, more) = sheet::compose(&views, &spec)?;
        faults.extend(more);
        faults.sort();
        Ok((page, faults))
    }
}
