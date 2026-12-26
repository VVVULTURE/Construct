//! Steps go by the rules they were made under (`RULES`): what an old design is stays, what is made anew goes by the newest.
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::*;
use glam::DVec3;

fn engine() -> Engine {
    Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())))
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    History::new().apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
}

fn prim(kind: PrimitiveKind, at: [&str; 3], op: BodyOp) -> FeatureKind {
    FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets: vec![] }
}

fn block(x: &str, y: &str, z: &str) -> PrimitiveKind {
    PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() }
}

/// A plate and a rod that only touches its top, cut from it.
fn touched(at: [&str; 3]) -> (Document, BodyId) {
    let mut doc = Document::new("x");
    let b = BodyId(add(&mut doc, prim(block("30", "25", "12"), ["0"; 3], BodyOp::NewBody)), 0);
    add(&mut doc, prim(PrimitiveKind::Cylinder { radius: "4".into(), height: "6".into() }, at, BodyOp::Cut));
    (doc, b)
}

fn volumes(s: &Scene) -> Vec<f64> {
    s.bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).collect()
}

/// The face of the top one clicks at.
fn click(s: &Scene, b: BodyId, x: f64, y: f64) -> FaceRef {
    let sb = s.body(b).unwrap();
    let at = |i: u32| DVec3::from(sb.mesh.positions[i as usize].map(f64::from));
    let p = DVec3::new(x, y, 12.0);
    let k = sb.mesh.indices.chunks_exact(3).position(|t| {
        let q = [at(t[0]), at(t[1]), at(t[2])];
        q.iter().all(|v| (v.z - 12.0).abs() < 1e-4) && (0..3).all(|i| (q[(i + 1) % 3] - q[i]).cross(p - q[i]).z >= -1e-4)
    });
    let name = sb.face_names[sb.mesh.tri_face[k.unwrap()] as usize].clone();
    FaceRef { body: b, hint: Some(Hint { point: p, dir: DVec3::Z, of: naming::pieces(&sb.face_names, &name) }), name }
}

fn thicken(f: &FaceRef) -> FeatureKind {
    FeatureKind::Thicken { faces: vec![f.clone()], thickness: "2".into(), symmetric: false, op: BodyOp::NewBody, targets: vec![] }
}

/// What 0.1.0.240 made of eight designs, and it is that again after saving: a step on the outline of a tool that only
/// touched, and one beside it. With the outline gone each would take the whole top.
#[test]
fn old_steps_come_out_as_they_did() {
    let (mut old, b) = touched(["14", "12", "12"]);
    old.features.iter_mut().for_each(|f| f.rules = 0);
    let mut e = engine();
    let s = e.recompute(&old);
    for (x, y, thick) in [(14.0, 12.0, 100.531), (2.0, 2.0, 1399.469)] {
        let f = click(&s, b, x, y);
        assert_eq!(f.name, if x > 10.0 { "f1:+z#1" } else { "f1:+z#2" });
        for (kind, want) in [
            (FeatureKind::PressPull { faces: vec![f.clone()], distance: "3".into() }, None),
            (FeatureKind::Shell { body: b, open_faces: vec![f.clone()], thickness: "1".into() }, None),
            (FeatureKind::MoveFaces { faces: vec![f.clone()], translate: ["0".into(), "0".into(), "2".into()], axis: OriginAxis::Z, angle: "0 deg".into() }, None),
            (thicken(&f), Some(thick)),
        ] {
            let mut doc = old.clone();
            let id = add(&mut doc, kind);
            // the step on it may be old or new
            for rules in [0, NO_MARKS] {
                doc.features.last_mut().unwrap().rules = rules;
                let text = doc.to_json();
                assert_eq!(text.matches("\"rules\"").count(), usize::from(rules > 0));
                let back = Document::from_json(&text).unwrap();
                assert_eq!(back, doc);
                for s in [e.recompute(&doc), engine().recompute(&back)] {
                    let v = volumes(&s);
                    match want {
                        None => assert!(!s.status[&id].errors.is_empty() && v.len() == 1, "{f:?}: {v:?}"),
                        Some(w) => assert!(s.status[&id].errors.is_empty() && v.len() == 2 && (v[1] - w).abs() < 1e-3, "{f:?}: {v:?}"),
                    }
                    assert!((v[0] - 9000.0).abs() < 1e-6);
                }
            }
        }
    }
}

