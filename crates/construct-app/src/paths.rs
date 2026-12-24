//! Paths, guides, rails and centrelines picked by clicking a curve: what is joined to it at its
//! ends comes along.

use super::*;
use construct_sketch::Sketch2d;

/// What the open dialog asks a path for, by the number in [`Field::Curves`].
pub(super) const PATH: u8 = 0;
pub(super) const GUIDE: u8 = 1;
pub(super) const RAILS: u8 = 2;
pub(super) const CENTRE: u8 = 3;

/// A curve and all that is joined to it end to end, as a path; the curve alone where the others
/// branch. None listed stands for all of the sketch's.
fn joined(s: &Sketch2d, curve: u32) -> Vec<u32> {
    let ends = |id: u32| -> Vec<[f64; 2]> { s.curve(id).and_then(|c| c.geom.ends()).map(|(a, b)| [a, b].into_iter().filter_map(|p| s.pos(p)).collect()).unwrap_or_default() };
    let mut got = vec![curve];
    let mut k = 0;
    while k < got.len() {
        let here = ends(got[k]);
        for c in s.curves.iter().filter(|c| !c.construction) {
            if !got.contains(&c.id) && ends(c.id).iter().any(|p| here.iter().any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-6)) {
                got.push(c.id);
            }
        }
        k += 1;
    }
    if s.chain(&got).is_err() {
        got = vec![curve];
    }
    got.sort_unstable();
    let mut all: Vec<u32> = s.curves.iter().filter(|c| !c.construction).map(|c| c.id).collect();
    all.sort_unstable();
    if got == all { vec![] } else { got }
}

impl App {
    /// The curve of a sketch under a place in the view, for a dialog that asks for a path.
    pub(super) fn path_curve(&self, px: DVec2) -> Option<(FeatureId, u32)> {
        let d = self.dialog.as_ref().filter(|d| matches!(d.field, Field::Curves(_)))?;
        let upto = d.edit.and_then(|e| self.doc.index_of(e)).unwrap_or(usize::MAX);
        let skip = |f: FeatureId| self.doc.hidden_sketches.contains(&f) || self.doc.index_of(f).is_none_or(|i| i >= upto);
        let want = pick::SketchWant { points: false, lines: true, all_curves: true };
        match pick::pick_sketch_part(self.scene.as_ref()?, &self.cam, px, self.viewport_size, 8.0, &skip, want)? {
            (sketch, Err(curve), _) => Some((sketch, curve)),
            _ => None,
        }
    }

    /// A click while a dialog asks for a path.
    pub(super) fn pick_path(&mut self, px: DVec2) {
        let Some((sketch, curve)) = self.path_curve(px) else { return };
        let Some(s) = self.scene.as_ref().and_then(|s| s.sketches.get(&sketch)) else { return };
        let path = PathRef { sketch, curves: joined(&s.sketch, curve) };
        let Some(d) = &mut self.dialog else { return };
        let on = |at: &mut Option<PathRef>| *at = Some(path.clone()).filter(|p| at.as_ref() != Some(p));
        match (&mut d.kind, d.field) {
            (FeatureKind::Sweep { path: at, .. } | FeatureKind::Pipe { path: at, .. }, Field::Curves(PATH)) => *at = path,
            (FeatureKind::Sweep { way, .. }, Field::Curves(GUIDE)) => on(&mut way.guide),
            (FeatureKind::Loft { way, .. }, Field::Curves(CENTRE)) => on(&mut way.centre),
            // clicked again it is taken out
            (FeatureKind::Loft { way, .. }, Field::Curves(RAILS)) => match way.rails.iter().position(|r| *r == path) {
                Some(i) => drop(way.rails.remove(i)),
                None => way.rails.push(path),
            },
            _ => return,
        }
        self.sel.clear();
        self.want += 1;
    }

    /// The curves of the open dialog's paths.
    pub(super) fn path_parts(&self) -> Vec<Sel> {
        let (Some(d), Some(sc)) = (&self.dialog, &self.scene) else { return vec![] };
        let all: Vec<&PathRef> = match &d.kind {
            FeatureKind::Sweep { path, way, .. } => [path].into_iter().chain(&way.guide).collect(),
            FeatureKind::Pipe { path, .. } => vec![path],
            FeatureKind::Loft { way, .. } => way.rails.iter().chain(&way.centre).collect(),
            _ => vec![],
        };
        let curves = |p: &PathRef| -> Vec<u32> {
            if !p.curves.is_empty() {
                return p.curves.clone();
            }
            sc.sketches.get(&p.sketch).map(|s| s.sketch.curves.iter().filter(|c| !c.construction).map(|c| c.id).collect()).unwrap_or_default()
        };
        all.into_iter().flat_map(|p| curves(p).into_iter().map(|c| Sel::Sketched { sketch: p.sketch, part: Part::Curve(c) })).collect()
    }
}

pub(super) fn path_name(doc: &Document, p: &PathRef) -> String {
    let of = doc.feature(p.sketch).map_or("?", |f| f.name.as_str());
    if p.curves.is_empty() { of.to_string() } else { format!("{} curve{} of {of}", p.curves.len(), if p.curves.len() == 1 { "" } else { "s" }) }
}

