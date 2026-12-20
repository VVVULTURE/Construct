//! Select by Boundary: the bodies inside, across or outside a box, cylinder or sphere round
//! a body that is clicked.

use super::*;
use construct_geom::BodyMesh;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Shape {
    #[default]
    Box,
    /// Along X.
    Cylinder,
    Sphere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Inside,
    Partly,
    Outside,
}

/// A shape about the origin: half its sides for a box; for a cylinder half its length, then
/// its radius; for a sphere its radius.
#[derive(Debug, Clone, Copy)]
pub struct Bound {
    pub shape: Shape,
    pub half: DVec3,
}

/// How far the origin is from a flat convex outline.
fn away(poly: &[DVec3]) -> f64 {
    let n = poly.len();
    let sides = (0..n).map(|i| {
        let (a, d) = (poly[i], poly[(i + 1) % n] - poly[i]);
        let t = if d.length_squared() > 0.0 { (-a.dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        (a + d * t).length()
    });
    let rim = sides.fold(f64::INFINITY, f64::min);
    let up = (1..n.saturating_sub(1)).map(|i| (poly[i] - poly[0]).cross(poly[i + 1] - poly[0])).sum::<DVec3>().normalize_or_zero();
    let foot = up * up.dot(poly.first().copied().unwrap_or(DVec3::INFINITY));
    let within = up != DVec3::ZERO && (0..n).all(|i| (poly[(i + 1) % n] - poly[i]).cross(foot - poly[i]).dot(up) >= 0.0);
    if within { foot.length().min(rim) } else { rim }
}

/// The part of a flat convex outline between `-h` and `h` along an axis.
fn between(mut poly: Vec<DVec3>, axis: usize, h: f64) -> Vec<DVec3> {
    for s in [1.0, -1.0] {
        let d = |p: &DVec3| h - s * p[axis];
        let mut out = Vec::with_capacity(poly.len() + 1);
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let (da, db) = (d(&a), d(&b));
            if da >= 0.0 {
                out.push(a);
            }
            if da * db < 0.0 {
                out.push(a + (b - a) * (da / (da - db)));
            }
        }
        poly = out;
    }
    poly
}

impl Bound {
    fn grown(&self, by: f64) -> Bound {
        Bound { shape: self.shape, half: (self.half + by).max(DVec3::ZERO) }
    }

    fn holds(&self, p: DVec3) -> bool {
        let h = self.half;
        match self.shape {
            Shape::Box => p.abs().cmple(h).all(),
            Shape::Cylinder => p.x.abs() <= h.x && p.y.hypot(p.z) <= h.y,
            Shape::Sphere => p.length() <= h.x,
        }
    }

    fn meets(&self, t: [DVec3; 3]) -> bool {
        let h = self.half;
        match self.shape {
            Shape::Box => !(0..3).fold(t.to_vec(), |p, i| between(p, i, h[i])).is_empty(),
            Shape::Cylinder => {
                let p: Vec<DVec3> = between(t.to_vec(), 0, h.x).into_iter().map(|q| q.with_x(0.0)).collect();
                !p.is_empty() && away(&p) <= h.y
            }
            Shape::Sphere => away(&t) <= h.x,
        }
    }

    /// Where a body lies, from its display mesh, with the shape about `centre`. `full` for
    /// one that has an inside: the shape may lie wholly in its material.
    pub fn place(&self, m: &BodyMesh, centre: DVec3, full: bool) -> Place {
        let at: Vec<DVec3> = m.positions.iter().map(|p| DVec3::from(p.map(f64::from)) - centre).collect();
        // the mesh holds single-precision numbers: what just reaches the shape is inside it,
        // and what just touches it from outside is not
        let slack = 1e-4 + 1e-6 * (self.half.max_element() + centre.abs().max_element());
        if at.is_empty() {
            return Place::Outside;
        }
        let wide = self.grown(slack);
        if at.iter().all(|p| wide.holds(*p)) {
            return Place::Inside;
        }
        let tris = || m.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]].map(|k| at[k as usize]));
        let small = self.grown(-slack);
        // an odd way out of the middle crosses the skin an odd number of times from inside
        let way = DVec3::new(0.5313, 0.2971, 0.7934).normalize();
        let round = || full && tris().filter(|t| pick::ray_tri(DVec3::ZERO, way, t[0], t[1], t[2]).is_some()).count() % 2 == 1;
        if tris().any(|t| small.meets(t)) || round() { Place::Partly } else { Place::Outside }
    }
}

