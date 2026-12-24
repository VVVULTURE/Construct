//! Design Advice on bodies whose walls, gaps and drafts are known.

use construct_io::advice::{Advice, Fault, Limits, advise};
use construct_model::command::Command;
use construct_model::engine::{Engine, Scene};
use construct_model::plastic::{PlasticRule, library};
use construct_model::*;
use glam::DVec3;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn put(doc: &mut Document, kind: PrimitiveKind, at: [f64; 3], op: BodyOp, on: &[BodyId]) -> BodyId {
    let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(|v| v.to_string()), op, targets: on.to_vec() };
    BodyId(Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap(), 0)
}

fn block(size: [f64; 3]) -> PrimitiveKind {
    let [x, y, z] = size.map(|v| v.to_string());
    PrimitiveKind::Box { x, y, z }
}

fn rod(radius: f64, height: f64) -> PrimitiveKind {
    PrimitiveKind::Cylinder { radius: radius.to_string(), height: height.to_string() }
}

fn asked() -> Limits {
    Limits { thinnest: 1.0, thickest: 4.0, variation: 0.6, draft: 1.0, gap: 1.0 }
}

fn look(doc: &Document, body: BodyId) -> (Advice, Scene) {
    let mut e = engine();
    let s = e.recompute(doc);
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    (advise(&mut e, &s, body, DVec3::Z).unwrap(), s)
}

fn total(a: &Advice, f: impl Fn(&construct_io::advice::Patch) -> bool) -> f64 {
    a.patches.iter().filter(|p| f(p)).map(|p| (p.at[1] - p.at[0]).cross(p.at[2] - p.at[0]).length() / 2.0).sum()
}

#[test]
fn a_plate_is_as_thick_as_it_is_all_over() {
    let mut doc = Document::new("x");
    let b = put(&mut doc, block([100.0, 60.0, 4.0]), [0.0; 3], BodyOp::NewBody, &[]);
    let (a, _) = look(&doc, b);
    assert!((total(&a, |_| true) - 13280.0).abs() < 1e-3);
    for p in &a.patches {
        // its narrow sides too, which look across at each other over 60 and 100 mm
        assert!((p.thick.unwrap() - 4.0).abs() < 1e-6, "{p:?}");
        assert!(p.gap.is_none() && !p.undercut, "{p:?}");
    }
    assert!((a.usual.unwrap() - 4.0).abs() < 1e-6);
    // only its four upright sides are wrong: they have no draft
    let al = a.alerts(&asked());
    assert_eq!(al.iter().map(|a| a.fault).collect::<Vec<_>>(), [Fault::LittleDraft; 4]);
    assert!((al.iter().map(|a| a.area).sum::<f64>() - 1280.0).abs() < 1e-3 && al.iter().all(|a| a.worst.abs() < 1e-6));
    let l = Limits { thickest: 3.9, draft: 0.0, ..asked() };
    assert_eq!(a.alerts(&l).iter().map(|a| a.fault).collect::<Vec<_>>(), [Fault::TooThick; 6]);
    let l = Limits { thinnest: 4.1, thickest: 9.0, draft: 0.0, ..asked() };
    assert_eq!(a.alerts(&l).iter().map(|a| a.fault).collect::<Vec<_>>(), [Fault::TooThin; 6]);
}

#[test]
fn a_tube_and_its_bore() {
    let mut doc = Document::new("x");
    let b = put(&mut doc, rod(20.0, 50.0), [0.0; 3], BodyOp::NewBody, &[]);
    put(&mut doc, rod(17.0, 60.0), [0.0, 0.0, -5.0], BodyOp::Cut, &[b]);
    let (a, _) = look(&doc, b);
    for p in &a.patches {
        assert!((p.thick.unwrap() - 3.0).abs() < 0.12, "{p:?}");
        assert!(!p.undercut, "{p:?}");
    }
    // the bore is a gap of its own diameter
    let g: Vec<f64> = a.patches.iter().filter_map(|p| p.gap).collect();
    assert!(!g.is_empty() && g.iter().all(|g| (g - 34.0).abs() < 0.4), "{:?}", g.iter().fold((1e9f64, 0.0f64), |(a, b), g| (a.min(*g), b.max(*g))));
}

