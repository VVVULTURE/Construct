//! Named Views: the folder in the browser with the views kept in the design.

use super::*;
use construct_model::views::{NamedView, free_name};

/// This camera as a design keeps it.
pub(super) fn kept(cam: &Camera, name: String) -> NamedView {
    // turning round and round counts on
    let azimuth = (cam.yaw.to_degrees() + 180.0).rem_euclid(360.0) - 180.0;
    NamedView { name, target: cam.target, azimuth, elevation: cam.pitch.to_degrees(), distance: cam.distance, orthographic: cam.ortho, focal: focal_length_mm(cam.fov_y), shows: None }
}

/// The camera of a view. Straight up and down it stands as near to that as the program's own.
pub(super) fn camera(v: &NamedView) -> Camera {
    let mut c = Camera { target: v.target, distance: v.distance, yaw: v.azimuth.to_radians(), pitch: v.elevation.to_radians(), ortho: v.orthographic, fov_y: fov_for_focal_length(v.focal) };
    c.orbit(0.0, 0.0);
    c
}

/// Whether the view shown is this one, but for rounding.
fn is_shown(cam: &Camera, v: &NamedView) -> bool {
    let c = camera(v);
    let near = 1e-6 * c.distance;
    cam.ortho == c.ortho && cam.target.distance(c.target) < near && cam.eye().distance(c.eye()) < near && (cam.fov_y - c.fov_y).abs() < 1e-6
}

