//! A smooth surface between edges, as a step of a design.
use construct_kernel_ogeom::OgeomSession;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::*;

fn apply(doc: &mut Document, h: &mut History, c: Command) -> Option<FeatureId> {
    h.apply(doc, &c).unwrap().feature
}

fn upper_edge(s: &Scene, b: BodyId, x: f32) -> EdgeRef {
    let body = s.body(b).unwrap();
    let k = body.mesh.edges.iter().position(|(_, l)| l.iter().all(|p| (p[0] - x).abs() < 1e-4 && (p[2] - 10.0).abs() < 1e-4)).unwrap();
    EdgeRef { body: b, name: body.edge_names[k].clone(), hint: None }
}

fn area(s: &Scene) -> f64 {
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    s.bodies.iter().map(|b| if let SceneBodyKind::Sheet { area, .. } = b.kind { area } else { 0.0 }).sum()
}

#[test]
fn a_blend_follows_its_edges_and_its_weight() {
    let mut e = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
    let (mut doc, mut h) = (Document::new("x"), History::new());
    for (n, v) in [("gap", "20 mm"), ("w", "1")] {
        apply(&mut doc, &mut h, Command::SetParam { name: n.into(), expr: v.into(), comment: String::new() });
    }
    let block = |x: &str| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "20".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: [x.into(), "0".into(), "0".into()], op: BodyOp::NewBody, targets: vec![] };
    let ids = ["0", "10 mm + gap"].map(|x| BodyId(apply(&mut doc, &mut h, Command::AddFeature { name: None, kind: block(x), index: None }).unwrap(), 0));
    let s = e.recompute(&doc);
    let (from, to) = (vec![upper_edge(&s, ids[0], 10.0)], vec![upper_edge(&s, ids[1], 30.0)]);
    let made = |flip: bool| FeatureKind::Blend { from: from.clone(), to: to.clone(), meet: [Meeting::Tangent; 2], flip: [flip; 2], weight: ["w".into(), String::new()] };
    let id = apply(&mut doc, &mut h, Command::AddFeature { name: None, kind: made(false), index: None }).unwrap();
    let one = area(&e.recompute(&doc));
    apply(&mut doc, &mut h, Command::EditFeature { id, kind: made(true) });
    let two = area(&e.recompute(&doc));
    // flat between the tops, over a hump from the walls
    assert!((one.min(two) - 400.0).abs() < 1e-6 && one.max(two) > 450.0, "{one} {two}");
    let arched = one > two;
    apply(&mut doc, &mut h, Command::EditFeature { id, kind: made(!arched) });
    let was = area(&e.recompute(&doc));
    // the weight makes it swing further, the gap makes it longer, and it is kept
    let set = |doc: &mut Document, h: &mut History, n: &str, v: &str| apply(doc, h, Command::SetParam { name: n.into(), expr: v.into(), comment: String::new() });
    set(&mut doc, &mut h, "w", "2");
    let more = area(&e.recompute(&doc));
    assert!(more > was + 10.0, "{was} {more}");
    set(&mut doc, &mut h, "w", "1");
    set(&mut doc, &mut h, "gap", "40 mm");
    // all of it twice as large across: the curve is alike, twice as long
    assert!((area(&e.recompute(&doc)) - 2.0 * was).abs() < 1e-3 * was);
    let kept = Document::from_json(&doc.to_json()).unwrap();
    assert_eq!(kept.feature(id).unwrap().kind, doc.feature(id).unwrap().kind);
    // renamed along
    apply(&mut doc, &mut h, Command::RenameParam { from: "w".into(), to: "pull".into() });
    assert!(matches!(&doc.feature(id).unwrap().kind, FeatureKind::Blend { weight, .. } if weight[0] == "pull"));
    set(&mut doc, &mut h, "pull", "-1");
    assert_eq!(e.recompute(&doc).errors(), 1);
}
