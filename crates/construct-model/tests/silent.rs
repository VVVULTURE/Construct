//! Results that were wrong and looked right.

use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::sketch::Sketch2d;
use construct_model::*;
use glam::DVec3;
use std::f64::consts::PI;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    e.tessellate = false;
    e
}

fn add(d: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(d).unwrap().feature.unwrap()
}

fn solid(kind: PrimitiveKind, plane: OriginPlane, at: [&str; 3]) -> FeatureKind {
    FeatureKind::Primitive { kind, plane: PlaneRef::Origin(plane), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] }
}

fn cuboid(x: &str, y: &str, z: &str, at: [&str; 3]) -> FeatureKind {
    solid(PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() }, OriginPlane::XY, at)
}

fn set(d: &mut Document, name: &str, expr: &str) {
    Command::SetParam { name: name.into(), expr: expr.into(), comment: String::new() }.apply(d).unwrap();
}

fn volume(s: &Scene, b: BodyId) -> f64 {
    match &s.body(b).expect("the body").kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
        _ => panic!("no solid"),
    }
}

/// What the last feature says: errors, then warnings.
fn says(s: &Scene, d: &Document) -> (Vec<String>, Vec<String>) {
    let st = &s.status[&d.features.last().unwrap().id];
    (st.errors.clone(), st.warnings.clone())
}

fn refused(d: &Document, why: &str) {
    let (errors, _) = says(&engine().recompute(d), d);
    assert!(errors.iter().any(|e| e.contains(why)), "{errors:?} without {why}");
}

#[test]
fn a_finer_export_is_finer_than_the_screen() {
    let mut d = Document::new("x");
    add(&mut d, solid(PrimitiveKind::Sphere { radius: "10".into() }, OriginPlane::XY, ["0", "0", "0"]));
    let mut e = engine();
    e.tessellate = true;
    let count = |s: &Scene| s.bodies[0].mesh.indices.len();
    let screen = count(&e.recompute(&d));
    e.quality.chord /= 20.0;
    let fine = count(&e.recompute(&d));
    assert!(fine > 5 * screen, "{fine} and {screen} on the screen");
    e.quality = Default::default();
    assert_eq!(count(&e.recompute(&d)), screen);
}

/// A bar of `long` with `n` slots across its top, 10 apart, the first at `at`, and a face or
/// edge of it picked while it has one slot and is 60 long.
fn slotted(pick: impl Fn(&Scene, BodyId) -> FeatureKind) -> Document {
    let mut d = Document::new("x");
    for (n, e) in [("n", "1"), ("long", "60 mm"), ("at", "30 mm")] {
        set(&mut d, n, e);
    }
    let bar = BodyId(add(&mut d, cuboid("long", "10", "10", ["0", "0", "0"])), 0);
    let slot = BodyId(add(&mut d, cuboid("2", "10", "5", ["at", "0", "5"])), 0);
    let kind = PatternKind::Linear { axis: AxisRef::Origin(OriginAxis::X), count: "n".into(), spacing: "-10".into(), second: None, spread: Default::default() };
    add(&mut d, FeatureKind::Pattern { bodies: vec![slot], kind, join: true, skip: vec![] });
    add(&mut d, FeatureKind::Combine { target: bar, tools: vec![slot], op: BodyOp::Cut, keep_tools: false });
    let mut e = engine();
    e.tessellate = true;
    let s = e.recompute(&d);
    let kind = pick(&s, bar);
    add(&mut d, kind);
    d
}

/// The piece of the top right of the slot, clicked at x = 46.
fn right_piece(s: &Scene, b: BodyId) -> FeatureKind {
    let names = &s.body(b).unwrap().face_names;
    let name = names.iter().find(|n| n.ends_with("+z#2")).unwrap().clone();
    let hint = Hint { point: DVec3::new(46.0, 5.0, 10.0), dir: DVec3::Z, of: naming::pieces(names, &name) };
    assert_eq!(hint.of, 2);
    FeatureKind::PressPull { faces: vec![FaceRef { body: b, name, hint: Some(hint) }], distance: "3".into() }
}

