//! Blend: a smooth skin between two runs of edges.

use super::*;

/// A click on an edge, given with what runs on from it: into the side whose turn it is, or out again. An edge of another body
/// while the second side is still empty begins that one.
pub(super) fn pick(from: &mut Vec<EdgeRef>, to: &mut Vec<EdgeRef>, field: &mut Field, all: Vec<EdgeRef>) {
    let edge = all[0].clone();
    for v in [&mut *from, &mut *to] {
        if v.iter().any(|e| e.body == edge.body && e.name == edge.name) {
            return chain::toggle(v, all);
        }
    }
    if *field == Field::Edges && to.is_empty() && from.first().is_some_and(|e| e.body != edge.body) {
        *field = Field::Edges2;
    }
    chain::toggle(if *field == Field::Edges2 { to } else { from }, all);
}

/// What was selected before: the edges of the first body, and those of the others.
pub(super) fn sides(all: Vec<EdgeRef>) -> (Vec<EdgeRef>, Vec<EdgeRef>) {
    let first = all.first().map(|e| e.body);
    all.into_iter().partition(|e| Some(e.body) == first)
}

/// Its settings, after the two buttons that say which edges are clicked.
pub(super) fn ui(ui: &mut egui::Ui, i: usize, meet: &mut [Meeting; 2], flip: &mut [bool; 2], weight: &mut [String; 2], sc: Option<&Scene>, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        for (w, t, tip) in [(Meeting::Touch, "Touch", "Only meets the edges (G0)"), (Meeting::Tangent, "Tangent", "Runs on from the edges' faces without a crease (G1)"), (Meeting::Curvature, "Curvature", "Runs on from the edges' faces, bent there as they are (G2)")] {
            let r = ui.selectable_value(&mut meet[i], w, t).on_hover_text(tip);
            marks.push((format!("blend-{}-{}", i + 1, t.to_lowercase()), r.rect));
            changed |= r.changed();
        }
    });
    if meet[i] != Meeting::Touch {
        let r = ui.checkbox(&mut flip[i], "Other face").on_hover_text("Where the edges have two faces, run on from the other one");
        marks.push((format!("blend-{}-flip", i + 1), r.rect));
        changed |= r.changed();
        changed |= expr_field(ui, "Weight", &mut weight[i], sc, construct_model::params::Dim::NONE);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    /// Two boxes joined over the gap between them by clicking an edge of each: level first, then
    /// from one's wall.
    #[test]
    fn two_edges_are_blended_by_clicks() {
        let mut r = Run::new();
        for x in ["0", "30"] {
            r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "20".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x, "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap();
        }
        r.shown();
        r.a.run_tool("blend");
        r.shown();
        // seen from high above, both upper edges over the gap are free
        r.a.cam.pitch = 1.3;
        r.click_on(DVec3::new(10.0, 8.0, 10.0));
        let sides = |r: &Run| { let Some(Dialog { kind: FeatureKind::Blend { from, to, .. }, field, .. }) = &r.a.dialog else { panic!() }; (from.len(), to.len(), *field) };
        assert_eq!(sides(&r), (1, 0, Field::Edges));
        r.click_on(DVec3::new(30.0, 8.0, 10.0));
        assert_eq!(sides(&r), (1, 1, Field::Edges2));
        r.shown();
        let area = |r: &mut Run| {
            r.shown();
            for _ in 0..4 {
                r.frame(vec![]);
            }
            let s = r.a.scene.as_ref().unwrap();
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            let m = &s.bodies.last().unwrap().mesh;
            let v = |k: u32| DVec3::from(m.positions[k as usize].map(f64::from));
            m.indices.chunks(3).map(|t| (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0])).length() / 2.0).sum::<f64>()
        };
        // on from both tops it is flat; from both walls it goes up and over; from one of each neither
        let one = area(&mut r);
        r.click("blend-1-flip");
        let mixed = area(&mut r);
        r.click("blend-2-flip");
        let other = area(&mut r);
        let (flat, over) = (one.min(other), one.max(other));
        assert!((flat - 400.0).abs() < 1e-3 && mixed > flat + 5.0 && over > mixed + 5.0, "{flat} {mixed} {over}");
        r.click("blend-1-touch");
        area(&mut r);
        r.click("blend-2-touch");
        assert!((area(&mut r) - 400.0).abs() < 1e-3);
        // out again by another click
        r.click_on(DVec3::new(30.0, 8.0, 10.0));
        assert_eq!(sides(&r).1, 0);
    }
}
