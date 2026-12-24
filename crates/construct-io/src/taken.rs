//! The annotations of the model put on the views of a sheet: each on a view that shows it
//! true, tied to edges like one made by hand, with its text where there is room. A size is
//! taken only where the sheet writes just what the annotation says.

use crate::drawing::{DrawEdge, Drawn};
use construct_drawing::{AnnotationKind, Item, Page, Spec, ViewKind};
use construct_drawing::sheet::{self, Axes, Dim, DimBox, DimDir, Placed as View};
use construct_geom::SurfaceKind;
use construct_model::callout::{Callout, Placed, Says, SizeOf};
use construct_model::drawing::{DimKind, Drawing, DrawingDim, DrawingNote, NoteAt, PointRef};
use construct_model::engine::{Engine, Scene};
use construct_model::measure::Size;
use construct_model::Document;
use glam::{DVec2, DVec3};

/// An annotation of the model, with the edges a sheet can hold on to.
#[derive(Debug, Clone)]
pub struct ModelNote {
    pub what: Callout,
    pub placed: Result<Placed, String>,
    on: Vec<Held>,
}

/// One thing it stands on.
#[derive(Debug, Clone, Default)]
struct Held {
    /// Its edges, or itself, by their places in the list of the sheet's edges.
    edges: Vec<usize>,
    /// Square out of a flat face.
    flat: Option<DVec3>,
    /// Along the axis of a round face or edge.
    axis: Option<DVec3>,
}

/// What came of putting them on a sheet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Taken {
    pub dims: usize,
    pub notes: usize,
    /// Those that were on it already.
    pub there: usize,
    /// Those that could not be put, by their place in the design's list, with why.
    pub left: Vec<(usize, String)>,
}

pub(crate) fn model_notes(engine: &mut Engine, scene: &Scene, doc: &Document, edges: &[DrawEdge]) -> Result<Vec<ModelNote>, String> {
    let mut out = Vec::new();
    for (c, p) in doc.callouts.iter().zip(&scene.callouts) {
        let mut on = Vec::new();
        for s in c.on.iter().filter(|_| p.is_ok()) {
            let mut h = Held::default();
            let names = engine.callout_edges(&s.on)?;
            let body = s.on.body();
            h.edges = (0..edges.len()).filter(|i| edges[*i].body == body && names.contains(&edges[*i].name)).collect();
            match engine.measure(&[s.on.pick()])?.sizes.first() {
                Some(Size::Face(f)) if f.kind == SurfaceKind::Plane => h.flat = f.normal.try_normalize(),
                Some(Size::Face(f)) if f.kind != SurfaceKind::Sphere => h.axis = f.axis.and_then(|a| a.1.try_normalize()),
                Some(Size::Edge(e)) => h.axis = e.circle.and_then(|c| c.1.try_normalize()),
                _ => {}
            }
            on.push(h);
        }
        out.push(ModelNote { what: c.clone(), placed: p.clone(), on });
    }
    Ok(out)
}

type Box2 = (DVec2, DVec2);

fn hit(a: &Box2, b: &Box2) -> bool {
    a.0.cmplt(b.1).all() && b.0.cmplt(a.1).all()
}

/// Whether a line goes through a box.
fn through([a, b]: [DVec2; 2], r: &Box2) -> bool {
    let d = b - a;
    let (mut from, mut to) = (0.0f64, 1.0f64);
    for i in 0..2 {
        if d[i].abs() < 1e-12 {
            if a[i] <= r.0[i] || a[i] >= r.1[i] {
                return false;
            }
        } else {
            let (s, t) = ((r.0[i] - a[i]) / d[i], (r.1[i] - a[i]) / d[i]);
            (from, to) = (from.max(s.min(t)), to.min(s.max(t)));
        }
    }
    from < to
}

fn lines(items: &[Item]) -> impl Iterator<Item = [DVec2; 2]> + '_ {
    items.iter().filter_map(|i| if let Item::Line { pts, .. } = i { Some(pts) } else { None }).flat_map(|p| p.windows(2).map(|w| [w[0], w[1]]))
}

fn texts(items: &[Item]) -> Vec<&str> {
    items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect()
}