#[test]
fn a_piece_of_a_face_stays_the_one_that_was_picked() {
    let mut d = slotted(right_piece);
    let bar = BodyId(d.features[0].id, 0);
    let mut e = engine();
    // (28 long, 10 wide, 3 up)
    assert!((volume(&e.recompute(&d), bar) - (5900.0 + 840.0)).abs() < 1e-6);
    for (n, slots) in [("2", 2.0), ("3", 3.0)] {
        set(&mut d, "n", n);
        let s = e.recompute(&d);
        assert!((volume(&s, bar) - (6000.0 - 100.0 * slots + 840.0)).abs() < 1e-6, "{}", volume(&s, bar));
        let (errors, warnings) = says(&s, &d);
        assert!(errors.is_empty() && warnings.iter().any(|w| w.contains("was split")), "{warnings:?}");
    }
}

#[test]
fn a_piece_keeps_its_name_where_the_part_only_grows() {
    let mut d = slotted(right_piece);
    let bar = BodyId(d.features[0].id, 0);
    // the slot is past the place of the click now, and there are two pieces as before
    set(&mut d, "long", "100 mm");
    set(&mut d, "at", "50 mm");
    let s = engine().recompute(&d);
    assert!((volume(&s, bar) - (10_000.0 - 100.0 + 48.0 * 30.0)).abs() < 1e-6, "{}", volume(&s, bar));
    assert_eq!(says(&s, &d), (vec![], vec![]));
}

#[test]
fn a_piece_of_an_edge_stays_the_one_that_was_picked() {
    // the front top edge right of the slot, clicked near its end, far from its middle
    let mut d = slotted(|s, b| {
        let names = &s.body(b).unwrap().edge_names;
        let mesh = &s.body(b).unwrap().mesh;
        let on = |i: usize| mesh.edges[i].1.iter().all(|p| p[1].abs() < 1e-4 && (p[2] - 10.0).abs() < 1e-4 && p[0] > 31.9);
        let i = (0..names.len()).find(|i| on(*i)).unwrap();
        let hint = Hint { point: DVec3::new(59.0, 0.0, 10.0), dir: DVec3::X, of: naming::pieces(names, &names[i]) };
        FeatureKind::Chamfer { edges: vec![EdgeRef { body: b, name: names[i].clone(), hint: Some(hint) }], distance: "1".into(), kind: Default::default(), second: String::new(), flip: false }
    });
    let bar = BodyId(d.features[0].id, 0);
    let mut e = engine();
    for (n, slots) in [("1", 1.0), ("2", 2.0), ("3", 3.0)] {
        set(&mut d, "n", n);
        let v = volume(&e.recompute(&d), bar);
        assert!((v - (6000.0 - 100.0 * slots - 14.0)).abs() < 1e-6, "{n}: {v}");
    }
}

#[test]
fn solids_the_kernel_cannot_cut_overlap_all_the_same() {
    // a pin of radius 1 through the side of a rod of radius 3
    let mut d = Document::new("x");
    let round = |r: &str| PrimitiveKind::Cylinder { radius: r.into(), height: "4".into() };
    let rod = add(&mut d, solid(round("3"), OriginPlane::YZ, ["4", "3", "3"]));
    let pin = add(&mut d, solid(round("1"), OriginPlane::XY, ["6", "5", "2"]));
    let mut e = engine();
    assert_eq!(e.recompute(&d).errors(), 0);
    let found = e.interference(&[BodyId(rod, 0), BodyId(pin, 0)], 0.0).unwrap();
    assert!(found.len() == 1 && (found[0].volume - 11.867).abs() < 1e-2, "{found:?}");
    // and two that only touch do not
    let mut d = Document::new("x");
    add(&mut d, cuboid("5", "5", "5", ["0", "0", "0"]));
    add(&mut d, cuboid("5", "5", "5", ["5", "0", "0"]));
    e.recompute(&d);
    assert_eq!(e.interference(&[], 0.0), Ok(vec![]));
}

