//! The Measure tool and the exact sizes the inspector shows. The kernel's thread works them
//! out; until it answers, nothing is shown rather than something approximate.

use super::*;
use construct_geom::{CurveKind, SurfaceKind};
use construct_model::measure::{Measured, Pick, Size};

#[derive(Default)]
pub(crate) struct MeasureUi {
    pub on: bool,
    pub picks: Vec<Pick>,
    /// What was last asked, at which state of the design.
    asked: Option<(Vec<Pick>, u64)>,
    pub number: u64,
    answer: Option<(u64, Result<Measured, String>)>,
}

#[cfg(test)]
impl MeasureUi {
    /// What came of the last question, when it has.
    pub fn answer(&self) -> Option<Result<Measured, String>> {
        (self.asked.as_ref()?.0 == self.picks).then(|| self.answer.clone().map(|a| a.1)).flatten()
    }
}

fn axis_text(d: DVec3) -> String {
    for (v, n) in [(DVec3::X, "X"), (DVec3::Y, "Y"), (DVec3::Z, "Z")] {
        if d.normalize_or_zero().dot(v).abs() > 1.0 - 1e-12 {
            return format!("along {n}");
        }
    }
    format!("along {:.4}, {:.4}, {:.4}", d.x, d.y, d.z)
}

impl App {
    /// A length in the design's unit.
    pub(super) fn len_text(&self, mm: f64) -> String {
        let u = self.doc.units;
        format!("{} {}", plain(mm / u.factor()), u.symbol())
    }
    pub(super) fn point_text(&self, p: DVec3) -> String {
        let u = self.doc.units;
        let p = p / u.factor();
        format!("{}, {}, {} {}", plain(p.x), plain(p.y), plain(p.z), u.symbol())
    }

    /// A pick as rows of name and value.
    fn size_rows(&self, s: &Size) -> Vec<(&'static str, String)> {
        let u = self.doc.units;
        let area = |a: f64| format!("{} {}²", plain(a / u.factor().powi(2)), u.symbol());
        match s {
            Size::Corner(p) => vec![("Point", self.point_text(*p))],
            Size::Edge(e) => {
                let mut v = vec![("Length", self.len_text(e.length))];
                if let Some((c, n, r)) = e.circle {
                    v.push(("Diameter", self.len_text(r * 2.0)));
                    v.push(("Radius", self.len_text(r)));
                    let turn = (e.length / r).to_degrees();
                    if turn < 359.999 {
                        v.push(("Arc", format!("{}°", plain(turn))));
                    }
                    v.push(("Centre", self.point_text(c)));
                    v.push(("Axis", axis_text(n)));
                } else if e.kind == CurveKind::Line {
                    v.push(("Direction", axis_text(e.end - e.start)));
                }
                v
            }
            Size::Face(f) => {
                let mut v = vec![("Area", format!("{}{}", construct_geom::about(f.about), area(f.area)))];
                match (f.kind, f.axis) {
                    (SurfaceKind::Plane, _) => v.push(("Faces", axis_text(f.normal))),
                    (SurfaceKind::Cylinder | SurfaceKind::Sphere, Some((c, d, r))) => {
                        v.push(("Diameter", self.len_text(r * 2.0)));
                        v.push(("Radius", self.len_text(r)));
                        v.push(if f.kind == SurfaceKind::Sphere { ("Centre", self.point_text(c)) } else { ("Axis", axis_text(d)) });
                    }
                    (_, Some((_, d, _))) => v.push(("Axis", axis_text(d))),
                    _ => {}
                }
                v
            }
            Size::Body(Some(m)) => {
                let d = m.bbox_max - m.bbox_min;
                vec![("Volume", format!("{}{} {}³", construct_geom::about(m.about), plain(m.volume / u.factor().powi(3)), u.symbol())), ("Area", format!("{}{}", construct_geom::about(m.about), area(m.area))), ("Box", format!("{} × {} × {}", plain(d.x / u.factor()), plain(d.y / u.factor()), self.len_text(d.z)))]
            }
            Size::Body(None) => vec![],
        }
    }

