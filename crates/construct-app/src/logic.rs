//! The app without a window: its own logic, run as a person would.
use super::*;

pub(crate) struct Run {
    pub a: App,
    pub ctx: egui::Context,
    time: f64,
    /// Where the last click was.
    pub last: egui::Pos2,
    /// What the frames so far drew with, once `painted` is to be asked.
    pub textures: Option<egui::TexturesDelta>,
    shapes: Vec<egui::epaint::ClippedShape>,
    /// What the last frame says of its widgets, once `there` was asked.
    nodes: Vec<egui::accesskit::Node>,
    /// The window.
    pub size: egui::Vec2,
}

/// Something on the window that can be clicked or typed into.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Widget {
    pub name: String,
    pub role: egui::Role,
    pub rect: egui::Rect,
}

pub(super) fn sized(side: &str) -> FeatureKind {
    let kind = PrimitiveKind::Box { x: side.into(), y: side.into(), z: side.into() };
    FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }
}

/// The files of one test, which go when its thread ends.
struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

thread_local! {
    static FILES: Files = Files(std::env::temp_dir().join(format!("construct-logic-{}-{:?}", std::process::id(), std::thread::current().id())));
}

pub(super) fn folder(name: &str) -> PathBuf {
    let d = FILES.with(|f| f.0.join(name));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A folder for the recovery copies of one test.
fn copies() -> PathBuf {
    folder("copies")
}

/// How many recovery copies there are, whoever has them.
fn copied() -> usize {
    std::fs::read_dir(copies()).map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "construct")).count()).unwrap_or(0)
}

impl Run {
    /// Lets the time for a recovery copy come.
    fn later(&mut self) {
        self.a.last_autosave = Instant::now().checked_sub(std::time::Duration::from_secs(3600)).unwrap();
        self.a.autosave();
    }
    fn sketch(&mut self) -> FeatureId {
        self.a.begin_sketch(PlaneRef::Origin(OriginPlane::XY), construct_model::engine::face_frame(DVec3::ZERO, DVec3::Z));
        self.a.sketch.as_ref().unwrap().fid
    }
    pub fn new() -> Run {
        // never the user's own list of designs
        crate::home::set_dir_override(std::env::temp_dir().join("construct-logic-no-settings"));
        let ctx = egui::Context::default();
        let mut a = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()), None);
        a.ui_cfg = Default::default();
        a.home = false;
        a.home_ui.dir = None;
        // no test starts a program
        a.slicers = Some(vec![]);
        a.recovery = crate::recovery::Copies::new(Some(copies()), folder("old"));
        Run { a, ctx, time: 0.0, last: egui::Pos2::ZERO, textures: None, shapes: vec![], nodes: vec![], size: egui::vec2(1400.0, 900.0) }
    }
    pub fn add(&mut self, side: &str) -> FeatureId {
        self.a.apply(Command::AddFeature { name: None, kind: sized(side), index: None }).unwrap().feature.unwrap()
    }
    /// The view as it is once everything asked for is worked out.
    pub fn shown(&mut self) -> usize {
        let since = Instant::now();
        loop {
            self.a.pump();
            if self.a.sent == self.a.want && self.a.scene_rev == self.a.want {
                return self.a.scene.as_ref().unwrap().bodies.len();
            }
            assert!(since.elapsed().as_secs() < 120, "asked for {} and got {}: {:?}", self.a.want, self.a.scene_rev, self.a.log.last());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    fn has_glyph(&self, c: char) -> bool {
        self.ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(13.0), c))
    }
    pub fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 0.1;
        let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)), time: Some(self.time), focused: true, events, ..Default::default() };
        let a = &mut self.a;
        let mut out = self.ctx.run_ui(raw, |ui| eframe::App::ui(a, ui, &mut eframe::Frame::_new_kittest()));
        match &mut self.textures {
            Some(all) => all.append(std::mem::take(&mut out.textures_delta)),
            None => out.textures_delta.clear(),
        }
        self.shapes = std::mem::take(&mut out.shapes);
        self.nodes = out.platform_output.accesskit_update.map_or(vec![], |u| u.nodes.into_iter().map(|n| n.1).collect());
    }
    /// The widgets of the window that are not greyed out, by what a screen reader is told.
    pub fn there(&mut self) -> Vec<Widget> {
        self.ctx.enable_accesskit();
        self.frame(vec![]);
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, self.size);
        let of = |n: &egui::accesskit::Node| {
            let b = n.bounds()?;
            let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
            let name = n.label().or(n.value()).unwrap_or_default().trim().to_string();
            let used = n.supports_action(egui::accesskit::Action::Click) || n.supports_action(egui::accesskit::Action::SetValue);
            (used && !n.is_disabled() && window.contains(rect.center()) && rect.area() > 0.0).then(|| Widget { name, role: n.role(), rect })
        };
        let mut all: Vec<Widget> = self.nodes.iter().filter_map(of).collect();
        all.sort_by(|a, b| (a.rect.min.y, a.rect.min.x, &a.name).partial_cmp(&(b.rect.min.y, b.rect.min.x, &b.name)).unwrap());
        all
    }
    /// Cuts the last frame in triangles, as egui does before it draws.
    pub fn cut(&mut self) {
        self.ctx.tessellate(std::mem::take(&mut self.shapes), 1.0);
    }
    /// The last frame, as egui's renderer takes it: triangles, and every texture since the start.
    pub fn painted(&mut self) -> (Vec<egui::ClippedPrimitive>, egui::TexturesDelta) {
        (self.ctx.tessellate(std::mem::take(&mut self.shapes), 1.0), self.textures.take().expect("asked for before the first frame"))
    }
    pub fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
    }
    /// Where buttons of the panels were in the frames before is remembered: from here on only what is there.
    pub fn forget(&mut self) {
        self.ctx.data_mut(|d| d.remove::<std::collections::BTreeMap<String, egui::Rect>>(egui::Id::unique("sim-marks")));
        self.a.handle_rects.clear();
    }
    pub fn click(&mut self, name: &str) {
        assert!(self.a.handle_rects.contains_key(name), "{name} is not in the window");
        let pos = self.a.handle_rects[name].center();
        self.press(pos);
    }
    /// A click in the view on a place of the design.
    pub fn click_on(&mut self, p: DVec3) {
        // before the first frame the view is nowhere yet
        while !self.a.viewport_rect.is_finite() {
            self.frame(vec![]);
        }
        let q = self.a.cam.project(p, self.a.viewport_size).unwrap();
        // beside the view it would click a button, and the test would not know
        assert!(q.cmpge(DVec2::ZERO).all() && q.cmple(self.a.viewport_size).all(), "{p} is not in the view: {q}");
        self.press(self.a.viewport_rect.min + egui::vec2(q.x as f32, q.y as f32));
    }
    pub fn click_at(&mut self, pos: egui::Pos2) {
        self.press(pos);
    }
    /// The left button held from one place to another, in ten moves.
    pub fn drag(&mut self, from: egui::Pos2, to: egui::Pos2, held: egui::Modifiers) {
        self.drag_with(egui::PointerButton::Primary, from, to, held);
    }
    pub fn drag_with(&mut self, with: egui::PointerButton, from: egui::Pos2, to: egui::Pos2, held: egui::Modifiers) {
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: with, pressed, modifiers: held };
        self.frame(vec![egui::Event::ModifiersChanged(held), egui::Event::PointerMoved(from)]);
        self.frame(vec![button(from, true)]);
        for k in 1..=10 {
            self.frame(vec![egui::Event::PointerMoved(from + (to - from) * (k as f32 / 10.0))]);
        }
        self.frame(vec![button(to, false)]);
        self.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    }
    fn press(&mut self, pos: egui::Pos2) {
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
    }
}

/// A crank of 20, a rod of 50 and a rocker of 40 on ground 60 long, by as-built joints: the crank's is given, the rocker's
/// is at rest upright. Closed where the rod and the rocker meet, or not yet. The parts, and the joints of crank and rocker.
pub fn linkage(r: &mut Run, closed: bool) -> ([BodyId; 3], [FeatureId; 2]) {
    let bar = |r: &mut Run, at: [f64; 3], long: f64| {
        let mut s = Sketch2d::default();
        s.add_rectangle([-5.0, -5.0], [long + 5.0, 5.0]);
        for x in [0.0, long] {
            s.add_circle([x, 0.0], 2.0);
        }
        let fr = construct_geom::Frame3 { origin: DVec3::from(at), ..construct_geom::Frame3::WORLD };
        let sk = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Fixed(fr), sketch: s, projected: vec![] }, index: None }).unwrap().feature.unwrap();
        BodyId(r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Extrude { sketch: sk, profiles: vec![], extent: Extent::Distance("4".into()), op: BodyOp::NewBody, targets: vec![], taper: String::new(), faces: vec![], wall: None }, index: None }).unwrap().feature.unwrap(), 0)
    };
    let crank = bar(r, [0.0, 0.0, 0.0], 20.0);
    let rod = bar(r, [20.0, 0.0, 4.0], 50.0);
    let rocker = bar(r, [60.0, 0.0, 0.0], 40.0);
    r.shown();
    let point = |x: f64| JointOrigin::Point([format!("{x}"), "0".into(), "0".into()]);
    let rim = |r: &Run, b: BodyId, near: DVec3| {
        let s = r.a.scene.as_ref().unwrap().body(b).unwrap();
        let far = |l: &[[f32; 3]]| l.iter().map(|p| (DVec3::from(p.map(f64::from)).distance(near) - 2.0).abs()).fold(0.0, f64::max);
        let i = (0..s.edge_names.len()).find(|i| far(&s.mesh.edges[*i].1) < 0.01).unwrap();
        JointOrigin::Circle(EdgeRef { body: b, name: s.edge_names[i].clone(), hint: None })
    };
    let joint = |moving, target, angle: &str, rest: &str| FeatureKind::Joint { moving, on_moving: point(0.0), target, kind: JointKind::Revolute, angle: angle.into(), offset: String::new(), slide: Default::default(), tilt: String::new(), flip: false, limits: JointLimits { rest: [rest.into(), String::new()], ..Default::default() }, link: None, as_built: true, along: None };
    let on = rim(r, crank, DVec3::new(20.0, 0.0, 4.0));
    let add = |r: &mut Run, kind| r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap();
    let drive = add(r, joint(crank, point(0.0), "0", ""));
    add(r, joint(rod, on, "", ""));
    let follow = add(r, joint(rocker, point(60.0), "", "90 deg"));
    if closed {
        let ends = [rim(r, rod, DVec3::new(70.0, 0.0, 8.0)), rim(r, rocker, DVec3::new(100.0, 0.0, 4.0))];
        add(r, FeatureKind::CloseLoop { a: ends[0].clone(), b: ends[1].clone(), kind: JointKind::Cylindrical });
    }
    ([crank, rod, rocker], [drive, follow])
}

#[test]
fn undo_with_a_dialog_open_takes_back_the_dialog_alone() {
    let mut r = Run::new();
    r.add("10");
    r.a.open_dialog(sized("20"), Field::None);
    assert_eq!(r.shown(), 2);
    r.a.undo();
    assert!(r.a.dialog.is_none());
    assert_eq!((r.a.doc.features.len(), r.shown()), (1, 1));
}

#[test]
fn undo_with_nothing_to_undo_takes_the_preview_away() {
    let mut r = Run::new();
    r.a.open_dialog(sized("20"), Field::None);
    assert_eq!(r.shown(), 1);
    r.a.undo();
    assert_eq!(r.shown(), 0);
}

#[test]
fn redo_leaves_an_open_dialog_alone() {
    let mut r = Run::new();
    r.a.open_dialog(sized("20"), Field::None);
    assert_eq!(r.shown(), 1);
    r.a.redo();
    assert_eq!((r.shown(), r.a.dialog.is_some()), (1, true));
}

#[test]
fn a_refused_ok_leaves_the_dialog_open() {
    let mut r = Run::new();
    let id = r.add("10");
    r.a.open_dialog(FeatureKind::Move { bodies: vec![BodyId(id, 0)], translate: ["1".into(), "2".into(), "3".into()], axis: OriginAxis::Z, angle: "0 deg".into() }, Field::Bodies);
    // the timeline's own menu works beside a dialog
    r.a.apply(Command::DeleteFeatures { ids: vec![id], cascade: false });
    r.a.commit_dialog();
    assert!(r.a.log.last().unwrap().1, "{:?}", r.a.log.last());
    assert!(r.a.dialog.is_some());
}

#[test]
fn a_new_name_and_size_are_one_step() {
    let mut r = Run::new();
    let id = r.add("10");
    let steps = r.a.hist.undo_len();
    r.a.edit_feature(id);
    let d = r.a.dialog.as_mut().unwrap();
    (d.name, d.kind) = ("Lid".into(), sized("20"));
    r.a.commit_dialog();
    assert_eq!((r.a.doc.features[0].name.as_str(), r.a.hist.undo_len() - steps), ("Lid", 1));
}

#[test]
fn an_empty_name_is_said_to_be_wrong() {
    let mut r = Run::new();
    let id = r.add("10");
    r.a.edit_feature(id);
    r.a.dialog.as_mut().unwrap().name = " ".into();
    r.a.commit_dialog();
    assert!(r.a.log.last().unwrap().1, "{:?}", r.a.log.last());
    r.a.dialog.as_mut().expect("the dialog is still open").name = "Lid".into();
    r.a.commit_dialog();
    assert_eq!(r.a.doc.features[0].name, "Lid");
}

