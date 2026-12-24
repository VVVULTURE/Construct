//! Bodies kept without the features that made them.

use construct_io::bake_commands;
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene};
use construct_model::*;
use glam::DVec3;
use std::collections::BTreeMap;

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn add(doc: &mut Document, h: &mut History, kind: FeatureKind) -> FeatureId {
    h.apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
}

fn block(doc: &mut Document, h: &mut History, at: [&str; 3], size: [&str; 3]) -> BodyId {
    let [x, y, z] = size.map(String::from);
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Box { x, y, z }, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(String::from), op: BodyOp::NewBody, targets: vec![] };
    BodyId(add(doc, h, kind), 0)
}

fn round(c: [f64; 2], r: f64) -> construct_model::sketch::Sketch2d {
    let mut s = construct_model::sketch::Sketch2d::default();
    s.add_circle(c, r);
    s
}

fn drill(sketch: FeatureId, body: BodyId) -> FeatureKind {
    FeatureKind::Extrude { sketch, profiles: vec![], extent: Extent::Distance("-4".into()), op: BodyOp::Cut, targets: vec![body], taper: String::new(), faces: vec![], wall: None }
}

type Places = BTreeMap<(BodyId, String), [i64; 3]>;

/// Where each face and edge of a name is.
fn places(e: &mut Engine, s: &Scene) -> Places {
    let at = |p: DVec3| p.to_array().map(|v| (v * 1e6).round() as i64);
    let mut out = BTreeMap::new();
    for b in &s.bodies {
        for (f, n) in e.face_names(b.id) {
            out.insert((b.id, n), at(e.kernel().face_sample(f).unwrap().0));
        }
        for (x, n) in e.edge_names(b.id) {
            out.insert((b.id, n), at(e.kernel().edge_info(x).unwrap().mid));
        }
    }
    out
}

fn volumes(s: &Scene) -> Vec<(BodyId, f64)> {
    s.bodies.iter().map(|b| (b.id, match &b.kind { construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } => m.volume, _ => 0.0 })).collect()
}

/// A plate with a rounded edge and a hole from its top, and a bar.
fn design() -> (Document, History, BodyId, BodyId, [FeatureId; 3]) {
    let (mut doc, mut h) = (Document::new("d"), History::new());
    let a = block(&mut doc, &mut h, ["0", "0", "0"], ["40", "30", "10"]);
    let b = block(&mut doc, &mut h, ["60", "0", "0"], ["10", "10", "50"]);
    let (px, py) = (format!("{}:+x", a.0), format!("{}:+y", a.0));
    let mut both = [px, py];
    both.sort();
    let round_off = add(&mut doc, &mut h, FeatureKind::Fillet { edges: vec![EdgeRef { body: a, name: both.join("&"), hint: None }], radius: "5".into(), radius_end: String::new() });
    let top = FaceRef { body: a, name: format!("{}:+z", a.0), hint: None };
    let sk = add(&mut doc, &mut h, FeatureKind::Sketch { plane: PlaneRef::Face(top), sketch: round([20.0, 15.0], 3.0), projected: vec![] });
    let hole = add(&mut doc, &mut h, drill(sk, a));
    (doc, h, a, b, [round_off, sk, hole])
}

#[test]
fn bodies_keep_their_numbers_and_names() {
    let (mut doc, mut h, a, b, _) = design();
    let face = format!("{}:+z", b.0);
    for c in [
        Command::SetBodyColour { body: a, rgb: [0.1, 0.2, 0.3] },
        Command::SetFaceLook { body: b, face: face.clone(), look: Some(construct_model::look::by_name("Gloss red").unwrap()) },
        Command::SetComponents { components: vec![Component { name: "Bar".into(), bodies: vec![b], ..Default::default() }] },
    ] {
        h.apply(&mut doc, &c).unwrap();
    }
    let before = doc.clone();
    let mut e = engine();
    let s = e.recompute(&doc);
    assert_eq!(s.errors(), 0);
    let (was, sizes) = (places(&mut e, &s), volumes(&s));
    assert!(was.len() > 30);
    let cmds = bake_commands(&mut e, &s, &doc).unwrap();
    h.apply_all(&mut doc, "Bake history", &cmds).unwrap();
    assert_eq!(doc.features.len(), 1);
    // through a file, in a session of its own
    let doc2 = construct_io::from_bytes(&construct_io::to_bytes(&doc).unwrap()).unwrap();
    assert_eq!(doc2, doc);
    let mut e = engine();
    let s = e.recompute(&doc2);
    assert_eq!((s.errors(), s.bodies.iter().map(|b| b.problems.len()).sum::<usize>()), (0, 0));
    assert_eq!(places(&mut e, &s), was);
    for ((i, v), (j, w)) in volumes(&s).into_iter().zip(sizes) {
        assert!(i == j && (v - w).abs() < 1e-9 * w, "{v} {w}");
    }
    // all that was said of them still is
    assert_eq!((&doc.body_appearance, &doc.face_looks, &doc.components), (&before.body_appearance, &before.face_looks, &before.components));

    // and they can be worked on, by the names they had
    let px = format!("{}:-x", a.0);
    let mut edge = [px, format!("{}:-y", a.0)];
    edge.sort();
    let v0 = volumes(&s)[0].1;
    add(&mut doc, &mut h, FeatureKind::Fillet { edges: vec![EdgeRef { body: a, name: edge.join("&"), hint: None }], radius: "5".into(), radius_end: String::new() });
    let s = e.recompute(&doc);
    let gone = (25.0 - 25.0 * std::f64::consts::PI / 4.0) * 10.0;
    assert!(s.errors() == 0 && (v0 - volumes(&s)[0].1 - gone).abs() < 1e-6, "{v0} {:?} {gone} {:?}", volumes(&s), s.status);
    // baked once more, the first base is gone with its file
    let cmds = bake_commands(&mut e, &s, &doc).unwrap();
    let old = doc.attachments.keys().next().unwrap().clone();
    h.apply_all(&mut doc, "Bake history", &cmds).unwrap();
    assert!(doc.features.len() == 1 && doc.attachments.len() == 1 && !doc.attachments.contains_key(&old));
    assert_eq!(volumes(&engine().recompute(&doc)).len(), 2);
    for _ in 0..3 {
        h.undo(&mut doc).unwrap();
    }
    assert!(doc.features == before.features && doc.attachments.is_empty());
}