#[test]
fn sizes_that_make_no_sense_are_refused() {
    let hole = |tip: &str| {
        let mut d = Document::new("x");
        add(&mut d, cuboid("20", "20", "20", ["0", "0", "-20"]));
        let mut s = Sketch2d::default();
        s.add_point(10.0, 10.0);
        let sketch = add(&mut d, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
        add(&mut d, FeatureKind::Hole { sketch, place: None, points: vec![], kind: HoleKind::Simple, diameter: "4".into(), depth: HoleDepth::Distance("10".into()), tip_angle: tip.into(), targets: vec![], thread: String::new() });
        d
    };
    let d = hole("118 deg");
    let cone = PI * 4.0 * (2.0 / 59f64.to_radians().tan()) / 3.0;
    assert!((volume(&engine().recompute(&d), BodyId(d.features[0].id, 0)) - (8000.0 - 40.0 * PI - cone)).abs() < 1e-6);
    for tip in ["200 deg", "-60 deg", "300 deg", "400 deg"] {
        refused(&hole(tip), "between 0 and 180");
    }
    let ring = |r: &str| {
        let mut d = Document::new("x");
        add(&mut d, solid(PrimitiveKind::Torus { major: "5".into(), minor: r.into() }, OriginPlane::XY, ["0", "0", "0"]));
        d
    };
    assert_eq!(engine().recompute(&ring("2")).errors(), 0);
    refused(&ring("7"), "through itself");
}

#[test]
fn copies_in_the_same_place_are_told_of() {
    let round = |count: &str, angle: &str| {
        let mut d = Document::new("x");
        let b = BodyId(add(&mut d, cuboid("2", "2", "2", ["10", "0", "0"])), 0);
        let kind = PatternKind::Circular { axis: AxisRef::Origin(OriginAxis::Z), count: count.into(), angle: angle.into(), both: false };
        add(&mut d, FeatureKind::Pattern { bodies: vec![b], kind, join: false, skip: vec![] });
        d
    };
    for a in ["360 deg", "-360 deg", "90 deg"] {
        let d = round("4", a);
        assert_eq!(says(&engine().recompute(&d), &d), (vec![], vec![]), "{a}");
    }
    refused(&round("4", "720 deg"), "more than once");
    let d = round("4", "0");
    let (_, warnings) = says(&engine().recompute(&d), &d);
    assert!(warnings.iter().any(|w| w.contains("same place")), "{warnings:?}");
}

#[test]
fn a_derived_design_says_what_did_not_come_across() {
    let mut of = Document::new("Bracket");
    add(&mut of, cuboid("2", "2", "2", ["0", "0", "0"]));
    let mut s = Sketch2d::default();
    let (p, q) = (s.add_point(0.0, 0.0), s.add_point(5.0, 0.0));
    s.add_line(p, q);
    let sketch = add(&mut of, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: s, projected: vec![] });
    add(&mut of, FeatureKind::SurfaceExtrude { sketch, curves: vec![], distance: "5".into(), symmetric: false });
    let mut d = Document::new("x");
    d.attachments.insert("b.json".into(), serde_json::to_vec(&DerivedSource { document: of, attachments: Default::default() }).unwrap());
    let derive = |bodies: Vec<String>| FeatureKind::Derive { attachment: "b.json".into(), bodies, source: String::new(), place: None, params: vec![], no_bodies: false };
    let id = add(&mut d, derive(vec![]));
    let s = engine().recompute(&d);
    assert!((volume(&s, BodyId(id, 0)) - 8.0).abs() < 1e-9);
    let (_, warnings) = says(&s, &d);
    assert!(warnings.iter().any(|w| w.contains("only the solids of Bracket") && w.contains("(Body2)")), "{warnings:?}");
    // chosen by name, the others are left out on purpose
    d.features[0].kind = derive(vec!["Body1".into()]);
    assert_eq!(says(&engine().recompute(&d), &d), (vec![], vec![]));
}

fn config(name: &str, params: &[(&str, &str)]) -> Configuration {
    Configuration { name: name.into(), params: params.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), suppressed: vec![], styles: None, joints: vec![] }
}

#[test]
fn a_configuration_may_turn_a_dependency_round() {
    let mut d = Document::new("x");
    set(&mut d, "a", "1 mm");
    set(&mut d, "b", "a");
    d.configurations = vec![config("Other", &[("a", "b"), ("b", "2 mm")]), config("Circle", &[("a", "b"), ("b", "a")])];
    Command::ApplyConfiguration { name: "Other".into() }.apply(&mut d).unwrap();
    assert_eq!(d.params.evaluate(d.units).get("a").unwrap().value, 2.0);
    // refused, nothing of it stays, also without an undo history
    let was = d.to_json();
    assert!(Command::ApplyConfiguration { name: "Circle".into() }.apply(&mut d).unwrap_err().to_string().contains("circular"));
    assert_eq!(d.to_json(), was);
}