#[test]
fn what_was_drawn_outlives_its_sketch_in_the_timeline() {
    let mut r = Run::new();
    r.a.begin_sketch(PlaneRef::Origin(OriginPlane::XY), construct_model::engine::face_frame(DVec3::ZERO, DVec3::Z));
    let se = r.a.sketch.as_mut().unwrap();
    let fid = se.fid;
    se.sketch.add_point(1.0, 2.0);
    r.a.apply(Command::DeleteFeatures { ids: vec![fid], cascade: false });
    r.a.finish_sketch(true);
    assert!(r.a.sketch.is_none());
    let kept = r.a.doc.features.iter().any(|f| matches!(&f.kind, FeatureKind::Sketch { sketch, .. } if sketch.points.len() == 1));
    assert!(kept, "features {} log {:?}", r.a.doc.features.len(), r.a.log.last());
}

#[test]
fn unsaved_work_is_offered_after_a_crash() {
    // two designs of one name, at the same time
    let (mut one, mut two) = (Run::new(), Run::new());
    for (r, side) in [(&mut one, "10"), (&mut two, "20")] {
        r.add(side);
        r.later();
    }
    assert_eq!(copied(), 2);
    let mut r = Run::new();
    assert_eq!(r.a.recovery.left().len(), 0, "both are still at work");
    // one ends without a word
    drop(two);
    r.a.left = r.a.recovery.left();
    assert_eq!(r.a.left.len(), 1);
    r.a.home = true;
    r.frame(vec![]);
    r.click("left-open0");
    assert!(!r.a.home && r.a.dirty() && r.a.path.is_none());
    assert!(matches!(&r.a.doc.features[0].kind, FeatureKind::Primitive { kind: PrimitiveKind::Box { x, .. }, .. } if x == "20"));
    // it stays until the work is safe
    assert_eq!(copied(), 2);
    assert!(r.a.save_to(folder("saved").join("back.construct")));
    r.frame(vec![]);
    assert_eq!(copied(), 1);
    drop(one);
    r.a.left = r.a.recovery.left();
    r.a.home = true;
    r.frame(vec![]);
    r.click("left-delete0");
    assert_eq!(copied(), 1, "asked once more");
    r.click("left-delete0");
    assert_eq!((copied(), r.a.left.len()), (0, 0));
    assert_eq!(std::fs::read_dir(copies()).unwrap().count(), 0, "nothing else lies about");
}

/// The graphics card is gone: what was not saved is there again at the next start.
#[test]
fn a_lost_card_leaves_the_work_behind() {
    let mut r = Run::new();
    r.add("10");
    assert_eq!(copied(), 0);
    r.a.watch.lose("Unknown, for a test");
    r.frame(vec![]);
    assert!(r.a.allow_close && copied() == 1);
    assert!(r.a.log.last().unwrap().0.contains("offered on the home page"), "{:?}", r.a.log.last());
    drop(r);
    let mut r = Run::new();
    r.a.left = r.a.recovery.left();
    r.a.recover(0);
    assert_eq!((r.a.doc.features.len(), r.a.dirty()), (1, true));
    r.a.recovery.forget();
    // nothing unsaved: nothing is left behind
    let mut r = Run::new();
    r.a.watch.lose("Unknown, for a test");
    r.frame(vec![]);
    assert!(r.a.allow_close && copied() == 0);
}

/// A fall in the middle of a frame does the same, and other faults of the card are messages.
#[test]
fn work_survives_a_fall_and_faults_are_said_once() {
    let mut r = Run::new();
    r.add("10");
    for _ in 0..3 {
        r.a.watch.fault("Validation Error\n\nCaused by:\n  something\n");
        r.frame(vec![]);
    }
    let said = r.a.log.iter().filter(|l| l.0.contains("Validation Error Caused by: something")).count();
    assert_eq!((said, r.a.allow_close, copied()), (1, false, 0));
    let app = Kept(r.a);
    let fell = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _app = app;
        panic!("for a test");
    }));
    assert!(fell.is_err() && copied() == 1);
}

/// Without a graphics card the processor renders: to the end, on and on until it is stopped, and
/// not past leaving the workspace.
#[test]
fn renders_without_a_graphics_card() {
    let mut r = Run::new();
    r.add("10");
    r.shown();
    r.a.ui_cfg.space = Space::Render;
    r.a.raytrace.quality = 0;
    r.frame(vec![]);
    let until = |r: &mut Run, done: &dyn Fn(&RenderSession) -> bool| {
        let since = Instant::now();
        while !done(r.a.raytrace.session.as_ref().unwrap()) {
            assert!(since.elapsed().as_secs() < 60);
            std::thread::sleep(std::time::Duration::from_millis(5));
            r.frame(vec![]);
        }
    };
    let ctx = r.ctx.clone();
    r.a.start_render(&ctx);
    until(&mut r, &|s| !s.running);
    let s = r.a.raytrace.session.as_ref().unwrap();
    assert!(matches!(s.by, Tracing::Processor { .. }) && s.by.samples() == 32 && s.by.texture().is_some());
    let i = s.by.read().unwrap();
    assert_eq!((i.width as u32, i.height as u32), s.by.size());
    // the box is there: not all of one colour
    assert!(i.rgba.chunks(4).any(|p| p[0].abs_diff(i.rgba[0]) > 30));
    // moving the view takes it away
    r.a.cam.distance *= 1.1;
    r.frame(vec![]);
    assert!(r.a.raytrace.session.is_none());
    r.a.raytrace.quality = 3;
    r.a.start_render(&ctx);
    until(&mut r, &|s| s.by.samples() >= 3);
    r.a.raytrace.session.as_mut().unwrap().stop();
    let n = |r: &Run| r.a.raytrace.session.as_ref().unwrap().by.samples();
    std::thread::sleep(std::time::Duration::from_millis(600));
    let was = n(&r);
    std::thread::sleep(std::time::Duration::from_millis(600));
    assert!(n(&r) == was && !r.a.raytrace.session.as_ref().unwrap().running);
    r.a.start_render(&ctx);
    r.a.ui_cfg.space = Space::Design;
    (r.frame(vec![]), r.frame(vec![]));
    assert!(r.a.raytrace.session.is_none());
}

#[test]
fn recovered_work_belongs_to_the_file_it_came_from() {
    let p = folder("from").join("part.construct");
    let mut r = Run::new();
    r.add("10");
    assert!(r.a.save_to(p.clone()));
    r.later();
    assert_eq!(copied(), 0, "nothing is unsaved");
    // drawn, but not finished
    let fid = r.sketch();
    r.a.sketch.as_mut().unwrap().sketch.add_point(1.0, 2.0);
    r.later();
    drop(r);
    let mut r = Run::new();
    r.a.left = r.a.recovery.left();
    r.a.recover(0);
    // Save asks where, and offers that file
    assert_eq!((r.a.path.as_ref(), r.a.dirty()), (None, true));
    assert_eq!(r.a.save_place(), (Some(folder("from")), "part.construct".into()));
    assert!(matches!(&r.a.doc.feature(fid).unwrap().kind, FeatureKind::Sketch { sketch, .. } if sketch.points.len() == 1));
    assert_eq!(construct_io::load(&p).unwrap().features.len(), 1, "the file is as it was");
    // saved there after all, what was in it is a version
    assert!(r.a.save_to(p.clone()));
    assert_eq!(construct_io::versions::list(&p).unwrap().len(), 2);
    assert_eq!(r.a.path.as_ref(), Some(&p));
    // thrown away on purpose
    r.add("20");
    r.later();
    assert_eq!(copied(), 1);
    r.a.reset_doc(Document::new("next"), None);
    assert_eq!(copied(), 0);
}

/// Run by the next test as a program of its own, to be killed.
#[test]
fn works_until_it_is_killed() {
    let Some(dir) = std::env::var_os("CONSTRUCT_TEST_COPIES") else { return };
    let mut r = Run::new();
    r.a.recovery = crate::recovery::Copies::new(Some(dir.into()), folder("old"));
    r.add("20");
    r.later();
    println!("written");
    std::thread::sleep(std::time::Duration::from_secs(60));
}

#[test]
fn a_killed_run_leaves_its_work_and_one_beside_it_does_not_touch_it() {
    use std::io::BufRead;
    let start = || {
        let me = std::env::current_exe().unwrap();
        let mut c = std::process::Command::new(me).args(["--exact", "app::logic::works_until_it_is_killed", "--nocapture"]).env("CONSTRUCT_TEST_COPIES", copies()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let said = std::io::BufReader::new(c.stdout.take().unwrap()).lines().map_while(Result::ok).any(|l| l.contains("written"));
        assert!(said);
        c
    };
    let (mut one, mut two) = (start(), start());
    let r = Run::new();
    assert_eq!((copied(), r.a.recovery.left().len()), (2, 0));
    let end = |c: &mut std::process::Child| {
        c.kill().unwrap();
        c.wait().unwrap();
        // its other files, which it had no time to tidy up
        let of = format!("construct-logic-{}-", c.id());
        for e in std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&of)) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    };
    end(&mut one);
    let left = r.a.recovery.left();
    end(&mut two);
    assert_eq!(left.iter().map(|l| l.name.as_deref()).collect::<Vec<_>>(), [Ok("Untitled")]);
    // the one that is looking has it now
    let next = Run::new();
    assert_eq!(next.a.recovery.left().len(), 1);
    drop(left);
    assert_eq!(next.a.recovery.left().len(), 2);
}

#[test]
fn copies_of_earlier_versions_are_offered_and_stay() {
    let mut d = Document::new("From before");
    Command::AddFeature { name: None, kind: sized("5"), index: None }.apply(&mut d).unwrap();
    let old = folder("old").join("From_before.recovery.construct");
    construct_io::save_fresh(&d, &old).unwrap();
    let mut r = Run::new();
    r.a.left = r.a.recovery.left();
    r.a.recover(0);
    assert_eq!((r.a.doc.features.len(), r.a.dirty(), r.a.left.len()), (1, true, 1));
    assert!(r.a.save_to(folder("saved").join("new.construct")));
    r.frame(vec![]);
    assert!(old.exists());
    r.a.home = true;
    r.frame(vec![]);
    r.click("left-delete0");
    assert!(old.exists(), "asked first");
    r.click("left-delete0");
    assert!(!old.exists() && std::fs::read_dir(folder("old")).unwrap().count() == 0);
}

#[test]
fn a_damaged_copy_is_only_told_about() {
    std::fs::write(folder("copies").join("1-1.construct"), "PK\u{3}\u{4} no more than this").unwrap();
    let mut r = Run::new();
    r.a.left = r.a.recovery.left();
    assert!(r.a.left[0].name.is_err());
    r.a.recover(0);
    assert!(r.a.log.last().unwrap().1 && r.a.left.len() == 1);
    r.a.home = true;
    r.frame(vec![]);
    r.click("left-open0");
    assert!(r.a.home && copied() == 1);
}

#[test]
fn work_goes_on_where_no_copy_can_be_written() {
    // a file where the folder should be
    let blocked = folder("saved").join("blocked");
    std::fs::write(&blocked, "").unwrap();
    let mut r = Run::new();
    r.a.recovery = crate::recovery::Copies::new(Some(blocked), folder("old"));
    r.add("10");
    r.later();
    assert!(r.a.log.last().unwrap().1, "{:?}", r.a.log.last());
    assert_eq!(r.a.recovery.left().len(), 0);
    // a copy that cannot be replaced stays as it was, and the next try is made
    let mut r = Run::new();
    r.add("10");
    r.later();
    let at = std::fs::read_dir(copies()).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "construct")).unwrap();
    let before = std::fs::read(&at).unwrap();
    let lock = |on: bool| {
        // on Windows a file marked so, elsewhere its folder, cannot be written
        let p = if cfg!(windows) { at.clone() } else { copies() };
        let mut m = std::fs::metadata(&p).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        m.set_readonly(on);
        #[cfg(unix)]
        std::os::unix::fs::PermissionsExt::set_mode(&mut m, if on { 0o555 } else { 0o755 });
        std::fs::set_permissions(&p, m).unwrap();
    };
    lock(true);
    r.add("20");
    r.later();
    let (said, now) = (r.a.log.last().unwrap().1, std::fs::read(&at).unwrap());
    lock(false);
    assert!(said && now == before && r.a.doc.features.len() == 2);
    r.later();
    assert_eq!(construct_io::load(&at).unwrap().features.len(), 2);
}

/// What only a newer version knows is told of once the design is open, as the last thing said.
#[test]
fn opening_a_design_with_unknown_fields_says_so() {
    let mut r = Run::new();
    let at = std::env::temp_dir().join(format!("construct-unknown-{}.construct", std::process::id()));
    for unknown in [true, false] {
        let mut doc = Document::new("d");
        if unknown {
            doc.unknown.insert("holograms".into(), serde_json::json!([1, 2]));
        }
        construct_io::save_fresh(&doc, &at).unwrap();
        r.a.open_path(at.clone());
        let said = r.a.log.last().unwrap().0.clone();
        assert_eq!(said.contains("holograms") && said.contains("is kept"), unknown, "{said}");
        assert_eq!(r.a.doc.unknown.len(), unknown as usize);
    }
    std::fs::remove_file(&at).unwrap();
}

#[test]
fn a_refused_finish_leaves_the_sketch_open() {
    let mut r = Run::new();
    let fid = r.sketch();
    let se = r.a.sketch.as_mut().unwrap();
    se.sketch.add_line_xy([0.0, 0.0], [12.0, 5.0]);
    let good = se.sketch.clone();
    se.sketch.points.pop();
    r.a.finish_sketch(true);
    assert!(r.a.log.last().unwrap().1, "{:?}", r.a.log.last());
    r.a.sketch.as_mut().expect("the sketch is still open").sketch = good.clone();
    r.a.finish_sketch(true);
    assert!(r.a.sketch.is_none() && !r.a.cam.ortho);
    assert!(matches!(&r.a.doc.feature(fid).unwrap().kind, FeatureKind::Sketch { sketch, .. } if *sketch == good));
}

