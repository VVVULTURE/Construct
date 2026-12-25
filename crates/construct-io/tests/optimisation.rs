//! A shape optimisation from the studies and bodies of a document.

use construct_model::command::{Command, History};
use construct_model::engine::Engine;
use construct_model::*;

/// A 40 × 8 × 20 block, and a 6 mm cube in the middle of its underside. With two studies: down
/// on the +x end with its own weight, and along y.
fn document() -> (Document, BodyId) {
    let mut doc = Document::new("arm");
    let mut h = History::new();
    let mut boxed = |size: [&str; 3], at: [&str; 3]| {
        let [x, y, z] = size.map(String::from);
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
        BodyId(h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0)
    };
    let (arm, cube) = (boxed(["40", "8", "20"], ["0", "0", "0"]), boxed(["6", "8", "6"], ["17", "0", "0"]));
    let face = |of: &str| FaceRef { body: arm, name: format!("{}:{of}", arm.0), hint: None };
    let study = |name: &str, force: [&str; 3]| StressStudy {
        name: name.into(),
        body: arm,
        cell: "1 mm".into(),
        material: "Steel".into(),
        fixed: vec![face("-x")],
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: vec![face("+x")], force: force.map(String::from) }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let mut down = study("down", ["0", "0", "-1000"]);
    down.loads.push(StudyLoad::Gravity { acceleration: ["0", "0", "-9.81"].map(String::from) });
    doc.studies = vec![down, study("side", ["0", "300", "0"])];
    (doc, cube)
}

#[test]
fn studies_and_bodies_make_an_optimisation() {
    let (doc, cube) = document();
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let scene = e.recompute(&doc);
    let p = construct_io::optimisation(&scene, &doc, &doc.studies, &[], &[cube]).unwrap();
    assert_eq!(p.cases.iter().map(|c| (&c.name[..], c.loads.len())).collect::<Vec<_>>(), [("down", 2), ("side", 1)]);
    let s = construct_generative::Settings { member: 2.0, keep: 0.4, steps: 30, ..Default::default() };
    let r = construct_generative::optimise(&p, &s, &Default::default(), &mut |_| true).unwrap();
    // of the block's 6,400 mm³ the cube takes 288, and 40 % of the rest is 2,444.8
    let left = r.solid.iter().filter(|s| **s).count() as f64;
    assert!((left / 2444.8 - 1.0).abs() < 0.04, "{left}");
    let cube_cells = (0..r.solid.len()).map(|c| [c % 40, c / 40 % 8, c / 320]).filter(|[i, _, k]| (17..23).contains(i) && *k < 6);
    assert_eq!(cube_cells.filter(|[i, j, k]| r.solid[(k * 8 + j) * 40 + i]).count(), 0);
    assert_eq!(r.compliance.len(), 2);

    let no = |studies: &[StressStudy], solid: &[BodyId]| construct_io::optimisation(&scene, &doc, studies, solid, &[]).unwrap_err();
    assert!(no(&[], &[]).contains("no stress study"));
    let mut other = doc.studies.clone();
    other[1].cell = "2 mm".into();
    assert!(no(&other, &[]).contains("cell size"));
    let mut hot = doc.studies.clone();
    hot[1].delta_t = "50".into();
    // its temperature is a load of its case alone
    let warm = construct_io::optimisation(&scene, &doc, &hot, &[], &[]).unwrap();
    assert_eq!(warm.cases.iter().map(|c| c.heat.as_ref().map(|h| h.rise.clone())).collect::<Vec<_>>(), [None, Some(construct_fea::TemperatureField::Uniform(50.0))]);
    assert!(no(&doc.studies, &[BodyId(FeatureId(99), 0)]).contains("not in the model"));
}