#[test]
fn a_deleted_feature_leaves_nothing_in_the_way() {
    let mut d = Document::new("x");
    let gone = add(&mut d, cuboid("1", "1", "1", ["0", "0", "0"]));
    let stays = add(&mut d, cuboid("1", "1", "1", ["0", "0", "0"]));
    for b in [BodyId(gone, 0), BodyId(stays, 0)] {
        Command::SetBodyMaterial { body: b, material: "Oak".into() }.apply(&mut d).unwrap();
    }
    Command::CaptureConfiguration { name: "All".into() }.apply(&mut d).unwrap();
    Command::DeleteFeatures { ids: vec![gone], cascade: false }.apply(&mut d).unwrap();
    // any change of the configurations was refused for the feature that is gone
    Command::SetConfigurations { configurations: d.configurations.clone() }.apply(&mut d).unwrap();
    Command::ApplyConfiguration { name: "All".into() }.apply(&mut d).unwrap();
    assert_eq!(d.body_materials.keys().collect::<Vec<_>>(), [&BodyId(stays, 0)]);
}

#[test]
fn moving_a_feature_leaves_the_marker_where_it_is() {
    let mut d = Document::new("x");
    let ids: Vec<FeatureId> = (0..5).map(|_| add(&mut d, cuboid("1", "1", "1", ["0", "0", "0"]))).collect();
    d.rollback = Some(3);
    for (from, to, active) in [(4, 0, vec![4, 0, 1, 2]), (0, 4, vec![1, 2]), (4, 3, vec![0, 1, 2]), (0, 2, vec![1, 2, 0]), (3, 1, vec![0, 3, 1, 2]), (2, 3, vec![0, 1])] {
        let mut e = d.clone();
        Command::MoveFeature { id: ids[from], to }.apply(&mut e).unwrap();
        let want: Vec<FeatureId> = active.iter().map(|i: &usize| ids[*i]).collect();
        assert_eq!(e.active().iter().map(|f| f.id).collect::<Vec<_>>(), want, "{from} to {to}");
    }
}

fn named(name: &str) -> Command {
    Command::SetMeta { name: name.into(), description: String::new() }
}

#[test]
fn undo_keeps_to_its_limit_and_redo_to_its_design() {
    let (mut h, mut d) = (History::new(), Document::new("0"));
    h.limit = 3;
    for i in 1..=6 {
        h.apply_all(&mut d, "several", &[named(&i.to_string())]).unwrap();
    }
    assert_eq!(h.undo_len(), 3);
    h.apply_all(&mut d, "none", &[]).unwrap();
    assert_eq!(h.undo_len(), 3);
    h.undo(&mut d).unwrap();
    assert_eq!((d.meta.name.as_str(), h.can_redo()), ("5", Some("several")));
    // what redo has would throw away the change made now
    h.amend(&mut d, &named("amended")).unwrap();
    assert_eq!((h.redo(&mut d), d.meta.name.as_str()), (None, "amended"));
}

