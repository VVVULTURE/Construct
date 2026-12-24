//! Working without history: once a step is worked out, the bodies go into the design's base
//! feature, and the step that made them is not kept.

use super::*;

impl App {
    /// Turns it on or off. On, the history there is goes into a base feature as well.
    pub(super) fn set_direct(&mut self, on: bool) {
        if self.sketch.is_some() || self.dialog.is_some() {
            return self.error("Finish the current command first.");
        }
        let marker = self.doc.rollback.is_some();
        if on && marker {
            return self.error("Drag the timeline's marker to its end first: what is after it would be lost.");
        }
        if self.apply(Command::SetDirect { on }).is_some() {
            self.info(if on {
                "Working without history: what is done to bodies is not kept as steps. Sketches and planes stay where they are. Undo goes back as always."
            } else {
                "From now on every step is kept in the timeline again."
            });
        }
    }

    /// Asks for the last step to be put away, when all is worked out and nothing is open.
    pub(super) fn settle(&mut self) {
        let now = self.sent == self.want && self.scene_rev == self.want;
        let good = self.scene.as_ref().is_some_and(|s| s.errors() == 0 && !s.stopped);
        if self.doc.direct && now && good && self.settling != Some(self.want) && construct_io::settles(&self.doc) {
            self.settling = Some(self.want);
            self.worker.send(Job::Settle { rev: self.want, doc: Box::new(self.doc.clone()) });
        }
    }

    pub(super) fn settled(&mut self, rev: u64, result: Result<Option<Command>, String>) {
        if self.settling != Some(rev) {
            return;
        }
        // something is open that may read what goes, or the design is another by now
        if rev != self.want || self.dialog.is_some() || self.sketch.is_some() {
            self.settling = None;
            return;
        }
        match result {
            Ok(Some(c)) => match self.hist.amend(&mut self.doc, &c) {
                Ok(_) => {
                    self.want += 1;
                    self.drop_lost();
                }
                Err(e) => self.error(format!("The last step stays in the timeline: {e}")),
            },
            Ok(None) => {}
            Err(e) => self.error(format!("The last step stays in the timeline: {e}.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;
    use construct_model::engine::SceneBodyKind;

    fn size(r: &Run, b: BodyId) -> f64 {
        match &r.a.scene.as_ref().unwrap().body(b).unwrap().kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
            k => panic!("{k:?}"),
        }
    }

    /// Until nothing more comes: the step worked out, put away, and worked out again.
    fn quiet(r: &mut Run) {
        for _ in 0..3 {
            r.shown();
            let t = std::time::Instant::now();
            while r.a.settling == Some(r.a.want) && construct_io::settles(&r.a.doc) && t.elapsed().as_secs() < 20 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                r.frame(vec![]);
            }
        }
    }

    #[test]
    fn steps_go_into_the_base() {
        let mut r = Run::new();
        let a = r.add("10");
        let b = BodyId(a, 0);
        r.a.set_direct(true);
        quiet(&mut r);
        assert!(r.a.doc.features.len() == 1 && matches!(r.a.doc.features[0].kind, FeatureKind::Base { .. }), "{:?}", r.a.doc.features);
        // a rounded edge, by the name it has had from the start
        let mut edge = [format!("{a}:+x"), format!("{a}:+y")];
        edge.sort();
        let edges = vec![construct_model::EdgeRef { body: b, name: edge.join("&"), hint: None }];
        let round = |radius: &str| Command::AddFeature { name: None, kind: FeatureKind::Fillet { edges: edges.clone(), radius: radius.into(), radius_end: String::new(), how: Default::default() }, index: None };
        let steps = r.a.hist.undo_len();
        r.a.apply(round("2")).unwrap();
        quiet(&mut r);
        let v = 1000.0 - (4.0 - std::f64::consts::PI) * 10.0;
        assert!(r.a.doc.features.len() == 1 && (size(&r, b) - v).abs() < 1e-6, "{} {:?}", size(&r, b), r.a.doc.features);
        assert_eq!((r.a.hist.undo_len(), r.a.doc.attachments.len()), (steps + 1, 1));
        // one step back, and forward again
        r.a.hist.undo(&mut r.a.doc).unwrap();
        r.a.want += 1;
        quiet(&mut r);
        assert!((size(&r, b) - 1000.0).abs() < 1e-9);
        r.a.hist.redo(&mut r.a.doc).unwrap();
        r.a.want += 1;
        quiet(&mut r);
        assert!((size(&r, b) - v).abs() < 1e-6 && r.a.doc.features.len() == 1);
        // one that does not work stays to be mended
        let bad = r.a.apply(round("2")).unwrap().feature.unwrap();
        quiet(&mut r);
        assert!(r.a.doc.feature(bad).is_some());
        r.a.apply(Command::DeleteFeatures { ids: vec![bad], cascade: false }).unwrap();
        // with history again, steps are kept
        r.a.set_direct(false);
        r.add("3");
        quiet(&mut r);
        assert_eq!(r.a.doc.features.len(), 2);
    }
}
