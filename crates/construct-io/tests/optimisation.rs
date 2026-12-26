//! A shape optimisation from the studies and bodies of a document.

mod cuts;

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

/// A T, held at its foot and pushed down on all of its top: printed foot down its arms hang in the air. Without them the
/// load would be on what is left over the post, and seem to be carried many times over. That is no part that holds.
#[test]
fn a_print_that_lacks_its_loaded_face_does_not_hold() {
    let mut doc = Document::new("tee");
    let mut h = History::new();
    for (size, at, op) in [(["12", "20", "30"], ["24", "0", "0"], BodyOp::NewBody), (["60", "20", "8"], ["0", "0", "30"], BodyOp::Join)] {
        let [x, y, z] = size.map(String::from);
        let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op, targets: vec![] };
        h.apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap();
    }
    let body = BodyId(FeatureId(1), 0);
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let scene = e.recompute(&doc);
    // the faces by where they are: the foot, and all pieces of the top
    let b = scene.body(body).unwrap();
    let at = |z: f32| -> Vec<FaceRef> {
        let mut on: Vec<usize> = b.mesh.indices.chunks(3).zip(&b.mesh.tri_face).filter(|(t, _)| t.iter().all(|i| (b.mesh.positions[*i as usize][2] - z).abs() < 1e-4)).map(|(_, f)| *f as usize).collect();
        on.dedup();
        on.iter().map(|f| FaceRef { body, name: b.face_names[*f].clone(), hint: None }).collect()
    };
    let study = StressStudy {
        name: "press".into(),
        body,
        cell: "2 mm".into(),
        material: "Steel".into(),
        fixed: at(0.0),
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: at(38.0), force: ["0", "0", "-2000"].map(String::from) }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let p = construct_io::optimisation(&scene, &doc, &[study], &[], &[]).unwrap();
    let found = |print: Option<construct_generative::Build>| {
        let making = construct_generative::Making { print, ..Default::default() };
        let l = construct_generative::Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member: 4.0, thickest: None, steps: 40, threads: 4 };
        let mut r = construct_generative::lightest(&p, &l, &Default::default(), &mut |_| true).unwrap();
        r.only_all_there();
        let s = construct_io::generative::smooth_part_if(&p, &l, &mut r, &Default::default(), &mut |_| true).unwrap();
        println!("{print:?}: missing {:.3}, safety {:.2}, holds {}, smooth {:?}", r.missing, r.safety(), r.holds, s.as_ref().map(|s| s.holds));
        (r, s)
    };
    let (r, s) = found(Some(construct_generative::Build { axis: 2, down: false, overhang: 45.0 }));
    // nothing of it is missing any more, in the cells or in the smooth part: all 1200 mm² of the top are there, and that its arms
    // hang is told
    assert!(r.missing == 0.0 && r.missing_words().is_none());
    // (what the user gets: where the smooth one would not keep the limits, the cells)
    let mesh = s.map_or_else(|| r.outcome.shape(), |s| s.mesh);
    let top: f64 = (0..mesh.triangle_count()).map(|t| mesh.tri(t)).filter(|t| t.iter().all(|p| p.z > 37.9)).map(|[a, b, c]| (b - a).cross(c - a).z / 2.0).sum();
    assert!((top - 1200.0).abs() < 12.0, "{top}");
    let making = construct_generative::Making { print: Some(construct_generative::Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() };
    let l = construct_generative::Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member: 4.0, thickest: None, steps: 40, threads: 4 };
    assert!(construct_generative::measure_cells(&r.outcome, &l).iter().any(|m| !m.keeps && m.said.contains("hang in the air")));
    // and should cells of it be missing after all, the figures alone would say yes, and the answer is no
    let mut lost = r.clone();
    let o = &mut lost.outcome;
    (0..o.solid.len()).filter(|e| !(8..22).contains(&(e % o.dims[0]))).for_each(|e| o.solid[e] = false);
    (lost.holds, lost.checked[0].safety) = (true, 9.0);
    lost.only_all_there();
    assert!(lost.missing > 0.3 && !lost.holds && lost.missing_words().unwrap().contains("NOT those of your part"), "{}", lost.missing);
    let s = construct_io::generative::smooth_part_if(&p, &l, &mut lost, &Default::default(), &mut |_| true).unwrap();
    assert!(s.is_none_or(|s| !s.holds && s.finer_holds != Some(true)));
    let (r, _) = found(None);
    assert!(r.missing == 0.0 && r.holds && r.missing_words().is_none());
}