#[test]
fn a_cancelled_new_sketch_leaves_nothing() {
    let mut r = Run::new();
    r.sketch();
    r.a.sketch.as_mut().unwrap().sketch.add_point(1.0, 2.0);
    r.a.finish_sketch(false);
    assert!(r.a.sketch.is_none() && r.a.doc.features.is_empty());
}

#[cfg(windows)]
#[test]
fn saving_over_the_open_file_keeps_its_versions_however_its_path_is_written() {
    let p = folder("same").join("part.construct");
    let mut r = Run::new();
    r.add("10");
    assert!(r.a.save_to(p.clone()));
    r.add("20");
    assert!(r.a.save_to(p.with_file_name("PART.construct")));
    assert_eq!(construct_io::versions::list(&p).unwrap().len(), 2);
}

#[test]
fn keys_do_nothing_to_a_design_behind_the_home_page() {
    let mut r = Run::new();
    let id = r.add("10");
    r.shown();
    r.a.home = true;
    r.a.sel = vec![Sel::Feature(id)];
    r.key(egui::Key::E, egui::Modifiers::NONE);
    let opened = r.a.dialog.take().is_some();
    r.key(egui::Key::Delete, egui::Modifiers::NONE);
    let gone = r.a.doc.features.is_empty();
    r.key(egui::Key::Z, egui::Modifiers::COMMAND);
    assert_eq!((opened, gone, r.a.hist.undo_len()), (false, false, 1));
}

#[test]
fn keys_do_nothing_behind_the_question_to_save() {
    let mut r = Run::new();
    let id = r.add("10");
    r.shown();
    r.a.guard(|_| {});
    r.a.sel = vec![Sel::Feature(id)];
    r.frame(vec![]);
    r.key(egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(r.a.doc.features.len(), 1);
    // answered, they work again
    r.a.confirm = None;
    r.key(egui::Key::Delete, egui::Modifiers::NONE);
    assert_eq!(r.a.doc.features.len(), 0);
    r.key(egui::Key::Z, egui::Modifiers::COMMAND);
    assert_eq!(r.a.doc.features.len(), 1);
}

#[test]
fn escape_in_a_text_field_leaves_the_dialog_open() {
    let mut r = Run::new();
    r.a.show_params = true;
    r.a.open_dialog(sized("20"), Field::None);
    for _ in 0..3 {
        r.frame(vec![]);
    }
    r.click("param-name");
    assert!(r.ctx.egui_wants_keyboard_input());
    r.key(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(r.a.dialog.is_some());
    // the next one is for the dialog
    r.key(egui::Key::Escape, egui::Modifiers::NONE);
    assert!(r.a.dialog.is_none());
}

#[test]
fn a_selection_does_not_pass_to_what_takes_its_place() {
    let mut r = Run::new();
    r.add("10");
    let id = r.add("20");
    r.a.sel = vec![Sel::Feature(id), Sel::Body(BodyId(id, 0))];
    r.a.undo();
    r.shown();
    assert_eq!(r.add("30"), id);
    r.shown();
    assert_eq!(r.a.sel.len(), 0);
}

#[test]
fn nothing_of_one_design_carries_over_to_the_next() {
    let mut r = Run::new();
    let id = r.add("10");
    r.a.renaming = Some((id, "Old".into()));
    r.a.tl.preview = Some(0);
    r.a.tl.playing = Some(0.0);
    r.a.confirm_bake = true;
    r.a.measuring.on = true;
    r.a.new_param = ("width".into(), "20 mm".into());
    // the program's own
    r.a.ui_cfg.recovery_minutes = 7;
    r.a.show_grid = false;
    r.a.parts.open = true;
    r.a.cam.ortho = false;
    r.a.begin_sketch(PlaneRef::Origin(OriginPlane::XY), construct_model::engine::face_frame(DVec3::ZERO, DVec3::Z));
    let mut other = Document::new("other");
    Command::AddFeature { name: None, kind: sized("5"), index: None }.apply(&mut other).unwrap();
    r.a.reset_doc(other, None);
    let a = &r.a;
    let left: Vec<&str> = [("renaming", a.renaming.is_some()), ("timeline preview", a.tl.preview.is_some()), ("timeline playing", a.tl.playing.is_some()), ("bake question", a.confirm_bake), ("sketch camera", a.cam.ortho), ("measuring", a.measuring.on), ("typed parameter", !a.new_param.0.is_empty())].iter().filter(|x| x.1).map(|x| x.0).collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!((r.a.ui_cfg.recovery_minutes, r.a.show_grid, r.a.parts.open), (7, false, true));
    assert_eq!(r.shown(), 1);
}

#[test]
fn a_late_view_of_the_design_before_is_not_shown() {
    let mut r = Run::new();
    r.shown();
    for side in ["10", "20", "30"] {
        r.add(side);
    }
    // asked for, and not waited for
    r.a.pump();
    let mut other = Document::new("other");
    Command::AddFeature { name: None, kind: sized("5"), index: None }.apply(&mut other).unwrap();
    r.a.reset_doc(other, None);
    assert!(r.a.scene.is_none(), "nothing of the design before can be clicked");
    let since = Instant::now();
    while r.a.scene_rev != r.a.want || r.a.scene.is_none() {
        r.a.pump();
        assert!(r.a.scene.as_ref().is_none_or(|s| s.bodies.len() == 1));
        assert!(since.elapsed().as_secs() < 20);
    }
}

/// Runs what is in the Script window with its button.
fn run_script(r: &mut Run) -> (Vec<String>, Option<Result<String, String>>) {
    r.frame(vec![]);
    r.frame(vec![]);
    r.click("script-run");
    let since = Instant::now();
    loop {
        r.frame(vec![]);
        let s = r.a.script_said();
        if s.1.is_some() {
            return s;
        }
        assert!(since.elapsed().as_secs() < 60);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// The script the window starts with is one step; a failed one changes nothing; one that is
/// overtaken by the user is not put in; and no script is lost or runs on by opening something.
#[test]
fn scripts_run_from_their_window() {
    let mut r = Run::new();
    r.a.script.open = true;
    let (said, done) = run_script(&mut r);
    assert!(matches!(&done, Some(Ok(_))), "{done:?}");
    // 60 x 12 x 3 and five posts of radius 3 that stand 5, 7, 9, 11, 13 over it
    let v = 2160.0 + std::f64::consts::PI * 9.0 * 45.0;
    assert!(said.len() == 1 && (said[0].trim_start_matches("Volume: ").parse::<f64>().unwrap() - v).abs() < 1e-6, "{said:?}");
    assert_eq!(r.shown(), 1);
    r.a.undo();
    assert!(r.a.doc.features.is_empty() && r.a.hist.can_undo().is_none());

    r.a.script_set("block(1, 1, 1);\nblock(0, 1, 1);");
    let (_, done) = run_script(&mut r);
    assert!(matches!(&done, Some(Err(e)) if e.starts_with("line 2: ")), "{done:?}");
    assert!(r.a.doc.features.is_empty());

    // a loop without an end, stopped
    r.a.script_set("print(1); let i = 0; loop { block(1, 1, 1); i += 1; }");
    r.frame(vec![]);
    r.frame(vec![]);
    r.click("script-run");
    r.frame(vec![]);
    r.click("script-stop");
    let since = Instant::now();
    while r.a.script_said().1.is_none() {
        assert!(since.elapsed().as_secs() < 60);
        r.frame(vec![]);
    }
    assert!(matches!(&r.a.script_said().1, Some(Err(e)) if e.starts_with("line 1: stopped")), "{:?}", r.a.script_said());
    assert!(r.a.doc.features.is_empty());

    // something was done meanwhile
    r.a.script_set("for i in 0..200000 { let x = i; } block(1, 1, 1);");
    r.frame(vec![]);
    r.frame(vec![]);
    r.click("script-run");
    r.add("7 mm");
    let since = Instant::now();
    while r.a.script_said().1.is_none() {
        assert!(since.elapsed().as_secs() < 60);
        r.frame(vec![]);
    }
    assert!(matches!(&r.a.script_said().1, Some(Err(e)) if e.contains("worked on while")), "{:?}", r.a.script_said());
    assert_eq!(r.a.doc.features.len(), 1);

    // another file: asks first, then replaces
    let p = folder("scripts").join("one.rhai");
    std::fs::write(&p, "// input a = 3 : Side\nblock(a, a, a);").unwrap();
    r.a.open_script(p.clone());
    assert!(r.a.script_text().starts_with("for i"));
    r.frame(vec![]);
    r.frame(vec![]);
    r.click("script-discard");
    assert!(r.a.script_text().starts_with("// input a"));
    assert_eq!(r.a.doc.features.len(), 1, "opening runs nothing");
    // a value put in by hand
    r.frame(vec![]);
    r.frame(vec![]);
    r.click("script-input-a");
    r.key(egui::Key::A, egui::Modifiers::COMMAND);
    r.frame(vec![egui::Event::Text("20 mm".into())]);
    let (_, done) = run_script(&mut r);
    assert!(matches!(&done, Some(Ok(_))), "{done:?}");
    assert!(matches!(&r.a.doc.features[1].kind, FeatureKind::Primitive { kind: PrimitiveKind::Box { x, .. }, .. } if x == "20 mm"));
    // the script stays with another design
    r.a.reset_doc(Document::new("next"), None);
    assert!(r.a.script_text().starts_with("// input a") && r.a.script_said().1.is_none());
    assert_eq!(script::scan(&folder("scripts")), [p]);
}

#[test]
fn work_in_a_component_belongs_to_it() {
    let mut r = Run::new();
    let loose = r.add("10");
    r.shown();
    // an empty one is worked in at once
    r.a.new_component();
    r.shown();
    let o = r.a.doc.components[0].origin.unwrap();
    assert_eq!(r.a.working_in().unwrap().name, "Component1");
    // a dialog starts on its planes, and what it makes is in it, all of it one step
    let steps = r.a.hist.undo_len();
    r.a.open_dialog(sized("5"), Field::None);
    assert!(matches!(&r.a.dialog.as_ref().unwrap().kind, FeatureKind::Primitive { plane: PlaneRef::Copy(f, 1), .. } if *f == o));
    r.shown();
    r.a.commit_dialog();
    r.shown();
    r.shown();
    let part = r.a.doc.features.last().unwrap().id;
    assert_eq!((r.a.doc.components[0].bodies.clone(), r.a.hist.undo_len() - steps), (vec![BodyId(part, 0)], 1));
    assert!(r.a.stands_back(BodyId(loose, 0)) && !r.a.stands_back(BodyId(part, 0)));
    // its timeline is its own
    r.frame(vec![]);
    assert_eq!(r.a.tl.cells.len(), 2);
    r.a.undo();
    r.shown();
    assert!(r.a.doc.components[0].bodies.is_empty() && r.a.doc.feature(part).is_none());
    r.a.redo();
    r.shown();
    r.shown();
    assert_eq!(r.a.doc.components[0].bodies, [BodyId(part, 0)]);
    assert!(r.a.hist.can_redo().is_none() && r.a.working_in().is_some());
    // back to the design, through the browser
    r.frame(vec![]);
    r.click("comp-active-Component1");
    r.frame(vec![]);
    assert!(r.a.active.is_none());
    assert_eq!(r.a.tl.cells.len(), 3);
    let far = r.add("3");
    r.shown();
    r.shown();
    assert!(r.a.doc.component_of(BodyId(far, 0)).is_none());
    // and in again; a sketch asks for a plane and takes one of its origin's
    r.frame(vec![]);
    r.click("comp-active-Component1");
    r.frame(vec![]);
    assert_eq!(r.a.active, Some(o));
    r.a.sel.clear();
    r.a.start_tool("sketch");
    r.frame(vec![]);
    r.frame(vec![]);
    r.click("origin-Component1-YZ");
    let se = r.a.sketch.as_ref().unwrap().fid;
    assert!(matches!(&r.a.doc.feature(se).unwrap().kind, FeatureKind::Sketch { plane: PlaneRef::Copy(f, 3), .. } if *f == o));
    assert_eq!(r.a.doc.home(se).unwrap().name, "Component1");
    // gone with its origin
    r.a.finish_sketch(true);
    r.a.apply(Command::DeleteFeatures { ids: vec![o], cascade: true });
    r.shown();
    assert!(r.a.working_in().is_none());
    r.frame(vec![]);
    assert_eq!(r.a.tl.cells.len(), r.a.doc.features.len());
}

#[test]
fn features_are_moved_within_the_timeline_of_a_component() {
    let mut r = Run::new();
    r.a.new_component();
    let o = r.a.active.unwrap();
    let a = r.add("5");
    r.a.active = None;
    let other = r.add("6");
    r.a.active = Some(o);
    let b = r.add("7");
    r.a.active = None;
    let last = r.add("8");
    r.a.active = Some(o);
    r.shown();
    r.shown();
    r.frame(vec![]);
    let order = |r: &Run| r.a.doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
    assert_eq!((order(&r), r.a.tl.cells.len()), (vec![o, a, other, b, last], 3));
    let drag = |r: &mut Run, from: usize, to: egui::Pos2| {
        let at = r.a.tl.cells[from].center();
        r.frame(vec![egui::Event::PointerMoved(at)]);
        r.frame(vec![egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE }]);
        for k in 1..=4 {
            r.frame(vec![egui::Event::PointerMoved(at + (to - at) * k as f32 / 4.0)]);
        }
        r.frame(vec![egui::Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE }]);
        r.frame(vec![]);
    };
    // the first block past the second, no further than the component's own last one
    let to = r.a.tl.cells[2].right_center() + egui::vec2(1.0, 0.0);
    drag(&mut r, 1, to);
    assert_eq!(order(&r), [o, other, b, a, last]);
    r.shown();
    r.frame(vec![]);
    let to = r.a.tl.cells[1].left_center();
    drag(&mut r, 2, to);
    assert_eq!(order(&r), [o, other, a, b, last]);
    // the marker goes from one of its own to the next, and the end is that of the design
    r.shown();
    for (button, at) in [(1, 3), (1, 2), (1, 0), (3, 2), (3, 3), (3, 5)] {
        r.frame(vec![]);
        let pos = r.a.tl.buttons[button].center();
        r.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            r.frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        assert_eq!(r.a.doc.rollback.unwrap_or(5), at, "button {button}");
    }
}

#[test]
fn another_design_comes_in_as_a_component() {
    let part = folder("parts").join("Bracket.construct");
    let mut d = Document::new("bracket");
    Command::AddFeature { name: None, kind: sized("8"), index: None }.apply(&mut d).unwrap();
    construct_io::save(&d, &part).unwrap();
    let mut r = Run::new();
    r.add("10");
    r.shown();
    let steps = r.a.hist.undo_len();
    // cancelled, nothing of it stays
    r.a.insert_design(&part);
    assert_eq!((r.a.doc.components.len(), r.shown()), (1, 2));
    r.frame(vec![]);
    r.key(egui::Key::Escape, egui::Modifiers::NONE);
    assert_eq!((r.a.doc.components.len(), r.a.doc.features.len(), r.a.hist.undo_len(), r.shown()), (0, 1, steps, 1));
    // put 20 to the right, all of it one step
    r.a.insert_design(&part);
    r.shown();
    if let FeatureKind::ComponentOrigin { translate, .. } = &mut r.a.dialog.as_mut().unwrap().kind {
        translate[0] = "20 mm".into();
    }
    r.a.want += 1;
    r.a.commit_dialog();
    r.shown();
    r.shown();
    assert_eq!(r.a.hist.undo_len(), steps + 1);
    let c = r.a.doc.components[0].clone();
    assert_eq!((c.name.as_str(), c.bodies.len()), ("Bracket", 1));
    let low = |r: &Run| r.a.scene.as_ref().unwrap().body(c.bodies[0]).unwrap().mesh.positions.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    assert_eq!(low(&r), 20.0);
    // its own design changes, and that is offered and taken over
    Command::EditFeature { id: d.features[0].id, kind: sized("9") }.apply(&mut d).unwrap();
    construct_io::save(&d, &part).unwrap();
    r.a.derived_at = None;
    r.frame(vec![]);
    r.frame(vec![]);
    r.click("update-Bracket");
    r.shown();
    let high = r.a.scene.as_ref().unwrap().body(c.bodies[0]).unwrap().mesh.positions.iter().map(|p| p[0]).fold(0.0, f32::max);
    assert_eq!((low(&r), high), (20.0, 29.0));
}

#[test]
fn nothing_lights_up_behind_a_window() {
    let mut r = Run::new();
    r.add("10");
    r.shown();
    // so close that the box is behind everything
    r.a.cam.fit(DVec3::splat(4.9), DVec3::splat(5.1));
    let over = |r: &mut Run, p: egui::Pos2| {
        r.frame(vec![egui::Event::PointerMoved(p)]);
        r.frame(vec![egui::Event::PointerMoved(p)]);
        r.a.hover.is_some()
    };
    r.frame(vec![]);
    let middle = r.a.viewport_rect.center();
    assert!(over(&mut r, middle));
    // a window in the middle of the program's own
    r.a.confirm_bake = true;
    r.frame(vec![]);
    r.frame(vec![]);
    assert!(!over(&mut r, egui::pos2(700.0, 450.0)));
    assert!(over(&mut r, egui::pos2(700.0, 250.0)), "beside it as before");
    r.a.confirm_bake = false;
    r.frame(vec![]);
    assert!(over(&mut r, egui::pos2(700.0, 450.0)));
}

#[test]
fn a_body_is_named_in_the_panel() {
    let mut r = Run::new();
    let b = BodyId(r.add("10"), 0);
    r.shown();
    r.a.sel = vec![Sel::Body(b)];
    r.frame(vec![]);
    r.click("body-name");
    r.key(egui::Key::A, egui::Modifiers::COMMAND);
    for c in ["L", "i", "d"] {
        r.frame(vec![egui::Event::Text(c.into())]);
        r.frame(vec![]);
    }
    assert!(!r.a.doc.body_names.contains_key(&b), "not at every letter");
    r.key(egui::Key::Enter, egui::Modifiers::NONE);
    assert_eq!(r.a.doc.body_names.get(&b).map(String::as_str), Some("Lid"));
}

#[test]
fn several_bodies_are_named_for_a_derived_design() {
    let part = folder("parts").join("Two.construct");
    let mut d = Document::new("two");
    for (n, name) in ["Lid", "Box"].iter().enumerate() {
        let id = Command::AddFeature { name: None, kind: sized(&format!("{}", 8 - n)), index: None }.apply(&mut d).unwrap().feature.unwrap();
        Command::RenameBody { body: BodyId(id, 0), name: name.to_string() }.apply(&mut d).unwrap();
    }
    construct_io::save(&d, &part).unwrap();
    let mut r = Run::new();
    r.a.derive_from(&part);
    r.shown();
    for _ in 0..3 {
        r.frame(vec![]);
    }
    r.click("derive-bodies");
    for c in "Lid, Box".chars() {
        r.frame(vec![egui::Event::Text(c.to_string())]);
    }
    assert!(matches!(&r.a.dialog.as_ref().unwrap().kind, FeatureKind::Derive { bodies, .. } if *bodies == ["Lid", "Box"]), "{:?}", r.a.dialog.as_ref().unwrap().kind);
}

/// Ruled on what is drawn: one line that was selected before the tool, then all of the sketch, and back to edges.
#[test]
fn ruled_stands_on_sketch_curves() {
    let mut r = Run::new();
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [20.0, 10.0]);
    let sk = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] }, index: None }).unwrap().feature.unwrap();
    r.shown();
    r.a.cam = crate::camera::Camera { target: DVec3::new(10.0, 5.0, 0.0), distance: 80.0, ..r.a.cam.clone() };
    r.a.ui_cfg.sel_curves = true;
    (0..3).for_each(|_| r.frame(vec![]));
    r.click_on(DVec3::new(9.0, 0.0, 0.0));
    assert!(matches!(&r.a.sel[..], [Sel::Sketched { part: Part::Curve(_), .. }]), "{:?}", r.a.sel);
    r.a.run_tool("ruled");
    r.shown();
    (0..2).for_each(|_| r.frame(vec![]));
    let area = |r: &Run| r.a.scene.as_ref().unwrap().bodies.iter().map(|b| if let SceneBodyKind::Sheet { area, .. } = &b.kind { *area } else { 0.0 }).sum::<f64>();
    let on = |r: &Run| if let Some(Dialog { kind: FeatureKind::Ruled { sketch, curves, .. }, .. }) = &r.a.dialog { (*sketch, curves.len()) } else { panic!("{:?}", r.a.log) };
    assert_eq!(on(&r), (Some(sk), 1));
    assert!((area(&r) - 200.0).abs() < 1e-6, "{} {:?}", area(&r), r.a.scene.as_ref().unwrap().status);
    r.click("ruled-on-edges");
    (0..2).for_each(|_| r.frame(vec![]));
    assert_eq!(on(&r), (None, 0));
    r.click("ruled-on-sketch");
    (0..2).for_each(|_| r.frame(vec![]));
    assert_eq!(on(&r), (Some(sk), 0));
    r.key(egui::Key::Enter, Default::default());
    r.shown();
    assert!(r.a.dialog.is_none() && (area(&r) - 600.0).abs() < 1e-6, "{} {:?}", area(&r), r.a.log);
}

