//! Moving the parts of a mechanism by dragging them: the joint that drives them takes the value that keeps the place that was
//! grabbed under the pointer.

use super::*;
use construct_model::mechanism::{self, Closing, Link};

#[derive(Default)]
pub struct Drives {
    pub on: bool,
    held: Option<Held>,
}

/// A part in the hand.
struct Held {
    joint: FeatureId,
    motion: JointMotion,
    /// Its value when it was grabbed, and now.
    from: f64,
    at: f64,
    /// What was grabbed: a place of the bodies of this link, as everything stood then.
    link: usize,
    place: DVec3,
    drives: usize,
    links: Vec<Link>,
    closings: Vec<Closing>,
}

impl Held {
    /// Where the grabbed place is on the screen with the joint at a value, and which value it got to.
    fn seen(&self, to: f64, cam: &Camera, size: DVec2) -> Option<(DVec2, f64)> {
        let (got, moves) = mechanism::drive(&self.links, &self.closings, self.drives, self.motion, to)?;
        cam.project(moves[self.link].transform_point3(self.place), size).map(|p| (DVec2::new(p.x, p.y), got))
    }

    /// The value that brings the grabbed place nearest to the pointer, going on from where it is.
    fn follow(&mut self, to: DVec2, cam: &Camera, size: DVec2) {
        let (h, most) = if self.motion == JointMotion::Angle { (1e-4, 0.35) } else { (1e-3, cam.distance * 0.1) };
        let (lo, hi) = self.links[self.drives].limits[self.motion as usize];
        for _ in 0..12 {
            let (Some((p, _)), Some((q, _))) = (self.seen(self.at, cam, size), self.seen(self.at + h, cam, size)) else { return };
            let way = (q - p) / h;
            let off = to - p;
            // straight at the eye, or at a dead point: nothing to go by
            if way.length() < 1e-6 {
                return;
            }
            let mut step = (off.dot(way) / way.length_squared()).clamp(-most, most);
            let mut better = false;
            for _ in 0..8 {
                let next = (self.at + step).clamp(lo, hi);
                if let Some((p, got)) = self.seen(next, cam, size).filter(|s| s.0.distance(to) < off.length() - 1e-6) {
                    let _ = p;
                    (self.at, better) = (got, true);
                    break;
                }
                step /= 2.0;
            }
            if !better {
                return;
            }
        }
    }
}

impl App {
    /// Whether a part is in the hand.
    pub(super) fn drives_held(&self) -> bool {
        self.drives.held.is_some()
    }

    pub(super) fn drives_tool(&mut self) {
        self.drives.on = !self.drives.on;
        if self.drives.on {
            self.sel.clear();
            if self.scene.as_ref().is_some_and(|s| s.mechanism.0.is_empty()) {
                self.info("There is no joint yet that a part could move by.");
            }
        }
        self.drives_drop();
    }

    /// Lets go without a change.
    pub(super) fn drives_drop(&mut self) {
        if self.drives.held.take().is_some() {
            self.want += 1;
        }
    }

    /// The left button went down on the view: takes the part there. Whether there is one that moves.
    pub(super) fn drives_grab(&mut self, p: DVec2, size: DVec2) {
        let Some(s) = &self.scene else { return };
        let (o, d) = self.cam.ray(p, size);
        let Some(Hit::Face { body, point, .. }) = pick::pick_face(s, o, d) else { return };
        let body = s.bodies[body].id;
        let (links, closings) = s.mechanism.clone();
        let of = |b: BodyId, before: usize| links[..before].iter().rposition(|l| l.bodies.contains(&b));
        let Some(link) = of(body, links.len()) else { return self.info("No joint moves this part.") };
        // the joint that moves it: its own, or the one that drives its chain, or that of the part it sits on
        let mut at = Some(link);
        let mut found = None;
        // (no longer than there are joints: what follows can be led round in no circle)
        for _ in 0..=links.len() {
            let Some(i) = at else { break };
            let l = &links[i];
            let drives = mechanism::driver(&self.doc, l.joint).or(l.follows.map(|f| f.0)).and_then(|j| links.iter().position(|l| l.joint == j));
            if let Some(i) = drives.filter(|d| *d != i) {
                at = Some(i);
                if links[i].follows.is_some() {
                    continue;
                }
            }
            let i = at.unwrap_or(i);
            if let Some(m) = self.doc.feature(links[i].joint).and_then(|f| construct_model::motion::motions(&f.kind).first()) {
                found = Some((i, *m));
                break;
            }
            at = links[i].on.and_then(|b| of(b, i));
        }
        let Some((drives, motion)) = found else { return self.info("The joints of this part are rigid.") };
        let v = &links[drives].at;
        let from = if motion == JointMotion::Angle { v.angle } else { v.offset };
        self.drives.held = Some(Held { joint: links[drives].joint, motion, from, at: from, link, place: point, drives, links, closings });
    }