#[test]
fn every_command_is_undone_exactly_and_leaves_no_trace_when_refused() {
    let mut d = Document::new("x");
    set(&mut d, "w", "4 mm");
    set(&mut d, "v", "w * 2");
    let a = add(&mut d, cuboid("w", "w", "w", ["0", "0", "0"]));
    let b = add(&mut d, cuboid("v", "1", "1", ["0", "0", "0"]));
    let m = add(&mut d, FeatureKind::Move { bodies: vec![BodyId(a, 0)], translate: ["1".into(), "0".into(), "0".into()], axis: OriginAxis::Z, angle: "0".into() });
    d.attachments.insert("a.stl".into(), vec![1, 2, 3]);
    d.components.push(Component { name: "Arm".into(), bodies: vec![BodyId(b, 0)], ..Default::default() });
    let body = BodyId(b, 0);
    let s = |t: &str| t.to_string();
    d.configurations.push(config("Small", &[("w", "1 mm")]));
    d.studies.push(StressStudy { name: s("Stress"), body, cell: s("1"), material: s(""), fixed: vec![], sliding: vec![], loads: vec![], delta_t: s(""), thermal: None, elements: Default::default(), beyond: Default::default(), event: None });
    d.thermal_studies.push(ThermalStudyDef { name: s("Heat"), body, cell: s("1"), material: s(""), loads: vec![] });
    d.motions.push(MotionStudy { name: s("Run"), steps: 10, seconds: 1.0, tracks: vec![] });
    d.drawings.push(serde_json::from_value(serde_json::json!({ "name": "Sheet", "spec": serde_json::to_value(construct_drawing::Spec::default()).unwrap() })).unwrap());
    set(&mut d, "spare", "1 mm");
    let look = look::library()[0].1[0].look.clone();
    let tiles = |file: &str, width: f64| decal::BodyPicture { picture: s(file), width, angle: 0.0 };
    let sticker = |file: &str| decal::Decal { name: s("Badge"), picture: s(file), body, face: s("f2:+z"), width: 5.0, at: [0.0; 2], angle: 0.0, opacity: 1.0 };
    let part = ExtraPart { name: s("Screw"), material: s(""), qty: 4, mass_g: None, properties: vec![] };
    let rule = sheetmetal::SheetRule { name: s("Thin"), thickness: s("1"), bend_radius: s("1"), k_factor: s("0.4") };
    let cube = || cuboid("2", "2", "2", ["0", "0", "0"]);
    let good = vec![
        Command::SetParam { name: s("w"), expr: s("5 mm"), comment: s("side") },
        Command::SetParam { name: s("new"), expr: s("w + v"), comment: s("") },
        Command::RenameParam { from: s("w"), to: s("wide") },
        Command::AddFeature { name: None, kind: cube(), index: Some(1) },
        Command::EditFeature { id: a, kind: cube() },
        Command::RenameFeature { id: a, name: s("Base") },
        Command::SuppressFeature { id: a, suppressed: true },
        Command::DeleteFeatures { ids: vec![a], cascade: true },
        Command::MoveFeature { id: b, to: 0 },
        Command::SetRollback { at: Some(1) },
        Command::SetBodyVisible { body, visible: false },
        Command::SetSketchVisible { sketch: b, visible: false },
        Command::RenameBody { body, name: s("Arm") },
        Command::SetBodyColour { body, rgb: [1.0, 0.0, 0.0] },
        Command::SetBodyTexture { body, texture: s(TEXTURES[0]) },
        Command::SetBodyMaterial { body, material: s("Oak") },
        Command::SetBodyProperties { body, properties: vec![] },
        Command::CaptureConfiguration { name: s("One") },
        Command::SetConfigurations { configurations: vec![config("One", &[("w", "1 mm")])] },
        Command::SetComponents { components: vec![] },
        Command::PlaceComponent { component: s("Arm"), translate: [s("9"), s("0"), s("0")], axis: OriginAxis::Z, angle: s("0") },
        Command::RemoveParam { name: s("spare") },
        Command::ApplyConfiguration { name: s("Small") },
        Command::SetStudies { studies: vec![] },
        Command::SetThermalStudies { studies: vec![] },
        Command::SetMotions { motions: vec![] },
        Command::SetDrawings { drawings: vec![] },
        Command::SetSheetRule { rule: Some(rule) },
        Command::SetRules { rules: vec![rules::Rule { name: s("Never"), when: s("1 > 2"), then: rules::Then::Refuse(s("so")) }] },
        Command::SetPlasticRule { rule: Some(plastic::PlasticRule::default()) },
        Command::SetAnalyses { analyses: vec![SavedAnalysis { name: s("Stripes"), kind: AnalysisKind::Zebra }] },
        Command::SetNamedViews { views: vec![views::NamedView { name: s("Near"), target: DVec3::ZERO, azimuth: 0.0, elevation: 0.0, distance: 10.0, orthographic: false, focal: 38.0, shows: None }] },
        Command::SetCallouts { callouts: vec![callout::Callout { id: 0, on: vec![callout::Spot { on: callout::On::Face(FaceRef { body, name: s("f2:+z"), hint: None }), at: DVec3::splat(0.5) }], says: callout::Says::Symbol(construct_drawing::AnnotationKind::Note { text: s("KEEP DRY") }), offset: DVec3::new(0.0, 0.0, 5.0) }] },
        Command::SetExtraParts { parts: vec![part] },
        Command::SetBodyLook { body, look: Some(look.clone()) },
        Command::SetFaceLook { body, face: s("f2:+z"), look: Some(look) },
        Command::SetMaterial { name: s(""), material: Some(material::Material { name: "Mine".into(), ..material::LIBRARY[0].clone() }) },
        Command::SetUnits { units: construct_params::LengthUnit::Inch },
        named("y"),
        Command::Attach { name: s("a.stl"), bytes: vec![4, 5] },
        Command::SetDecals { decals: vec![sticker("a.stl")] },
        Command::SetBodyPicture { body, picture: Some(tiles("a.stl", 5.0)) },
        Command::SetRendering { rendering: Some(rendering::Rendering { exposure: 2.0, ..Default::default() }) },
        Command::Attach { name: s("b.stl"), bytes: vec![6] },
    ];
    let bad = vec![
        Command::SetParam { name: s("w"), expr: s("v"), comment: s("") },
        Command::SetParam { name: s("mm"), expr: s("1"), comment: s("") },
        Command::RenameParam { from: s("w"), to: s("v") },
        Command::RemoveParam { name: s("w") },
        Command::AddFeature { name: None, kind: cuboid("2 +", "2", "2", ["0", "0", "0"]), index: None },
        Command::EditFeature { id: m, kind: cube() },
        Command::DeleteFeatures { ids: vec![a], cascade: false },
        Command::DeleteFeatures { ids: vec![b, FeatureId(99)], cascade: true },
        Command::MoveFeature { id: m, to: 0 },
        Command::SetRollback { at: Some(9) },
        Command::SetBodyTexture { body, texture: s("Marble of no kind") },
        Command::SetDecals { decals: vec![sticker("nowhere.png")] },
        Command::SetBodyPicture { body, picture: Some(tiles("nowhere.png", 5.0)) },
        Command::SetRendering { rendering: Some(rendering::Rendering { exposure: f32::NAN, ..Default::default() }) },
        Command::SetBodyPicture { body, picture: Some(tiles("a.stl", f64::INFINITY)) },
        Command::SetDecals { decals: vec![decal::Decal { width: 0.0, ..sticker("a.stl") }] },
        Command::SetDecals { decals: vec![decal::Decal { opacity: f64::NAN, ..sticker("a.stl") }] },
        Command::SetBodyMaterial { body, material: s("Unobtainium") },
        Command::SetConfigurations { configurations: vec![config("One", &[("nobody", "1 mm")])] },
        Command::ApplyConfiguration { name: s("None") },
        Command::PlaceComponent { component: s("Arm"), translate: [s("9 +"), s("0"), s("0")], axis: OriginAxis::Z, angle: s("0") },
        Command::Attach { name: s("../b.stl"), bytes: vec![6] },
    ];
    let state = |d: &Document| (d.to_json(), d.attachments.clone());
    let was = state(&d);
    let mut h = History::new();
    for c in &good {
        h.apply(&mut d, c).unwrap_or_else(|e| panic!("{}: {e}", c.label()));
        let now = state(&d);
        h.undo(&mut d).unwrap();
        assert!(state(&d) == was, "undo of {}", c.label());
        h.redo(&mut d).unwrap();
        assert!(state(&d) == now, "redo of {}", c.label());
        h.undo(&mut d).unwrap();
    }
    for c in &bad {
        // on its own, and as the last of several
        assert!(h.apply(&mut d, c).is_err(), "{} went through", c.label());
        assert!(state(&d) == was, "{} left a trace", c.label());
        assert!(h.apply_all(&mut d, "two", &[good[0].clone(), good.last().unwrap().clone(), c.clone()]).is_err());
        assert!(state(&d) == was, "{} left a trace", c.label());
    }
}