#[test]
fn what_comes_after_the_marker_stays_as_it_was() {
    let (mut doc, mut h, a, _, [round_off, sk, hole]) = design();
    let mut e = engine();
    let s = e.recompute(&doc);
    let (was, sizes) = (places(&mut e, &s), volumes(&s));
    // after the rounded edge, and once more after the sketch, which the hole reads
    for (at, left) in [(3, vec![sk, hole]), (4, vec![sk, hole])] {
        let mut doc = doc.clone();
        let mut h = History::new();
        h.apply(&mut doc, &Command::SetRollback { at: Some(at) }).unwrap();
        let s = e.recompute(&doc);
        let cmds = bake_commands(&mut e, &s, &doc).unwrap();
        h.apply_all(&mut doc, "Bake history", &cmds).unwrap();
        assert_eq!(doc.features.iter().skip(1).map(|f| f.id).collect::<Vec<_>>(), left);
        assert_eq!(doc.active().len(), at - 2);
        h.apply(&mut doc, &Command::SetRollback { at: None }).unwrap();
        let s = e.recompute(&doc);
        assert_eq!((places(&mut e, &s), volumes(&s)), (was.clone(), sizes.clone()));
        // the base stays before what reads it, and does not go without that
        let base = doc.features[0].id;
        assert_eq!(doc.dependents(base), left);
        assert!(h.apply(&mut doc, &Command::MoveFeature { id: base, to: 2 }).is_err());
        assert!(h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![base], cascade: false }).is_err());
        h.apply(&mut doc, &Command::SetBodyColour { body: a, rgb: [1.0, 0.0, 0.0] }).unwrap();
        h.apply(&mut doc, &Command::DeleteFeatures { ids: vec![base], cascade: true }).unwrap();
        assert!(doc.features.is_empty() && doc.body_appearance.is_empty());
    }
    // a copy of the hole needs the hole itself
    let plane = PlaneRef::Origin(OriginPlane::XZ);
    let copy = add(&mut doc, &mut h, FeatureKind::FeatureMirror { feature: hole, body: a, plane, faces: None, also: vec![] });
    h.apply(&mut doc, &Command::SetRollback { at: Some(5) }).unwrap();
    let whole = doc.clone();
    let s = e.recompute(&doc);
    let why = bake_commands(&mut e, &s, &doc).unwrap_err();
    let name = |f| doc.feature(f).unwrap().name.clone();
    assert!(why.contains(&name(copy)), "{why}");
    assert_eq!(doc, whole);
    let _ = round_off;
}

#[test]
fn a_damaged_base_says_so() {
    let (mut doc, mut h, ..) = design();
    let mut e = engine();
    let s = e.recompute(&doc);
    let cmds = bake_commands(&mut e, &s, &doc).unwrap();
    h.apply_all(&mut doc, "Bake history", &cmds).unwrap();
    let (key, good) = doc.attachments.iter().next().map(|(k, v)| (k.clone(), v.clone())).unwrap();
    let id = doc.features[0].id;
    let mut spoiled: Vec<Vec<u8>> = vec![vec![], b"ogeom 99".to_vec(), vec![0xff; 50], good[..good.len() / 2].to_vec()];
    // each number of one line in thirty is another
    for n in (0..good.len()).step_by(good.len() / 60) {
        if let Some(k) = (n..good.len()).find(|k| good[*k].is_ascii_digit()) {
            let mut b = good.clone();
            b[k] = if b[k] == b'9' { b'1' } else { b'9' };
            spoiled.push(b);
        }
    }
    let mut refused = 0;
    for b in &spoiled {
        let mut d = doc.clone();
        d.attachments.insert(key.clone(), b.clone());
        // an error, a body with problems, or a body that is a little different; never a panic
        refused += usize::from(!engine().recompute(&d).status[&id].errors.is_empty());
    }
    assert!(refused >= 4, "{refused} of {}", spoiled.len());
    // one body or face more than there are
    let mut d = doc.clone();
    let FeatureKind::Base { bodies, .. } = &mut d.features[0].kind else { panic!() };
    bodies[0].faces.pop();
    assert!(engine().recompute(&d).errors() == 1);
    let FeatureKind::Base { bodies, .. } = &mut d.features[0].kind else { panic!() };
    bodies.pop();
    assert!(engine().recompute(&d).errors() == 1);
}