/// A circle in a rectangle: the disc is a profile like the plate round it, clicked before the tool or after it.
#[test]
fn a_shape_within_a_shape_is_picked() {
    use std::f64::consts::PI;
    // (the view goes to the first body by itself)
    let look = |r: &mut Run| {
        r.a.cam = crate::camera::Camera { target: DVec3::new(20.0, 10.0, 0.0), distance: 120.0, ..r.a.cam.clone() };
        (0..3).for_each(|_| r.frame(vec![]));
    };
    for first in [true, false] {
        let mut r = Run::new();
        let mut s = Sketch2d::default();
        s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
        let disc = s.add_circle([20.0, 10.0], 5.0).0.to_string();
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] }, index: None }).unwrap();
        r.shown();
        look(&mut r);
        if first {
            r.click_on(DVec3::new(21.0, 11.0, 0.0));
            assert!(matches!(&r.a.sel[..], [Sel::Sketched { part: Part::Profile(k), .. }] if *k == disc), "{:?}", r.a.sel);
        }
        r.a.run_tool("extrude");
        r.shown();
        (0..2).for_each(|_| r.frame(vec![]));
        look(&mut r);
        if !first {
            r.click_on(DVec3::new(21.0, 11.0, 0.0));
            r.shown();
        }
        let Some(Dialog { kind: FeatureKind::Extrude { profiles, extent, .. }, .. }) = &mut r.a.dialog else { panic!("{:?}", r.a.log) };
        assert_eq!(*profiles, [disc.clone()], "first {first}");
        *extent = Extent::Distance("4".into());
        r.a.want += 1;
        r.shown();
        let volume = |r: &Run| r.a.scene.as_ref().unwrap().bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).sum::<f64>();
        assert!((volume(&r) - 100.0 * PI).abs() < 1e-6, "{first}: {}", volume(&r));
        // the plate as well, and the hole is gone
        look(&mut r);
        r.click_on(DVec3::new(2.0, 2.0, 0.0));
        r.shown();
        assert!((volume(&r) - 3200.0).abs() < 1e-6, "{first}: {} {:?}", volume(&r), r.a.dialog.as_ref().map(|d| &d.kind));
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        assert!(r.a.dialog.is_none() && (volume(&r) - 3200.0).abs() < 1e-6, "{:?}", r.a.log);
    }
}

/// A plate with a line across and a disc over its edge: each piece is clicked, and what the line parts comes together again.
#[test]
fn shapes_between_curves_are_picked() {
    use std::f64::consts::PI;
    let look = |r: &mut Run| {
        r.a.cam = crate::camera::Camera { target: DVec3::new(20.0, 10.0, 0.0), distance: 120.0, ..r.a.cam.clone() };
        (0..3).for_each(|_| r.frame(vec![]));
    };
    let mut r = Run::new();
    let mut s = Sketch2d::default();
    s.add_rectangle([0.0, 0.0], [40.0, 20.0]);
    s.add_line_xy([10.0, 0.0], [10.0, 20.0]);
    s.add_circle([40.0, 10.0], 6.0);
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] }, index: None }).unwrap();
    r.shown();
    look(&mut r);
    r.a.run_tool("extrude");
    r.shown();
    (0..2).for_each(|_| r.frame(vec![]));
    let volume = |r: &Run| r.a.scene.as_ref().unwrap().bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).sum::<f64>();
    let half = 18.0 * PI;
    // left of the line; right of it, less half the disc; that half; the half outside
    let mut want = 0.0;
    for (at, area) in [([5.0, 10.0], 200.0), ([20.0, 10.0], 600.0 - half), ([37.0, 10.0], half), ([43.0, 10.0], half)] {
        look(&mut r);
        r.click_on(DVec3::new(at[0], at[1], 0.0));
        r.shown();
        want += 10.0 * area;
        assert!((volume(&r) - want).abs() < 1e-6 * want, "{at:?}: {} for {want}, {:?}", volume(&r), r.a.scene.as_ref().unwrap().status);
    }
    // and one of them out again
    r.click_on(DVec3::new(5.0, 10.0, 0.0));
    r.key(egui::Key::Enter, Default::default());
    r.shown();
    assert!(r.a.dialog.is_none() && (volume(&r) - want + 2000.0).abs() < 1e-6 * want, "{} {:?}", volume(&r), r.a.log);
}

/// A skeleton: only its sketch is ticked, and comes as a step of its own that Extrude works on; one undo takes all of it back.
#[test]
fn a_sketch_of_another_design_is_brought() {
    let part = folder("skeleton").join("Frame.construct");
    let mut d = Document::new("frame");
    let mut s = Sketch2d::default();
    s.add_circle([0.0, 0.0], 5.0);
    let ring = Command::AddFeature { name: Some("Rim".into()), kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XZ), sketch: s, projected: vec![] }, index: None }.apply(&mut d).unwrap().feature.unwrap();
    construct_io::save(&d, &part).unwrap();
    let mut r = Run::new();
    r.a.derive_from(&part);
    r.shown();
    (0..3).for_each(|_| r.frame(vec![]));
    r.click("derive-no-bodies");
    (0..2).for_each(|_| r.frame(vec![]));
    r.click(&format!("bring-step-{}", ring.0));
    r.frame(vec![]);
    r.key(egui::Key::Enter, Default::default());
    r.shown();
    assert!(r.a.dialog.is_none() && r.a.doc.features.len() == 2 && r.a.doc.features[1].name == "Rim", "{:?}", r.a.log);
    let rim = r.a.doc.features[1].id;
    let s = r.a.scene.clone().unwrap();
    assert!(s.errors() == 0 && s.sketches[&rim].regions.len() == 1, "{:?}", s.status);
    // clicked in the view like any other
    r.a.cam = crate::camera::Camera { target: DVec3::ZERO, distance: 60.0, ..r.a.cam.clone() };
    (0..3).for_each(|_| r.frame(vec![]));
    r.click_on(DVec3::new(1.0, 0.0, 1.0));
    assert!(matches!(&r.a.sel[..], [Sel::Sketched { sketch, .. }] if *sketch == rim), "{:?}", r.a.sel);
    r.a.sel.clear();
    r.a.undo();
    assert!(r.a.doc.features.is_empty(), "{:?}", r.a.doc.features);
}

