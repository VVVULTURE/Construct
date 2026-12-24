//! Fillet's kinds of rounds and its further sets of edges.

use super::*;
use construct_model::{RoundHow, RoundKind, RoundSet};

/// The edges a click stands for.
pub(super) fn clicked(sc: Option<&Scene>, sel: Option<Sel>, own: &str, chained: bool) -> Vec<EdgeRef> {
    match (sel, sc) {
        // a face stands for the edges round it, but not those its own preview made
        (Some(Sel::Face { body, name, .. }), Some(sc)) => {
            let mut all = face_outline(sc, body, &name);
            all.retain(|e| !e.name.split('&').any(|n| n.starts_with(own)));
            all
        }
        (Some(Sel::Edge { body, name, hint }), sc) => {
            let e = EdgeRef { body, name, hint: Some(hint) };
            sc.filter(|_| chained).map_or_else(|| vec![e.clone()], |s| chain::of(s, &e))
        }
        _ => vec![],
    }
}

/// A click for the first edges or a further set: in, and out of where they were; or out, if they
/// were all in there already.
pub(super) fn pick(edges: &mut Vec<EdgeRef>, how: &mut RoundHow, field: Field, all: Vec<EdgeRef>) {
    let has = |v: &[EdgeRef], e: &EdgeRef| v.iter().any(|x| x.body == e.body && x.name == e.name);
    let to = if let Field::RoundSet(i) = field { usize::from(i) + 1 } else { 0 };
    let mut lists: Vec<&mut Vec<EdgeRef>> = std::iter::once(edges).chain(how.sets.iter_mut().map(|s| &mut s.edges)).collect();
    if to >= lists.len() || all.is_empty() {
        return;
    }
    let had = all.iter().all(|e| has(lists[to], e));
    for l in &mut lists {
        l.retain(|e| !has(&all, e));
    }
    if !had {
        lists[to].extend(all);
    }
}

/// What the size of a set means, and the size.
fn kind_ui(ui: &mut egui::Ui, n: usize, size: &mut String, kind: &mut RoundKind, end: Option<&mut String>, sc: Option<&Scene>, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    use construct_params::Dim;
    let mut changed = false;
    let variable = end.as_ref().is_some_and(|e| !e.trim().is_empty());
    let now = if variable { 3 } else { match kind { RoundKind::Radius => 0, RoundKind::Chord => 1, RoundKind::Sides { .. } => 2 } };
    let mut to = now;
    ui.horizontal_wrapped(|ui| {
        for (i, (l, tip)) in [("Constant", "One radius"), ("Chord length", "The same width of round whatever the angle between the faces"), ("Asymmetric", "Another distance on each face"), ("Variable", "From one radius to another along the edges")].iter().enumerate() {
            if i < 3 || end.is_some() {
                let r = ui.selectable_value(&mut to, i, *l).on_hover_text(*tip);
                marks.push((format!("round{n}-kind{i}"), r.rect));
            }
        }
    });
    if to != now {
        *kind = match to {
            1 => RoundKind::Chord,
            2 => RoundKind::Sides { second: size.clone(), rho: String::new(), flip: false },
            _ => RoundKind::Radius,
        };
        if let Some(end) = end {
            *end = if to == 3 { size.clone() } else { String::new() };
        }
        return true;
    }
    match (kind, end) {
        (_, Some(end)) if variable => {
            changed |= expr_field(ui, "Start radius", size, sc, Dim::LENGTH);
            changed |= expr_field(ui, "End radius", end, sc, Dim::LENGTH);
            ui.label(RichText::new("The radius runs linearly along each edge or chain.").small().weak());
        }
        (RoundKind::Radius, _) => changed |= expr_field(ui, "Radius", size, sc, Dim::LENGTH),
        (RoundKind::Chord, _) => changed |= expr_field(ui, "Chord length", size, sc, Dim::LENGTH),
        (RoundKind::Sides { second, rho, flip }, _) => {
            changed |= expr_field(ui, "Distance 1", size, sc, Dim::LENGTH);
            changed |= expr_field(ui, "Distance 2", second, sc, Dim::LENGTH);
            let r = ui.checkbox(flip, "Flip");
            marks.push((format!("round{n}-flip"), r.rect));
            changed |= r.changed();
            let mut conic = !rho.trim().is_empty();
            if ui.checkbox(&mut conic, "Conic").on_hover_text("A sharper or a flatter section than an ellipse: near 0 almost a chamfer, near 1 almost the sharp edge").changed() {
                *rho = if conic { "0.5".into() } else { String::new() };
                changed = true;
            }
            if conic {
                changed |= expr_field(ui, "Rho", rho, sc, Dim::NONE);
            }
        }
    }
    changed
}