/// In a new design such a tool leaves nothing, and a step on a piece of a face that is really parted does not bring it back.
#[test]
fn new_steps_leave_no_mark() {
    let (mut doc, b) = touched(["9", "12", "12"]);
    assert!(doc.features.iter().all(|f| f.rules == NO_MARKS));
    let mut e = engine();
    assert_eq!(e.recompute(&doc).body(b).unwrap().face_names.len(), 6);
    add(&mut doc, prim(block("2", "25", "4"), ["18", "0", "8"], BodyOp::Cut));
    let s = e.recompute(&doc);
    for (x, want) in [(9.0, 900.0), (2.0, 900.0), (25.0, 500.0)] {
        let f = click(&s, b, x, 12.0);
        assert!(f.name.starts_with("f1:+z#"), "{f:?}");
        let mut doc = doc.clone();
        let id = add(&mut doc, thicken(&f));
        for s in [e.recompute(&doc), engine().recompute(&Document::from_json(&doc.to_json()).unwrap())] {
            assert!((volumes(&s)[1] - want).abs() < 1e-6 && s.status[&id].warnings.is_empty(), "{x}: {:?}", volumes(&s));
        }
    }
}

/// Another size does not make an old step a new one, nor do undo and redo; one put into an old design is new.
#[test]
fn a_step_keeps_its_rules() {
    let (mut doc, b) = touched(["14", "12", "12"]);
    doc.features.iter_mut().for_each(|f| f.rules = 0);
    let (mut h, mut e) = (History::new(), engine());
    let faces = |e: &mut Engine, d: &Document| e.recompute(d).body(b).unwrap().face_names.len();
    let rod = doc.features[1].id;
    assert_eq!(faces(&mut e, &doc), 7);
    h.apply(&mut doc, &Command::EditFeature { id: rod, kind: prim(PrimitiveKind::Cylinder { radius: "5".into(), height: "6".into() }, ["14", "12", "12"], BodyOp::Cut) }).unwrap();
    assert_eq!((doc.features[1].rules, faces(&mut e, &doc)), (0, 7));
    h.apply(&mut doc, &Command::AddFeature { name: None, kind: prim(PrimitiveKind::Cylinder { radius: "2".into(), height: "6".into() }, ["24", "5", "12"], BodyOp::Cut), index: None }).unwrap();
    // the new one takes its own away and leaves the other's
    assert_eq!((doc.features[2].rules, faces(&mut e, &doc)), (NO_MARKS, 7));
    h.apply(&mut doc, &Command::SuppressFeature { id: rod, suppressed: true }).unwrap();
    assert_eq!(faces(&mut e, &doc), 6);
    (0..3).for_each(|_| drop(h.undo(&mut doc)));
    assert_eq!((doc.features[1].rules, faces(&mut e, &doc)), (0, 7));
    (0..3).for_each(|_| drop(h.redo(&mut doc)));
    assert_eq!(doc.features.iter().map(|f| f.rules).collect::<Vec<_>>(), [0, 0, NO_MARKS]);
    // the same steps by the other rules are other steps, for an engine that has them already too
    h.undo(&mut doc);
    assert_eq!(faces(&mut e, &doc), 7);
    doc.features[1].rules = NO_MARKS;
    assert_eq!(faces(&mut e, &doc), 6);
}

/// Rules this version does not know: the design is refused, and so is such a step in a design within one.
#[test]
fn newer_rules_are_said() {
    let (mut doc, _) = touched(["14", "12", "12"]);
    doc.features[1].rules = RULES + 1;
    let e = Document::from_json(&doc.to_json()).unwrap_err();
    assert!(e.contains(&format!("made by a newer Construct (rules {}; this build knows them up to {RULES})", RULES + 1)), "{e}");
    let s = engine().recompute(&doc);
    assert!(s.status[&doc.features[1].id].errors[0].contains("newer Construct"), "{:?}", s.status);
}

/// A step on a part of a face that is whole again says what it took.
#[test]
fn a_face_that_is_whole_again_is_named_so() {
    let (mut doc, b) = touched(["9", "12", "12"]);
    let slot = add(&mut doc, prim(block("2", "25", "4"), ["18", "0", "8"], BodyOp::Cut));
    let mut e = engine();
    let f = click(&e.recompute(&doc), b, 2.0, 2.0);
    let id = add(&mut doc, thicken(&f));
    doc.feature_mut(slot).unwrap().suppressed = true;
    let s = e.recompute(&doc);
    assert!((volumes(&s)[1] - 1500.0).abs() < 1e-6);
    assert_eq!(s.status[&id].warnings, [format!("face {} was a part of a face that is whole again; all of it was used", f.name)]);
    // parted elsewhere it is a piece as before
    let f = FaceRef { name: "f1:+z#7".into(), ..f };
    doc.feature_mut(slot).unwrap().suppressed = false;
    doc.feature_mut(id).unwrap().kind = thicken(&f);
    assert!(e.recompute(&doc).status[&id].warnings[0].contains("the piece nearest the original was used"));
}