#[test]
fn escape_ends_a_pick_with_a_drawing_sheet_shown() {
    let mut r = Run::new();
    r.add("10");
    r.shown();
    r.a.set_space(crate::workspace::Space::Drawing);
    r.frame(vec![]);
    for tool in ["combinegroups", "sketch", "measure"] {
        r.a.run_tool(tool);
        let waits = |a: &App| a.waiting.is_some() || a.pick_sketch_plane || a.measuring.on;
        assert!(waits(&r.a), "{tool}");
        r.key(egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!waits(&r.a), "{tool}");
    }
}

/// A step that comes to very many triangles asks first, in the dialog, and is made on OK alone.
#[test]
fn very_many_triangles_are_said_first() {
    let mut r = Run::new();
    let body = BodyId(r.add("30"), 0);
    let op = |cell: &str, wall: &str| MeshOp::Lattice { surface: Default::default(), cell: cell.into(), wall: wall.into(), skin: "0".into(), detail: String::new(), large: None };
    r.a.open_dialog(FeatureKind::MeshEdit { body, op: op("15", "3") }, Field::Body);
    r.shown();
    r.frame(vec![]);
    assert!(!r.a.handle_rects.contains_key("dialog-large"), "a coarse one asks nothing");
    r.a.dialog.as_mut().unwrap().kind = FeatureKind::MeshEdit { body, op: op("4", "0.45") };
    r.a.want += 1;
    r.shown();
    r.frame(vec![]);
    r.frame(vec![]);
    let had = r.a.doc.features.len();
    assert!(r.a.handle_rects.contains_key("dialog-large") && r.a.dialog.as_ref().unwrap().many.is_some());
    let triangles = |r: &Run| r.a.scene.as_ref().unwrap().bodies.iter().map(|b| b.mesh.indices.len() / 3).sum::<usize>();
    assert_eq!(triangles(&r), 12, "not made as a preview");
    // another size is another question
    if let FeatureKind::MeshEdit { op: MeshOp::Lattice { cell, .. }, .. } = &mut r.a.dialog.as_mut().unwrap().kind { *cell = "3.9".into(); }
    r.a.want += 1;
    r.frame(vec![]);
    assert!(r.a.dialog.as_ref().unwrap().many.is_none());
    r.shown();
    r.frame(vec![]);
    assert!(r.a.dialog.as_ref().unwrap().many.is_some());
    r.a.commit_dialog();
    assert!(r.a.dialog.is_none() && r.a.doc.features.len() == had + 1);
    r.shown();
    assert!(triangles(&r) > construct_model::MOST_LATTICE, "{}", triangles(&r));
}

/// Rows of the browser and cells of the timeline that are scrolled out of sight are left out:
/// what is in sight is the same as with all of them, which a screen reader gets.
#[test]
fn leaving_out_what_is_out_of_sight_shows() {
    let mut seen: Vec<Vec<Vec<String>>> = vec![];
    let mut drawn = vec![];
    for all in [true, false] {
        let mut r = Run::new();
        if all {
            r.ctx.enable_accesskit();
        }
        let made: Vec<BodyId> = (0..120).map(|_| BodyId(r.add("10"), 0)).collect();
        // half of them in components, one inside another, and not in the order they were made
        let part = |name: &str, parent: &str, b: &[BodyId]| construct_model::Component { name: name.into(), parent: parent.into(), bodies: b.iter().rev().copied().collect(), ..Default::default() };
        r.a.apply(Command::SetComponents { components: vec![part("A", "", &made[..30]), part("B", "A", &made[30..45]), part("C", "", &made[45..60])] }).unwrap();
        assert_eq!(r.shown(), 120);
        // the time it took is written at the bottom
        r.a.scene.as_mut().unwrap().stats.millis = 0.0;
        (0..3).for_each(|_| r.frame(vec![]));
        let mut of = vec![];
        let mut most = 0;
        let steps = [(egui::pos2(100.0, 500.0), egui::vec2(0.0, 0.0)), (egui::pos2(100.0, 500.0), egui::vec2(0.0, -700.0)), (egui::pos2(100.0, 500.0), egui::vec2(0.0, -90000.0)), (egui::pos2(600.0, 855.0), egui::vec2(-400.0, 0.0)), (egui::pos2(600.0, 855.0), egui::vec2(-90000.0, 0.0)), (egui::pos2(100.0, 500.0), egui::vec2(0.0, 1500.0))];
        for (at, by) in steps {
            r.frame(vec![egui::Event::PointerMoved(at)]);
            r.frame(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: by, phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: egui::Modifiers::NONE }]);
            (0..30).for_each(|_| r.frame(vec![]));
            most = most.max(r.shapes.len());
            let words = |s: &egui::Shape| if let egui::Shape::Text(t) = s { t.galley.text().to_string() } else { String::new() };
            of.push(r.shapes.iter().filter(|s| s.clip_rect.intersects(s.shape.visual_bounding_rect())).map(|s| format!("{:?} {}", s.shape.visual_bounding_rect(), words(&s.shape))).collect());
        }
        seen.push(of);
        drawn.push(most);
    }
    let names = |s: &[String]| s.iter().filter(|w| w.contains("Body")).count();
    for (i, (a, b)) in seen[0].iter().zip(&seen[1]).enumerate() {
        assert!(names(a) > 10, "step {i}: {}", names(a));
        assert_eq!(a, b, "step {i}");
    }
    // the steps did scroll
    assert!(seen[1].windows(2).all(|w| w[0] != w[1]));
    assert!(drawn[1] <= drawn[0], "{drawn:?}");
}

/// Every sign the program writes is one its fonts have: others come out as empty boxes.
#[test]
fn the_fonts_have_every_sign_that_is_written() {
    let mut r = Run::new();
    r.frame(vec![]);
    let mut missing = std::collections::BTreeSet::new();
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut seen = 0;
    for part in ["construct-app", "construct-io", "construct-model"] {
        for file in std::fs::read_dir(crates.join(part).join("src")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "rs")) {
            let text = std::fs::read_to_string(&file).unwrap();
            for (n, line) in text.lines().enumerate().filter(|l| !l.1.trim_start().starts_with("//")) {
                // what stands between quotes
                for c in line.split('"').skip(1).step_by(2).flat_map(str::chars).filter(|c| !c.is_ascii()) {
                    seen += 1;
                    if !r.has_glyph(c) {
                        missing.insert(format!("{c} (U+{:04X}) in {}:{}", c as u32, file.file_name().unwrap().to_string_lossy(), n + 1));
                    }
                }
            }
        }
    }
    assert!(seen > 100 && !r.has_glyph('\u{23EE}'), "{seen}: this test can tell");
    assert!(missing.is_empty(), "{missing:#?}");
}

/// Construct works on its own computer: nothing but the look for a newer version (update.rs) reaches out to a network.
#[test]
fn only_the_update_check_goes_online() {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let (mut looked, mut found, mut knows) = (0, vec![], false);
    let mut folders: Vec<_> = std::fs::read_dir(crates).unwrap().flatten().map(|e| e.path().join("src")).filter(|p| p.is_dir()).collect();
    while let Some(folder) = folders.pop() {
        for path in std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()) {
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            looked += 1;
            let update = path.ends_with("construct-app/src/update.rs");
            // (put together here, so that this file does not find itself)
            let ways = ["ur\u{65}q::", "re\u{71}west", "Tcp\u{53}tream", "Tcp\u{4c}istener", "Udp\u{53}ocket", "ToSocket\u{41}ddrs"];
            for (n, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate().filter(|l| ways.iter().any(|w| l.1.contains(w))) {
                if update { knows = true } else { found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim())) }
            }
        }
    }
    assert!(looked > 60 && knows, "{looked}: this test can tell");
    assert!(found.is_empty(), "{found:#?}");
}

/// Bake replaces what is before the marker, and what comes after still finds its edge.
#[test]
fn baked_up_to_the_marker() {
    let mut r = Run::new();
    let a = r.add("10");
    let b = BodyId(a, 0);
    let mut edge = [format!("{a}:+x"), format!("{a}:+y")];
    edge.sort();
    let edges = vec![construct_model::EdgeRef { body: b, name: edge.join("&"), hint: None }];
    let id = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Fillet { edges, radius: "2".into(), radius_end: String::new(), how: Default::default() }, index: None }).unwrap().feature.unwrap();
    r.a.apply(Command::SetBodyColour { body: b, rgb: [1.0, 0.0, 0.0] }).unwrap();
    r.shown();
    let size = |r: &Run| match &r.a.scene.as_ref().unwrap().body(b).unwrap().kind {
        construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
        k => panic!("{k:?}"),
    };
    let was = size(&r);
    r.a.apply(Command::SetRollback { at: Some(1) }).unwrap();
    r.a.confirm_bake = true;
    r.frame(vec![]);
    r.frame(vec![]);
    let go = r.there().into_iter().find(|w| w.name == "Bake").unwrap().rect.center();
    r.click_at(go);
    assert!(!r.a.confirm_bake && matches!(r.a.doc.features[0].kind, FeatureKind::Base { .. }), "{:?}", r.a.doc.features);
    assert_eq!((r.a.doc.features[1].id, r.a.doc.body_appearance[&b]), (id, [1.0, 0.0, 0.0]));
    r.a.apply(Command::SetRollback { at: None }).unwrap();
    r.shown();
    assert!((size(&r) - was).abs() < 1e-9);
}

/// The words of two annotations at one place stand clear of each other, and one that stands aside
/// goes with the pointer from where it is seen, not from its own place.
#[test]
fn words_that_stand_aside_are_dragged_from_there() {
    use construct_drawing::AnnotationKind;
    use construct_model::callout::{Callout, On, Says, Spot};
    let mut r = Run::new();
    let body = BodyId(r.add("20"), 0);
    r.shown();
    let on = Spot { on: On::Face(FaceRef { body, name: r.a.scene.as_ref().unwrap().body(body).unwrap().face_names[0].clone(), hint: None }), at: DVec3::splat(0.5) };
    let note = |text: &str| Callout { id: 0, on: vec![on.clone()], says: Says::Symbol(AnnotationKind::Note { text: text.into() }), offset: DVec3::new(0.0, 0.0, 15.0) };
    r.a.apply(Command::SetCallouts { callouts: vec![note("DEBURR"), note("DRY")] });
    r.shown();
    let see = |r: &mut Run| {
        (0..4).for_each(|_| r.frame(vec![]));
        ["callout0", "callout1"].map(|n| r.a.handle_rects[n])
    };
    let [a, b] = see(&mut r);
    assert!(!a.intersects(b), "{a:?} {b:?}");
    // they are left where they were put, in the design
    assert_eq!(r.a.doc.callouts[0].offset, r.a.doc.callouts[1].offset);
    let by = egui::vec2(90.0, -60.0);
    r.drag(b.center(), b.center() + by, egui::Modifiers::NONE);
    let [a2, b2] = see(&mut r);
    assert!((b2.center() - b.center() - by).length() < 1.5, "{b:?} {b2:?}");
    // the other has room now, and is where it was put: half of what they were apart
    assert!((a2.min.y - a.min.y - (b.min.y - a.min.y) / 2.0).abs() < 1.0 && (a2.min.x - a.min.x).abs() < 1.0, "{a:?} {b:?} {a2:?}");
    assert_ne!(r.a.doc.callouts[0].offset, r.a.doc.callouts[1].offset);
}

/// The view is moved with the middle button and turned with the right one from anywhere in it, also from
/// on top of a symbol or a handle: that stays as it is, and only the left button takes hold of it.
#[test]
fn looking_around_takes_nothing_along() {
    use construct_drawing::AnnotationKind;
    use construct_model::callout::{Callout, On, Says, Spot};
    use egui::PointerButton::{Middle, Primary, Secondary};
    for (handle, tool) in [("callout0", None), ("move-z", Some("move"))] {
        let mut r = Run::new();
        let body = BodyId(r.add("20"), 0);
        r.shown();
        let on = Spot { on: On::Face(FaceRef { body, name: r.a.scene.as_ref().unwrap().body(body).unwrap().face_names[0].clone(), hint: None }), at: DVec3::splat(0.5) };
        r.a.apply(Command::SetCallouts { callouts: vec![Callout { id: 0, on: vec![on], says: Says::Symbol(AnnotationKind::Note { text: "DEBURR".into() }), offset: DVec3::new(0.0, 0.0, 15.0) }] });
        r.shown();
        if let Some(t) = tool {
            r.a.run_tool(t);
            r.shown();
            (0..3).for_each(|_| r.frame(vec![]));
            r.click("move-faces");
            let b = r.a.scene.as_ref().unwrap().body(body).unwrap().mesh.positions.iter().map(|p| DVec3::from(p.map(f64::from))).fold([DVec3::MAX, DVec3::MIN], |[a, b], p| [a.min(p), b.max(p)]);
            r.click_on(((b[0] + b[1]) / 2.0).with_z(b[1].z));
            r.shown();
        }
        for (with, takes) in [(Middle, false), (Secondary, false), (Primary, true)] {
            (0..4).for_each(|_| r.frame(vec![]));
            let state = |r: &Run| (serde_json::to_string(&r.a.doc).unwrap(), serde_json::to_string(&r.a.dialog.as_ref().map(|d| &d.kind)).unwrap());
            let eye = |r: &Run| r.a.cam.ray(r.a.viewport_size / 2.0, r.a.viewport_size);
            let (was, looked) = (state(&r), eye(&r));
            let from = r.a.handle_rects[handle].center();
            r.drag_with(with, from, from + egui::vec2(60.0, -45.0), egui::Modifiers::NONE);
            r.shown();
            assert_eq!(state(&r) != was, takes, "{handle} {with:?}");
            assert_eq!(eye(&r) != looked, !takes, "{handle} {with:?}");
        }
    }
}