/// The whole of the dialog but its name and buttons.
pub(super) fn ui(ui: &mut egui::Ui, d: &mut Dialog, (edges, radius, radius_end, how): (&[EdgeRef], &mut String, &mut String, &mut RoundHow), sc: Option<&Scene>, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let mut changed = false;
    let button = |ui: &mut egui::Ui, d: &mut Dialog, f: Field, n: usize, marks: &mut Vec<(String, egui::Rect)>| {
        let r = ui.selectable_label(d.field == f, format!("Edges: {n}"));
        marks.push((if let Field::RoundSet(i) = f { format!("round-set{i}") } else { "round-set".into() }, r.rect));
        if r.clicked() {
            d.field = f;
        }
    };
    // a full round is about faces
    let mut full = d.field == Field::Faces;
    ui.horizontal(|ui| {
        for (l, v, tip) in [("Edges", false, "Round edges"), ("Full round", true, "A face gives way to a round that touches the faces on both sides of it, such as the top of a rib")] {
            let r = ui.selectable_value(&mut full, v, l).on_hover_text(tip);
            marks.push((format!("round-{}", if v { "full" } else { "edges" }), r.rect));
        }
    });
    if full != (d.field == Field::Faces) {
        d.field = if full { Field::Faces } else { Field::Edges };
        if !full {
            how.full.clear();
        }
        return true;
    }
    if full {
        ui.label(if how.full.is_empty() { "Click the face to round over".into() } else { format!("Faces: {}", how.full.len()) });
        let r = ui.checkbox(&mut how.other, "Between the other two sides");
        marks.push(("round-other".into(), r.rect));
        return r.changed();
    }
    button(ui, d, Field::Edges, edges.len(), marks);
    // (one that changes along its edges is made alone)
    let alone = how.sets.is_empty() && !how.rolling;
    changed |= kind_ui(ui, 0, radius, &mut how.kind, alone.then_some(radius_end), sc, marks);
    let mut gone = None;
    for (i, s) in how.sets.iter_mut().enumerate() {
        ui.separator();
        ui.horizontal(|ui| {
            button(ui, d, Field::RoundSet(i as u8), s.edges.len(), marks);
            let r = ui.small_button("Remove").on_hover_text("These edges stay sharp");
            marks.push((format!("round-gone{i}"), r.rect));
            if r.clicked() {
                gone = Some(i);
            }
        });
        changed |= kind_ui(ui, i + 1, &mut s.size, &mut s.kind, None, sc, marks);
    }
    if let Some(i) = gone {
        how.sets.remove(i);
        d.field = Field::Edges;
        changed = true;
    }
    if radius_end.trim().is_empty() {
        ui.separator();
        let r = ui.add_enabled(how.sets.len() < 20, egui::Button::new("More edges, another size")).on_hover_text("Edges with a size of their own, in the same step: where they meet, the corner is made for both");
        marks.push(("round-more".into(), r.rect));
        if r.clicked() {
            how.sets.push(RoundSet { edges: vec![], size: radius.clone(), kind: RoundKind::Radius });
            d.field = Field::RoundSet((how.sets.len() - 1) as u8);
        }
        ui.horizontal(|ui| {
            ui.label("Corners");
            let one = how.sets.is_empty() && how.kind == RoundKind::Radius;
            for (l, v, tip) in [("Set back", false, "The rounds stop short of the corner, and one smooth patch closes it"), ("Rolling ball", true, "The ball rolls on through the corner. For rounds of one radius")] {
                let r = ui.add_enabled(one || !v, egui::Button::selectable(how.rolling == v, l)).on_hover_text(tip).on_disabled_hover_text(tip);
                marks.push((format!("round-{}", if v { "rolling" } else { "setback" }), r.rect));
                if r.clicked() && how.rolling != v {
                    how.rolling = v;
                    changed = true;
                }
            }
            if !one && how.rolling {
                how.rolling = false;
                changed = true;
            }
        });
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;
    use std::f64::consts::PI;

    /// What a round of radius `r` takes off a straight edge of a cube of 20.
    fn off(r: f64) -> f64 {
        (1.0 - PI / 4.0) * r * r * 20.0
    }

    fn how(r: &mut Run) -> (&mut Vec<EdgeRef>, &mut String, &mut String, &mut RoundHow) {
        match r.a.dialog.as_mut().map(|d| &mut d.kind) {
            Some(FeatureKind::Fillet { edges, radius, radius_end, how }) => (edges, radius, radius_end, how),
            _ => panic!("no fillet"),
        }
    }

    #[test]
    fn a_fillet_of_several_kinds_by_clicks() {
        let mut r = Run::new();
        let id = BodyId(r.add("20"), 0);
        r.shown();
        let b = r.a.scene.as_ref().unwrap().body(id).unwrap().clone();
        let v = |f: fn(f32, f32) -> f32, k: usize| f64::from(b.mesh.positions.iter().map(|p| p[k]).reduce(f).unwrap());
        let (lo, hi) = (DVec3::from_array([0, 1, 2].map(|k| v(f32::min, k))), DVec3::from_array([0, 1, 2].map(|k| v(f32::max, k))));
        assert!(((hi - lo) - DVec3::splat(20.0)).length() < 1e-6);
        // two edges of the top that do not meet, both in sight from the front right
        let front = DVec3::new(lo.x + 12.0, lo.y, hi.z);
        let back = DVec3::new(lo.x + 12.0, hi.y, hi.z);
        let gone = |r: &mut Run| {
            r.a.want += 1;
            r.shown();
            (0..4).for_each(|_| r.frame(vec![]));
            let s = r.a.scene.as_ref().unwrap();
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            let SceneBodyKind::Solid { mass: Some(m), .. } = &s.body(id).unwrap().kind else { panic!() };
            8000.0 - m.volume
        };
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} for {b}");
        r.a.run_tool("fillet");
        (0..4).for_each(|_| r.frame(vec![]));
        r.click_on(front);
        near(gone(&mut r), off(2.0));
        // a second set with a size of its own
        r.click("round-more");
        assert_eq!(r.a.dialog.as_ref().unwrap().field, Field::RoundSet(0));
        let before = r.a.scene.as_ref().unwrap().body(id).unwrap().edge_names.len();
        // (seen from behind)
        r.a.cam.yaw += PI;
        (0..2).for_each(|_| r.frame(vec![]));
        r.click_on(back);
        assert!(how(&mut r).3.sets[0].edges.len() == 1 && before > 12);
        how(&mut r).3.sets[0].size = "4".into();
        near(gone(&mut r), off(2.0) + off(4.0));
        // by chord length: 2 √2 apart is a radius of 2
        r.click("round1-kind1");
        how(&mut r).3.sets[0].size = "sqrt(8)".into();
        near(gone(&mut r), 2.0 * off(2.0));
        // two distances, and the other way round
        r.click("round1-kind2");
        {
            let s = &mut how(&mut r).3.sets[0];
            s.size = "3".into();
            let RoundKind::Sides { second, .. } = &mut s.kind else { panic!() };
            *second = "5".into();
        }
        let two = off(2.0) + (1.0 - PI / 4.0) * 15.0 * 20.0;
        near(gone(&mut r), two);
        let middle = |r: &Run| if let SceneBodyKind::Solid { mass: Some(m), .. } = &r.a.scene.as_ref().unwrap().body(id).unwrap().kind { m.centroid } else { panic!() };
        let was = middle(&r);
        r.click("round1-flip");
        near(gone(&mut r), two);
        assert!((middle(&r) - was).length() > 1e-3);
        // an edge clicked for another set leaves the one it was in
        let list = how(&mut r).0.clone();
        let (edges, _, _, h) = how(&mut r);
        pick(edges, h, Field::RoundSet(0), list.clone());
        assert!(edges.is_empty() && h.sets[0].edges.len() == 2);
        pick(edges, h, Field::Edges, list.clone());
        assert!(edges.len() == 1 && h.sets[0].edges.len() == 1);
        pick(edges, h, Field::Edges, list.clone());
        assert!(edges.is_empty());
        pick(edges, h, Field::Edges, list);
        // kept as it is, and its sizes go by parameters
        let kind = r.a.dialog.as_ref().unwrap().kind.clone();
        assert_eq!(serde_json::from_str::<FeatureKind>(&serde_json::to_string(&kind).unwrap()).unwrap(), kind);
        gone(&mut r);
        r.a.commit_dialog();
        r.shown();
        let f = r.a.doc.features.last().unwrap().id;
        // a set taken out again; then the ball rolls round corners
        r.a.edit_feature(f);
        (0..4).for_each(|_| r.frame(vec![]));
        r.click("round-gone0");
        near(gone(&mut r), off(2.0));
        r.click("round-rolling");
        assert!(how(&mut r).3.rolling);
        near(gone(&mut r), off(2.0));
        r.click("round0-kind3");
        r.a.commit_dialog();
    }

    #[test]
    fn a_full_round_by_one_click() {
        let mut r = Run::new();
        let id = BodyId(r.add("20"), 0);
        r.shown();
        r.a.run_tool("fillet");
        (0..4).for_each(|_| r.frame(vec![]));
        r.click("round-full");
        r.click_on(DVec3::new(9.0, 9.0, 20.0));
        r.a.want += 1;
        r.shown();
        let volume = |r: &Run| {
            let s = r.a.scene.as_ref().unwrap();
            assert_eq!(s.errors(), 0, "{:?}", s.status);
            let SceneBodyKind::Solid { mass: Some(m), .. } = &s.body(id).unwrap().kind else { panic!() };
            (m.volume, m.inertia)
        };
        let want = 8000.0 - 20.0 * 2.0 * 100.0 * (1.0 - PI / 4.0);
        let one = volume(&r);
        assert!((one.0 - want).abs() < 1e-6, "{one:?}");
        // across the other way: as much off, and the part turned by a quarter
        r.click("round-other");
        r.a.want += 1;
        r.shown();
        let two = volume(&r);
        assert!((two.0 - want).abs() < 1e-6 && one.1 != two.1, "{two:?}");
        // editing it starts with its face
        r.a.commit_dialog();
        r.shown();
        let f = r.a.doc.features.last().unwrap().id;
        r.a.edit_feature(f);
        assert_eq!(r.a.dialog.as_ref().unwrap().field, Field::Faces);
        (0..3).for_each(|_| r.frame(vec![]));
        // back to edges, of which there are none
        r.click("round-edges");
        assert!(how(&mut r).3.full.is_empty());
    }

    /// Designs from before have no such part, and one without it is written as they are.
    #[test]
    fn a_plain_fillet_is_written_as_before() {
        let old = r#"{"Fillet":{"edges":[],"radius":"2 mm"}}"#;
        let k: FeatureKind = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&k).unwrap(), old);
    }
}
