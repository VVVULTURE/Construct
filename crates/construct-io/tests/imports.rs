//! Solids and meshes of other programs: nothing of a file may go missing without a word.

use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use construct_model::command::Command;
use construct_model::engine::{Engine, SceneBodyKind};
use construct_model::*;
use glam::DVec3;
use std::io::Write;

fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
    Command::AddFeature { name: None, kind, index: None }.apply(doc).unwrap().feature.unwrap()
}

/// The volumes of what a design comes to, smallest first (-1 for a surface), and what the last
/// feature says: errors, then warnings.
fn made(doc: &Document) -> (Vec<f64>, Vec<String>, Vec<String>) {
    let mut e = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
    e.tessellate = false;
    construct_io::wire_engine(&mut e);
    let s = e.recompute(doc);
    let mut v: Vec<f64> = s
        .bodies
        .iter()
        .map(|b| match &b.kind {
            SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
            _ => -1.0,
        })
        .collect();
    v.sort_by(f64::total_cmp);
    let st = s.status[&doc.features.last().unwrap().id].clone();
    (v, st.errors, st.warnings)
}

fn import(name: &str, text: &str) -> (Vec<f64>, Vec<String>, Vec<String>) {
    let mut doc = Document::new("x");
    doc.attachments.insert(name.into(), text.as_bytes().to_vec());
    add(&mut doc, FeatureKind::ImportStep { attachment: name.into() });
    made(&doc)
}

fn is(v: &[f64], want: &[f64]) {
    assert!(v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6 * b.abs()), "{v:?} is not {want:?}");
}

/// A 10 mm cube and a pin 30 mm along x, as STEP and as IGES.
fn two() -> (String, String) {
    let mut k = OgeomSession::new();
    let a = k.primitive(&Primitive::Box { dx: 10., dy: 10., dz: 10. }, &Frame3::WORLD).unwrap().body;
    let b = k.primitive(&Primitive::Cylinder { r: 3., h: 5. }, &Frame3 { origin: glam::DVec3::new(30., 0., 0.), ..Frame3::WORLD }).unwrap().body;
    let list = [("Box".to_string(), a), ("Pin".to_string(), b)];
    (k.export_step(&list).unwrap(), k.export_iges(&list).unwrap())
}

const PIN: f64 = 45.0 * std::f64::consts::PI;

/// The text without its first line that has `part` in it.
fn without(text: &str, part: &str) -> String {
    let i = text.lines().position(|l| l.contains(part)).expect(part);
    text.lines().enumerate().filter(|(j, _)| *j != i).map(|(_, l)| format!("{l}\n")).collect()
}

#[test]
fn a_whole_file_comes_in_without_a_warning() {
    let (step, iges) = two();
    for (name, t) in [("a.step", &step), ("a.igs", &iges)] {
        let (v, errors, warnings) = import(name, t);
        is(&v, &[PIN, 1000.0]);
        assert_eq!((errors, warnings), (vec![], vec![]), "{name}");
    }
}

#[test]
fn a_solid_without_a_product_is_not_lost() {
    let (step, _) = two();
    for part in ["=PRODUCT_DEFINITION(", "=SHAPE_DEFINITION_REPRESENTATION(", "=ADVANCED_BREP_SHAPE_REPRESENTATION("] {
        let (v, errors, _) = import("a.step", &without(&step, part));
        assert!(errors.is_empty(), "{errors:?}");
        is(&v, &[PIN, 1000.0]);
    }
}

#[test]
fn a_solid_that_cannot_be_read_is_told_of() {
    let (step, iges) = two();
    let (v, _, warnings) = import("a.step", &without(&step, "=MANIFOLD_SOLID_BREP("));
    is(&v, &[PIN]);
    assert!(warnings.iter().any(|w| w.contains("could not be read") && w.contains("CLOSED_SHELL")), "{warnings:?}");
    // the parameters of the cube's solid, its shell, a face and an edge
    for part in ["186,89,", "514,6,", "510,23,", "110,0.,10.,0.,0.,0.,0.;"] {
        let (v, _, warnings) = import("a.igs", &without(&iges, part));
        is(&v, &[PIN]);
        assert!(warnings.iter().any(|w| w.contains("manifold solid failed to build")), "{part}: {warnings:?}");
    }
}