/// Middle-drag moves the view and right-drag turns it, the other way round with Shift; the older way can be chosen. Settings of
/// older versions, which all say theirs, get the new one. A right-click that does not drag still opens the menu.
#[test]
fn the_middle_button_pans_and_the_right_one_orbits() {
    use egui::PointerButton::{Middle, Secondary};
    let old: crate::workspace::UiSettings = serde_json::from_str(r#"{"middle_pans": false, "zoom_speed": 2.0}"#).unwrap();
    assert!(old.middle_pans && old.zoom_speed == 2.0);
    let kept: crate::workspace::UiSettings = serde_json::from_str(&serde_json::to_string(&crate::workspace::UiSettings { middle_pans: false, ..Default::default() }).unwrap()).unwrap();
    assert!(!kept.middle_pans);
    for (new, button, shift, turns) in [(true, Middle, false, false), (true, Secondary, false, true), (true, Middle, true, true), (true, Secondary, true, false), (false, Middle, false, true), (false, Secondary, false, false), (false, Middle, true, false), (false, Secondary, true, false)] {
        let mut r = Run::new();
        r.add("20");
        r.shown();
        assert!(r.a.ui_cfg.middle_pans);
        r.a.ui_cfg.middle_pans = new;
        (0..4).for_each(|_| r.frame(vec![]));
        let eye = |r: &Run| r.a.cam.ray(r.a.viewport_size / 2.0, r.a.viewport_size);
        let (o, d) = eye(&r);
        let mid = r.a.viewport_rect.center();
        let held = if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE };
        r.drag_with(button, mid, mid + egui::vec2(80.0, 30.0), held);
        let (o2, d2) = eye(&r);
        assert!(o.distance(o2) > 1e-3, "{new} {button:?} {shift}: nothing moved");
        assert_eq!(d.distance(d2) > 1e-6, turns, "{new} {button:?} {shift}");
        assert!(r.a.radial.is_none(), "{new} {button:?} {shift}: a drag opened the menu");
        if button == Secondary && !shift {
            r.frame(vec![egui::Event::PointerButton { pos: mid, button, pressed: true, modifiers: held }]);
            r.frame(vec![egui::Event::PointerButton { pos: mid, button, pressed: false, modifiers: held }]);
            assert!(r.a.radial.is_some(), "a right-click opens the menu");
        }
    }
}

/// A strength study by clicks: with the elements it takes by itself, then with cubes. The answer says which,
/// has both to compare, and its report as well.
#[test]
fn a_strength_study_says_what_it_was_made_with() {
    let mut r = Run::new();
    r.size = egui::vec2(1400.0, 2200.0);
    let id = r.add("20");
    r.shown();
    let face = |n: &str| FaceRef { body: BodyId(id, 0), name: format!("{id}:{n}"), hint: None };
    let study = StressStudy {
        name: "Press".into(),
        body: BodyId(id, 0),
        cell: "5 mm".into(),
        material: "Steel".into(),
        fixed: vec![face("-z")],
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: vec![face("+z")], force: ["0", "0", "-1000"].map(String::from) }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    r.a.apply(Command::SetStudies { studies: vec![study] });
    r.shown();
    r.a.run_tool("stress");
    let run = |r: &mut Run| {
        (0..3).for_each(|_| r.frame(vec![]));
        r.click("sim-run");
        let since = Instant::now();
        while r.a.stress_rx.is_some() || r.a.stress_result.is_none() {
            r.frame(vec![]);
            // it grows with the computer's load, not with what it does
            assert!(since.elapsed().as_secs() < 300);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        (0..3).for_each(|_| r.frame(vec![]));
        r.a.stress_result.clone().unwrap()
    };
    let first = run(&mut r);
    assert_eq!(first.kind, construct_fea::Kind::Surface);
    assert!(r.a.report().unwrap().1.contains("elements on the surface"));
    r.click("stress-elements-cubes");
    assert_eq!(r.a.study_draft.as_ref().unwrap().elements, construct_model::StudyElements::Cubes);
    let second = run(&mut r);
    assert_eq!((second.kind, second.elements), (construct_fea::Kind::Cubes, 64));
    assert!(r.a.report().unwrap().1.contains("cubes of 5.000 mm"));
    // cubes cannot go beyond the linear study; elements on the surface can, and the panel and report tell of it
    assert!(r.a.study_draft.as_ref().unwrap().beyond.is_none(), "the usual study unless asked");
    r.click("stress-bend-yields");
    r.click("stress-elements-auto");
    let b = r.a.study_draft.as_ref().unwrap().beyond.clone();
    assert!(b.yields && b.let_go && !b.large);
    let third = run(&mut r);
    let p = third.path.as_ref().unwrap();
    assert!(p.reached == 1.0 && p.plastic == Some(0.0) && p.left.is_some_and(|l| l.0 < 1e-6));
    // the longest lines of all must not push the panel wider, neither at once nor little by little
    let wide = |r: &Run| r.a.handle_rects["sim-run"].width();
    let before = wide(&r);
    (0..60).for_each(|_| r.frame(vec![]));
    assert!((wide(&r) - before).abs() < 0.5 && before < 400.0, "{before} {}", wide(&r));
    let page = r.a.report().unwrap().1;
    assert!(page.contains("Load against movement") && page.contains("Load reached") && page.contains("none: it does not yield") && page.contains("Yielding") && page.contains("springs back all the way"));
    // drawn as it moves, a round number of times larger, and back again
    let body = BodyId(id, 0);
    assert!(r.a.sim_moves(body).is_none());
    r.click("moved-larger");
    let (moves, times) = r.a.sim_moves(body).unwrap();
    let drawn = times * moves.most;
    assert!((0.7..=2.001).contains(&drawn), "a tenth of 20 mm, or the round number below: {drawn}");
    assert!(moves.at(DVec3::new(10.0, 10.0, 20.0)).z < 0.0 && moves.at(DVec3::ZERO).length() < 1e-3 * moves.most);
    r.click("moved-true");
    assert_eq!(r.a.sim_moves(body).unwrap().1, 1.0);
    r.click("moved-not");
    assert!(r.a.sim_moves(body).is_none());
    r.click("stress-bend-usual");
    assert_eq!(r.a.study_draft.as_ref().unwrap().beyond, Default::default());
    // the load at once: each moment can be looked at, its highest first, and the chart tells of the places read
    r.click("stress-event-sudden");
    let wide = r.a.handle_rects["sim-run"].width();
    let sudden = run(&mut r);
    let t = sudden.times.clone().unwrap();
    assert!(t.seconds.len() > 50 && r.a.moved.moment == t.top && sudden.plain().unwrap().contains("times as far as if the load rested on it"));
    let at_top = r.a.sim_moves(body).unwrap().0.at(DVec3::new(10.0, 10.0, 20.0)).z;
    r.click("time-slider");
    let mid = r.a.moved.moment;
    assert!(mid != t.top && (mid as f64 / t.seconds.len() as f64 - 0.5).abs() < 0.1, "{mid}");
    assert!(r.a.sim_moves(body).unwrap().0.at(DVec3::new(10.0, 10.0, 20.0)).z != at_top);
    r.click("time-top");
    assert_eq!(r.a.moved.moment, t.top);
    r.click("time-chart");
    assert!((r.a.moved.moment as f64 / t.seconds.len() as f64 - 0.5).abs() < 0.1);
    r.click("time-play");
    let from = r.a.moved.moment;
    let since = Instant::now();
    while r.a.moved.moment == from {
        r.frame(vec![]);
        assert!(since.elapsed().as_secs() < 60, "it does not play");
    }
    r.click("time-play");
    assert!((r.a.handle_rects["sim-run"].width() - wide).abs() < 0.5);
    let page = r.a.report().unwrap().1;
    assert!(page.contains("the load is there at once") && page.contains("Highest stress (MPa)") && page.contains("At rest it would move"));
    // a fall needs nothing that holds it
    r.click("stress-event-falls");
    let mut st = r.a.study_draft.clone().unwrap();
    (st.fixed, st.loads) = (vec![], vec![]);
    r.a.study_draft = Some(st);
    let falls = run(&mut r);
    let words = falls.plain().unwrap();
    assert!(words.contains("hits the floor at 4.4 m/s") && falls.times.as_ref().unwrap().floor.iter().any(|f| *f > 0.0), "{words}");
    r.click("stress-event-no");
    assert!(r.a.study_draft.as_ref().unwrap().event.is_none());
    // how it swings, hanging free: a list, each shown swinging, and what a motor does to it
    (0..3).for_each(|_| r.frame(vec![]));
    r.click("sim-swings");
    assert!(r.a.swing_rx.is_some());
    let since = Instant::now();
    while r.a.swing_rx.is_some() || r.a.moved.swings.is_empty() {
        r.frame(vec![]);
        assert!(r.a.sim.error.is_none() && since.elapsed().as_secs() < 300, "{:?}", r.a.sim.error);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    (0..3).for_each(|_| r.frame(vec![]));
    let often: Vec<f64> = r.a.moved.swings.iter().map(|s| s.0).collect();
    assert!(often.len() == 6 && often.windows(2).all(|w| w[0] <= w[1]) && often[0] > 1000.0, "{often:?}");
    assert!(r.a.moved.picked == Some(0) && r.a.moved.show_buckled);
    let shape = r.a.sim_moves(body).unwrap().0;
    r.click("swing-2");
    assert!(r.a.moved.picked == Some(2) && !Arc::ptr_eq(&shape, &r.a.sim_moves(body).unwrap().0));
    assert!((r.a.handle_rects["sim-run"].width() - wide).abs() < 0.5);
    // 1000 N on 400 mm² make 2.5 MPa, a little more at the held edge
    for a in [&first, &second] {
        assert!((2.0..6.0).contains(&a.max_von_mises), "{}", a.max_von_mises);
    }
}

/// Where the card takes too long for shadows they are off after a while, told of once, and stay on
/// when they are switched on again by hand; where all is slow they stay.
#[test]
fn shadows_that_take_too_long_are_switched_off_once() {
    // so many milliseconds on the card, ten frames in a second
    let slow = |r: &mut Run, with: f32, without: f32| {
        let from = r.a.log.len();
        for _ in 0..60 {
            let on = r.a.shadows_now();
            r.a.clock.took.lock().unwrap().push((if on { with } else { without } / 1e3, on));
            r.a.started = r.a.started.checked_sub(std::time::Duration::from_millis(100)).unwrap();
            r.frame(vec![]);
        }
        r.a.log[from..].iter().filter(|l| l.0.contains("Shadows in the view are switched off")).count()
    };
    let set = || {
        let mut r = Run::new();
        r.add("20");
        r.shown();
        r.a.ui_cfg.live_light = true;
        r.frame(vec![]);
        r
    };
    for (with, without) in [(90.0, 90.0), (40.0, 1.0)] {
        let mut r = set();
        assert_eq!(slow(&mut r, with, without), 0);
        assert!(r.a.shadows_now());
    }
    let mut r = set();
    assert_eq!(slow(&mut r, 90.0, 5.0), 1);
    assert!(!r.a.ui_cfg.live_shadows && !r.a.ui_cfg.live_shadows_kept);
    // by hand, in the menu of the bar below
    let r_view = r.a.viewport_rect;
    r.click_at(r_view.center_bottom() + egui::vec2(17.0, -26.0));
    let tick = r.there().into_iter().find(|w| w.name == "Shadows in that light").expect("it is in the menu").rect;
    r.click_at(egui::pos2(tick.min.x + 8.0, tick.center().y));
    assert!(r.a.ui_cfg.live_shadows && r.a.ui_cfg.live_shadows_kept);
    r.a.slow = Default::default();
    assert_eq!(slow(&mut r, 90.0, 5.0), 0);
    assert!(r.a.shadows_now());
}

/// Reduce in the dialog of Mesh Edit: by deviation, by number, on a grid and back.
#[test]
fn a_mesh_is_reduced_by_clicks() {
    let mut r = Run::new();
    let solid = BodyId(r.add("20"), 0);
    let op = MeshOp::Lattice { surface: Default::default(), cell: "14".into(), wall: "3".into(), skin: "2".into(), detail: "1".into(), large: None };
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::MeshEdit { body: solid, op }, index: None }).unwrap();
    r.shown();
    let triangles = |r: &mut Run| {
        r.shown();
        (0..4).for_each(|_| r.frame(vec![]));
        let s = r.a.scene.as_ref().unwrap();
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        s.body(solid).unwrap().mesh.indices.len() / 3
    };
    let all = triangles(&mut r);
    r.a.open_dialog(FeatureKind::MeshEdit { body: solid, op: MeshOp::Repair }, Field::Body);
    triangles(&mut r);
    r.click("mesh-op3");
    let near = triangles(&mut r);
    assert!(near < all && near > 100, "{all} {near}");
    r.click("mesh-reduce1");
    let half = triangles(&mut r);
    assert!(half <= near / 2 && half + 2 >= near / 2, "{near} {half}");
    r.click("mesh-reduce2");
    assert!(triangles(&mut r) < all);
    assert!(matches!(&r.a.dialog.as_ref().unwrap().kind, FeatureKind::MeshEdit { op: MeshOp::Reduce { .. }, .. }));
    r.click("mesh-reduce0");
    assert_eq!(triangles(&mut r), near);
    r.a.commit_dialog();
    assert_eq!(triangles(&mut r), near);
}

