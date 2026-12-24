//! The Geometric Pattern dialog.

use super::*;
use construct_params::Dim;
use construct_model::graded::{PatternGrade as Grade, PatternLayout as Lay, PatternObject as Object};

impl App {
    /// A pattern as it begins on a face.
    pub(super) fn first_graded(face: FaceRef) -> FeatureKind {
        FeatureKind::GeometricPattern {
            face,
            object: Object::Circle,
            layout: Lay::Triangular,
            spacing: "8 mm".into(),
            spokes: String::new(),
            sizes: ["2 mm".into(), "6 mm".into()],
            grade: Grade::Middle,
            spread: String::new(),
            angle: String::new(),
            offset: Default::default(),
            facing: false,
            margin: "2 mm".into(),
            over: false,
            depth: String::new(),
            op: BodyOp::Cut,
        }
    }
}

/// All of it but the face. Whether something was changed.
pub(super) fn ui(ui: &mut egui::Ui, kind: &mut FeatureKind, sc: Option<&Scene>, marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let FeatureKind::GeometricPattern { object, layout, spacing, spokes, sizes, grade, spread, angle, offset, facing, margin, over, depth, op, .. } = kind else { return false };
    let mut changed = false;
    changed |= choose(ui, "Object", object, &[(Object::Circle, "Circle", "geo-circle"), (Object::Square, "Square", "geo-square"), (Object::Hexagon, "Hexagon", "geo-hexagon"), (Object::Triangle, "Triangle", "geo-triangle")], marks);
    changed |= choose(ui, "Laid out", layout, &[(Lay::Rectangular, "Rows", "geo-rows"), (Lay::Triangular, "Staggered", "geo-staggered"), (Lay::Hexagonal, "Honeycomb", "geo-comb"), (Lay::Circular, "Circles", "geo-circles"), (Lay::Radial, "Spokes", "geo-spokes")], marks);
    changed |= expr_field(ui, "Spacing", spacing, sc, Dim::LENGTH);
    if *layout == Lay::Radial {
        changed |= optional_field(ui, "Spokes", spokes, "12", sc, Dim::NONE);
    }
    let what = match object {
        Object::Circle => "Diameter",
        Object::Square | Object::Triangle => "Side",
        Object::Hexagon => "Across flats",
    };
    let r = ui.scope(|ui| expr_field(ui, &format!("{what}, first"), &mut sizes[0], sc, Dim::LENGTH));
    marks.push(("geo-first".into(), r.response.rect));
    changed |= r.inner;
    changed |= expr_field(ui, &format!("{what}, second"), &mut sizes[1], sc, Dim::LENGTH);
    if sizes[0] != sizes[1] {
        changed |= choose(ui, "From first to second", grade, &[(Grade::Middle, "Middle out", "geo-middle"), (Grade::Along, "Across", "geo-across"), (Grade::Rim, "Rim in", "geo-rim")], marks);
        changed |= optional_field(ui, "Spread", spread, "1: evenly", sc, Dim::NONE);
    }
    changed |= optional_field(ui, "Turn", angle, "0 deg", sc, Dim::ANGLE);
    if matches!(layout, Lay::Circular | Lay::Radial) && *object != Object::Circle {
        changed |= ui.checkbox(facing, "Turn each to the middle").changed();
    }
    changed |= optional_field(ui, "Move along", &mut offset[0], "0 mm", sc, Dim::LENGTH);
    changed |= optional_field(ui, "Move across", &mut offset[1], "0 mm", sc, Dim::LENGTH);
    let r = ui.checkbox(over, "Also over the rim").on_hover_text("keeps objects that lie only partly on the face");
    marks.push(("geo-over".into(), r.rect));
    changed |= r.changed();
    if !*over {
        changed |= optional_field(ui, "From the rim", margin, "0 mm", sc, Dim::LENGTH);
    }
    changed |= op_combo(ui, op);
    if matches!(op, BodyOp::Join | BodyOp::NewBody) {
        if depth.trim().is_empty() {
            *depth = "2 mm".into();
            changed = true;
        }
        changed |= expr_field(ui, "Height", depth, sc, Dim::LENGTH);
    } else {
        changed |= optional_field(ui, "Depth", depth, "through all", sc, Dim::LENGTH);
    }
    changed
}

fn choose<T: Copy + PartialEq>(ui: &mut egui::Ui, label: &str, now: &mut T, all: &[(T, &str, &str)], marks: &mut Vec<(String, egui::Rect)>) -> bool {
    let was = *now;
    ui.horizontal_wrapped(|ui| {
        ui.label(label);
        for (v, text, key) in all {
            let r = ui.selectable_value(now, *v, *text);
            marks.push(((*key).into(), r.rect));
        }
    });
    was != *now
}

#[cfg(test)]
mod tests {
    use super::super::logic::{Run, sized};
    use super::*;

    /// Tool first, then the face; other shapes and ways by clicks; made, and undone as one step.
    #[test]
    fn a_pattern_is_laid_out_by_clicks() {
        let mut r = Run::new();
        r.a.apply(Command::AddFeature { name: None, kind: sized("60"), index: None });
        r.shown();
        let volume = |r: &Run| match &r.a.scene.as_ref().unwrap().bodies[0].kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
            k => panic!("{k:?}"),
        };
        let whole = volume(&r);
        r.a.run_tool("geopattern");
        r.frame(vec![]);
        assert!(r.a.dialog.is_none());
        r.click_on(DVec3::new(20.0, 30.0, 60.0));
        r.shown();
        let top = |r: &Run| matches!(&r.a.dialog, Some(Dialog { kind: FeatureKind::GeometricPattern { face, .. }, .. }) if face.name.ends_with("+z"));
        assert!(top(&r), "{:?}", r.a.log);
        r.frame(vec![]);
        r.frame(vec![]);
        for h in ["geo-hexagon", "geo-comb", "geo-rim"] {
            r.click(h);
            r.shown();
            r.frame(vec![]);
        }
        assert_eq!(r.a.scene.as_ref().unwrap().errors(), 0);
        let Some(Dialog { kind: FeatureKind::GeometricPattern { object, layout, grade, .. }, .. }) = &r.a.dialog else { panic!() };
        assert_eq!((*object, *layout, *grade), (Object::Hexagon, Lay::Hexagonal, Grade::Rim));
        r.key(egui::Key::Enter, Default::default());
        r.shown();
        assert!(r.a.dialog.is_none() && r.a.doc.features.len() == 2 && volume(&r) < whole - 1000.0);
        r.key(egui::Key::Z, egui::Modifiers::COMMAND);
        r.shown();
        assert!((volume(&r) - whole).abs() < 1e-6 && r.a.doc.features.len() == 1);
    }
}