/// A bracket with a boss and rounded edges, held at one side and pushed on top of the boss, printed as it lies: no wall of it needs
/// supports, and both faces are all there.
#[test]
#[ignore = "a minute optimised"]
fn a_bracket_is_printed_without_supports() {
    let doc = construct_io::load(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/bracket.construct"))).unwrap();
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let scene = e.recompute(&doc);
    assert_eq!(scene.errors(), 0);
    let body = BodyId(FeatureId(1), 0);
    let face = |n: &str| vec![FaceRef { body, name: n.into(), hint: None }];
    let study = StressStudy {
        name: "press".into(),
        body,
        cell: "1 mm".into(),
        material: "Steel".into(),
        fixed: face("f1:+x"),
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: face("f2:top"), force: ["0", "-180", "-300"].map(String::from) }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let p = construct_io::optimisation(&scene, &doc, &[study], &[], &[]).unwrap();
    let making = construct_generative::Making { print: Some(construct_generative::Build { axis: 2, down: false, overhang: 45.0 }), ..Default::default() };
    let l = construct_generative::Light { safety: 3.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member: 3.0, thickest: None, steps: 150, threads: 0 };
    let mut r = construct_generative::lightest(&p, &l, &Default::default(), &mut |_| true).unwrap();
    r.only_all_there();
    let s = construct_io::generative::smooth_part_if(&p, &l, &mut r, &Default::default(), &mut |_| true).unwrap().unwrap();
    let said = construct_generative::measure_part(&p, &l, &r.outcome, &s.mesh);
    println!("{:.2} g, safety {:.3}, by {:?}, thicker in {}, {:?}", s.mass, s.checked[0].safety, s.judge, s.thicker.len(), said.iter().map(|m| &m.said).collect::<Vec<_>>());
    assert!(s.holds && r.missing == 0.0 && said.iter().all(|m| !m.supports));
    // nothing under the rim of the boss stands on a hair: half of what was asked for is the least, and it is told
    let leg = cuts::thinnest_leg(&s.mesh, 0.5, 19.0, 3.0);
    println!("thinnest leg {leg:?}");
    assert!(leg.is_none_or(|l| l.0 > 1.5) && said.iter().any(|m| m.thinnest.is_some_and(|t| t > 1.5)));
    let flat = |on: &dyn Fn(glam::DVec3) -> bool| -> f64 { (0..s.mesh.triangle_count()).map(|t| s.mesh.tri(t)).filter(|t| t.iter().all(|p| on(*p))).map(|[a, b, c]| (b - a).cross(c - a).length() / 2.0).sum() };
    let (side, top) = (flat(&|p| (p.x - 40.0).abs() < 1e-3), flat(&|p| (p.z - 20.0).abs() < 1e-3));
    // (the top is a ring in the mesh, a little less than the round one)
    assert!((side - 170.0).abs() < 1.0 && (top - 84.3).abs() < 1.5, "{side} {top}");
}

/// A block held at one end and loaded on all of its top, printed: what is put beneath the top to hold it is as thick as members have to
/// be, at any angle.
fn a_loaded_top_stands_on_members(overhang: f64) {
    let mut doc = Document::new("block");
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "40".into(), y: "20".into(), z: "30".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let body = BodyId(History::new().apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let scene = e.recompute(&doc);
    let face = |n: &str| vec![FaceRef { body, name: format!("{}:{n}", body.0), hint: None }];
    let study = StressStudy {
        name: "press".into(),
        body,
        cell: "1 mm".into(),
        material: "Steel".into(),
        fixed: face("-x"),
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: face("+z"), force: ["0", "0", "-500"].map(String::from) }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let p = construct_io::optimisation(&scene, &doc, &[study], &[], &[]).unwrap();
    let making = construct_generative::Making { print: Some(construct_generative::Build { axis: 2, down: false, overhang }), ..Default::default() };
    let l = construct_generative::Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member: 4.0, thickest: None, steps: 150, threads: 0 };
    let mut r = construct_generative::lightest(&p, &l, &Default::default(), &mut |_| true).unwrap();
    r.only_all_there();
    let s = construct_io::generative::smooth_part_if(&p, &l, &mut r, &Default::default(), &mut |_| true).unwrap().unwrap();
    let said = construct_generative::measure_part(&p, &l, &r.outcome, &s.mesh);
    let leg = cuts::thinnest_leg(&s.mesh, 0.5, 26.0, 4.0);
    println!("{overhang}: {:.2} g, thinnest leg {leg:?}, {:?}", s.mass, said.iter().map(|m| &m.said).collect::<Vec<_>>());
    assert!(r.missing == 0.0 && said.iter().all(|m| !m.supports));
    // the surface is so even that the stress has a true value: another study with smaller elements agrees
    let mut again = construct_fea::Study::new(p.material, 0.6);
    (again.fixed, again.loads, again.feather) = (p.cases[0].fixed.clone(), p.cases[0].loads.clone(), 16.0);
    let other = construct_fea::solve_on_surface(&s.mesh, &again).unwrap();
    // (a crease that the search left counts; what is at the held edge has no true value, and the next element can be beside it: the
    // figure is between that with it and that without)
    let all = p.material.yield_strength / other.max_von_mises;
    let most = if other.elsewhere.as_ref().is_some_and(|e| e.what == "at the held edge") { other.safety_factor } else { all };
    println!("safety {:.3}, with smaller elements {all:.3} to {most:.3}", s.checked[0].safety);
    assert!(s.holds && matches!(s.judge, construct_generative::Judge::Surface { .. }) && s.checked[0].safety > 0.8 * all && s.checked[0].safety < 1.25 * most);
    // members lose up to a cell when they are made smooth
    assert!(leg.is_none_or(|l| l.0 > 2.5) && said.iter().any(|m| m.thinnest.is_some_and(|t| t > 2.0)));
}

#[test]
#[ignore = "a minute optimised"]
fn a_loaded_top_stands_on_members_at_30_degrees() {
    a_loaded_top_stands_on_members(60.0);
}

#[test]
#[ignore = "a minute optimised"]
fn a_loaded_top_stands_on_members_at_45_degrees() {
    a_loaded_top_stands_on_members(45.0);
}

#[test]
#[ignore = "two minutes optimised"]
fn a_loaded_top_stands_on_members_at_60_degrees() {
    a_loaded_top_stands_on_members(30.0);
}

/// A block held at one end and bent, milled from any side. Cubes said it had a safety of 2 where it has 1.5; the finished part is
/// judged by a study on its surface, and the search goes on until that is content. Another such study with elements half as large
/// agrees.
#[test]
#[ignore = "two minutes optimised"]
fn a_milled_arm_holds_by_the_study_on_its_surface() {
    let mut doc = Document::new("block");
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "40".into(), y: "20".into(), z: "30".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let body = BodyId(History::new().apply(&mut doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    let scene = e.recompute(&doc);
    let face = |n: &str| vec![FaceRef { body, name: format!("{}:{n}", body.0), hint: None }];
    let study = StressStudy {
        name: "press".into(),
        body,
        cell: "1 mm".into(),
        material: "Steel".into(),
        fixed: face("-x"),
        sliding: vec![],
        loads: vec![StudyLoad::Force { faces: face("+x"), force: ["0", "0", "-1500"].map(String::from) }],
        delta_t: String::new(),
        thermal: None,
        elements: Default::default(),
        beyond: Default::default(), event: None,
    };
    let p = construct_io::optimisation(&scene, &doc, &[study], &[], &[]).unwrap();
    let making = construct_generative::Making { mill: Some(construct_generative::Milling { from: construct_generative::all_round(), radius: 2.0 }), ..Default::default() };
    let l = construct_generative::Light { safety: 2.0, weighs: None, once: false, still: vec![], still_in: vec![], above: None, making, member: 3.0, thickest: None, steps: 150, threads: 0 };
    let mut r = construct_generative::lightest(&p, &l, &Default::default(), &mut |_| true).unwrap();
    let cubes = r.mass;
    let s = construct_io::generative::smooth_part_if(&p, &l, &mut r, &Default::default(), &mut |_| true).unwrap().unwrap();
    let mut again = construct_fea::Study::new(p.material, 0.75);
    (again.fixed, again.loads, again.feather) = (p.cases[0].fixed.clone(), p.cases[0].loads.clone(), 0.9);
    let other = construct_fea::solve_finer(&s.mesh, &again).unwrap();
    println!("{cubes:.2} g by cubes, {:.2} g by its surface with a safety of {:.3}, by smaller elements {:.3}; {}", s.mass, s.checked[0].safety, other.safety_factor, s.judge.said(&s.checked));
    assert!(s.holds && matches!(s.judge, construct_generative::Judge::Surface { .. }) && s.checked[0].safety >= 2.0 && s.finer.is_none());
    assert!((other.safety_factor / s.checked[0].safety - 1.0).abs() < 0.15 && s.mass < 1.5 * cubes);
}
