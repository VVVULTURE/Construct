//! Drawings of a design: what the kernel projects, and dimensions tied to the model's edges.

use crate::{bom, explode_offsets};
use construct_drawing::{Balloon, Dim, DimDir, DimShape, Page, PartRow, Spec, ViewData, ViewKind, sheet};
use construct_geom::{CurveKind, EdgeInfo, Frame3, Quality};
use construct_model::drawing::{DimKind, Drawing, DrawingDim, PointRef};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::{BodyId, Document, EdgeRef, Hint};
use glam::{DVec2, DVec3};
use std::collections::BTreeMap;

/// Views worked out earlier from the same model; empty it when the model changes.
pub type Cache = BTreeMap<String, ViewData>;

/// An edge a dimension can hold on to.
#[derive(Debug, Clone)]
pub struct DrawEdge {
    pub body: BodyId,
    pub name: String,
    pub info: EdgeInfo,
    pub line: Vec<DVec3>,
}

impl DrawEdge {
    pub fn to_ref(&self) -> EdgeRef {
        EdgeRef { body: self.body, name: self.name.clone(), hint: Some(Hint { point: self.info.mid, dir: (self.info.end - self.info.start).normalize_or_zero() }) }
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
    pub parts: Vec<PartRow>,
    pub balloons: Vec<Balloon>,
}

/// The views a sheet shows, from the visible solids.
pub(crate) fn views(engine: &mut Engine, scene: &Scene, spec: &Spec, offsets: &BTreeMap<BodyId, DVec3>, cache: &mut Cache) -> Result<Vec<ViewData>, String> {
    let bodies: Vec<_> = scene.bodies.iter().filter(|b| b.visible).filter_map(|b| if let SceneBodyKind::Solid { h, .. } = b.kind { Some((b.id, h)) } else { None }).collect();
    if bodies.is_empty() {
        return Err("no visible solid bodies to draw".into());
    }
    let hs: Vec<_> = bodies.iter().map(|b| b.1).collect();
    let standard = [ViewKind::Front, ViewKind::Top, ViewKind::Right, ViewKind::Iso].into_iter().filter(|k| *k == ViewKind::Front || !spec.omit.contains(k));
    let mut out = Vec::new();
    for kind in standard.chain(spec.sections.iter().map(|s| ViewKind::Section(s.name))) {
        let name = kind.label();
        let ax = sheet::axes(spec, kind)?;
        let key = match kind {
            ViewKind::Iso => format!("{kind:?} {}", spec.explode),
            _ => format!("{kind:?} {ax:?}"),
        };
        if let Some(v) = cache.get(&key) {
            out.push(v.clone());
            continue;
        }
        let v = if let ViewKind::Section(_) = kind {
            let plane = Frame3 { origin: ax.eye * ax.on.dot(ax.eye), x: ax.right, y: ax.up };
            let (cut, curves) = engine.kernel().section_bodies(&hs, &plane).map_err(|e| format!("{name}: {e}"))?;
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
            let curves = engine.kernel().project_view(&set, ax.eye, ax.up).map_err(|e| format!("{name} view: {e}"))?;
            ViewData { kind, curves, cut: vec![] }
        };
        cache.insert(key, v.clone());
        out.push(v);
    }
    Ok(out)
}

/// The parts list and balloons; a balloon points at the part where the view shows it.
pub(crate) fn parts(scene: &Scene, doc: &Document, offsets: &BTreeMap<BodyId, DVec3>) -> (Vec<PartRow>, Vec<Balloon>) {
    let rows = bom(scene, doc);
    (
        rows.iter().map(|r| PartRow { item: r.item, name: r.name.clone(), material: r.material.clone(), qty: r.qty, mass_g: r.mass_g }).collect(),
        rows.iter().map(|r| Balloon { item: r.item, at: r.centroid + r.bodies.first().and_then(|b| offsets.get(b)).copied().unwrap_or_default() }).collect(),
    )
}

/// Works out what a saved drawing shows. `scene` must come from this engine.
pub fn draw(engine: &mut Engine, scene: &Scene, doc: &Document, d: &Drawing, cache: &mut Cache) -> Result<Drawn, String> {
    let offsets = if d.spec.explode != 0.0 { explode_offsets(scene, Some(doc), d.spec.explode) } else { BTreeMap::new() };
    let views = views(engine, scene, &d.spec, &offsets, cache)?;
    let mut edges = Vec::new();
    for b in scene.bodies.iter().filter(|b| b.visible) {
        let SceneBodyKind::Solid { h, .. } = b.kind else { continue };
        let names = engine.edge_names(b.id);
        let mesh = engine.kernel().tessellate(h, Quality::default()).map_err(|e| e.to_string())?;
        for (e, line) in mesh.edges {
            let Some(name) = names.get(&e) else { continue };
            let info = engine.kernel().edge_info(e).map_err(|e| e.to_string())?;
            edges.push(DrawEdge { body: b.id, name: name.clone(), info, line: line.iter().map(|p| DVec3::from(p.map(|v| v as f64))).collect() });
        }
    }
    let (parts, balloons) = if d.parts_list { parts(scene, doc, &offsets) } else { Default::default() };
    Ok(Drawn { views, edges, parts, balloons })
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
        let Some((c, n, r)) = e.info.circle else { return 0.0 };
        let same = |o: &&DrawEdge| o.body == e.body && o.info.circle.is_some_and(|(c2, n2, r2)| c.distance(c2) < 1e-6 && (r - r2).abs() < 1e-6 && n.cross(n2).length() < 1e-6);
        self.edges.iter().filter(same).map(|o| o.info.length).sum()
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

    /// A dimension as it measures the model now.
    pub fn resolve(&self, spec: &Spec, id: usize, d: &DrawingDim) -> Result<Dim, String> {
        let line = |e: &EdgeRef| {
            let e = self.find(e).ok_or("the edge it was on is gone")?;
            if e.straight() { Ok(e.ends()) } else { Err("its edge is no longer straight".to_string()) }
        };
        let shape = match &d.kind {
            DimKind::Linear { a, b, dir } => DimShape::Linear { a: self.point(a)?, b: self.point(b)?, dir: *dir },
            DimKind::Between { a, b } => {
                let ax = sheet::axes(spec, d.view)?;
                let (a, b) = (line(a)?, line(b)?);
                let (da, db) = (ax.project(a[1] - a[0]), ax.project(b[1] - b[0]));
                if da.length() < 1e-9 || db.length() < 1e-9 || da.normalize().perp_dot(db.normalize()).abs() > 1e-6 {
                    return Err("its two edges are no longer parallel".into());
                }
                // square across from the middle of one to the other
                let m = (a[0] + a[1]) / 2.0;
                let t = ax.project(m - b[0]).dot(db) / db.length_squared();
                DimShape::Linear { a: m, b: b[0] + (b[1] - b[0]) * t, dir: DimDir::Aligned }
            }
            DimKind::Round { edge, diameter } => {
                let e = self.find(edge).ok_or("the edge it was on is gone")?;
                let (centre, axis, radius) = e.info.circle.ok_or("its edge is no longer round")?;
                DimShape::Round { centre, axis, radius, diameter: *diameter }
            }
            DimKind::Angle { a, b } => DimShape::Angle { a: line(a)?, b: line(b)? },
        };
        Ok(Dim { id, view: d.view, shape, offset: DVec2::from(d.offset), prefix: d.prefix.clone(), suffix: d.suffix.clone() })
    }

    /// The finished sheet, and the dimensions that could not be drawn with why.
    pub fn page(&self, d: &Drawing) -> Result<(Page, Vec<(usize, String)>), String> {
        let mut spec = d.spec.clone();
        spec.parts = self.parts.clone();
        spec.balloons = self.balloons.clone();
        let mut faults = Vec::new();
        for (i, x) in d.dims.iter().enumerate() {
            match self.resolve(&spec, i, x) {
                Ok(x) => spec.dims.push(x),
                Err(e) => faults.push((i, e)),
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