    /// Asks for what is picked now, if that has not been asked.
    pub(super) fn measure_pump(&mut self) {
        let picks: Vec<Pick> = if self.measuring.on {
            self.measuring.picks.clone()
        } else if matches!(self.ui_cfg.space, Space::Drawing | Space::Render) || self.dialog.is_some() || self.sketch.is_some() {
            vec![]
        } else {
            self.sel
                .iter()
                .filter_map(|s| match s {
                    Sel::Face { body, name, hint } => Some(Pick::Face(FaceRef { body: *body, name: name.clone(), hint: Some(hint.clone()) })),
                    Sel::Edge { body, name, hint } => Some(Pick::Edge(EdgeRef { body: *body, name: name.clone(), hint: Some(hint.clone()) })),
                    Sel::Vertex { edge, at } => Some(Pick::Corner(edge.clone(), *at)),
                    _ => None,
                })
                .collect()
        };
        // the scene on screen must be the one asked about
        let state = self.scene_rev;
        if self.want != self.scene_rev || self.measuring.asked.as_ref().is_some_and(|a| a.0 == picks && a.1 == state) {
            return;
        }
        self.measuring.asked = Some((picks.clone(), state));
        self.measuring.number += 1;
        self.measuring.answer = None;
        if matches!(picks.len(), 1 | 2) {
            let round = self.round_to_measure(&picks);
            self.worker.send(Job::Measure { number: self.measuring.number, doc: Box::new(self.shown_doc()), picks, round });
        }
    }

    pub(super) fn measured(&mut self, number: u64, r: Result<Measured, String>) {
        if number == self.measuring.number {
            self.measuring.answer = Some((number, r));
        }
    }

    /// The end of an edge close to the pointer.
    pub(super) fn corner_near(&self, b: &construct_model::engine::SceneBody, edge: usize, at: DVec2, size: DVec2) -> Option<DVec3> {
        let (_, line) = b.mesh.edges.get(edge)?;
        let (a, z) = (line.first()?, line.last()?);
        let (a, z) = (DVec3::from(a.map(|v| v as f64)), DVec3::from(z.map(|v| v as f64)));
        // a closed edge has no corner
        (a.distance(z) > 1e-4).then_some(())?;
        let near = |p: DVec3| self.cam.project(p, size).map(|q| DVec2::new(q.x, q.y).distance(at));
        [a, z].into_iter().filter(|p| near(*p).is_some_and(|d| d < 9.0)).min_by(|p, q| near(*p).unwrap_or(9e9).total_cmp(&near(*q).unwrap_or(9e9)))
    }

    /// A click while measuring: a corner close to the pointer, else the edge or face there.
    pub(super) fn measure_click(&mut self, hit: &Option<Hit>, at: DVec2, size: DVec2) {
        let Some(hit) = hit else { return };
        let corner = if let (Hit::Edge { body, edge, .. }, Some(s)) = (hit, &self.scene) {
            self.corner_near(&s.bodies[*body], *edge, at, size)
        } else {
            None
        };
        let pick = match (self.hit_to_sel(hit), corner) {
            (Some(Sel::Edge { body, name, hint }), Some(p)) => Pick::Corner(EdgeRef { body, name, hint: Some(hint) }, p),
            (Some(Sel::Edge { body, name, hint }), None) => Pick::Edge(EdgeRef { body, name, hint: Some(hint) }),
            (Some(Sel::Face { body, name, hint }), _) => Pick::Face(FaceRef { body, name, hint: Some(hint) }),
            _ => return,
        };
        self.measure_too(pick);
    }

    /// One more thing to measure; the third begins anew.
    pub(super) fn measure_too(&mut self, pick: Pick) {
        if self.measuring.picks.len() >= 2 {
            self.measuring.picks.clear();
        }
        self.measuring.picks.push(pick);
    }

    /// Whether the edge or face is one being measured (drawn as selected).
    pub(super) fn is_measured(&self, body: BodyId, name: &str, face: bool) -> bool {
        self.measuring.on
            && self.measuring.picks.iter().any(|p| match p {
                Pick::Face(f) => face && f.body == body && f.name == name,
                Pick::Edge(e) => !face && e.body == body && e.name == name,
                _ => false,
            })
    }

