//! A kernel that panics is a feature that fails.

mod brittle;

use construct_model::command::Command;
use construct_model::engine::{Scene, SceneBodyKind};
use construct_model::*;

fn add(d: &mut Document, kind: PrimitiveKind) -> FeatureId {
    let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] };
    Command::AddFeature { name: None, kind, index: None }.apply(d).unwrap().feature.unwrap()
}

fn cube(d: &mut Document, side: &str) -> FeatureId {
    add(d, PrimitiveKind::Box { x: side.into(), y: side.into(), z: side.into() })
}

fn volumes(s: &Scene) -> Vec<f64> {
    s.bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume.round() } else { -1.0 }).collect()
}

#[test]
fn the_features_round_a_broken_one_are_worked_out() {
    let mut d = Document::new("x");
    cube(&mut d, "2");
    let ball = |r: &str| PrimitiveKind::Sphere { radius: r.into() };
    let one = add(&mut d, ball("13"));
    cube(&mut d, "3");
    let two = add(&mut d, ball("13"));
    let mut e = brittle::engine();
    for _ in 0..2 {
        let s = e.recompute(&d);
        assert_eq!(volumes(&s), [8.0, 27.0]);
        for (f, st) in &s.status {
            let broke = st.errors == ["the geometry kernel broke down on this feature: a sphere of 13"];
            assert_eq!(broke, *f == one || *f == two, "{f}: {st:?}");
        }
    }
    // what is wrong with it can be put right, in the same engine
    for id in [one, two] {
        let mut kind = d.feature(id).unwrap().kind.clone();
        if let FeatureKind::Primitive { kind, .. } = &mut kind {
            *kind = ball("1");
        }
        Command::EditFeature { id, kind }.apply(&mut d).unwrap();
    }
    let s = e.recompute(&d);
    assert_eq!((s.errors(), volumes(&s)), (0, vec![8.0, 4.0, 27.0, 4.0]));
}

#[test]
fn a_panic_outside_the_features_goes_on_and_leaves_the_engine_usable() {
    let mut d = Document::new("x");
    cube(&mut d, "2");
    let mut e = brittle::engine();
    e.recompute(&d);
    let mut bad = d.clone();
    add(&mut bad, PrimitiveKind::Cylinder { radius: "13".into(), height: "1".into() });
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| e.recompute(&bad))).is_err());
    assert_eq!(volumes(&e.recompute(&d)), [8.0]);
}