/// A tray with walls of 2, a rib of 0.8 and a solid corner of 10.
#[test]
fn thin_and_thick_places_are_told_apart() {
    let mut doc = Document::new("x");
    let b = put(&mut doc, block([60.0, 40.0, 20.0]), [0.0; 3], BodyOp::NewBody, &[]);
    put(&mut doc, block([56.0, 36.0, 30.0]), [2.0, 2.0, 2.0], BodyOp::Cut, &[b]);
    put(&mut doc, block([0.8, 38.0, 14.0]), [30.0, 1.0, 1.0], BodyOp::Join, &[b]);
    put(&mut doc, block([11.0, 11.0, 14.0]), [1.0, 1.0, 1.0], BodyOp::Join, &[b]);
    let (a, _) = look(&doc, b);
    assert!((a.usual.unwrap() - 2.0).abs() < 1e-3, "{:?}", a.usual);
    let al = a.alerts(&asked());
    let of = |f: Fault| al.iter().filter(|a| a.fault == f).collect::<Vec<_>>();
    let thin = of(Fault::TooThin);
    // both sides of the rib and its top: 36 by 13 twice, 36 by 0.8
    assert!(thin.iter().all(|a| (a.worst - 0.8).abs() < 1e-3), "{thin:?}");
    let area: f64 = thin.iter().map(|a| a.area).sum();
    assert!((area - (2.0 * 36.0 * 13.0 + 36.0 * 0.8)).abs() < 40.0, "{area}");
    let thick = of(Fault::TooThick);
    assert!(!thick.is_empty() && thick.iter().all(|a| a.worst > 9.0 && a.worst < 13.0), "{thick:?}");
    assert!(of(Fault::Undercut).is_empty() && of(Fault::NarrowGap).is_empty(), "{al:?}");
}

/// A slot of 0.6 is a gap; a hole from the side holds the part in the mould, one along it does not.
#[test]
fn gaps_and_undercuts() {
    let mut doc = Document::new("x");
    let b = put(&mut doc, block([40.0, 30.0, 12.0]), [0.0; 3], BodyOp::NewBody, &[]);
    put(&mut doc, block([0.6, 40.0, 8.0]), [20.0, -5.0, 5.0], BodyOp::Cut, &[b]);
    put(&mut doc, rod(3.0, 40.0), [8.0, 15.0, -5.0], BodyOp::Cut, &[b]);
    let (a, _) = look(&doc, b);
    let al = a.alerts(&asked());
    let gaps: Vec<_> = al.iter().filter(|a| a.fault == Fault::NarrowGap).collect();
    assert!(gaps.len() == 2 && gaps.iter().all(|a| (a.worst - 0.6).abs() < 1e-3), "{gaps:?}");
    assert!((gaps.iter().map(|a| a.area).sum::<f64>() - 2.0 * 30.0 * 7.0).abs() < 25.0, "{gaps:?}");
    assert!(al.iter().all(|a| a.fault != Fault::Undercut), "{al:?}");

    // the same block with a groove in its side, 4 high and 5 deep
    let mut doc = Document::new("x");
    let b = put(&mut doc, block([40.0, 30.0, 12.0]), [0.0; 3], BodyOp::NewBody, &[]);
    put(&mut doc, block([5.0, 40.0, 4.0]), [35.0, -5.0, 4.0], BodyOp::Cut, &[b]);
    let (a, _) = look(&doc, b);
    // its floor, its roof and its wall
    let under = total(&a, |p| p.undercut);
    assert!((under - 30.0 * (5.0 + 5.0 + 4.0)).abs() < 6.0, "{under}");
}

