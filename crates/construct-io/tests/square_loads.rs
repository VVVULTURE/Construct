//! Loads that stand square to their faces, against forces worked out by hand, as the solver gets them.

use construct_fea::Load;
use construct_model::command::Command;
use construct_model::engine::{Engine, Scene};
use construct_model::*;
use glam::DVec3;

fn made(d: &Document) -> Scene {
    let s = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(d);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    s
}

fn part(kind: PrimitiveKind) -> (Document, FeatureId) {
    let mut d = Document::new("x");
    let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0"; 3].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let id = Command::AddFeature { name: None, kind, index: None }.apply(&mut d).unwrap().feature.unwrap();
    (d, id)
}

/// 20 x 10 x 5
fn block() -> (Document, FeatureId) {
    part(PrimitiveKind::Box { x: "20".into(), y: "10".into(), z: "5".into() })
}

fn study(id: FeatureId, fixed: &str, load: StudyLoad) -> StressStudy {
    StressStudy {
        name: "s".into(),
        body: BodyId(id, 0),
        cell: "2.5".into(),
        material: "Steel".into(),
        fixed: faces(id, &[fixed]),
        sliding: vec![],
        loads: vec![load],
        delta_t: String::new(),
        thermal: None,
        elements: StudyElements::Cubes,
        beyond: Default::default(),
        event: None,
    }
}

fn faces(id: FeatureId, names: &[&str]) -> Vec<FaceRef> {
    names.iter().map(|n| FaceRef { body: BodyId(id, 0), name: format!("{id}:{n}"), hint: None }).collect()
}

fn square(id: FeatureId, on: &[&str], amount: &str, pressure: bool, turn: [&str; 3]) -> StudyLoad {
    StudyLoad::Square { faces: faces(id, on), amount: amount.into(), pressure, turn: turn.map(String::from) }
}

fn forces(d: &Document, st: &StressStudy) -> Vec<DVec3> {
    construct_io::stress_loads(&made(d), d, st).unwrap().iter().map(|l| if let Load::Force { force, .. } = l { *force } else { panic!("{l:?}") }).collect()
}

fn are(got: Vec<DVec3>, want: &[[f64; 3]], why: &str) {
    assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| a.distance(DVec3::from(*b)) < 1e-4), "{why}: {got:?} for {want:?}");
}

#[test]
fn a_force_goes_straight_into_the_face_or_out_of_it() {
    let (d, id) = block();
    let on = |f: &[&str], amount: &str, turn| forces(&d, &study(id, "-x", square(id, f, amount, false, turn)));
    let no = ["", "", ""];
    are(on(&["+x"], "1000", no), &[[-1000.0, 0.0, 0.0]], "pushes");
    are(on(&["+x"], "-1000", no), &[[1000.0, 0.0, 0.0]], "pulls");
    are(on(&["+z"], "2*50", ["0", "0 deg", ""]), &[[0.0, 0.0, -100.0]], "a formula, and angles of nothing");
    // both sides of the block pressed together, and faces of 200 and 50 share by their area
    are(on(&["+y", "-y"], "100", no), &[[0.0, -50.0, 0.0], [0.0, 50.0, 0.0]], "a clamp");
    are(on(&["+z", "+x"], "250", no), &[[0.0, 0.0, -200.0], [-50.0, 0.0, 0.0]], "shares");
}

#[test]
fn it_is_turned_about_each_axis_in_their_order() {
    let (d, id) = block();
    let on = |turn| forces(&d, &study(id, "-x", square(id, &["+z"], "100", false, turn)));
    let (c, s) = (100.0 * 30f64.to_radians().cos(), 50.0);
    are(on(["30", "", ""]), &[[0.0, s, -c]], "about X");
    are(on(["", "30 deg", ""]), &[[-s, 0.0, -c]], "about Y");
    are(on(["", "", "30"]), &[[0.0, 0.0, -100.0]], "about the way it goes");
    // X first: out is up, then -Y, then +X
    are(on(["90", "0", "90"]), &[[-100.0, 0.0, 0.0]], "about X, then Z");
    are(on(["-30", "", ""]), &[[0.0, -s, -c]], "the other way");
}