/// The open Select by Boundary window.
pub struct Boundary {
    body: Option<BodyId>,
    shape: Shape,
    outside: bool,
    crossed: bool,
    /// Box sides along X, Y and Z (the first is also a cylinder's length), and a radius.
    size: [String; 4],
    before: Vec<Sel>,
    /// What the selection was last worked out from.
    from: Option<(u64, String)>,
    wrong: Option<String>,
}

fn middle(b: &SceneBody) -> DVec3 {
    if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind {
        return m.centroid;
    }
    let p = |k: u32| DVec3::from(b.mesh.positions[k as usize].map(f64::from));
    let (sum, area) = b.mesh.indices.chunks_exact(3).fold((DVec3::ZERO, 0.0), |(s, a), t| {
        let (x, y, z) = (p(t[0]), p(t[1]), p(t[2]));
        let w = (y - x).cross(z - x).length();
        (s + (x + y + z) / 3.0 * w, a + w)
    });
    if area > 0.0 { sum / area } else { DVec3::ZERO }
}

impl App {
    pub(super) fn open_boundary(&mut self) {
        let body = self.sel_bodies().first().copied();
        self.select.boundary = Some(Boundary { body: None, shape: Shape::Box, outside: false, crossed: false, size: Default::default(), before: self.sel.clone(), from: None, wrong: None });
        if let Some(b) = body {
            self.bound_on(b);
        }
    }

    /// Puts the shape round a body, just large enough to hold it.
    fn bound_on(&mut self, id: BodyId) {
        let Some((c, m)) = self.scene.as_ref().and_then(|s| s.body(id)).map(|b| (middle(b), b.mesh.clone())) else { return };
        let Some(bd) = &mut self.select.boundary else { return };
        let off = || m.positions.iter().map(|p| DVec3::from(p.map(f64::from)) - c);
        let far = off().fold(DVec3::ZERO, |a, p| a.max(p.abs()));
        let text = |v: f64| format!("{} mm", (v - 1e-4).ceil().max(1.0));
        bd.size = [text(2.0 * far.x), text(2.0 * far.y), text(2.0 * far.z), text(off().map(|p| p.length()).fold(0.0, f64::max))];
        (bd.body, bd.from) = (Some(id), None);
    }

    /// A click on a body while the window is open puts the shape round that body.
    pub(super) fn bound_click(&mut self, hit: &Option<Hit>) {
        if let Some(Sel::Face { body, .. } | Sel::Edge { body, .. }) = hit.as_ref().and_then(|h| self.hit_to_sel(h)) {
            self.bound_on(body);
        }
    }

    fn bound(&self) -> Result<Option<(DVec3, Bound)>, String> {
        let (Some(s), Some(bd)) = (&self.scene, &self.select.boundary) else { return Ok(None) };
        let Some(b) = bd.body.and_then(|b| s.body(b)) else { return Ok(None) };
        let len = |i: usize| match s.params.eval_field(&bd.size[i], construct_params::Dim::LENGTH) {
            Ok(v) if v > 0.0 => Ok(v),
            Ok(_) => Err("A size has to be more than 0.".to_string()),
            Err(e) => Err(e.to_string()),
        };
        let half = match bd.shape {
            Shape::Box => DVec3::new(len(0)?, len(1)?, len(2)?) / 2.0,
            Shape::Cylinder => DVec3::new(len(0)? / 2.0, len(3)?, len(3)?),
            Shape::Sphere => DVec3::splat(len(3)?),
        };
        Ok(Some((middle(b), Bound { shape: bd.shape, half })))
    }