/// The part of the Sweep dialog that says how the profile is carried.
pub(super) fn sweep_ui(doc: &Document, sc: Option<&Scene>, ui: &mut egui::Ui, way: &mut SweepWay, field: &mut Field, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    changed |= one_path_ui(doc, ui, "Guide", GUIDE, &mut way.guide, field, marks);
    if way.guide.is_some() {
        changed |= ui.checkbox(&mut way.grow, "Grows with the distance to the guide").changed();
    } else {
        let r = ui.checkbox(&mut way.parallel, "Keep its direction").on_hover_text("the profile stays as it stands instead of square to the path");
        marks.push(("sweep-parallel".into(), r.rect));
        changed |= r.changed();
    }
    for (label, tip, text, dim, off, on) in [
        ("Twist", "turned by this from the start of the path to its end", &mut way.twist, construct_params::Dim::ANGLE, "0 deg", !way.parallel),
        ("Size at the end", "of what it is at the start: 0.5 is half as large", &mut way.scale, construct_params::Dim::NONE, "1", !way.parallel && !way.grow),
        ("Distance along the path", "blank: all of it", &mut way.distance, construct_params::Dim::LENGTH, "all of it", true),
    ] {
        if on {
            changed |= blank_field(ui, label, tip, text, sc, dim, off, marks);
        } else if !text.is_empty() {
            text.clear();
            changed = true;
        }
    }
    changed
}

/// The part of the Loft dialog that says how it runs between its profiles.
pub(super) fn loft_ui(doc: &Document, sc: Option<&Scene>, ui: &mut egui::Ui, way: &mut LoftWay, ruled: bool, field: &mut Field, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    if !ruled {
        ui.horizontal(|ui| {
            let r = ui.selectable_label(*field == Field::Curves(RAILS), if way.rails.is_empty() { "Rails: none".into() } else { format!("Rails: {}", way.rails.len()) }).on_hover_text("click, then click curves in the view that cross the outline of every profile; again takes one out");
            marks.push(("loft-rails".into(), r.rect));
            if r.clicked() {
                *field = Field::Curves(RAILS);
            }
            if !way.rails.is_empty() && ui.small_button("×").on_hover_text("no rails").clicked() {
                way.rails.clear();
                changed = true;
            }
        });
        changed |= one_path_ui(doc, ui, "Centreline", CENTRE, &mut way.centre, field, marks);
    }
    let r = ui.checkbox(&mut way.closed, "Close: from the last profile back to the first");
    marks.push(("loft-closed".into(), r.rect));
    changed |= r.changed();
    if !ruled && !way.closed && way.rails.is_empty() && way.centre.is_none() {
        for (k, label) in ["Start", "End"].into_iter().enumerate() {
            let end = &mut way.ends[k];
            ui.horizontal(|ui| {
                ui.label(label);
                let mut square = end.is_some();
                for (v, l, tip) in [(false, "Free", "as the other profiles make it"), (true, "Square", "leaves the profile square to its plane")] {
                    let r = ui.selectable_label(square == v, l).on_hover_text(tip);
                    marks.push((format!("loft-{}-{}", label.to_lowercase(), l.to_lowercase()), r.rect));
                    if r.clicked() && square != v {
                        square = v;
                        *end = v.then(|| "1".into());
                        changed = true;
                    }
                }
            });
            if let Some(w) = end {
                changed |= expr_field(ui, "Weight", w, sc, construct_params::Dim::NONE);
            }
        }
    }
    // what no longer goes together goes
    if ruled && *way != (LoftWay { closed: way.closed, ..Default::default() }) {
        *way = LoftWay { closed: way.closed, ..Default::default() };
        changed = true;
    }
    if (way.closed || !way.rails.is_empty() || way.centre.is_some()) && way.ends != [None, None] {
        way.ends = [None, None];
        changed = true;
    }
    changed
}

fn one_path_ui(doc: &Document, ui: &mut egui::Ui, label: &str, n: u8, at: &mut Option<PathRef>, field: &mut Field, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let r = ui.selectable_label(*field == Field::Curves(n), format!("{label}: {}", at.as_ref().map_or("none".into(), |p| path_name(doc, p)))).on_hover_text("click, then click a curve in the view");
        marks.push((format!("path-{}", label.to_lowercase()), r.rect));
        if r.clicked() {
            *field = Field::Curves(n);
        }
        if at.is_some() && ui.small_button("×").on_hover_text("none").clicked() {
            *at = None;
            changed = true;
        }
    });
    changed
}

/// A field that may be left blank, which stands for what is written in grey.
#[allow(clippy::too_many_arguments)]
fn blank_field(ui: &mut egui::Ui, label: &str, tip: &str, text: &mut String, sc: Option<&Scene>, dim: construct_params::Dim, off: &str, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(label).on_hover_text(tip);
        let r = ui.add(egui::TextEdit::singleline(text).hint_text(off).desired_width(90.0)).on_hover_text(tip);
        marks.push((format!("sweep-{}", label.split(' ').next().unwrap_or_default().to_lowercase()), r.rect));
        changed = r.changed();
        if !text.trim().is_empty()
            && let Some(Err(e)) = sc.map(|s| s.params.eval_field(text, dim))
        {
            ui.colored_label(Color32::from_rgb(255, 110, 90), e.to_string());
        }
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_takes_what_is_joined() {
        let mut s = Sketch2d::default();
        let (a, ..) = s.add_line_xy([0.0, 0.0], [10.0, 0.0]);
        let (b, ..) = s.add_line_xy([10.0, 0.0], [10.0, 10.0]);
        assert!(joined(&s, a).is_empty(), "all there is");
        let (c, _) = s.add_circle([50.0, 0.0], 3.0);
        assert_eq!((joined(&s, b), joined(&s, c)), (vec![a, b], vec![c]));
        // three at one place are no path
        let (d, ..) = s.add_line_xy([10.0, 0.0], [20.0, 0.0]);
        assert_eq!((joined(&s, a), joined(&s, d)), (vec![a], vec![d]));
    }
}