/// A view things can be put on.
struct Sight<'a> {
    v: &'a View,
    ax: Axes,
    /// Its lines, those that are hidden apart.
    lines: [Vec<&'a [DVec2]>; 2],
    /// How near a line counts as on it: both are drawn as many short straight ones.
    near: f64,
}

impl Sight<'_> {
    /// 0 where a line is seen there, 1 where a hidden one is drawn, none where nothing is.
    fn seen(&self, p: DVec3) -> Option<u8> {
        let p = self.ax.see(p);
        let on = |l: &&[DVec2]| {
            l.windows(2).any(|w| {
                let d = w[1] - w[0];
                let t = ((p - w[0]).dot(d) / d.length_squared().max(1e-300)).clamp(0.0, 1.0);
                p.distance(w[0] + d * t) < self.near
            })
        };
        (0..2).find(|k| self.lines[*k].iter().any(|l| on(l))).map(|k| k as u8)
    }

    fn sees(&self, e: &DrawEdge) -> Option<u8> {
        [0.2, 0.5, 0.8].into_iter().map(|t| self.seen(e.along(t))).collect::<Option<Vec<_>>>()?.into_iter().max()
    }

    fn level(&self, d: DVec3) -> bool {
        d.dot(self.ax.eye).abs() < 1e-9
    }

    fn rect(&self) -> Box2 {
        (self.v.at, self.v.at + self.v.size)
    }
}

fn sights<'a>(drawn: &'a Drawn, page: &'a Page, spec: &Spec) -> Vec<Sight<'a>> {
    let mut out: Vec<Sight> = page
        .views
        .iter()
        .filter(|v| !matches!(v.kind, ViewKind::Detail(_)) && !spec.is_pictorial(v.kind))
        .filter_map(|v| {
            let ax = sheet::axes(spec, v.kind).ok().filter(|a| a.fold.is_none())?;
            let data = drawn.views.iter().find(|x| x.kind == v.kind)?;
            let hidden = spec.show_hidden && !spec.cuts(v.kind);
            let lines = [false, true].map(|h| data.curves.iter().filter(|c| c.hidden == h && (!h || hidden)).map(|c| &c.points[..]).collect());
            Some(Sight { v, ax, lines, near: 1e-3 * v.true_size().max_element() + 1e-3 })
        })
        .collect();
    let order = |k: ViewKind| match k {
        ViewKind::Front => 0,
        ViewKind::Top => 1,
        ViewKind::Right => 2,
        ViewKind::Section(_) => 4,
        _ => 3,
    };
    out.sort_by_key(|s| order(s.v.kind));
    out
}

/// Where its text could stand, from its anchor, nearest first.
fn places(kind: &DimKind, at: DVec2, u: Option<DVec2>, half: DVec2, view: Box2) -> Vec<DVec2> {
    let mut out = Vec::new();
    let (lo, hi) = view;
    match (kind, u) {
        (DimKind::Angle { .. }, _) => {
            for r in [12.0, 18.0, 25.0, 35.0, 50.0] {
                out.extend((0..16).map(|k| DVec2::from_angle(f64::from(k) * std::f64::consts::TAU / 16.0) * r));
            }
        }
        // along its line, off the view to either side
        (_, Some(u)) => {
            let n = u.perp();
            let corners = [lo, hi, DVec2::new(lo.x, hi.y), DVec2::new(hi.x, lo.y)].map(|c| (c - at).dot(n));
            let ends = [corners.iter().copied().fold(f64::MIN, f64::max), -corners.iter().copied().fold(f64::MAX, f64::min)];
            for k in 0..6 {
                for (side, end) in [1.0, -1.0].into_iter().zip(ends) {
                    // off the overall sizes, which are below and left
                    let clear = 8.0 + 7.0 * f64::from(k) + half.dot(n.abs()) - 1.5;
                    out.extend([0.0, 14.0, -14.0, 24.0, -24.0].map(|s| n * side * (end + clear) + u * s));
                }
            }
        }
        _ => {
            for k in 0..5 {
                out.extend(round(view, half, 8.0 + 7.0 * f64::from(k)).into_iter().map(|p| p - at));
            }
        }
    }
    out.sort_by(|a, b| a.length().total_cmp(&b.length()));
    out
}