/// Move on faces: chosen in its dialog, a face clicked and pulled along by its arrow; turned about
/// its middle; bodies again.
#[test]
fn faces_are_moved_by_clicks() {
    let mut r = Run::new();
    let id = BodyId(r.add("20"), 0);
    r.shown();
    let volume = |r: &mut Run| {
        r.shown();
        (0..3).for_each(|_| r.frame(vec![]));
        let s = r.a.scene.as_ref().unwrap();
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        if let SceneBodyKind::Solid { mass: Some(m), .. } = &s.body(id).unwrap().kind { (m.volume, m.centroid) } else { panic!() }
    };
    let (was, mid) = volume(&mut r);
    r.a.run_tool("move");
    volume(&mut r);
    r.click("move-faces");
    assert!(matches!(&r.a.dialog.as_ref().unwrap().kind, FeatureKind::MoveFaces { faces, .. } if faces.is_empty()) && r.a.dialog.as_ref().unwrap().field == Field::Faces);
    let top = r.a.scene.as_ref().unwrap().body(id).unwrap().mesh.positions.iter().map(|p| f64::from(p[2])).fold(f64::NEG_INFINITY, f64::max);
    r.click_on(DVec3::new(mid.x + 2.0, mid.y - 2.0, top));
    let set = |r: &mut Run, z: &str, turn: &str| {
        let Some(FeatureKind::MoveFaces { faces, translate, axis, angle }) = r.a.dialog.as_mut().map(|d| &mut d.kind) else { panic!() };
        assert_eq!(faces.len(), 1);
        (translate[2], *axis, *angle) = (z.into(), OriginAxis::Y, turn.into());
        r.a.want += 1;
    };
    set(&mut r, "5 mm", "0");
    let up = volume(&mut r).0;
    assert!((up / was - 1.25).abs() < 1e-9, "{was} {up}");
    // the arrows are where the face is now
    assert!(r.a.handle_rects.contains_key("move-z"), "{:?}", r.a.handle_rects.keys().collect::<Vec<_>>());
    set(&mut r, "0 mm", "10 deg");
    let (same, leaned) = volume(&mut r);
    assert!((same - was).abs() < 1e-6 && (leaned.x - mid.x).abs() > 0.1);
    r.a.commit_dialog();
    volume(&mut r);
    let kind = r.a.doc.features.last().unwrap().kind.clone();
    assert_eq!(serde_json::from_str::<FeatureKind>(&serde_json::to_string(&kind).unwrap()).unwrap(), kind);
    // and back to whole bodies
    r.a.run_tool("move");
    (0..3).for_each(|_| r.frame(vec![]));
    r.click("move-faces");
    (0..3).for_each(|_| r.frame(vec![]));
    r.click("move-bodies");
    assert!(matches!(&r.a.dialog.as_ref().unwrap().kind, FeatureKind::Move { .. }) && r.a.dialog.as_ref().unwrap().field == Field::Bodies);
}

/// A plane can be clicked in the view: by its tile on an empty canvas, and by its name where a part
/// stands before it.
#[test]
fn origin_planes_are_there_to_be_clicked() {
    for part in [false, true] {
        for (name, plane) in [("tile-XY", OriginPlane::XY), ("tile-XZ", OriginPlane::XZ), ("tile-YZ", OriginPlane::YZ)] {
            let mut r = Run::new();
            if part {
                r.add("20");
            }
            r.shown();
            (0..3).for_each(|_| r.frame(vec![]));
            assert!(!r.a.handle_rects.contains_key(name));
            r.a.run_tool("sketch");
            (0..2).for_each(|_| r.frame(vec![]));
            r.click(name);
            r.frame(vec![]);
            assert!(r.a.sketch.is_some(), "{name}");
            assert!(matches!(&r.a.doc.features.last().unwrap().kind, FeatureKind::Sketch { plane: PlaneRef::Origin(p), .. } if *p == plane), "{name}");
        }
    }
    // beside the name: the tile, where nothing is before it, and else the part's own face
    for part in [false, true] {
        let mut r = Run::new();
        if part {
            r.add("20");
        }
        r.shown();
        (0..3).for_each(|_| r.frame(vec![]));
        r.a.run_tool("sketch");
        (0..2).for_each(|_| r.frame(vec![]));
        let side = f64::from(r.a.model_extent) / 2.0 * 0.6;
        r.click_on(if part { DVec3::new(3.0, 0.0, 3.0) } else { DVec3::new(side * 0.9, side * 0.9, 0.0) });
        r.frame(vec![]);
        assert!(matches!(&r.a.doc.features.last().unwrap().kind, FeatureKind::Sketch { plane, .. } if matches!(plane, PlaneRef::Face(_)) == part), "{:?}", r.a.doc.features.last());
    }
}

#[test]
fn a_version_is_released_by_clicks_and_its_revision_goes_on_the_drawing() {
    use construct_io::versions;
    let mut r = Run::new();
    r.add("20");
    r.shown();
    let p = std::env::temp_dir().join(format!("construct-release-{}.construct", std::process::id()));
    construct_io::save(&r.a.doc, &p).unwrap();
    r.a.path = Some(p.clone());
    r.a.open_versions();
    let click = |r: &mut Run, name: &str| {
        (0..3).for_each(|_| r.frame(vec![]));
        r.click(name);
        r.frame(vec![]);
    };
    click(&mut r, "version-release1");
    click(&mut r, "release-what");
    r.frame(vec![egui::Event::Text("First issue".into())]);
    click(&mut r, "release-ok");
    let v = versions::list(&p).unwrap();
    let got = v[0].release.clone().unwrap();
    assert_eq!((got.rev.as_str(), got.what.as_str(), got.date.len()), ("A", "First issue", 10));
    // on the sheet, once
    let mut rows = vec![];
    assert_eq!(r.a.add_releases(&mut rows), Ok(1));
    assert_eq!(r.a.add_releases(&mut rows), Ok(0));
    assert_eq!(rows[0].rev, "A");
    click(&mut r, "version-take-back");
    assert!(versions::list(&p).unwrap()[0].release.is_none());
    std::fs::remove_file(&p).unwrap();
}

/// A long study says what it does, and Stop ends it soon in whichever part it is.
#[test]
#[ignore = "about a minute: a large study stopped again and again"]
fn a_long_study_tells_and_stops() {
    let mut r = Run::new();
    r.size = egui::vec2(1400.0, 2200.0);
    let id = r.add("20");
    r.shown();
    let face = |n: &str| FaceRef { body: BodyId(id, 0), name: format!("{id}:{n}"), hint: None };
    let study = StressStudy {
        name: "Press".into(),
        body: BodyId(id, 0),
        cell: "0.6 mm".into(),
        material: "Steel".into(),
        fixed: vec![face("-z")],
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: vec![face("+z")], force: ["0", "0", "-90000"].map(String::from) }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: construct_model::Beyond { yields: true, ..Default::default() },
        event: None,
    };
    r.a.apply(Command::SetStudies { studies: vec![study] });
    r.shown();
    r.a.run_tool("stress");
    (0..3).for_each(|_| r.frame(vec![]));
    let mut slowest: f64 = 0.0;
    for wait in [0.05, 0.3, 0.6, 1.0, 1.5, 2.0, 3.0, 4.5, 6.0, 8.0, 11.0, 15.0] {
        r.click("sim-run");
        let since = Instant::now();
        while since.elapsed().as_secs_f64() < wait && r.a.stress_rx.is_some() {
            r.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let doing = r.a.sim.doing.as_ref().unwrap().0.lock().unwrap().clone();
        assert!(r.a.handle_rects["sim-run"].width() < 400.0, "{doing} pushes the panel wider");
        r.click("sim-stop");
        let since = Instant::now();
        while r.a.stress_rx.is_some() {
            r.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        slowest = slowest.max(since.elapsed().as_secs_f64());
        println!("after {wait} s, at \"{doing}\": stopped in {:.2} s", since.elapsed().as_secs_f64());
        assert!(r.a.stress_result.is_none(), "nothing half done is shown");
        (0..3).for_each(|_| r.frame(vec![]));
    }
    println!("slowest {slowest:.2} s");
    // (0.8 s with 444,000 elements; more on a computer that has other work)
    assert!(slowest < 5.0);
}

/// Boundary Fill by its numbers in the view: two blocks that overlap make three cells; two are dropped, one again
/// taken in, and what is left is as large as those are.
#[test]
fn cells_are_chosen_by_their_numbers() {
    let mut r = Run::new();
    let mut ids = vec![];
    for x in ["0", "10"] {
        let [a, b, c] = ["20", "20", "20"].map(String::from);
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: a, y: b, z: c }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
        ids.push(BodyId(r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0));
    }
    r.shown();
    (0..4).for_each(|_| r.frame(vec![]));
    r.a.sel = ids.iter().map(|b| Sel::Body(*b)).collect();
    r.a.start_tool("bfill");
    r.shown();
    (0..4).for_each(|_| r.frame(vec![]));
    let kept = |r: &Run| match &r.a.dialog.as_ref().unwrap().kind { FeatureKind::BoundaryFill { cells, .. } => cells.clone(), _ => panic!("another dialog") };
    assert!(kept(&r).is_empty() && ["cell1", "cell2", "cell3"].iter().all(|c| r.a.handle_rects.contains_key(*c)) && !r.a.handle_rects.contains_key("cell4"));
    for (name, left) in [("cell2", vec![1, 3]), ("cell1", vec![3]), ("cell2", vec![2, 3])] {
        r.click(name);
        r.shown();
        r.frame(vec![]);
        let mut now = kept(&r);
        now.sort_unstable();
        assert_eq!(now, left, "after {name}");
    }
    r.key(egui::Key::Enter, egui::Modifiers::NONE);
    // each cell is 10 x 20 x 20, and a body of its own; the blocks are still there
    assert_eq!(r.shown(), 4);
    let s = r.a.scene.as_ref().unwrap();
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let made: Vec<f64> = s.bodies.iter().filter(|b| !ids.contains(&b.id)).map(|b| match &b.kind { SceneBodyKind::Solid { mass: Some(m), .. } => m.volume, _ => 0.0 }).collect();
    assert!(made.len() == 2 && made.iter().all(|v| (v - 4000.0).abs() < 1e-6), "{made:?}");
}

/// Emboss with its Wrap: a bar 80 wide on a post 40 wide is refused straight on, and goes round it once Wrap is
/// ticked, in its true size.
#[test]
fn a_bar_is_wrapped_round_a_post_by_clicks() {
    let mut r = Run::new();
    r.size = egui::vec2(1600.0, 1400.0);
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "20".into(), height: "40".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let body = BodyId(r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
    let plane = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ConstructionPlane { base: PlaneRef::Origin(OriginPlane::XZ), offset: "30".into() }, index: None }).unwrap().feature.unwrap();
    let mut sketch = construct_model::sketch::Sketch2d::default();
    sketch.add_rectangle([-40.0, 15.0], [40.0, 25.0]);
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Construction(plane), sketch, projected: vec![] }, index: None }).unwrap();
    r.shown();
    let volume = |r: &Run| match &r.a.scene.as_ref().unwrap().body(body).unwrap().kind { SceneBodyKind::Solid { mass: Some(m), .. } => m.volume, _ => 0.0 };
    let before = volume(&r);
    // of its three faces the one with the most triangles is the round one
    let b = r.a.scene.as_ref().unwrap().body(body).unwrap().clone();
    let many = |i: usize| b.mesh.tri_face.iter().filter(|f| **f as usize == i).count();
    let at = (0..b.face_names.len()).max_by_key(|i| many(*i)).unwrap();
    r.a.sel = vec![Sel::Face { body, name: b.face_names[at].clone(), hint: construct_model::Hint { point: DVec3::new(0.0, -20.0, 20.0), dir: -DVec3::Y, of: 0 } }];
    r.a.run_tool("emboss");
    r.shown();
    (0..4).for_each(|_| r.frame(vec![]));
    assert!(r.a.scene.as_ref().unwrap().errors() == 1);
    r.click("emboss-wrap");
    r.shown();
    (0..4).for_each(|_| r.frame(vec![]));
    r.key(egui::Key::Enter, egui::Modifiers::NONE);
    r.shown();
    assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0);
    let want = 800.0 * (21.0f64.powi(2) - 400.0) / 40.0;
    assert!((volume(&r) - before - want).abs() < 2e-3, "{} for {want}", volume(&r) - before);
    r.a.undo();
    r.shown();
    assert!((volume(&r) - before).abs() < 1e-9);
}

/// What the preferences change is changed in the window: the way the wheel zooms, the unit a new design has, and how
/// long unsaved work waits for its copy.
#[test]
fn preferences_do_what_they_say() {
    let mut r = Run::new();
    r.add("20");
    r.shown();
    let zoomed = |r: &mut Run| {
        (0..3).for_each(|_| r.frame(vec![]));
        let was = r.a.cam.distance;
        let at = r.a.viewport_rect.center();
        r.frame(vec![egui::Event::PointerMoved(at)]);
        r.frame(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, 1.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: egui::Modifiers::NONE }]);
        (0..20).for_each(|_| r.frame(vec![]));
        r.a.cam.distance / was
    };
    let click = |r: &mut Run, name: &str| {
        (0..3).for_each(|_| r.frame(vec![]));
        r.click(name);
        r.frame(vec![]);
    };
    let one = zoomed(&mut r);
    r.a.prefs = true;
    // (a window that opens for the first time takes no click in its first moments)
    (0..12).for_each(|_| r.frame(vec![]));
    click(&mut r, "pref-reverse");
    click(&mut r, "pref-in");
    // typed over what stands there
    click(&mut r, "pref-recovery");
    r.key(egui::Key::A, egui::Modifiers::COMMAND);
    r.frame(vec![egui::Event::Text("25".into())]);
    r.key(egui::Key::Enter, egui::Modifiers::NONE);
    r.a.prefs = false;
    assert_eq!(r.a.ui_cfg.recovery_minutes, 25);
    let other = zoomed(&mut r);
    assert!((one < 1.0) != (other < 1.0) && (one * other - 1.0).abs() < 1e-6, "{one} and {other}");
    // 24 minutes are not enough for a copy, 26 are
    let waited = |r: &mut Run, minutes: u64| {
        r.a.last_autosave = Instant::now().checked_sub(std::time::Duration::from_secs(60 * minutes)).unwrap();
        r.a.copied = None;
        r.frame(vec![]);
        r.a.copied.is_some()
    };
    assert_eq!((waited(&mut r, 24), waited(&mut r, 26)), (false, true));
    r.a.recovery.forget();
    assert_eq!(r.a.doc.units, construct_params::LengthUnit::Millimetre);
    assert_eq!(r.a.ui_cfg.new_design().units, construct_params::LengthUnit::Inch);
}