impl App {
    pub(super) fn views_folder(&mut self, ui: &mut egui::Ui) {
        let all = self.doc.named_views.clone();
        let running = self.raytrace.session.as_ref().is_some_and(|s| s.running);
        let (mut marks, mut change, mut go) = (Vec::new(), None, None);
        let head = egui::CollapsingHeader::new(format!("Named Views ({})", all.len())).id_salt("Named Views").default_open(false).show(ui, |ui| {
            for (i, v) in all.iter().enumerate() {
                ui.horizontal(|ui| {
                    small_icon(ui, "capture");
                    if let Some((of, text)) = &mut self.view_naming
                        && *of == v.name
                    {
                        let r = ui.add(egui::TextEdit::singleline(text).desired_width(120.0));
                        marks.push(("name-view".into(), r.rect));
                        if r.lost_focus() {
                            let new = text.trim().to_string();
                            if !ui.input(|i| i.key_pressed(egui::Key::Escape)) && !new.is_empty() && new != v.name {
                                let mut all = all.clone();
                                all[i].name = new;
                                change = Some(all);
                            }
                            self.view_naming = None;
                        } else {
                            r.request_focus();
                        }
                        return;
                    }
                    let r = ui.add_enabled(!running, egui::Button::selectable(is_shown(&self.cam, v) && self.callouts_chosen() == v.shows.as_ref().map(|s| self.doc.callouts.iter().map(|c| c.id).filter(|id| s.contains(id)).collect()), &v.name)).on_hover_text("click to go to it · right-click for more").on_disabled_hover_text("a running render holds the view: stop it first");
                    marks.push((format!("view-{}", v.name), r.rect));
                    if r.clicked() {
                        go = Some(i);
                    }
                    r.context_menu(|ui| {
                        for (k, l) in [("update", "Update to the current view"), ("rename", "Rename"), ("delete", "Delete")] {
                            let r = ui.button(l);
                            marks.push((format!("{k}-view"), r.rect));
                            if r.clicked() {
                                let mut all = all.clone();
                                match k {
                                    "update" => all[i] = NamedView { shows: self.callouts_chosen(), ..kept(&self.cam, v.name.clone()) },
                                    "rename" => self.view_naming = Some((v.name.clone(), v.name.clone())),
                                    _ => drop(all.remove(i)),
                                }
                                change = (k != "rename").then_some(all);
                                ui.close();
                            }
                        }
                    });
                });
            }
            let r = ui.small_button("Keep this view").on_hover_text("where the model is looked at from now, how near, with this lens, and which annotations are shown");
            marks.push(("view-add".into(), r.rect));
            if r.clicked() {
                let mut all = all.clone();
                all.push(NamedView { shows: self.callouts_chosen(), ..kept(&self.cam, free_name(&all)) });
                change = Some(all);
            }
        });
        marks.push(("views".into(), head.header_response.rect));
        self.mark_handles(marks);
        if let Some(i) = go {
            self.cam = camera(&all[i]);
            self.callouts.only = all[i].shows.clone();
        }
        if let Some(views) = change.filter(|c| *c != all) {
            self.apply(Command::SetNamedViews { views });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, sized};
    use super::*;

    #[test]
    fn a_view_is_the_camera_it_was_made_from() {
        // twice round and a quarter, 30 degrees up, 100 away: by hand the eye is at
        // (1, 2 + 86.6025, 3 + 50)
        let cam = Camera { target: DVec3::new(1.0, 2.0, 3.0), distance: 100.0, yaw: 810f64.to_radians(), pitch: 30f64.to_radians(), ortho: false, fov_y: 2.0 * (12.0f64 / 50.0).atan() };
        let v = kept(&cam, "A".into());
        assert!((v.azimuth - 90.0).abs() < 1e-9 && (v.elevation - 30.0).abs() < 1e-9 && (v.focal - 50.0).abs() < 1e-9 && v.check().is_ok(), "{v:?}");
        let back = camera(&v);
        assert!((back.eye() - DVec3::new(1.0, 88.602_540, 53.0)).length() < 1e-5 && is_shown(&cam, &v));
        // half the height at the target, as the file says it: 100 * 12 / 50 = 24
        let size = DVec2::new(800.0, 600.0);
        for ortho in [false, true] {
            let c = camera(&NamedView { orthographic: ortho, elevation: 0.0, ..v.clone() });
            assert!(c.project(DVec3::new(1.0, 2.0, 27.0), size).unwrap().y.abs() < 1e-6);
        }
        // a render from the command line has the same camera as one of the app from this view
        for ortho in [false, true] {
            let v = NamedView { orthographic: ortho, ..v.clone() };
            let mut r = Run::new();
            r.a.cam = camera(&v);
            let (a, b) = (r.a.render_camera(), construct_io::named::view_camera(&v));
            assert!((a.eye - b.eye).length() < 1e-4 && a.target == b.target && (a.fov_y - b.fov_y).abs() < 1e-6 && a.up == b.up);
            assert!(a.ortho_half_height.is_some() == ortho && (a.ortho_half_height.unwrap_or(0.0) - b.ortho_half_height.unwrap_or(0.0)).abs() < 1e-4);
        }
        // another zoom, lens or kind is another view
        for other in [Camera { distance: 101.0, ..cam }, Camera { fov_y: 0.6, ..cam }, Camera { ortho: true, ..cam }] {
            assert!(!is_shown(&other, &v));
        }
        // straight down, from a file, there is still a way up
        let c = camera(&NamedView { elevation: 90.0, ..v });
        assert!(c.view_proj(1.0).is_finite() && c.project(DVec3::ZERO, size).is_some());
    }

    /// A right click, and what it offers.
    fn menu(r: &mut Run, on: &str, item: &str) {
        let pos = r.a.handle_rects[on].center();
        r.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            r.frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        (r.frame(vec![]), r.frame(vec![]));
        r.click(item);
        r.frame(vec![]);
    }

    #[test]
    fn views_are_made_gone_to_renamed_updated_and_deleted() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("10"), index: None });
        r.shown();
        (r.frame(vec![]), r.frame(vec![]));
        r.click("views");
        for _ in 0..30 {
            r.frame(vec![]);
        }
        let first = Camera { target: DVec3::splat(5.0), distance: 60.0, ortho: true, fov_y: fov_for_focal_length(85.0), ..Default::default() };
        r.a.cam = first;
        let steps = r.a.hist.undo_len();
        r.click("view-add");
        assert_eq!((r.a.doc.named_views.len(), r.a.doc.named_views[0].name.as_str(), r.a.hist.undo_len()), (1, "View 1", steps + 1));
        let second = Camera { distance: 200.0, yaw: 1.0, ..Default::default() };
        r.a.cam = second;
        r.frame(vec![]);
        r.click("view-add");
        assert_eq!(r.a.doc.named_views[1].name, "View 2");
        r.click("view-View 1");
        assert!(is_shown(&r.a.cam, &r.a.doc.named_views[0]) && r.a.cam.eye().distance(first.eye()) < 1e-9 && r.a.cam.ortho);
        // going to one is no change of the design
        assert_eq!(r.a.hist.undo_len(), steps + 2);
        // other render settings leave its lens alone, another lens in them does not
        let set = |exposure, focal| Command::SetRendering { rendering: Some(construct_model::rendering::Rendering { exposure, focal, ..Default::default() }) };
        r.a.apply(set(2.0, None));
        r.frame(vec![]);
        assert!((r.a.cam.fov_y - first.fov_y).abs() < 1e-9);
        r.a.apply(set(2.0, Some(50.0)));
        r.frame(vec![]);
        assert!((r.a.cam.fov_y - fov_for_focal_length(50.0)).abs() < 1e-9);
        r.a.apply(set(3.0, Some(50.0)));
        r.a.cam = first;
        r.frame(vec![]);
        assert_eq!(r.a.cam, first);
        // the menu
        r.a.cam = second;
        menu(&mut r, "view-View 1", "update-view");
        let v = &r.a.doc.named_views;
        assert!(v[0].name == "View 1" && is_shown(&second, &v[0]));
        r.a.undo();
        assert!(is_shown(&first, &r.a.doc.named_views[0]));
        menu(&mut r, "view-View 1", "rename-view");
        r.frame(vec![]);
        r.key(egui::Key::A, egui::Modifiers::COMMAND);
        r.frame(vec![egui::Event::Text("Close".into())]);
        r.key(egui::Key::Enter, egui::Modifiers::NONE);
        r.frame(vec![]);
        assert_eq!(r.a.doc.named_views.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Close", "View 2"]);
        menu(&mut r, "view-Close", "delete-view");
        assert_eq!(r.a.doc.named_views.len(), 1);
        r.a.undo();
        r.a.undo();
        assert_eq!(r.a.doc.named_views[0].name, "View 1");
    }

    #[test]
    fn all_views_are_rendered_into_a_folder() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("10"), index: None });
        let from = |name: &str, elevation| NamedView { name: name.into(), target: DVec3::splat(5.0), azimuth: -90.0, elevation, distance: 60.0, orthographic: false, focal: 40.0, shows: None };
        r.a.apply(Command::SetNamedViews { views: vec![from("Front", 0.0), from("High: up", 60.0)] });
        r.shown();
        r.a.viewport_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 90.0));
        r.a.raytrace.size = 0;
        r.a.raytrace.quality = 0;
        let dir = super::super::logic::folder("all-views");
        let ctx = egui::Context::default();
        r.a.render_to(&ctx, dir.clone(), true);
        let job = r.a.raytrace.turntable.take().unwrap();
        assert!(job.views && job.frames == 2);
        assert!(job.handle.unwrap().join().unwrap().unwrap().starts_with("Saved 2 named views to "));
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap();
        let (a, b) = (read("Front.png"), read("High_ up.png"));
        assert!(a.starts_with(b"\x89PNG") && a != b && std::fs::read_dir(&dir).unwrap().count() == 2);
        // once more: nothing is replaced
        r.a.render_to(&ctx, dir.clone(), true);
        assert!(r.a.raytrace.turntable.is_none() && read("Front.png") == a);
    }
}