/// Places all round a view, `off` from it.
fn round((lo, hi): Box2, half: DVec2, off: f64) -> Vec<DVec2> {
    let (lo, hi) = (lo - half - off, hi + half + off);
    let mut out = Vec::new();
    for i in 0..=8 {
        let p = lo + (hi - lo) * (f64::from(i) / 8.0);
        out.extend([DVec2::new(p.x, lo.y), DVec2::new(p.x, hi.y), DVec2::new(lo.x, p.y), DVec2::new(hi.x, p.y)]);
    }
    out
}

/// What is on the sheet already, and what room is left.
struct Room {
    taken: Vec<Box2>,
    lines: Vec<[DVec2; 2]>,
    views: Vec<Box2>,
    sheet: Box2,
}

impl Room {
    fn new(page: &Page) -> Room {
        let mut taken: Vec<Box2> = Vec::new();
        for i in &page.items {
            if let Item::Text { at, height, text, anchor, turn } = i {
                let w = text.chars().count() as f64 * height * 0.6;
                let x = match anchor {
                    construct_drawing::Anchor::Start => 0.0,
                    construct_drawing::Anchor::Middle => -w / 2.0,
                    construct_drawing::Anchor::End => -w,
                };
                let way = DVec2::from_angle(turn.to_radians());
                let ends = [(x, 0.0), (x + w, 0.0), (x, *height), (x + w, *height)].map(|(a, b)| *at + way * a + way.perp() * b);
                taken.push(ends.into_iter().fold((DVec2::MAX, DVec2::MIN), |b, p| (b.0.min(p), b.1.max(p))));
            }
        }
        for b in page.dims.iter().chain(&page.marks).chain(&page.balloons) {
            taken.push((b.centre - b.half, b.centre + b.half));
        }
        // what is inside a view is kept clear of with the view
        let inside = |p: DVec2| page.views.iter().any(|v| p.cmpge(v.at - 1e-6).all() && p.cmple(v.at + v.size + 1e-6).all());
        let lines = lines(&page.items).filter(|l| !(inside(l[0]) && inside(l[1]))).collect();
        Room { taken, lines, views: page.views.iter().map(|v| (v.at - 1.0, v.at + v.size + 1.0)).collect(), sheet: (DVec2::splat(12.0), page.size - 12.0) }
    }

    /// Whether there is room for these, drawn with these items: they are over nothing, and no
    /// line of them goes through a text.
    fn free(&self, all: &[Box2], items: &[Item], over_views: bool) -> bool {
        all.iter().all(|b| {
            b.0.cmpge(self.sheet.0).all()
                && b.1.cmple(self.sheet.1).all()
                && !self.taken.iter().any(|t| hit(b, t))
                && !self.lines.iter().any(|l| through(*l, b))
                && (over_views || !self.views.iter().any(|v| hit(b, v)))
        }) && !lines(items).any(|l| self.taken.iter().any(|t| through(l, t)))
    }

    fn take(&mut self, all: Vec<Box2>, items: &[Item]) {
        self.taken.extend(all);
        self.lines.extend(lines(items));
    }
}

fn boxed(b: &DimBox) -> Box2 {
    (b.centre - b.half - 1.0, b.centre + b.half + 1.0)
}

/// Whether two symbols are of one kind, whatever they say.
fn alike(a: &AnnotationKind, b: &AnnotationKind) -> bool {
    std::mem::discriminant(a) == std::mem::discriminant(b)
}

impl Drawn {
    /// Puts the model's annotations on the views of `d`, whose page is `page`. One that has a
    /// dimension of the same thing, or a symbol of its kind at the same place, is left as it is.
    pub fn take(&self, d: &mut Drawing, page: &Page) -> Taken {
        self.take_some(d, page, None)
    }