#[test]
fn a_pressure_leans_on_flat_faces() {
    let (d, id) = block();
    let of = |turn| construct_io::stress_loads(&made(&d), &d, &study(id, "-x", square(id, &["+z"], "2", true, turn))).unwrap();
    assert!(matches!(&of(["", "", ""])[..], [Load::Pressure { pressure, .. }] if *pressure == 2.0));
    // 2 MPa on 200 mm2
    are(forces(&d, &study(id, "-x", square(id, &["+z"], "2", true, ["90", "", ""]))), &[[0.0, 400.0, 0.0]], "along the face");
    let (d, id) = part(PrimitiveKind::Cylinder { radius: "5".into(), height: "20".into() });
    let on = |l| construct_io::stress_loads(&made(&d), &d, &study(id, "bottom", l));
    let e = on(square(id, &["side"], "2", false, ["", "", ""])).unwrap_err();
    assert!(e.contains("looks every way round"), "{e}");
    assert!(on(square(id, &["side"], "2", true, ["", "", ""])).is_ok());
    assert!(on(square(id, &["side"], "2", true, ["10", "", ""])).is_err());
    are(forces(&d, &study(id, "bottom", square(id, &["top"], "7", false, ["", "", ""]))), &[[0.0, 0.0, -7.0]], "its top");
}

/// The same part and push, said in both ways, comes to the same stress.
#[test]
fn it_is_the_force_by_x_y_and_z() {
    let (d, id) = block();
    let s = made(&d);
    let by_axes = StudyLoad::Force { faces: faces(id, &["+x"]), force: ["-1000", "0", "0"].map(String::from) };
    let [a, b] = [by_axes, square(id, &["+x"], "1000", false, ["", "", ""])].map(|l| construct_io::stress(&s, &d, &study(id, "-x", l)).unwrap());
    // Lightest gets what Strength gets
    let light = construct_io::optimisation(&s, &d, &[study(id, "-x", square(id, &["+x"], "1000", false, ["", "", ""]))], &[], &[]).unwrap();
    assert!(matches!(&light.cases[0].loads[..], [Load::Force { force, .. }] if force.distance(DVec3::new(-1000.0, 0.0, 0.0)) < 1e-6));
    let top = |r: &construct_fea::Results| r.max_von_mises;
    // 1000 N on 50 mm2
    assert!((top(&a) - top(&b)).abs() < 1e-3 * top(&a) && top(&a) > 19.0, "{} {}", top(&a), top(&b));
}

/// It goes along with parameters, is saved in a format older versions refuse, and other studies are saved as they were.
#[test]
fn it_is_saved_and_its_parameters_are_renamed() {
    let (mut d, id) = block();
    let format = |d: &Document| serde_json::from_str::<serde_json::Value>(&d.to_json()).unwrap()["format_version"].as_u64().unwrap();
    let old = study(id, "-x", StudyLoad::Force { faces: faces(id, &["+x"]), force: ["-1000", "0", "0"].map(String::from) });
    Command::SetStudies { studies: vec![old] }.apply(&mut d).unwrap();
    assert!(format(&d) <= 2, "{}", format(&d));
    Command::SetParam { name: "push".into(), expr: "40".into(), comment: String::new() }.apply(&mut d).unwrap();
    Command::SetStudies { studies: vec![study(id, "-x", square(id, &["+x"], "push*2", false, ["push", "", ""]))] }.apply(&mut d).unwrap();
    assert_eq!(format(&d), 10);
    Command::RenameParam { from: "push".into(), to: "load".into() }.apply(&mut d).unwrap();
    let d = Document::from_json(&d.to_json()).unwrap();
    let StudyLoad::Square { amount, turn, .. } = &d.studies[0].loads[0] else { panic!() };
    assert_eq!((amount.as_str(), turn[0].as_str()), ("load*2", "load"));
}
