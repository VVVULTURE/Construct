//! Steps that come to very many triangles: made when they are allowed, and as ever in a design
//! from before there was a limit.
use construct_kernel_ogeom::OgeomSession;
use construct_model::command::Command;
use construct_model::engine::{Engine, FeatureStatus, SceneBodyKind};
use construct_model::*;

/// A box of 10 mm whose sides are divided into n × n squares: 12 n² triangles.
fn fine_box(n: usize) -> construct_mesh::TriMesh {
    let mut m = construct_mesh::TriMesh::default();
    for axis in 0..3 {
        for side in 0..2 {
            let first = m.positions.len() as u32;
            for i in 0..=n {
                for j in 0..=n {
                    let mut p = [0.0f32; 3];
                    p[axis] = 10.0 * side as f32;
                    p[(axis + 1) % 3] = 10.0 * i as f32 / n as f32;
                    p[(axis + 2) % 3] = 10.0 * j as f32 / n as f32;
                    m.positions.push(p);
                }
            }
            for i in 0..n as u32 {
                for j in 0..n as u32 {
                    let a = first + i * (n as u32 + 1) + j;
                    let [b, c, d] = [a + n as u32 + 1, a + n as u32 + 2, a + 1];
                    m.indices.extend(if side == 1 { [a, b, c, a, c, d] } else { [a, c, b, a, d, c] });
                }
            }
        }
    }
    m
}

fn engine() -> Engine {
    let mut e = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
    construct_io::wire_engine(&mut e);
    e
}

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

/// What a step says, whether a solid came of it, and how many triangles there are.
fn made(doc: &Document, id: FeatureId) -> (FeatureStatus, bool, usize) {
    let s = engine().recompute(doc);
    (s.status[&id].clone(), s.bodies.iter().any(|b| matches!(b.kind, SceneBodyKind::Solid { .. })), s.bodies.iter().map(|b| b.mesh.indices.len() / 3).sum())
}

/// The same design as a version without the limit wrote it.
fn before(doc: &Document) -> Document {
    let text = serde_json::to_string(doc).unwrap();
    let old = text.replace(",\"large\":false", "").replace(",\"large\":true", "");
    assert!(old.len() < text.len());
    let mut d: Document = serde_json::from_str(&old).unwrap();
    d.attachments = doc.attachments.clone();
    d
}

#[test]
fn a_mesh_of_very_many_triangles_becomes_a_solid_when_allowed() {
    let design = |n: usize, large| {
        let mut doc = Document::new("x");
        doc.attachments.insert("a.stl".into(), construct_mesh::write_stl_binary(&fine_box(n), "x"));
        let mesh = add(&mut doc, FeatureKind::ImportMesh { attachment: "a.stl".into() });
        let id = add(&mut doc, FeatureKind::MeshToBrep { body: BodyId(mesh, 0), merge_planar: true, level: false, large });
        (doc, id)
    };
    // 12 · 91² are 99,372, and 12 · 92² are 101,568
    let (doc, id) = design(91, None);
    let (st, solid, _) = made(&doc, id);
    assert!(solid && st.errors.is_empty() && st.triangles.is_none(), "{:?}", st.errors);
    let (doc, id) = design(92, None);
    let (st, solid, _) = made(&doc, id);
    assert!(!solid && st.triangles == Some(101_568) && st.errors[0].contains("101568") && st.errors[0].contains("--large"), "{:?}", st.errors);
    let (st, solid, _) = made(&before(&doc), id);
    assert!(solid && st.errors.is_empty(), "saved before the limit: {:?}", st.errors);
    let (doc, id) = design(92, Some(true));
    let (st, solid, _) = made(&doc, id);
    assert!(solid && st.errors.is_empty(), "allowed: {:?}", st.errors);
}

#[test]
fn a_lattice_of_very_many_triangles_is_made_when_allowed() {
    let block = |s: &str| FeatureKind::Primitive { kind: PrimitiveKind::Box { x: s.into(), y: s.into(), z: s.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let mut doc = Document::new("x");
    let part = add(&mut doc, block("30"));
    let op = |cell: &str, wall: &str| MeshOp::Lattice { surface: LatticeSurface::Gyroid, cell: cell.into(), wall: wall.into(), skin: "0".into(), detail: String::new(), large: None };
    let fine = FeatureKind::MeshEdit { body: BodyId(part, 0), op: op("4", "0.45") };
    let id = add(&mut doc, fine.clone());
    let t = std::time::Instant::now();
    let (st, _, n) = made(&doc, id);
    let refused = t.elapsed();
    assert!(n == 12 && st.triangles.is_some_and(|n| n > MOST_LATTICE) && st.errors[0].contains("an estimate"), "{n} {:?}", st.errors);
    let (st, _, old) = made(&before(&doc), id);
    assert!(st.errors.is_empty() && old > MOST_LATTICE, "saved before the limit: {old} {:?}", st.errors);
    let mut yes = Command::EditFeature { id, kind: fine };
    yes.allow_large();
    yes.apply(&mut doc).unwrap();
    let t = std::time::Instant::now();
    let (st, _, n) = made(&doc, id);
    assert!(st.errors.is_empty() && n == old, "allowed: {n} {:?}", st.errors);
    println!("refused in {refused:?}, made in {:?}: {n}", t.elapsed());
    // one that is coarse needs no word
    Command::EditFeature { id, kind: FeatureKind::MeshEdit { body: BodyId(part, 0), op: op("15", "3") } }.apply(&mut doc).unwrap();
    let (st, _, n) = made(&doc, id);
    assert!(st.errors.is_empty() && n > 1000 && n < MOST_LATTICE, "{n} {:?}", st.errors);
    // and an edit that says nothing about it lifts no limit
    let mut doc = Document::new("x");
    let part = add(&mut doc, block("30"));
    let id = add(&mut doc, FeatureKind::MeshEdit { body: BodyId(part, 0), op: op("15", "3") });
    Command::EditFeature { id, kind: FeatureKind::MeshEdit { body: BodyId(part, 0), op: op("4", "0.45") } }.apply(&mut doc).unwrap();
    assert!(made(&doc, id).0.triangles.is_some());
}