    /// Only those with these numbers, as a named view has chosen them; none: all.
    pub fn take_some(&self, d: &mut Drawing, page: &Page, only: Option<&[u32]>) -> Taken {
        let mut out = Taken::default();
        let mut room = Room::new(page);
        // with what the views need to be seen, but the sheet's own words
        let spec = Spec { dims: vec![], marks: vec![], ..d.spec.clone() };
        let sights = sights(self, page, &spec);
        for (i, n) in self.model.iter().enumerate().filter(|(_, n)| only.is_none_or(|o| o.contains(&n.what.id))) {
            let r = match &n.placed {
                Err(e) => Err(e.clone()),
                Ok(_) if n.on.iter().any(|h| h.edges.is_empty()) => Err("it has no edge on the sheet to stand on".into()),
                Ok(p) => match &n.what.says {
                    Says::Size { .. } => self.take_size(n, p, d, &spec, &sights, &mut room).map(|new| if new { out.dims += 1 } else { out.there += 1 }),
                    Says::Symbol(k) => self.take_symbol(n, p, k, d, &spec, &sights, &mut room).map(|new| if new { out.notes += 1 } else { out.there += 1 }),
                },
            };
            if let Err(e) = r {
                out.left.push((i, e));
            }
        }
        out
    }

    /// The points a distance can be measured from: on a flat face the ends of its edges, else
    /// the centres its axis goes through, or the ends of a straight edge. The better first.
    fn points(&self, h: &Held, s: &Sight) -> Vec<(u8, PointRef, DVec3)> {
        let mut out = Vec::new();
        for i in &h.edges {
            let e = &self.edges[*i];
            if h.axis.is_some() {
                if let Some(c) = e.info.circle {
                    out.push((s.sees(e).unwrap_or(2), PointRef::Centre(e.to_ref()), c.0));
                }
            } else if h.flat.is_some() || e.straight() {
                for end in [false, true] {
                    let p = e.ends()[usize::from(end)];
                    if let Some(k) = s.seen(p) {
                        out.push((k, self.end_ref(*i, end), p));
                    }
                }
            }
        }
        out.retain(|x| x.0 < 2);
        out.sort_by_key(|x| x.0);
        out.truncate(60);
        out
    }

    /// The dimensions of a sheet that say what this one does, the best first.
    fn sizes(&self, n: &ModelNote, p: &Placed, of: SizeOf, value: f64, s: &Sight) -> Vec<(u8, DimKind)> {
        let edge = |i: &usize| &self.edges[*i];
        let straight = |i: &&usize| edge(i).straight() && s.level(edge(i).info.end - edge(i).info.start);
        let dir = |i: &usize| s.ax.project(edge(i).info.end - edge(i).info.start).normalize_or_zero();
        let mut out: Vec<(u8, f64, DimKind)> = Vec::new();
        match (of, &n.on[..]) {
            (SizeOf::Diameter | SizeOf::Radius, [h]) => {
                let r = if of == SizeOf::Diameter { value / 2.0 } else { value };
                for e in h.edges.iter().map(edge) {
                    let Some((_, a, own)) = e.info.circle else { continue };
                    if (own - r).abs() < 1e-6 && a.normalize_or_zero().dot(s.ax.eye).abs() > 1.0 - 1e-9 && let Some(k) = s.sees(e) {
                        out.push((k, 0.0, DimKind::Round { edge: e.to_ref(), diameter: of == SizeOf::Diameter, jog: false }));
                    }
                }
            }
            (SizeOf::Length, [h]) => {
                for i in &h.edges {
                    let e = edge(i);
                    let Some(k) = s.sees(e) else { continue };
                    if straight(&i) {
                        out.push((k, 0.0, DimKind::Linear { a: self.end_ref(*i, false), b: self.end_ref(*i, true), dir: DimDir::Aligned, jog: false }));
                    } else if e.info.circle.is_some_and(|c| c.1.normalize_or_zero().dot(s.ax.eye).abs() > 1.0 - 1e-9) {
                        out.push((k, 0.0, DimKind::Arc { edge: e.to_ref() }));
                    }
                }
            }
            (SizeOf::Distance, [a, b]) => {
                let Some(way) = p.span.and_then(|[a, b]| (b - a).try_normalize()).filter(|w| s.level(*w)) else { return vec![] };
                let u = s.ax.project(way);
                // across or up, wherever along the two things it is taken; else straight between
                let dir2 = if u.y.abs() < 1e-9 { DimDir::Horizontal } else if u.x.abs() < 1e-9 { DimDir::Vertical } else { DimDir::Aligned };
                let to = self.points(b, s);
                for (k, ra, pa) in self.points(a, s) {
                    for (l, rb, pb) in &to {
                        let d = s.ax.project(*pb - pa);
                        let aside = d.perp_dot(u).abs();
                        if (d.dot(u).abs() - value).abs() < 1e-6 && (dir2 != DimDir::Aligned || aside < 1e-6) {
                            // of those as good, the one with its two points most level
                            out.push((k.max(*l), aside, DimKind::Linear { a: ra.clone(), b: rb.clone(), dir: dir2, jog: false }));
                        }
                    }
                }
                if dir2 == DimDir::Aligned {
                    let square = |i: &&usize| straight(i) && dir(i).dot(u).abs() < 1e-9;
                    for i in a.edges.iter().filter(square) {
                        for j in b.edges.iter().filter(square) {
                            if let (Some(k), Some(l)) = (s.sees(edge(i)), s.sees(edge(j))) {
                                out.push((k.max(l), 1.0, DimKind::Between { a: edge(i).to_ref(), b: edge(j).to_ref(), jog: false }));
                            }
                        }
                    }
                }
            }
            (SizeOf::Angle, [a, b]) => {
                // a flat face is seen as a line where it is looked at along itself
                let lines = |h: &Held| -> Vec<(u8, usize)> {
                    if h.flat.is_some_and(|n| !s.level(n)) {
                        return vec![];
                    }
                    h.edges.iter().filter(straight).filter_map(|i| Some((s.sees(edge(i))?, *i))).collect()
                };
                let to = lines(b);
                for (k, i) in lines(a) {
                    for (l, j) in &to {
                        out.push((k.max(*l), 0.0, DimKind::Angle { a: edge(&i).to_ref(), b: edge(j).to_ref() }));
                    }
                }
            }
            _ => {}
        }
        out.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        // many edges make very many pairs, and those are all alike
        out.truncate(8);
        out.into_iter().map(|x| (x.0, x.2)).collect()
    }