    fn measure_rows(&self) -> Option<Result<Vec<(String, Vec<(&'static str, String)>)>, String>> {
        let (_, r) = self.measuring.answer.as_ref()?;
        let m = match r {
            Ok(m) => m,
            Err(e) => return Some(Err(e.clone())),
        };
        let mut out = Vec::new();
        if m.sizes.len() == 2 {
            let mut v = Vec::new();
            if let Some((d, p, q)) = m.gap {
                v.push(("Distance", self.len_text(d)));
                let e = (q - p).abs();
                // the parts of it, when it is not along one axis
                if [e.x, e.y, e.z].iter().filter(|x| **x > 1e-9).count() > 1 {
                    v.push(("Across X, Y, Z", self.point_text(e)));
                }
            }
            if let Some(a) = m.angle {
                v.push(("Angle", format!("{}°", plain(a))));
            }
            if let Some(d) = m.centres {
                v.push(("Between centres", self.len_text(d)));
            }
            if let Some(d) = m.axes.filter(|d| m.centres.is_none_or(|c| (c - d).abs() > 1e-9)) {
                v.push(("Between axes", self.len_text(d)));
            }
            out.push(("Between the two".to_string(), v));
        }
        for (i, s) in m.sizes.iter().enumerate() {
            let what = match s {
                Size::Corner(_) => "Vertex".to_string(),
                Size::Edge(e) => match e.kind {
                    CurveKind::Line => "Straight edge".into(),
                    CurveKind::Circle => "Round edge".into(),
                    CurveKind::Other => "Curved edge".into(),
                },
                Size::Face(f) => match f.kind {
                    SurfaceKind::Plane => "Flat face".into(),
                    SurfaceKind::Freeform => "Freeform face".into(),
                    k => format!("{k:?} face"),
                },
                Size::Body(_) => "Body".into(),
            };
            out.push((if m.sizes.len() == 2 { format!("{}. {what}", i + 1) } else { what }, self.size_rows(s)));
        }
        Some(Ok(out))
    }

    /// The exact sizes of what is picked, in the panel.
    pub(super) fn measure_table(&mut self, ui: &mut egui::Ui) {
        match self.measure_rows() {
            Some(Ok(groups)) => {
                for (i, (title, rows)) in groups.into_iter().enumerate() {
                    ui.strong(title);
                    egui::Grid::new(("measured", i)).num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
                        for (k, v) in rows {
                            ui.label(RichText::new(k).weak());
                            ui.label(v);
                            ui.end_row();
                        }
                    });
                    ui.add_space(6.0);
                }
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("Not measured: {e}")).weak());
            }
            None => {}
        }
    }

    pub(super) fn measure_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Measure");
        ui.label(match self.measuring.picks.len() {
            0 => "Click a corner, edge or face.",
            1 => "Click a second one for the distance and angle between them.",
            _ => "Click again to start over.",
        });
        ui.horizontal(|ui| {
            if ui.button("Clear").clicked() {
                self.measuring.picks.clear();
            }
            if ui.button("Done").clicked() {
                self.measuring = MeasureUi { number: self.measuring.number, ..Default::default() };
            }
        });
        ui.separator();
        self.measure_table(ui);
    }

    /// The picked corners, and the shortest way between two picks, on the model.
    pub(super) fn measure_marks(&self, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        if !self.measuring.on {
            return;
        }
        let on = |p: DVec3| self.cam.project(p, size).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32));
        let yellow = Color32::from_rgb(255, 220, 60);
        for p in &self.measuring.picks {
            if let Pick::Corner(_, p) = p
                && let Some(q) = on(*p)
            {
                painter.circle_filled(q, 5.0, yellow);
            }
        }
        let Some((_, Ok(m))) = &self.measuring.answer else { return };
        if let Some((d, p, q)) = m.gap
            && let (Some(a), Some(b)) = (on(p), on(q))
        {
            painter.circle_filled(a, 3.5, yellow);
            painter.circle_filled(b, 3.5, yellow);
            painter.line_segment([a, b], egui::Stroke::new(1.5, yellow));
            let mut t = self.len_text(d);
            if d < 1e-9
                && let Some(a) = m.angle
            {
                t = format!("{}°", plain(a));
            }
            let g = painter.layout_no_wrap(t, egui::FontId::proportional(15.0), Color32::WHITE);
            let r = egui::Rect::from_center_size(a + (b - a) * 0.5 + egui::vec2(0.0, -18.0), g.size() + egui::vec2(12.0, 6.0));
            painter.rect_filled(r, 4.0, Color32::from_rgba_unmultiplied(24, 26, 32, 230));
            painter.galley(r.min + egui::vec2(6.0, 3.0), g, Color32::WHITE);
        }
    }

    /// For scripted checks.
    pub(super) fn measure_report(&self) {
        println!("measured: {:?}", self.measure_rows());
        println!("selected: {:?}", self.sel.iter().map(|s| match s { Sel::Face { name, .. } | Sel::Edge { name, .. } => name.clone(), o => format!("{o:?}") }).collect::<Vec<_>>());
    }
}

/// Six decimals at most, without trailing zeros.
fn plain(v: f64) -> String {
    let t = format!("{v:.6}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.into() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_have_no_spare_zeros() {
        assert_eq!([10.0, 0.5, 31.415926535, -0.0, 1200.0, 1e-9].map(super::plain), ["10", "0.5", "31.415927", "0", "1200", "0"]);
    }
}