    /// Selects anew when something about the shape or the design has changed.
    fn bound_select(&mut self) {
        let Some(bd) = &self.select.boundary else { return };
        let key = (self.scene_rev, format!("{:?} {:?} {} {} {:?} {}", bd.body, bd.shape, bd.outside, bd.crossed, bd.size, self.ui_cfg.sel_priority));
        if bd.from.as_ref() == Some(&key) {
            return;
        }
        let (outside, crossed, asked) = (bd.outside, bd.crossed, self.bound());
        let mut sel = vec![];
        if let (Ok(Some((c, b))), Some(s)) = (&asked, &self.scene) {
            let at: Vec<(BodyId, Place)> = s.bodies.iter().filter(|b| b.visible).map(|x| (x.id, b.place(&x.mesh, *c, !matches!(x.kind, SceneBodyKind::Sheet { .. })))).collect();
            let want = if outside { Place::Outside } else { Place::Inside };
            let caught: Vec<BodyId> = at.iter().filter(|x| x.1 == want || (crossed && x.1 == Place::Partly)).map(|x| x.0).collect();
            let caught = if self.ui_cfg.sel_priority == select::COMPONENT {
                // one with bodies on both sides is itself across the boundary
                select::by_component(&self.doc.components, &|b| at.iter().any(|x| x.0 == b), &caught, false)
                    .into_iter()
                    .chain(crossed.then(|| {
                        let cut: Vec<BodyId> = at.iter().map(|x| x.0).filter(|b| {
                            let of: Vec<Place> = self.doc.rigid_group(*b).iter().filter_map(|g| at.iter().find(|x| x.0 == *g)).map(|x| x.1).collect();
                            self.doc.component_of(*b).is_some() && of.iter().any(|p| *p != Place::Inside) && of.iter().any(|p| *p != Place::Outside)
                        }).collect();
                        cut
                    }).into_iter().flatten())
                    .fold(vec![], |mut v, b| {
                        if !v.contains(&b) {
                            v.push(b);
                        }
                        v
                    })
            } else {
                caught
            };
            sel = caught.into_iter().map(Sel::Body).collect();
        }
        self.sel = sel;
        if let Some(bd) = &mut self.select.boundary {
            (bd.wrong, bd.from) = (asked.err(), Some(key));
        }
    }

    pub(super) fn close_boundary(&mut self, keep: bool) {
        if let Some(b) = self.select.boundary.take() {
            if keep {
                self.say_selected();
            } else {
                self.sel = b.before;
            }
        }
    }