    fn take_size(&self, n: &ModelNote, p: &Placed, d: &mut Drawing, spec: &Spec, sights: &[Sight], room: &mut Room) -> Result<bool, String> {
        let (Says::Size { of, prefix, suffix, tolerance }, Some(value)) = (&n.what.says, p.value) else { return Err("it has no size".into()) };
        let mut all: Vec<(u8, &Sight, DimKind)> = sights.iter().flat_map(|s| self.sizes(n, p, *of, value, s).into_iter().map(move |(k, x)| (k, s, x))).collect();
        all.sort_by_key(|x| x.0);
        if all.iter().any(|(_, s, k)| d.dims.iter().any(|x| x.view == s.v.kind && x.kind == *k)) {
            return Ok(false);
        }
        let sign = match of {
            SizeOf::Diameter => "Ø",
            SizeOf::Radius => "R",
            _ => "",
        };
        let fits = matches!(of, SizeOf::Diameter | SizeOf::Distance);
        let (words, half) = sheet::size_text(spec, sign, value, *of == SizeOf::Angle, fits, prefix, suffix, tolerance, DVec2::ZERO)?;
        let words = texts(&words);
        let mut why = None;
        for over_views in [false, true] {
            for (_, s, kind) in &all {
                let mut new = DrawingDim { view: s.v.kind, kind: kind.clone(), offset: [0.0; 2], prefix: prefix.clone(), suffix: suffix.clone(), tolerance: tolerance.clone() };
                let dim = match self.resolve(spec, 0, &new) {
                    Ok(x) => Dim { label: None, ..x },
                    Err(e) => {
                        why = Some(e);
                        continue;
                    }
                };
                let first = match sheet::dimension(spec, s.v, &dim) {
                    Ok(x) => x.1,
                    Err(e) => {
                        why = Some(e);
                        continue;
                    }
                };
                // the way its line runs, where it has one
                let u = match (&dim.shape, kind) {
                    (sheet::DimShape::Linear { a, b, .. }, DimKind::Linear { dir, .. }) => match dir {
                        DimDir::Horizontal => Some(DVec2::X),
                        DimDir::Vertical => Some(DVec2::Y),
                        DimDir::Aligned => s.ax.project(*b - *a).try_normalize(),
                    },
                    (sheet::DimShape::Linear { a, b, .. }, _) => s.ax.project(*b - *a).try_normalize(),
                    _ => None,
                };
                for off in places(kind, first.anchor, u, half, s.rect()) {
                    let Ok((items, b)) = sheet::dimension(spec, s.v, &Dim { offset: off, ..dim.clone() }) else { continue };
                    if texts(&items) != words {
                        why = Some("no view shows it true".into());
                        continue;
                    }
                    let mut all = vec![boxed(&b)];
                    if let Some(u) = u {
                        // its line too, between the two arrows
                        let long = value * s.v.scale / 2.0;
                        let mid = first.anchor + u.perp() * (off.dot(u.perp()));
                        let (p, q) = (mid - u * long, mid + u * long);
                        all.push((p.min(q) - 1.5, p.max(q) + 1.5));
                    }
                    if room.free(&all, &items, over_views) {
                        room.take(all, &items);
                        new.offset = off.to_array();
                        d.dims.push(new);
                        return Ok(true);
                    }
                }
            }
        }
        Err(if all.is_empty() { "no view on the sheet shows it true".into() } else { why.unwrap_or("there is no room for it".into()) })
    }

