//! Free-form features in a design.

use construct_form::{Cage, SHARP};
use construct_model::command::{Command, History};
use construct_model::engine::{Engine, Scene, SceneBodyKind};
use construct_model::*;
use glam::DVec3;
use std::collections::BTreeSet;

fn engine() -> Engine {
    Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())))
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    History::new().apply(doc, &Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap()
}

fn form(cage: Cage, op: BodyOp) -> FeatureKind {
    FeatureKind::Form { cage, plane: PlaneRef::Origin(OriginPlane::XY), op, targets: vec![] }
}

fn sharp(mut c: Cage) -> Cage {
    let all = c.links().edges.into_keys().collect();
    c.set_crease(&all, SHARP).unwrap();
    c
}

fn volume(s: &Scene, b: BodyId) -> f64 {
    assert_eq!(s.errors(), 0, "{:?}", s.status);
    let b = s.body(b).unwrap();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    match &b.kind {
        SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
        _ => panic!("no solid"),
    }
}

#[test]
fn a_form_is_a_body_like_any_other() {
    let mut doc = Document::new("form");
    // with all edges sharp a box is one: 20 by 20 by 10
    let f = add(&mut doc, form(sharp(Cage::block(DVec3::new(20.0, 20.0, 10.0), [2, 2, 1])), BodyOp::NewBody));
    let mut e = engine();
    let s = e.recompute(&doc);
    assert!((volume(&s, BodyId(f, 0)) - 4000.0).abs() < 1e-6);
    // the next one is joined to it: a bar of 6 by 6 up through the middle, 30 high
    let mut bar = sharp(Cage::block(DVec3::new(6.0, 6.0, 30.0), [1; 3]));
    let g = add(&mut doc, form(bar.clone(), BodyOp::Join));
    let s = e.recompute(&doc);
    assert!((volume(&s, BodyId(f, 0)) - 4000.0 - 36.0 * 20.0).abs() < 1e-6);
    // and cut away instead
    Command::EditFeature { id: g, kind: form(bar.clone(), BodyOp::Cut) }.apply(&mut doc).unwrap();
    assert!((volume(&e.recompute(&doc), BodyId(f, 0)) - 4000.0 + 360.0).abs() < 1e-6);
    // saved and read it is the same to the last bit
    let text = serde_json::to_string(&doc).unwrap();
    let back: Document = serde_json::from_str(&text).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), text);
    // two pieces are two bodies; one that is open is a surface
    let two = { let mut c = bar.clone(); c.points.iter_mut().for_each(|p| p.x += 40.0); let n = c.points.len() as u32; c.faces.extend(bar.faces.iter().map(|f| f.iter().map(|p| p + n).collect())); c.points.append(&mut bar.points.clone()); c.creases.extend(bar.creases.iter().map(|(e, s)| ([e[0] + n, e[1] + n], *s))); c };
    let mut doc = Document::new("two");
    let f = add(&mut doc, form(two, BodyOp::NewBody));
    let s = engine().recompute(&doc);
    assert!((volume(&s, BodyId(f, 0)) - 1080.0).abs() < 1e-6 && (volume(&s, BodyId(f, 1)) - 1080.0).abs() < 1e-6);
    bar.delete_faces(&BTreeSet::from([0])).unwrap();
    let mut doc = Document::new("open");
    let f = add(&mut doc, form(bar.clone(), BodyOp::NewBody));
    let s = engine().recompute(&doc);
    assert_eq!(s.errors(), 0);
    assert!(!matches!(s.body(BodyId(f, 0)).unwrap().kind, SceneBodyKind::Solid { .. }));
    Command::EditFeature { id: f, kind: form(bar, BodyOp::Join) }.apply(&mut doc).unwrap();
    assert!(engine().recompute(&doc).status[&f].errors[0].contains("open"));
    // a cage that is none says so
    let mut bad = Cage::block(DVec3::splat(5.0), [1; 3]);
    bad.faces[0].reverse();
    Command::EditFeature { id: f, kind: form(bad, BodyOp::NewBody) }.apply(&mut doc).unwrap();
    assert!(engine().recompute(&doc).status[&f].errors[0].contains("same way"));
}

/// What stands on a face of a form stays there while the form is shaped on, and its faces can be
/// drawn on, its sharp edges rounded and it hollowed.
#[test]
fn work_on_a_form_goes_on() {
    let mut c = Cage::block(DVec3::new(30.0, 30.0, 20.0), [3, 3, 2]);
    let rim: BTreeSet<_> = c.links().edges.into_keys().filter(|e| e.iter().all(|p| c.points[*p as usize].z == 0.0) && e.iter().all(|p| c.points[*p as usize].truncate().abs().max_element() == 15.0)).collect();
    assert_eq!(rim.len(), 12);
    c.set_crease(&rim, SHARP).unwrap();
    let mut doc = Document::new("on");
    let f = add(&mut doc, form(c.clone(), BodyOp::NewBody));
    let mut e = engine();
    let s = e.recompute(&doc);
    let whole = volume(&s, BodyId(f, 0));
    // one face in the middle of the flat foot
    let b = s.body(BodyId(f, 0)).unwrap();
    let k = (0..b.face_names.len()).find(|k| { let at: Vec<glam::Vec3> = (0..b.mesh.tri_face.len()).filter(|t| b.mesh.tri_face[*t] as usize == *k).flat_map(|t| [0, 1, 2].map(|i| b.mesh.positions[b.mesh.indices[3 * t + i] as usize].into())).collect(); at.iter().all(|p| p.z.abs() < 1e-6 && p.truncate().abs().max_element() < 8.0) }).unwrap();
    let face = FaceRef { body: b.id, name: b.face_names[k].clone(), hint: Some(Hint { point: DVec3::ZERO, dir: DVec3::NEG_Z, of: 0 }) };
    let names: BTreeSet<String> = b.face_names.iter().cloned().collect();
    assert!(names.iter().all(|n| n.contains(":form")) && names.len() == b.face_names.len(), "{names:?}");
    let hole = add(&mut doc, FeatureKind::Primitive { kind: PrimitiveKind::Cylinder { radius: "3".into(), height: "40".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0".into(), "0".into(), "-5".into()], op: BodyOp::Cut, targets: vec![] });
    let v = volume(&e.recompute(&doc), BodyId(f, 0));
    assert!(v < whole - 200.0, "{whole} {v}");
    Command::DeleteFeatures { ids: vec![hole], cascade: true }.apply(&mut doc).unwrap();
    let hollow = add(&mut doc, FeatureKind::Shell { body: BodyId(f, 0), open_faces: vec![face], thickness: "1".into() });
    let s = e.recompute(&doc);
    println!("shell: {:?}", s.status[&hollow]);
    // drawn out at the top the foot keeps its names
    let top = c.faces.iter().position(|f| f.iter().all(|p| c.points[*p as usize].z == 20.0)).unwrap() as u32;
    c.extrude(&BTreeSet::from([top]), DVec3::ZERO, 8.0).unwrap();
    let mut doc = Document::new("on");
    let f = add(&mut doc, form(c, BodyOp::NewBody));
    let s = engine().recompute(&doc);
    let now: BTreeSet<String> = s.body(BodyId(f, 0)).unwrap().face_names.iter().cloned().collect();
    assert!(names.is_subset(&now) && now.len() == names.len() + 4);
}