    pub(super) fn boundary_window(&mut self, ctx: &egui::Context) {
        if self.select.boundary.is_none() {
            return;
        }
        if self.dialog.is_some() || self.sketch.is_some() {
            return self.close_boundary(false);
        }
        self.bound_select();
        let named = self.select.boundary.as_ref().and_then(|b| b.body).and_then(|b| Some(self.scene.as_ref()?.body(b)?.name.clone()));
        let found = self.sel.len();
        let Some(bd) = &mut self.select.boundary else { return };
        let (mut open, mut keep, mut drop, mut marks) = (true, false, false, Vec::new());
        // beside the model and under the view cube, not over what is to be clicked
        let at = self.viewport_rect.right_top() + egui::vec2(-350.0, 130.0);
        egui::Window::new("Select By Boundary").default_pos(at).collapsible(false).resizable(false).open(&mut open).show(ctx, |ui| {
            let mut row = |r: egui::Response, key: &str| {
                marks.push((format!("bound-{key}"), r.rect));
                r
            };
            match &named {
                Some(n) => ui.label(format!("Round the middle of {n}")).on_hover_text("Click another body to put it there"),
                None => ui.colored_label(Color32::from_rgb(255, 220, 120), "Click the body to put the boundary round"),
            };
            ui.horizontal(|ui| {
                for (s, key, t) in [(Shape::Box, "box", "Box"), (Shape::Cylinder, "cylinder", "Cylinder"), (Shape::Sphere, "sphere", "Sphere")] {
                    row(ui.selectable_value(&mut bd.shape, s, t), key);
                }
            });
            ui.horizontal(|ui| {
                row(ui.radio_value(&mut bd.outside, false, "Inside"), "inside");
                row(ui.radio_value(&mut bd.outside, true, "Outside"), "outside");
            });
            row(ui.checkbox(&mut bd.crossed, "Intersected").on_hover_text("Also what lies partly inside"), "crossed");
            let fields: &[(usize, &str, &str)] = match bd.shape {
                Shape::Box => &[(0, "X", "x"), (1, "Y", "y"), (2, "Z", "z")],
                Shape::Cylinder => &[(0, "Length along X", "x"), (3, "Radius", "radius")],
                Shape::Sphere => &[(3, "Radius", "radius")],
            };
            egui::Grid::new("bound-size").num_columns(2).show(ui, |ui| {
                for (i, label, key) in fields {
                    ui.label(*label);
                    row(ui.add(egui::TextEdit::singleline(&mut bd.size[*i]).desired_width(110.0)), key);
                    ui.end_row();
                }
            });
            match &bd.wrong {
                Some(e) => ui.colored_label(Color32::from_rgb(255, 110, 90), e),
                None => ui.label(format!("{found} {} selected", if found == 1 { "body" } else { "bodies" })),
            };
            ui.separator();
            ui.horizontal(|ui| {
                keep = row(ui.add_enabled(named.is_some() && bd.wrong.is_none(), egui::Button::new("OK")), "ok").clicked();
                drop = row(ui.button("Cancel"), "cancel").clicked();
            });
        });
        self.mark_handles(marks);
        if keep {
            self.bound_select();
            self.close_boundary(true);
        } else if drop || !open {
            self.close_boundary(false);
        }
    }