    #[allow(clippy::too_many_arguments)]
    fn take_symbol(&self, n: &ModelNote, p: &Placed, k: &AnnotationKind, d: &mut Drawing, spec: &Spec, sights: &[Sight], room: &mut Room) -> Result<bool, String> {
        let (Some(h), Some(tip)) = (n.on.first(), p.tips.first()) else { return Err("it stands on nothing".into()) };
        let mut all: Vec<(u8, f64, &Sight, usize, f64)> = Vec::new();
        for s in sights {
            let to = s.ax.see(*tip);
            for i in &h.edges {
                let e = &self.edges[*i];
                // a flat face where it is seen as a line, a round one where it is a circle
                let good = match (h.flat, h.axis) {
                    (Some(n), _) => s.level(n),
                    (_, Some(a)) => a.dot(s.ax.eye).abs() > 1.0 - 1e-9,
                    _ => true,
                };
                let best = (1..20)
                    .map(|t| f64::from(t) / 20.0)
                    .filter_map(|t| Some((s.seen(e.along(t))?, s.ax.see(e.along(t)).distance(to), t)))
                    .min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
                if let Some((seen, far, t)) = best {
                    all.push((seen * 2 + u8::from(!good), far, s, *i, t));
                }
            }
        }
        if all.is_empty() {
            return Err("no view on the sheet shows it".into());
        }
        all.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let there = |x: &DrawingNote, s: &Sight, i: usize| matches!(&x.at, NoteAt::Edge(v, e, _) if *v == s.v.kind && e.body == self.edges[i].body && e.name == self.edges[i].name);
        if d.notes.iter().any(|x| alike(&x.kind, k) && all.iter().any(|(_, _, s, i, _)| there(x, s, *i))) {
            return Ok(false);
        }
        for over_views in [false, true] {
            for (_, _, s, i, t) in &all {
                let e = &self.edges[*i];
                let at = s.v.to_sheet(s.ax.see(e.along(*t)));
                let Ok((_, b)) = sheet::mark(spec.standard, Some(at), 0, DVec2::new(20.0, 20.0), k) else { continue };
                for off in places(&DimKind::Arc { edge: e.to_ref() }, at, None, b.half, s.rect()) {
                    let Ok((items, b)) = sheet::mark(spec.standard, Some(at), 0, off, k) else { continue };
                    let own = boxed(&b);
                    if room.free(&[own], &items, over_views) {
                        room.take(vec![own], &items);
                        d.notes.push(DrawingNote { at: NoteAt::Edge(s.v.kind, e.to_ref(), *t), offset: off.to_array(), kind: k.clone() });
                        return Ok(true);
                    }
                }
            }
        }
        Err("there is no room for it".into())
    }
}