    /// The pointer moved with a part in the hand.
    pub(super) fn drives_to(&mut self, p: DVec2, size: DVec2) {
        let settled = self.sent == self.want && self.scene_rev == self.want;
        let Some(h) = &mut self.drives.held else { return };
        let was = h.at;
        h.follow(p, &self.cam, size);
        // the model follows as fast as it is worked out
        if h.at != was && settled {
            self.want += 1;
        }
    }

    /// It is let go: the joint keeps the value, as one step.
    pub(super) fn drives_done(&mut self) {
        let Some(h) = self.drives.held.take() else { return };
        self.want += 1;
        let text = h.text(false);
        let Some((name, mut kind)) = self.doc.feature(h.joint).map(|f| (f.name.clone(), f.kind.clone())) else { return };
        let FeatureKind::Joint { angle, offset, .. } = &mut kind else { return };
        let field = if h.motion == JointMotion::Angle { angle } else { offset };
        if (h.at - h.from).abs() < 1e-9 || *field == text {
            return;
        }
        // a value that comes from a parameter is changed there
        if self.doc.params.params.iter().any(|p| construct_params::rename(field, &p.name, "construct_other") != *field) {
            return self.info(format!("{name} takes its value from {field}, so it went back: change the parameter instead."));
        }
        field.clone_from(&text);
        self.apply(Command::EditFeature { id: h.joint, kind });
        self.info(format!("{name} at {text}"));
    }

    /// Puts the joint in the hand where it is held, for the view.
    pub(super) fn drives_pose(&self, d: &mut Document) {
        let Some(h) = &self.drives.held else { return };
        if let Some(FeatureKind::Joint { angle, offset, .. }) = d.feature_mut(h.joint).map(|f| &mut f.kind) {
            *if h.motion == JointMotion::Angle { angle } else { offset } = h.text(true);
        }
    }
}