#[test]
fn an_iges_file_that_lost_its_unit_is_told_of() {
    // without that line the next one is read for it, and the cube comes in at 0.000254 mm
    let (v, _, warnings) = import("a.igs", &without(&two().1, "1H,,1H;"));
    assert!(v[1] < 1.0);
    assert!(warnings.iter().any(|w| w.contains("global section should have 3 lines and has 2")), "{warnings:?}");
}

/// A tetrahedron with legs of 1, facing out.
const MESH: &str = r#"<mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="1" y="0" z="0"/><vertex x="0" y="1" z="0"/><vertex x="0" y="0" z="1"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="1" v2="2" v3="3"/><triangle v1="0" v2="3" v3="2"/></triangles></mesh>"#;

fn package(parts: &[(&str, &str, String)]) -> Vec<u8> {
    let mut b = std::io::Cursor::new(vec![]);
    let mut z = zip::ZipWriter::new(&mut b);
    for (name, unit, body) in parts {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        write!(z, r#"<?xml version="1.0"?><model unit="{unit}" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">{body}</model>"#).unwrap();
    }
    z.finish().unwrap();
    b.into_inner()
}

fn mesh(bytes: &[u8]) -> Result<construct_mesh::TriMesh, String> {
    construct_io::decode_mesh("a.3mf", bytes).map(|m| construct_mesh::TriMesh { positions: m.positions, indices: m.indices })
}

#[test]
fn a_3mf_object_made_of_others_is_read() {
    // plain at 0; two of it 5 apart, the second mirrored, and all of that moved up by 7
    let b = package(&[(
        "3D/3dmodel.model",
        "millimeter",
        format!(r#"<resources><object id="1">{MESH}</object><object id="2"><components><component objectid="1"/><component objectid="1" transform="-1 0 0 0 1 0 0 0 1 5 0 0"/></components></object></resources><build><item objectid="1"/><item objectid="2" transform="1 0 0 0 1 0 0 0 1 0 0 7"/></build>"#),
    )]);
    let a = construct_mesh::analyse(&mesh(&b).unwrap(), 45.0);
    assert!(a.printable() && a.components == 3, "{a:?}");
    assert!((a.volume - 0.5).abs() < 1e-6);
    assert_eq!((a.bbox_min, a.bbox_max), (glam::DVec3::ZERO, glam::DVec3::new(5.0, 1.0, 8.0)));
}

#[test]
fn a_3mf_object_in_another_part_is_read() {
    let main = r#"<resources><object id="2"><components><component p:path="/3D/Objects/o.model" objectid="1" transform="1 0 0 0 1 0 0 0 1 2 0 0"/></components></object></resources><build><item objectid="2"/></build>"#;
    let main = ("3D/3dmodel.model", "centimeter", main.to_string());
    let sub = ("3D/Objects/o.model", "millimeter", format!(r#"<resources><object id="1">{MESH}</object></resources><build/>"#));
    for parts in [[main.clone(), sub.clone()], [sub.clone(), main.clone()]] {
        let a = construct_mesh::analyse(&mesh(&package(&parts)).unwrap(), 45.0);
        // each part's lengths are in its own unit
        assert_eq!((a.bbox_min.x, a.bbox_max.x), (20.0, 21.0));
    }
    assert!(mesh(&package(&[main])).unwrap_err().contains("has no part 3d/objects/o.model"));
}

#[test]
fn a_3mf_file_that_uses_what_it_does_not_have_is_refused() {
    let with = |rest: &str| mesh(&package(&[("3D/3dmodel.model", "millimeter", format!(r#"<resources><object id="1">{MESH}</object>{rest}"#))]));
    let e = with(r#"</resources><build><item objectid="1"/><item objectid="9"/></build>"#).unwrap_err();
    assert!(e.contains("object 9"), "{e}");
    // made of itself, and twice as many at each of 40 steps
    let e = with(r#"<object id="2"><components><component objectid="2"/></components></object></resources><build><item objectid="2"/></build>"#).unwrap_err();
    assert!(e.contains("without end"), "{e}");
    let more: String = (2..30).map(|i| format!(r#"<object id="{i}"><components><component objectid="{0}"/><component objectid="{0}"/></components></object>"#, i - 1)).collect();
    let e = with(&format!(r#"{more}</resources><build><item objectid="29"/></build>"#)).unwrap_err();
    assert!(e.contains("without end"), "{e}");
}

#[test]
fn a_hollow_mesh_makes_a_hollow_solid() {
    let mut m = construct_mesh::TriMesh::default();
    for (o, s, turn) in [(0.0f32, 10.0f32, false), (2.0, 6.0, true)] {
        let n = m.positions.len() as u32;
        for i in 0..8 {
            m.positions.push([i & 1, i >> 1 & 1, i >> 2].map(|b| o + s * b as f32));
        }
        for q in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6]] {
            for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                m.indices.extend(if turn { [t[0], t[2], t[1]] } else { t }.map(|i| i + n));
            }
        }
    }
    for merge_planar in [false, true] {
        let mut doc = Document::new("x");
        doc.attachments.insert("a.stl".into(), construct_mesh::write_stl_binary(&m, "x"));
        let id = add(&mut doc, FeatureKind::ImportMesh { attachment: "a.stl".into() });
        add(&mut doc, FeatureKind::MeshToBrep { body: BodyId(id, 0), merge_planar, level: false, large: None });
        let (v, errors, _) = made(&doc);
        assert!(errors.is_empty(), "{errors:?}");
        is(&v, &[784.0]);
    }
}

/// An L turned every way, from a file of single precision: its slanted faces come in as triangles in
/// planes a little apart. Levelled it is an L of eight faces again, that takes a sketch and a hole.
#[test]
fn a_turned_mesh_gets_its_flat_faces_back() {
    let out = [[0.0, 0.0], [40.0, 0.0], [40.0, 16.0], [16.0, 16.0], [16.0, 40.0], [0.0, 40.0f64]];
    let turn = glam::DQuat::from_euler(glam::EulerRot::XYZ, 0.54, 0.3, 1.2);
    let mut m = construct_mesh::TriMesh::default();
    for z in [0.0, 12.0] {
        m.positions.extend(out.map(|p| (turn * DVec3::new(p[0], p[1], z) + DVec3::new(30.0, -20.0, 5.0)).as_vec3().to_array()));
    }
    for i in 0..6u32 {
        let j = (i + 1) % 6;
        m.indices.extend([i, j, j + 6, i, j + 6, i + 6]);
    }
    for [a, b, c] in [[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 5u32]] {
        m.indices.extend([a, c, b, a + 6, b + 6, c + 6]);
    }
    let mut faces = vec![];
    for level in [false, true] {
        let mut doc = Document::new("x");
        doc.attachments.insert("a.stl".into(), construct_mesh::write_stl_binary(&m, "x"));
        let body = BodyId(add(&mut doc, FeatureKind::ImportMesh { attachment: "a.stl".into() }), 0);
        let made = add(&mut doc, FeatureKind::MeshToBrep { body, merge_planar: true, level, large: None });
        let mut e = Engine::new(Box::new(|| Box::new(OgeomSession::new())));
        construct_io::wire_engine(&mut e);
        let s = e.recompute(&doc);
        assert_eq!(s.errors(), 0, "{:?}", s.status);
        let b = s.body(body).unwrap();
        faces.push(b.face_names.len());
        let SceneBodyKind::Solid { mass: Some(k), .. } = &b.kind else { panic!() };
        assert!((k.volume - 12288.0).abs() < 0.02, "{}", k.volume);
        assert_eq!(s.status[&made].notes.is_empty(), !level, "{:?}", s.status[&made].notes);
    }
    assert!(faces[0] > 15 && faces[1] == 8, "{faces:?}");
}