/// Versions that know no rules refuse a design where that matters, and only there: where a step of rules 1 cuts or joins, be
/// it in a design within this one.
#[test]
fn older_versions_refuse_only_what_they_would_change() {
    let mut doc = Document::new("x");
    let b = BodyId(add(&mut doc, prim(block("30", "25", "12"), ["0"; 3], BodyOp::NewBody)), 0);
    let edge = engine().recompute(&doc).body(b).unwrap().edge_names[0].clone();
    add(&mut doc, FeatureKind::Fillet { edges: vec![EdgeRef { body: b, name: edge, hint: None }], radius: "1".into(), radius_end: String::new(), how: Default::default() });
    // (what makes a body of its own and changes no other is as it always was)
    assert!(doc.features.iter().all(|f| f.rules == NO_MARKS) && doc.format_needed() == 1);
    let rod = |r: &str| prim(PrimitiveKind::Cylinder { radius: r.into(), height: "6".into() }, ["14", "12", "12"], BodyOp::Cut);
    let mut new = doc.clone();
    let cut = add(&mut new, rod("4"));
    assert_eq!(new.format_needed(), 4);
    assert!(new.to_json().contains("\"format_version\": 4"));
    assert_eq!(Document::from_json(&new.to_json()).unwrap(), new);
    // an old one, also saved by this version, and with another size
    let mut old = new.clone();
    old.features.iter_mut().for_each(|f| f.rules = 0);
    History::new().apply(&mut old, &Command::EditFeature { id: cut, kind: rod("5") }).unwrap();
    assert_eq!(Document::from_json(&old.to_json()).unwrap().format_needed(), 1);
    let mut both = old.clone();
    add(&mut both, rod("2"));
    assert_eq!(both.format_needed(), 4);
    // one within another, and within that again
    let within = |d: &Document| {
        let mut outer = Document::new("outer");
        let source = DerivedSource { document: d.clone(), attachments: d.attachments.clone() };
        outer.attachments.insert("part".into(), serde_json::to_vec(&source).unwrap());
        add(&mut outer, FeatureKind::Insert { attachment: "part".into(), source: String::new(), on: PlaneRef::Origin(OriginPlane::XY) });
        outer
    };
    for (d, format) in [(&doc, 1), (&old, 1), (&new, 4), (&both, 4)] {
        assert_eq!((within(d).format_needed(), within(&within(d)).format_needed()), (format, format));
        assert_eq!(engine().recompute(&within(&within(d))).errors(), 0);
    }
}

/// Joins of a kind older versions do not know, and results whose shape they would make another way, are not for them.
#[test]
fn older_versions_refuse_joins_they_would_misread() {
    use construct_model::generative::{AreaShape, JoinArea, JoinOutcome, JoinStudy};
    let with = |j: JoinStudy, o: JoinOutcome| Document { joins: vec![j], outcomes: vec![o], ..Document::new("x") }.format_needed();
    let (j, o) = (JoinStudy::default(), JoinOutcome::default());
    assert_eq!(with(j.clone(), o.clone()), 2);
    assert_eq!(with(JoinStudy { places_too: true, ..j.clone() }, o.clone()), 4);
    assert_eq!(with(JoinStudy { unloaded: true, ..j.clone() }, o.clone()), 4);
    assert_eq!(with(j.clone(), JoinOutcome { unloaded: true, ..o.clone() }), 4);
    assert_eq!(with(j.clone(), JoinOutcome { smoothing: 1, ..o.clone() }), 4);
    assert_eq!(with(j.clone(), JoinOutcome { smoothing: 2, ..o.clone() }), 5);
    assert_eq!(with(j.clone(), JoinOutcome { smoothing: 3, ..o.clone() }), 6);
    let area = JoinArea { name: "a".into(), at: ["0", "0", "0"].map(String::from), shape: AreaShape::Ball { radius: "5".into() } };
    assert_eq!(with(JoinStudy { areas: vec![area], ..j }, o), 5);
}

/// Milling setups, from when Construct made programs for machines, stay in a design as they were, and it is said that they are there.
#[test]
fn milling_setups_are_kept_and_told() {
    let text = Document::new("x").to_json();
    let old = text.replacen('{', r#"{"mill_setups": [{"id": 1, "name": "Top", "operations": [{"tool": 6.0}]}],"#, 1);
    let mut doc = Document::from_json(&old).unwrap();
    let note = doc.unknown_note().unwrap();
    assert!(note.contains("has milling setups") && note.contains("kept") && !note.contains("newer"), "{note}");
    assert_eq!(doc.format_needed(), 2);
    add(&mut doc, prim(block("3", "4", "5"), ["0"; 3], BodyOp::NewBody));
    let saved: serde_json::Value = serde_json::from_str(&doc.to_json()).unwrap();
    assert_eq!(saved["mill_setups"], serde_json::from_str::<serde_json::Value>(&old).unwrap()["mill_setups"]);
    let both = Document::from_json(&old.replacen('{', r#"{"later": 5,"#, 1)).unwrap().unknown_note().unwrap();
    assert!(both.contains("(later)") && both.contains("milling setups"), "{both}");
}