/// A cone has the draft of its slope.
#[test]
fn draft_is_the_slope() {
    let mut doc = Document::new("x");
    let b = put(&mut doc, PrimitiveKind::Cone { r1: "10".into(), r2: "9".into(), height: "40".into() }, [0.0; 3], BodyOp::NewBody, &[]);
    let (a, _) = look(&doc, b);
    let want = (1.0f64 / 40.0).atan().to_degrees();
    let l = |draft| Limits { thinnest: 0.0, thickest: 99.0, draft, ..asked() };
    assert!(a.alerts(&l(want - 0.02)).is_empty(), "{:?}", a.alerts(&l(want - 0.02)));
    let al = a.alerts(&l(want + 0.02));
    assert!(al.len() == 1 && al[0].fault == Fault::LittleDraft && (al[0].worst - want).abs() < 0.01, "{al:?}");
    // it ends in the mould whichever way it stands
    assert!(a.patches.iter().all(|p| !p.undercut));
}

#[test]
fn the_rule_is_kept_checked_and_undone() {
    let mut doc = Document::new("x");
    let ev = |doc: &Document| doc.params.evaluate(doc.units);
    for r in library() {
        let v = r.values(&ev(&doc)).unwrap();
        assert!(v[0] < v[1] && (v[3] - 1.0).abs() < 1e-12, "{r:?}");
    }
    assert_eq!(doc.to_json(), { let d = Document::from_json(&doc.to_json()).unwrap(); d.to_json() });
    let mut h = construct_model::command::History::new();
    h.apply(&mut doc, &Command::SetParam { name: "wall".into(), expr: "2 mm".into(), comment: String::new() }).unwrap();
    let rule = PlasticRule { name: "Ours".into(), thinnest: "wall / 2".into(), thickest: "wall * 2".into(), ..Default::default() };
    h.apply(&mut doc, &Command::SetPlasticRule { rule: Some(rule.clone()) }).unwrap();
    assert_eq!(rule.values(&ev(&doc)).unwrap()[..2], [1.0, 4.0]);
    assert!(h.apply(&mut doc, &Command::RemoveParam { name: "wall".into() }).unwrap_err().to_string().contains("plastic rule"));
    h.apply(&mut doc, &Command::RenameParam { from: "wall".into(), to: "t".into() }).unwrap();
    assert_eq!(Document::from_json(&doc.to_json()).unwrap().plastic_rule.unwrap().thinnest.replace(' ', ""), "t/2");
    let bad = PlasticRule { thickest: "0.1 mm".into(), ..rule.clone() };
    assert!(h.apply(&mut doc, &Command::SetPlasticRule { rule: Some(bad) }).is_err());
    let bad = PlasticRule { draft: "3 mm".into(), ..rule };
    assert!(h.apply(&mut doc, &Command::SetPlasticRule { rule: Some(bad) }).is_err());
    h.undo(&mut doc);
    h.undo(&mut doc);
    assert!(doc.plastic_rule.is_none());
}

/// How long it takes: for `--ignored --nocapture`.
#[test]
#[ignore]
fn how_long_it_takes() {
    let mut doc = Document::new("x");
    let b = put(&mut doc, block([100.0, 100.0, 6.0]), [0.0; 3], BodyOp::NewBody, &[]);
    for i in 0..64 {
        put(&mut doc, rod(3.0, 20.0), [8.0 + (i % 8) as f64 * 12.0, 8.0 + (i / 8) as f64 * 12.0, -5.0], BodyOp::Cut, &[b]);
    }
    let mut e = engine();
    let s = e.recompute(&doc);
    let t = std::time::Instant::now();
    let a = advise(&mut e, &s, b, DVec3::Z).unwrap();
    println!("{} triangles, {} pieces: {:.2?}", s.bodies[0].mesh.indices.len() / 3, a.patches.len(), t.elapsed());
}