/// The side of every hole is known by the circle it comes from, however many are cut at once.
#[test]
fn round_sides_of_many_profiles_keep_their_names() {
    let mut d = Document::new("x");
    add(&mut d, cuboid("60", "40", "5", ["0"; 3]));
    let mut sketch = Sketch2d::default();
    let mut all = vec![];
    for i in 0..5 {
        for j in 0..3 {
            let (c, r) = ([8.0 + 11.0 * i as f64, 8.0 + 11.0 * j as f64], 1.0 + 0.27 * (i + j) as f64);
            sketch.add_circle(c, r);
            all.push((c, r));
        }
    }
    let s = add(&mut d, FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch, projected: vec![] });
    let body = BodyId(FeatureId(1), 0);
    add(&mut d, FeatureKind::Extrude { sketch: s, profiles: vec![], extent: Extent::Distance("5".into()), op: BodyOp::Cut, targets: vec![body], taper: String::new(), faces: vec![], wall: None });
    let mut e = engine();
    let scene = e.recompute(&d);
    assert_eq!(says(&scene, &d), (vec![], vec![]));
    let names = e.face_names(body);
    let mut seen = std::collections::HashSet::new();
    for (f, n) in &names {
        let i = e.kernel().face_info(*f).unwrap();
        if let Some((at, _, r)) = i.axis {
            assert!(all.iter().any(|(c, q)| (at.x - c[0]).hypot(at.y - c[1]) < 1e-6 && (q - r).abs() < 1e-6));
            assert!(seen.insert(n.clone()), "{n} twice");
        }
    }
    assert_eq!((names.len(), seen.len()), (21, 15), "{names:?}");
}