/// A profile laid nearly half round a post has walls with no exact sum. Selected by a double-click, the body says "about"
/// at its figures in the window, and why; before that step it does not.
#[test]
fn figures_that_are_not_exact_say_about() {
    // all that can be read on the window, each with its place
    fn read(r: &mut Run) -> Vec<(String, egui::Rect)> {
        r.ctx.enable_accesskit();
        r.frame(vec![]);
        let of = |n: &egui::accesskit::Node| Some((n.label().or(n.value())?.to_string(), n.bounds().map(|b| egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32)))?));
        r.nodes.iter().filter_map(of).collect()
    }
    fn body_at(r: &mut Run, p: DVec3) -> Vec<(String, egui::Rect)> {
        r.shown();
        r.click_on(p);
        let q = r.a.viewport_rect.min + { let q = r.a.cam.project(p, r.a.viewport_size).unwrap(); egui::vec2(q.x as f32, q.y as f32) };
        // the second right after it
        for pressed in [true, false] {
            r.frame(vec![egui::Event::PointerButton { pos: q, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        assert!(matches!(&r.a.sel[..], [Sel::Body(_)]), "{:?}", r.a.sel);
        read(r)
    }
    let line = |all: &[(String, egui::Rect)], start: &str| all.iter().find(|t| t.0.starts_with(start)).unwrap_or_else(|| panic!("no {start} in {all:?}")).clone();
    let mut r = Run::new();
    let kind = PrimitiveKind::Cylinder { radius: "2.5".into(), height: "14".into() };
    let post = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap();
    let body = BodyId(post, 0);
    r.shown();
    r.a.fit();
    let top = DVec3::new(0.0, 0.0, 14.0);
    let plain = body_at(&mut r, top);
    assert_eq!(line(&plain, "Volume").0, "Volume 274.8894 mm³");
    for what in ["Volume about", "Area about", "Centroid about"] {
        assert!(!plain.iter().any(|t| t.0.starts_with(what)), "{what}");
    }
    let s = r.a.scene.clone().unwrap();
    let b = s.body(body).unwrap();
    let side = b.mesh.indices.chunks(3).position(|t| { let z = t.iter().map(|i| b.mesh.positions[*i as usize][2]); z.clone().fold(f32::MIN, f32::max) - z.fold(f32::MAX, f32::min) > 1.0 }).unwrap();
    let face = FaceRef { body, name: b.face_names[b.mesh.tri_face[side] as usize].clone(), hint: None };
    let mut sketch = construct_model::sketch::Sketch2d::default();
    let [p, q, t] = [[-3.75, 5.0], [3.75, 5.0], [0.0, 7.0]].map(|p| sketch.add_point(p[0], p[1]));
    for (a, b) in [(p, q), (q, t), (t, p)] {
        sketch.add_line(a, b);
    }
    let sketch = r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XZ), sketch, projected: vec![] }, index: None }).unwrap().feature.unwrap();
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Emboss { sketch, profiles: vec![], faces: vec![face], depth: "0.7".into(), flip: false, shift: Default::default(), turn: String::new(), wrap: true }, index: None }).unwrap();
    r.shown();
    r.key(egui::Key::Escape, egui::Modifiers::NONE);
    let now = body_at(&mut r, top);
    // 274.889357 and 7.5 times (3.2 squared less 2.5 squared) over 5
    let volume = line(&now, "Volume");
    assert_eq!(volume.0, "Volume about 280.8744 mm³");
    line(&now, "Area about");
    line(&now, "Centroid about");
    // why, for who asks
    r.frame(vec![egui::Event::PointerMoved(volume.1.center())]);
    for _ in 0..20 {
        r.frame(vec![]);
    }
    assert!(read(&mut r).iter().any(|t| t.0.contains("no exact sum")), "{:?}", read(&mut r));
}

/// The text boxes of the window, with what stands in them.
fn boxes(r: &mut Run) -> Vec<(String, egui::Rect)> {
    r.ctx.enable_accesskit();
    r.frame(vec![]);
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, r.size);
    let of = |n: &egui::accesskit::Node| {
        let b = n.bounds().filter(|_| matches!(n.role(), egui::accesskit::Role::TextInput | egui::accesskit::Role::MultilineTextInput) && !n.is_disabled())?;
        let rect = egui::Rect::from_min_max(egui::pos2(b.x0 as f32, b.y0 as f32), egui::pos2(b.x1 as f32, b.y1 as f32));
        (window.contains_rect(rect) && rect.area() > 0.0).then(|| (n.value().unwrap_or_default().to_string(), rect))
    };
    r.nodes.iter().filter_map(of).collect()
}

/// Whoever types in a box goes on typing in it, in every tool and panel: what the first letter changes beside or above
/// the box must not take the cursor away.
#[test]
fn typing_goes_on_in_every_box() {
    let mut lost = vec![];
    let mut tried = 0;
    let mut had: Vec<&str> = vec![];
    for space in crate::workspace::Space::ALL {
        let tools: Vec<&str> = std::iter::once("").chain(crate::workspace::TOOLS.iter().map(|t| t.key).filter(|k| crate::workspace::groups(space).iter().any(|g| g.1.contains(k)) && !had.contains(k) && !k.contains("import"))).collect();
        had.extend(tools.iter().copied());
        for tool in tools {
            // ONLY=a tool: that one alone
            if std::env::var("ONLY").is_ok_and(|o| o != tool) {
                continue;
            }
            for picked in 0..4 {
                // (what a tool set going in the background can be done before the first letter or after it)
                let open = || {
                    let mut r = Run::new();
                    r.size = egui::vec2(1800.0, 2400.0);
                    let f = r.add("20");
                    r.shown();
                    r.a.set_space(space);
                    let b = BodyId(f, 0);
                    let s = r.a.scene.as_ref().unwrap().body(b).unwrap();
                    let hint = Hint { point: DVec3::ZERO, dir: DVec3::Z, of: 0 };
                    let (face, edge) = (s.face_names[0].clone(), s.edge_names[0].clone());
                    r.a.sel = match picked {
                        1 => vec![Sel::Face { body: b, name: face, hint }],
                        2 => vec![Sel::Edge { body: b, name: edge, hint }],
                        3 => vec![Sel::Body(b)],
                        _ => vec![],
                    };
                    (0..3).for_each(|_| r.frame(vec![]));
                    let before = (r.a.scene.clone(), r.a.scene_rev);
                    if !tool.is_empty() {
                        r.a.run_tool(tool);
                    }
                    r.shown();
                    (0..12).for_each(|_| r.frame(vec![]));
                    (r, before)
                };
                let (mut r, mut before) = open();
                let n = boxes(&mut r).len();
                let twice = r.a.scene_rev != before.1;
                for i in 0..n * (1 + usize::from(twice)) {
                    if i > 0 {
                        (r, before) = open();
                    }
                    let late = i >= n;
                    let i = i % n;
                    let mut done = None;
                    if late {
                        done = std::mem::replace(&mut r.a.scene, before.0.take());
                        (0..3).for_each(|_| r.frame(vec![]));
                    }
                    let Some((was, at)) = boxes(&mut r).get(i).cloned() else { continue };
                    r.click_at(at.center());
                    r.frame(vec![]);
                    if r.ctx.memory(|m| m.focused()).is_none() {
                        continue;
                    }
                    tried += 1;
                    for key in ["1", "2"] {
                        r.frame(vec![egui::Event::Text(key.into())]);
                        for _ in 0..4 {
                            r.a.pump();
                            r.frame(vec![]);
                            std::thread::sleep(std::time::Duration::from_millis(4));
                        }
                        if let Some(s) = done.take() {
                            r.a.scene = Some(s);
                            (0..3).for_each(|_| r.frame(vec![]));
                        }
                    }
                    let now = boxes(&mut r);
                    // (the box that is typed in may have moved meanwhile)
                    let here = r.ctx.memory(|m| m.focused()).and_then(|id| r.ctx.read_response(id)).map(|r| r.rect.center());
                    let near = here.and_then(|h| now.iter().find(|b| b.1.expand(4.0).contains(h)));
                    let whole = near.is_some_and(|n| n.0.contains("12") && n.0.chars().count() == was.chars().count() + 2);
                    if !whole || r.ctx.memory(|m| m.focused()).is_none() {
                        lost.push(format!("{space:?} {tool} picked {picked}{}, box {i} '{was}': then '{}', focus {}", if late { " late" } else { "" }, near.map_or("gone", |n| &n.0), r.ctx.memory(|m| m.focused()).is_some()));
                    }
                }
            }
        }
    }
    println!("{tried} boxes tried");
    lost.iter().for_each(|l| println!("LOST {l}"));
    assert!(lost.is_empty(), "{} boxes lose the cursor", lost.len());
}

/// A new force stands square to the face that was picked. Its amount and angles are typed, and said by X, Y and Z it is the
/// same force; a pressure is of the new kind only while it leans.
#[test]
fn a_push_stands_square_to_the_picked_face() {
    let mut r = Run::new();
    r.size = egui::vec2(1400.0, 2200.0);
    let id = r.add("20");
    r.shown();
    let face = |n: &str| FaceRef { body: BodyId(id, 0), name: format!("{id}:{n}"), hint: None };
    let study = StressStudy {
        name: "Press".into(),
        body: BodyId(id, 0),
        cell: "5 mm".into(),
        material: "Steel".into(),
        fixed: vec![face("-x")],
        sliding: vec![],
        loads: vec![],
        delta_t: String::new(),
        thermal: None,
        elements: construct_model::StudyElements::Cubes,
        beyond: Default::default(),
        event: None,
    };
    r.a.apply(Command::SetStudies { studies: vec![study] });
    r.shown();
    r.a.run_tool("stress");
    let settle = |r: &mut Run| (0..3).for_each(|_| r.frame(vec![]));
    let write = |r: &mut Run, at: &str, text: &str| {
        settle(r);
        r.click(at);
        r.key(egui::Key::A, egui::Modifiers::COMMAND);
        r.frame(vec![egui::Event::Text(text.into())]);
        settle(r);
    };
    let load = |r: &Run| r.a.study_draft.as_ref().unwrap().loads[0].clone();
    let picked = Sel::Face { body: BodyId(id, 0), name: format!("{id}:+x"), hint: construct_model::Hint { point: DVec3::new(20.0, 10.0, 10.0), dir: DVec3::X, of: 0 } };
    r.a.sel = vec![picked.clone()];
    settle(&mut r);
    r.click("sim-force");
    settle(&mut r);
    let square = |amount: &str, pressure, turn: [&str; 3]| (amount.to_string(), pressure, turn.map(String::from));
    let is = |r: &Run| match load(r) {
        StudyLoad::Square { faces, amount, pressure, turn } if faces.len() == 1 && faces[0].name == format!("{id}:+x") => (amount, pressure, turn),
        l => panic!("{l:?}"),
    };
    assert_eq!(is(&r), square("100", false, ["", "", ""]));
    write(&mut r, "sim-amount0", "-250");
    write(&mut r, "sim-turn0-2", "90");
    assert_eq!(is(&r), square("-250", false, ["", "", "90"]));
    // a pull along +X, a quarter turn about Z: along +Y
    r.click("sim-xyz0");
    settle(&mut r);
    assert!(matches!(load(&r), StudyLoad::Force { force, .. } if force == ["0", "250", "0"].map(String::from)), "{:?}", load(&r));
    r.click("sim-square0");
    settle(&mut r);
    assert_eq!(is(&r), square("250", false, ["", "", ""]));
    r.click("sim-run");
    let since = Instant::now();
    while r.a.stress_rx.is_some() || r.a.stress_result.is_none() {
        r.frame(vec![]);
        assert!(since.elapsed().as_secs() < 300);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // 250 N pressed onto 400 mm2 of a block 20 long: 250 * 20 / (400 * 200000) = 6.25e-5 mm, and its rim a little to the side
    let shorter = r.a.stress_result.as_ref().unwrap().max_displacement;
    assert!((5.0e-5..7.0e-5).contains(&shorter), "{shorter}");
    settle(&mut r);
    let page = r.a.report().unwrap().1;
    assert!(page.contains("250"), "{page}");
    // a pressure
    r.a.study_draft.as_mut().unwrap().loads.clear();
    r.a.sel = vec![picked];
    settle(&mut r);
    r.click("sim-pressure");
    settle(&mut r);
    assert!(matches!(load(&r), StudyLoad::Pressure { .. }));
    write(&mut r, "sim-turn0-1", "15");
    assert_eq!(is(&r), square("0.1", true, ["", "15", ""]));
    settle(&mut r);
    r.click("sim-turn0-1");
    r.key(egui::Key::A, egui::Modifiers::COMMAND);
    r.key(egui::Key::Backspace, egui::Modifiers::NONE);
    settle(&mut r);
    assert!(matches!(load(&r), StudyLoad::Pressure { pressure, .. } if pressure == "0.1"), "{:?}", load(&r));
}