impl Held {
    fn text(&self, exact: bool) -> String {
        match (self.motion, exact) {
            (JointMotion::Angle, true) => format!("{:.9} deg", self.at.to_degrees()),
            (JointMotion::Angle, false) => format!("{} deg", (self.at.to_degrees() * 100.0).round() / 100.0),
            (JointMotion::Offset, true) => format!("{:.9} mm", self.at),
            (JointMotion::Offset, false) => format!("{} mm", (self.at * 1000.0).round() / 1000.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, linkage};
    use super::*;

    fn turned(r: &Run, id: FeatureId) -> String {
        let Some(FeatureKind::Joint { angle, .. }) = r.a.doc.feature(id).map(|f| &f.kind) else { panic!() };
        angle.clone()
    }

    fn to(r: &Run, p: DVec3) -> egui::Pos2 {
        let v = r.a.viewport_rect;
        let q = r.a.cam.project(p, DVec2::new(v.width() as f64, v.height() as f64)).unwrap();
        v.min + egui::vec2(q.x as f32, q.y as f32)
    }

    /// The crank is dragged round by its end, and then by the rocker: the place that was grabbed is under the pointer when it
    /// is let go, the crank's joint has the value, and each drag is one step back.
    #[test]
    fn a_linkage_is_dragged() {
        let mut r = Run::new();
        let (parts, [drive, follow]) = linkage(&mut r, true);
        r.shown();
        r.a.cam = crate::camera::Camera { target: DVec3::new(35.0, 15.0, 0.0), distance: 220.0, ..r.a.cam.clone() };
        r.a.run_tool("drive");
        (0..3).for_each(|_| r.frame(vec![]));
        // on top of the crank, 6 from its pivot where the rod does not hide it, to 70 degrees
        let on = |deg: f64| DVec3::new(6.0 * deg.to_radians().cos(), 6.0 * deg.to_radians().sin(), 4.0);
        let under = |r: &Run, p: DVec3| {
            let v = r.a.viewport_rect;
            let size = DVec2::new(v.width() as f64, v.height() as f64);
            let q = r.a.cam.project(p, size).unwrap();
            let (o, d) = r.a.cam.ray(DVec2::new(q.x, q.y), size);
            let s = r.a.scene.as_ref().unwrap();
            let Some(Hit::Face { body, .. }) = pick::pick_face(s, o, d) else { panic!("nothing at {p}") };
            s.bodies[body].id
        };
        assert_eq!(under(&r, on(0.0)), parts[0]);
        let was = r.a.hist.undo_len();
        r.drag(to(&r, on(0.0)), to(&r, on(70.0)), Default::default());
        r.shown();
        let got: f64 = turned(&r, drive).trim_end_matches(" deg").parse().unwrap();
        assert!((got - 70.0).abs() < 0.5, "{got} {:?}", r.a.log);
        assert!(turned(&r, follow).is_empty() && r.a.hist.undo_len() == was + 1 && r.a.scene.as_ref().unwrap().errors() == 0);
        // by the rocker: its joint is blank, so the crank's is what changes
        let link = |r: &Run, b: BodyId| r.a.scene.as_ref().unwrap().mechanism.0.iter().find(|l| l.bodies.contains(&b)).unwrap().clone();
        let at = link(&r, parts[2]).at.angle;
        let place = |a: f64| DVec3::new(60.0 + 25.0 * a.cos(), 25.0 * a.sin(), 4.0);
        assert_eq!(under(&r, place(at)), parts[2]);
        r.drag(to(&r, place(at)), to(&r, place(at - 0.1)), Default::default());
        r.shown();
        let now = link(&r, parts[2]).at.angle;
        assert!((now - at + 0.1).abs() < 0.01, "from {at} to {now}: {:?}", r.a.log);
        assert!(turned(&r, follow).is_empty() && turned(&r, drive) != format!("{got} deg"));
        r.a.undo();
        assert_eq!(turned(&r, drive), format!("{got} deg"));
        r.shown();
        // farther than it can swing: it goes as far as it does, and no error comes of it
        r.drag(to(&r, place(at)), to(&r, DVec3::new(150.0, -40.0, 4.0)), Default::default());
        r.shown();
        assert!(r.a.scene.as_ref().unwrap().errors() == 0);
        // a value from a parameter stays, and it is said
        r.a.apply(Command::SetParam { name: "turn".into(), expr: "20 deg".into(), comment: String::new() });
        let mut kind = r.a.doc.feature(drive).unwrap().kind.clone();
        if let FeatureKind::Joint { angle, .. } = &mut kind {
            *angle = "turn".into();
        }
        r.a.apply(Command::EditFeature { id: drive, kind });
        r.shown();
        r.drag(to(&r, on(20.0)), to(&r, on(60.0)), Default::default());
        r.shown();
        assert!(turned(&r, drive) == "turn" && r.a.log.last().unwrap().0.contains("change the parameter"), "{:?}", r.a.log.last());
        assert!((link(&r, parts[0]).at.angle.to_degrees() - 20.0).abs() < 1e-6);
        r.key(egui::Key::Escape, Default::default());
        assert!(!r.a.drives.on);
        // without the tool a drag from a part turns the view as ever, and moves nothing
        let steps = r.a.hist.undo_len();
        r.drag(to(&r, on(20.0)), to(&r, on(60.0)), Default::default());
        assert!(r.a.hist.undo_len() == steps && !r.a.drives_held());
    }

    /// Joints that are in no closed chain: a part goes by its own joint, within its limits.
    #[test]
    fn an_open_chain_goes_by_the_joint_of_the_part() {
        let mut r = Run::new();
        let (_, [drive, follow]) = linkage(&mut r, false);
        let mut kind = r.a.doc.feature(follow).unwrap().kind.clone();
        if let FeatureKind::Joint { limits, .. } = &mut kind {
            limits.angle = ["80 deg".into(), "120 deg".into()];
        }
        r.a.apply(Command::EditFeature { id: follow, kind });
        r.shown();
        r.a.cam = crate::camera::Camera { target: DVec3::new(35.0, 15.0, 0.0), distance: 220.0, ..r.a.cam.clone() };
        r.a.run_tool("drive");
        (0..3).for_each(|_| r.frame(vec![]));
        let place = |deg: f64| DVec3::new(60.0 + 25.0 * deg.to_radians().cos(), 25.0 * deg.to_radians().sin(), 4.0);
        r.drag(to(&r, place(90.0)), to(&r, place(110.0)), Default::default());
        r.shown();
        let got: f64 = turned(&r, follow).trim_end_matches(" deg").parse().unwrap();
        assert!((got - 110.0).abs() < 0.5 && turned(&r, drive) == "0", "{got}");
        r.drag(to(&r, place(110.0)), to(&r, place(160.0)), Default::default());
        r.shown();
        assert_eq!(turned(&r, follow), "120 deg");
    }
}
