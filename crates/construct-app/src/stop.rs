//! Stopping what takes too long to work out: the design goes back to what was last shown.

use super::*;

/// Where the history stood when the design was last worked out and shown.
#[derive(Default, Clone, Copy)]
pub struct Shown {
    undo: usize,
    revision: u64,
}

#[derive(Default)]
pub struct Stopping {
    shown: Shown,
    /// Since when it is being worked out.
    since: Option<Instant>,
    /// Up to which number the results were stopped.
    upto: u64,
    /// What a dialog shows no preview of, as that was stopped.
    pub still: Option<FeatureKind>,
    /// What is in view is a preview, not the design as it is.
    pub stray: bool,
}

/// After how long the button comes: most steps are done before anyone could press it.
const SOON: f32 = 1.0;

impl App {
    /// A result came that is of the design as it is now.
    pub(super) fn all_shown(&mut self) {
        self.stopping.shown = Shown { undo: self.hist.undo_len(), revision: self.hist.revision };
    }

    pub(super) fn work_stopped(&mut self, rev: u64) {
        if rev < self.scene_rev.max(self.first) {
            return;
        }
        self.scene_rev = rev;
        // a design that was opened and never worked out: nothing of it can be shown
        self.scene.get_or_insert_default();
    }

    /// Ends what is being worked out, and takes back what was done since the design was last shown.
    pub(super) fn stop_work(&mut self) {
        if self.want == self.scene_rev {
            return;
        }
        let Shown { undo, revision } = self.stopping.shown;
        // a preview that was cancelled is in view until this is done, and what is worked out is
        // only what was there before it
        if self.stopping.stray && self.hist.revision == revision && self.dialog.is_none() && self.sketch.is_none() {
            return self.info("What was cancelled is still in view until the design is worked out again as it was, so that is not stopped.");
        }
        self.worker.stop(self.sent);
        self.stopping.upto = self.sent;
        if self.hist.revision == revision {
            if let Some(d) = &self.dialog {
                self.stopping.still = Some(d.kind.clone());
                self.want += 1;
                return self.info("Stopped the preview. OK makes the step without one; any change here shows a preview again.");
            }
            // (what is only looked at in another way, or was just opened)
            return self.info(if self.scene.is_some() { "Stopped. The design is as it was." } else { "Stopped. The design is as it was saved, but not worked out: the next change does that." });
        }
        if self.sketch.is_some() {
            // what is being drawn stands on that step
            return self.info("Stopped. The sketch is still open; the next change to it works it out again.");
        }
        self.dialog = None;
        let mut back = vec![];
        let now = self.hist.undo_len();
        if now >= undo {
            // as many as are there or, where a step was only changed or came in place of another, that one
            for _ in 0..(now - undo).max(1) {
                back.extend(self.hist.undo(&mut self.doc).map(|l| format!("{l} is undone")));
            }
        } else {
            for _ in 0..undo - now {
                back.extend(self.hist.redo(&mut self.doc).map(|l| format!("{l} is done again")));
            }
        }
        self.all_shown();
        self.want += 1;
        self.drop_lost();
        self.info(format!("Stopped: {}.", if back.is_empty() { "nothing could be taken back".into() } else { back.join(", ") }));
    }

