//! Rules over the values of a design.
use construct_kernel_ogeom::OgeomSession;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::rules::{Rule, Then};
use construct_model::*;

fn block(at: &str, size: &str) -> FeatureKind {
    FeatureKind::Primitive { kind: PrimitiveKind::Box { x: size.into(), y: size.into(), z: size.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [at.into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] }
}

fn volume(s: &Scene) -> f64 {
    s.bodies.iter().map(|b| if let SceneBodyKind::Solid { mass: Some(m), .. } = &b.kind { m.volume } else { 0.0 }).sum()
}

fn param(doc: &mut Document, h: &mut History, name: &str, expr: &str) {
    h.apply(doc, &Command::SetParam { name: name.into(), expr: expr.into(), comment: String::new() }).unwrap();
}

fn rule(name: &str, when: &str, then: Then) -> Rule {
    Rule { name: name.into(), when: when.into(), then }
}

#[test]
fn features_come_and_go_with_the_values() {
    let mut e = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
    let (mut doc, mut h) = (Document::new("x"), History::new());
    param(&mut doc, &mut h, "n", "2");
    param(&mut doc, &mut h, "long", "if(n > 2, 40 mm, 20 mm)");
    let add = |doc: &mut Document, h: &mut History, k| h.apply(doc, &Command::AddFeature { name: None, kind: k, index: None }).unwrap().feature.unwrap();
    add(&mut doc, &mut h, block("0", "10"));
    let b = add(&mut doc, &mut h, block("50", "long / 2"));
    assert!((volume(&e.recompute(&doc)) - 2000.0).abs() < 1e-6);
    h.apply(&mut doc, &Command::SetRules { rules: vec![rule("Second", "long >= 40 mm", Then::Only(vec![b])), rule("Limit", "n > 4", Then::Refuse("no room".into()))] }).unwrap();
    let s = e.recompute(&doc);
    assert!((volume(&s) - 1000.0).abs() < 1e-6 && s.errors() == 0);
    assert_eq!(s.ruled.out.get(&b).map(String::as_str), Some("Second"));
    // nothing in the design itself was changed by it
    assert!(!doc.feature(b).unwrap().suppressed);
    param(&mut doc, &mut h, "n", "3");
    let s = e.recompute(&doc);
    assert!((volume(&s) - 9000.0).abs() < 1e-6 && s.ruled == Default::default(), "{} {:?}", volume(&s), s.ruled);
    param(&mut doc, &mut h, "n", "5");
    assert_eq!(e.recompute(&doc).ruled.refused, ["Limit: no room"]);
    // away by hand it stays away
    h.apply(&mut doc, &Command::SuppressFeature { id: b, suppressed: true }).unwrap();
    assert!((volume(&e.recompute(&doc)) - 1000.0).abs() < 1e-6);
    h.undo(&mut doc);

    // kept, renamed along, and in the way of taking a parameter out
    assert_eq!(Document::from_json(&doc.to_json()).unwrap().rules, doc.rules);
    h.apply(&mut doc, &Command::RenameParam { from: "long".into(), to: "l".into() }).unwrap();
    assert_eq!(doc.rules[0].when, "l >= 40 mm");
    let t = h.apply(&mut doc, &Command::RemoveParam { name: "n".into() }).unwrap_err().to_string();
    assert!(t.contains("rule Limit"), "{t}");
    // a rule goes with the last feature it is about
    h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![b], cascade: false }).unwrap();
    assert_eq!(doc.rules.len(), 1);
    h.undo(&mut doc);
    assert_eq!(doc.rules.len(), 2);
    for bad in [rule("", "1 > 2", Then::Refuse(String::new())), rule("A", "1 >", Then::Refuse(String::new())), rule("A", "l > 3 deg", Then::Refuse(String::new())), rule("A", "nowhere > 3", Then::Refuse(String::new())), rule("A", "1 > 2", Then::Only(vec![])), rule("A", "1 > 2", Then::Only(vec![FeatureId(99)]))] {
        assert!(h.apply(&mut doc, &Command::SetRules { rules: vec![bad.clone()] }).is_err(), "{bad:?}");
    }
    // one whose parameter lost its value later says so and changes nothing
    param(&mut doc, &mut h, "n", "2");
    let mut odd = doc.clone();
    odd.rules[0].when = "gone > 1".into();
    let s = e.recompute(&odd);
    assert!(s.ruled.out.is_empty() && s.ruled.broken[0].contains("gone"), "{:?}", s.ruled);
}