    /// The shape in the view, with arrows that size it.
    pub(super) fn boundary_canvas(&mut self, ui: &mut egui::Ui, painter: &egui::Painter, rect: egui::Rect, size: DVec2) {
        let Ok(Some((c, b))) = self.bound() else { return };
        let h = b.half;
        let ring = |u: DVec3, v: DVec3, o: DVec3| (0..=64).map(|i| f64::from(i) / 64.0 * std::f64::consts::TAU).map(|a| c + o + u * a.cos() + v * a.sin()).collect::<Vec<_>>();
        let (x, y, z) = (DVec3::X * h.x, DVec3::Y * h.y, DVec3::Z * h.z);
        let lines: Vec<Vec<DVec3>> = match b.shape {
            Shape::Box => [-1.0, 1.0]
                .into_iter()
                .flat_map(|s| [-1.0, 1.0].map(|t| (s, t)))
                .flat_map(|(s, t)| [(x, y * s + z * t), (y, x * s + z * t), (z, x * s + y * t)])
                .map(|(d, o)| vec![c + o - d, c + o + d])
                .collect(),
            Shape::Cylinder => [ring(y, z, -x), ring(y, z, x)].into_iter().chain([y, -y, z, -z].map(|o| vec![c + o - x, c + o + x])).collect(),
            Shape::Sphere => vec![ring(x, y, DVec3::ZERO), ring(y, z, DVec3::ZERO), ring(x, z, DVec3::ZERO)],
        };
        for l in lines {
            let at: Vec<egui::Pos2> = l.iter().filter_map(|p| self.cam.project(*p, size)).map(|q| rect.min + egui::vec2(q.x as f32, q.y as f32)).collect();
            if at.len() == l.len() {
                painter.add(egui::Shape::line(at, egui::Stroke::new(1.5, Color32::from_rgb(110, 200, 255))));
            }
        }
        let grips: &[(usize, DVec3, f64, f64)] = match b.shape {
            Shape::Box => &[(0, DVec3::X, h.x, 2.0), (1, DVec3::Y, h.y, 2.0), (2, DVec3::Z, h.z, 2.0)],
            Shape::Cylinder => &[(0, DVec3::X, h.x, 2.0), (3, DVec3::Z, h.y, 1.0)],
            Shape::Sphere => &[(3, DVec3::Z, h.x, 1.0)],
        };
        for (i, dir, half, times) in grips {
            let col = [Color32::from_rgb(235, 90, 90), Color32::from_rgb(100, 205, 110), Color32::from_rgb(95, 150, 255), Color32::from_rgb(255, 170, 60)][*i];
            if let Some(v) = self.scaled_handle(ui, painter, rect, size, &format!("bound-grip-{i}"), c + *dir * *half, *dir, *half, col, false, *times)
                && let Some(bd) = &mut self.select.boundary
            {
                bd.size[*i] = format!("{} mm", fmt_step(v.max(0.1) * times));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(lo: [f32; 3], side: f32) -> BodyMesh {
        let positions: Vec<[f32; 3]> = (0..8).map(|i| [0, 1, 2].map(|k| lo[k] + if i >> k & 1 == 1 { side } else { 0.0 })).collect();
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        BodyMesh { normals: vec![[0.0, 0.0, 1.0]; 8], positions, indices: quads.iter().flat_map(|q: &[u32; 4]| [q[0], q[1], q[2], q[0], q[2], q[3]]).collect(), ..Default::default() }
    }

    fn at(shape: Shape, half: [f64; 3], m: &BodyMesh) -> Place {
        Bound { shape, half: half.into() }.place(m, DVec3::new(100.0, 0.0, 0.0), true)
    }

    #[test]
    fn what_lies_in_across_and_outside() {
        use Place::*;
        use Shape::*;
        // a 10 mm cube with its near corner 3, 4 and 0 from the middle
        let m = cube([103.0, 4.0, 0.0], 10.0);
        // a box that just holds it, one a little smaller, one that just touches it
        assert_eq!(at(Box, [13.0, 14.0, 10.0], &m), Inside);
        assert_eq!(at(Box, [13.0, 13.9, 10.0], &m), Partly);
        assert_eq!(at(Box, [3.0, 20.0, 20.0], &m), Outside);
        assert_eq!(at(Box, [3.1, 4.1, 1.0], &m), Partly);
        // the near edge is 5 from the middle, the far corner sqrt(13^2 + 14^2 + 10^2)
        assert_eq!(at(Sphere, [4.99, 0.0, 0.0], &m), Outside);
        assert_eq!(at(Sphere, [5.01, 0.0, 0.0], &m), Partly);
        let far = (169.0f64 + 196.0 + 100.0).sqrt();
        assert_eq!(at(Sphere, [far - 0.01, 0.0, 0.0], &m), Partly);
        assert_eq!(at(Sphere, [far + 1e-9, 0.0, 0.0], &m), Inside);
        // along X it is 3 to 13 away, and 4 to sqrt(14^2 + 10^2) from the axis
        assert_eq!(at(Cylinder, [2.9, 50.0, 50.0], &m), Outside);
        assert_eq!(at(Cylinder, [50.0, 3.99, 3.99], &m), Outside);
        assert_eq!(at(Cylinder, [50.0, 4.01, 4.01], &m), Partly);
        assert_eq!(at(Cylinder, [13.0, 296f64.sqrt() + 1e-9, 18.0], &m), Inside);
        assert_eq!(at(Cylinder, [12.9, 18.0, 18.0], &m), Partly);
        // a face across the shape with no corner or edge near it
        let wall = cube([101.0, -500.0, -500.0], 1000.0);
        for s in [Box, Cylinder, Sphere] {
            assert_eq!(at(s, [2.0; 3], &wall), Partly, "{s:?}");
            assert_eq!(at(s, [0.9; 3], &wall), Outside, "{s:?}");
        }
        // the shape wholly inside the material; an open skin has none
        let round = cube([-400.0, -500.0, -500.0], 1000.0);
        assert_eq!(at(Sphere, [5.0; 3], &round), Partly);
        assert_eq!(Bound { shape: Sphere, half: DVec3::splat(5.0) }.place(&round, DVec3::new(100.0, 0.0, 0.0), false), Outside);
    }
}