    /// In the status bar, once something takes its time.
    pub(super) fn stop_ui(&mut self, ui: &mut egui::Ui) {
        if self.want == self.scene_rev || self.playing() {
            self.stopping.since = None;
            return;
        }
        ui.spinner();
        let for_ = self.stopping.since.get_or_insert_with(Instant::now).elapsed().as_secs_f32();
        if for_ < SOON {
            return;
        }
        if self.stopping.upto > self.scene_rev {
            ui.label(format!("Stopping ({for_:.0} s): this step ends only when it is done"));
            return;
        }
        ui.label(format!("{for_:.0} s"));
        let r = ui.button("Stop").on_hover_text("Ends this and takes the design back to what it was before. Most steps listen to it within a second or so; some, and the check of a body, end only when they are done.");
        self.mark_handles(vec![("stop".into(), r.rect)]);
        if r.clicked() {
            self.stop_work();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, sized};
    use super::*;

    /// A block with so many holes in a row that it takes a while.
    fn holes(r: &mut Run, n: usize) -> FeatureKind {
        let plate = r.a.apply(Command::AddFeature { name: None, kind: sized("100"), index: None }).unwrap().feature.unwrap();
        let hole = FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "0.3".into(), height: "200".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["1".into(), "1".into(), "-50".into()], op: BodyOp::Cut, targets: vec![BodyId(plate, 0)] };
        let feature = r.a.apply(Command::AddFeature { name: None, kind: hole, index: None }).unwrap().feature.unwrap();
        let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: n.to_string(), spacing: "1".into(), second: Some(PatternRows { axis: AxisRef::Origin(OriginAxis::Y), count: n.to_string(), spacing: "1".into(), spread: Default::default() }), spread: Default::default() };
        FeatureKind::FeaturePattern { feature, body: BodyId(plate, 0), kind, skip: vec![], faces: None, also: vec![] }
    }

    /// Lets the worker begin, then presses the button in the status bar.
    fn stop(r: &mut Run) -> f32 {
        r.a.pump();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        r.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        r.frame(vec![]);
        assert!(r.a.want != r.a.scene_rev, "it was done before it could be stopped");
        r.click("stop");
        let t = Instant::now();
        r.shown();
        t.elapsed().as_secs_f32()
    }

    #[test]
    fn stop_takes_the_design_back_to_what_was_shown() {
        let mut r = Run::new();
        let many = holes(&mut r, 40);
        r.shown();
        let before = serde_json::to_string(&r.a.doc).unwrap();
        let volume = |r: &Run| match &r.a.scene.as_ref().unwrap().bodies[0].kind { SceneBodyKind::Solid { mass: Some(m), .. } => m.volume, _ => 0.0 };
        let was = volume(&r);
        r.a.apply(Command::AddFeature { name: None, kind: many, index: None }).unwrap();
        let took = stop(&mut r);
        assert!(took < 5.0, "{took} s to stop");
        assert_eq!(serde_json::to_string(&r.a.doc).unwrap(), before);
        assert!((volume(&r) - was).abs() < 1e-6 && r.a.scene.as_ref().unwrap().errors() == 0);
        // it is there to be done again, and an undo that is stopped is taken back too
        assert!(r.a.hist.can_redo().is_some());
        r.a.redo();
        stop(&mut r);
        assert_eq!(serde_json::to_string(&r.a.doc).unwrap(), before);
        // what comes after is worked out as ever
        r.a.apply(Command::AddFeature { name: None, kind: sized("5"), index: None }).unwrap();
        assert_eq!(r.shown(), 2);
    }

    #[test]
    fn a_stopped_preview_leaves_the_dialog_open() {
        let mut r = Run::new();
        let many = holes(&mut r, 40);
        r.shown();
        let steps = r.a.doc.features.len();
        r.a.open_dialog(many.clone(), Field::None);
        stop(&mut r);
        assert!(r.a.dialog.as_ref().is_some_and(|d| d.kind == many) && r.a.doc.features.len() == steps);
        // another size is shown again
        if let Some(Dialog { kind: FeatureKind::FeaturePattern { kind: PatternKind::Linear { count, second, .. }, .. }, .. }) = &mut r.a.dialog {
            (*count, *second) = ("3".into(), None);
        }
        r.a.want += 1;
        r.shown();
        assert_eq!(r.a.scene.as_ref().unwrap().status.len(), steps + 1);
    }

    #[test]
    fn a_cancelled_preview_does_not_stay_in_view() {
        let mut r = Run::new();
        let many = holes(&mut r, 14);
        let id = r.a.apply(Command::AddFeature { name: None, kind: many.clone(), index: None }).unwrap().feature.unwrap();
        r.shown();
        let faces = |r: &Run| r.a.scene.as_ref().unwrap().bodies[0].face_names.len();
        let was = faces(&r);
        // two holes, looked at and cancelled
        r.a.edit_feature(id);
        if let Some(Dialog { kind: FeatureKind::FeaturePattern { kind: PatternKind::Linear { count, second, .. }, .. }, .. }) = &mut r.a.dialog {
            (*count, *second) = ("2".into(), None);
        }
        r.a.want += 1;
        r.shown();
        assert!(faces(&r) < was);
        r.a.undo();
        r.a.pump();
        assert!(r.a.dialog.is_none() && r.a.want != r.a.scene_rev);
        r.a.stop_work();
        r.shown();
        assert_eq!((faces(&r), r.a.stopping.stray), (was, false));
    }

    #[test]
    fn a_design_just_opened_can_be_stopped() {
        let mut r = Run::new();
        let many = holes(&mut r, 40);
        r.a.apply(Command::AddFeature { name: None, kind: many, index: None }).unwrap();
        let doc = r.a.doc.clone();
        r.a.reset_doc(doc.clone(), None);
        stop(&mut r);
        assert_eq!(serde_json::to_string(&r.a.doc).unwrap(), serde_json::to_string(&doc).unwrap());
        assert!(r.a.scene.as_ref().unwrap().bodies.is_empty());
    }
}
