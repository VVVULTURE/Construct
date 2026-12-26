//! Shell where only a part of a flat face is open: by rules 3 (`OPENINGS_FOLLOW`) the opening follows walls that lean.
//! Before, it went straight on from the hollow's floor, and a wall was thinner there than set, or thicker. Steps made under
//! older rules keep that shape and say so.

use construct_model::command::Command;
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use std::f64::consts::PI;

fn add(d: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(d).unwrap().feature.unwrap()
}

/// A round block, as wide below and above as given, 6 high, its floor cut in halves and one of them open: walls of 0.8.
fn halved(r1: f64, r2: f64) -> Document {
    let mut d = Document::new("x");
    let kind = if r1 == r2 { PrimitiveKind::Cylinder { radius: r1.to_string(), height: "6".into() } } else { PrimitiveKind::Cone { r1: r1.to_string(), r2: r2.to_string(), height: "6".into() } };
    let b = add(&mut d, FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0"; 3].map(String::from), op: BodyOp::NewBody, targets: vec![] });
    let body = BodyId(b, 0);
    let face = |name: String| FaceRef { body, name, hint: None };
    let kind = FeatureKind::SplitFace { faces: vec![face(format!("{b}:bottom"))], sketch: None, curves: vec![], way: Default::default(), by: Some(FaceCutter::Plane(PlaneRef::Origin(OriginPlane::XZ))) };
    add(&mut d, kind);
    add(&mut d, FeatureKind::Shell { body, open_faces: vec![face(format!("{b}:bottom#1"))], thickness: "0.8".into() });
    d
}

/// The volume and what the last step says.
fn out(d: &Document) -> (f64, Vec<String>) {
    let s = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new()))).recompute(d);
    assert_eq!(s.errors(), 0, "{:?} {:?}", s.status, s.bodies.iter().map(|b| &b.face_names).collect::<Vec<_>>());
    let SceneBodyKind::Solid { mass: Some(m), .. } = &s.bodies[0].kind else { panic!() };
    (m.volume, s.status[&d.features.last().unwrap().id].warnings.clone())
}

fn old(d: &Document, rules: u32) -> Document {
    let mut d = d.clone();
    d.features.last_mut().unwrap().rules = rules;
    d
}

fn over(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    (b - a) / 6.0 * (f(a) + 4.0 * f((a + b) / 2.0) + f(b))
}

#[test]
fn an_opening_follows_the_walls_beside_it() {
    let t = 0.8;
    for (r1, r2) in [(5.0, 11.0), (11.0, 5.0)] {
        let d = halved(r1, r2);
        let lean: f64 = (r2 - r1) / 6.0;
        let slant = (1.0 + lean * lean).sqrt();
        let inside = |z: f64| r1 + lean * z - t * slant;
        let closed = PI * (over(0.0, 6.0, |z| (r1 + lean * z).powi(2)) - over(t, 6.0 - t, |z| inside(z).powi(2)));
        let (v, said) = out(&d);
        let want = closed - PI / 2.0 * over(0.0, t, |z| inside(z).powi(2));
        assert!((v - want).abs() < 1e-5 * want && said.is_empty(), "{v} for {want}, {said:?}");
        for rules in [0, NO_MARKS, ROUNDS_STAY] {
            let (v, said) = out(&Document::from_json(&old(&d, rules).to_json()).unwrap());
            let was = closed - PI / 2.0 * t * inside(t).powi(2);
            assert!((v - was).abs() < 1e-5 * was, "{v} for {was}");
            let thick = format!("is {:.2} mm thick beside the opening where 0.80 mm is set", t * (1.0 - lean / slant));
            assert!(said.len() == 1 && said[0].contains(&thick) && said[0].contains("make it anew"), "{said:?}");
        }
    }
}

#[test]
fn upright_walls_come_out_the_same() {
    let d = halved(5.0, 5.0);
    let (new, was) = (out(&d), out(&old(&d, ROUNDS_STAY)));
    assert!(new.0.to_bits() == was.0.to_bits() && new.1.is_empty() && was.1.is_empty(), "{new:?} {was:?}");
}

/// Versions that would make another shape of it do not open it: those that know no rules by the format.
#[test]
fn only_versions_that_know_it_open_it() {
    let d = halved(5.0, 11.0);
    assert_eq!(d.features.iter().map(|f| f.rules).collect::<Vec<_>>(), [NO_MARKS, NO_MARKS, OPENINGS_FOLLOW]);
    assert_eq!(d.format_needed(), 4);
    assert_eq!(old(&d, NO_MARKS).format_needed(), 1);
    // an edit keeps them, as with every step
    let mut was = old(&d, 0);
    let FeatureKind::Shell { body, open_faces, .. } = was.features[2].kind.clone() else { panic!() };
    Command::EditFeature { id: was.features[2].id, kind: FeatureKind::Shell { body, open_faces, thickness: "0.9".into() } }.apply(&mut was).unwrap();
    assert_eq!(was.features[2].rules, 0);
}

/// A round that runs into the open face keeps the opening from following a slope beside it: that is said by new rules too.
#[test]
fn where_it_cannot_follow_that_is_said() {
    let mut d = Document::new("x");
    let kind = PrimitiveKind::Box { x: "20".into(), y: "20".into(), z: "10".into() };
    let b = add(&mut d, FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0"; 3].map(String::from), op: BodyOp::NewBody, targets: vec![] });
    let body = BodyId(b, 0);
    let edge = |side: &str| vec![EdgeRef { body, name: if *side < *"-z" { format!("{b}:{side}&{b}:-z") } else { format!("{b}:-z&{b}:{side}") }, hint: None }];
    add(&mut d, FeatureKind::Fillet { edges: edge("+x"), radius: "2".into(), radius_end: String::new(), how: Default::default() });
    add(&mut d, FeatureKind::Chamfer { edges: edge("-x"), distance: "2".into(), kind: Default::default(), second: String::new(), flip: false });
    add(&mut d, FeatureKind::Shell { body, open_faces: vec![FaceRef { body, name: format!("{b}:-z"), hint: None }], thickness: "1".into() });
    let (new, was) = (out(&d), out(&old(&d, 0)));
    assert_eq!(new.0, was.0);
    assert!(new.1.len() == 1 && new.1[0].contains("is 0.29 mm thick beside the opening where 1.00 mm is set") && new.1[0].contains("after this step"), "{new:?}");
}
