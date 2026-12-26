//! What a change of a parameter must reach.

use construct_model::command::{Command, History};
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use construct_params::LengthUnit;

fn set(doc: &mut Document, name: &str, expr: &str) {
    Command::SetParam { name: name.into(), expr: expr.into(), comment: String::new() }.apply(doc).unwrap();
}

fn cube(doc: &mut Document, side: &str) -> FeatureId {
    let kind = PrimitiveKind::Box { x: side.into(), y: side.into(), z: side.into() };
    let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] };
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

fn volume(e: &mut Engine, doc: &Document) -> f64 {
    let s = e.recompute(doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    match &s.bodies[0].kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
        _ => panic!("no solid"),
    }
}

#[test]
fn the_same_number_in_another_unit_is_worked_out_again() {
    let mut doc = Document::new("x");
    doc.units = LengthUnit::Inch;
    set(&mut doc, "w", "10 mm");
    cube(&mut doc, "w");
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    assert!((volume(&mut e, &doc) - 1000.0).abs() < 1e-6);
    // ten inches now
    set(&mut doc, "w", "10");
    assert!((volume(&mut e, &doc) - 254f64.powi(3)).abs() < 1.0);
}

/// A design whose studies, configurations and features all use `w`.
fn used() -> Document {
    let mut doc = Document::new("x");
    set(&mut doc, "w", "10 mm");
    set(&mut doc, "h", "w * 2");
    let body = BodyId(cube(&mut doc, "w"), 0);
    let w = || "w".to_string();
    let study = StressStudy {
        name: "Stress".into(),
        body,
        cell: "w / 4".into(),
        material: String::new(),
        fixed: vec![],
        sliding: vec![],
        loads: vec![
            StudyLoad::Force { faces: vec![], force: [w(), w(), w()] },
            StudyLoad::Pressure { faces: vec![], pressure: w() },
            StudyLoad::Gravity { acceleration: [w(), w(), w()] },
            StudyLoad::Remote { faces: vec![], force: [w(), w(), w()], at: [w(), w(), w()] },
        ],
        delta_t: w(),
        thermal: Some(("Heat".into(), w())),
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let loads = vec![ThermalLoadDef::Temperature { faces: vec![], celsius: w() }, ThermalLoadDef::HeatFlow { faces: vec![], watts: w() }, ThermalLoadDef::Convection { faces: vec![], coefficient: w(), ambient: w() }];
    doc.studies.push(study);
    doc.thermal_studies.push(ThermalStudyDef { name: "Heat".into(), body, cell: w(), material: String::new(), loads });
    doc.configurations.push(Configuration { name: "Large".into(), params: vec![("w".into(), "20 mm".into()), ("h".into(), "w * 3".into())], suppressed: vec![], styles: None, joints: vec![] });
    doc
}

#[test]
fn a_new_name_reaches_studies_and_configurations() {
    let mut doc = used();
    Command::RenameParam { from: "w".into(), to: "side".into() }.apply(&mut doc).unwrap();
    // nothing left that is the old name alone
    let left: Vec<String> = doc.to_json().split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|t| *t == "w").map(String::from).collect();
    assert!(left.is_empty(), "{} left in {}", left.len(), doc.to_json());
    Command::ApplyConfiguration { name: "Large".into() }.apply(&mut doc).unwrap();
    let e = doc.params.evaluate(doc.units);
    assert_eq!((e.get("side").unwrap().value, e.get("h").unwrap().value), (20.0, 60.0));
}

#[test]
fn a_parameter_is_removed_only_where_nothing_reads_it() {
    let mut doc = Document::new("x");
    set(&mut doc, "w", "10 mm");
    let remove = Command::RemoveParam { name: "w".into() };
    let refused = |doc: &mut Document, by: &str| {
        let e = remove.apply(doc).unwrap_err().to_string();
        assert!(e.contains(by), "{e}");
        assert!(doc.params.get("w").is_some());
    };
    let all = used();
    let mut one = doc.clone();
    one.studies = all.studies.clone();
    refused(&mut one, "Stress");
    let mut one = doc.clone();
    one.thermal_studies = all.thermal_studies.clone();
    refused(&mut one, "Heat");
    let mut one = doc.clone();
    one.configurations = all.configurations.clone();
    refused(&mut one, "configuration Large");
    // one that only sets it goes on working without it
    set(&mut doc, "h", "1 mm");
    doc.configurations.push(Configuration { name: "Large".into(), params: vec![("w".into(), "20 mm".into()), ("h".into(), "3 mm".into())], suppressed: vec![], styles: None, joints: vec![] });
    let (mut h, was) = (History::new(), doc.to_json());
    h.apply(&mut doc, &remove).unwrap();
    h.apply(&mut doc, &Command::ApplyConfiguration { name: "Large".into() }).unwrap();
    assert_eq!(doc.params.get("h").unwrap().expr, "3 mm");
    h.undo(&mut doc).unwrap();
    h.undo(&mut doc).unwrap();
    assert_eq!(doc.to_json(), was);
    assert!(Command::RemoveParam { name: "nobody".into() }.apply(&mut doc).is_err());
}

#[test]
fn a_new_name_leaves_numbers_alone() {
    let mut doc = Document::new("x");
    set(&mut doc, "e3", "2 mm");
    set(&mut doc, "long", "1e3 * e3");
    Command::RenameParam { from: "e3".into(), to: "e4".into() }.apply(&mut doc).unwrap();
    assert_eq!(doc.params.get("long").unwrap().expr, "1e3 * e4");
    assert_eq!(doc.params.evaluate(doc.units).get("long").unwrap().value, 2000.0);
}
