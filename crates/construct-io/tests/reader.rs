//! Files other people made: damaged, hostile or only unusual ones.

use construct_io::*;
use construct_model::command::{Command, History};
use construct_model::sketch::{Geom, SCurve, Sketch2d};
use construct_model::*;
use std::io::{Cursor, Read, Write};

fn tmpdir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("construct-io-reader-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn zip(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (n, b) in entries {
        z.start_file(n.as_str(), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = vec![];
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().to_string(), b)
        })
        .collect()
}

fn stl(x: f64) -> String {
    format!("solid\nfacet\nouter loop\nvertex 0 0 0\nvertex {x} 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid\n")
}

#[test]
fn a_damaged_design_saved_over_keeps_its_history_somewhere() {
    let d = tmpdir("damaged");
    let p = d.join("part.construct");
    for i in 1..4 {
        save(&Document::new(&format!("v{i}")), &p).unwrap();
    }
    let mut parts = unzip(&std::fs::read(&p).unwrap());
    parts.iter_mut().filter(|e| e.0 == "document.json").for_each(|e| e.1.truncate(20));
    let whole = zip(&parts);
    std::fs::write(&p, &whole).unwrap();
    // the second save writes over the .bak
    for _ in 0..2 {
        save(&Document::new("new"), &p).unwrap();
    }
    assert_eq!(std::fs::read(d.join("part.construct.history-1.bak")).unwrap(), whole);
    assert_eq!(versions::from_archive(&whole).unwrap().len(), 3);
    assert!(!d.join("part.construct.history-2.bak").exists());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_version_numbered_to_the_last_does_not_stop_saving() {
    let d = tmpdir("last");
    let p = d.join("part.construct");
    save(&Document::new("a"), &p).unwrap();
    let mut parts = unzip(&std::fs::read(&p).unwrap());
    let h = parts.iter_mut().find(|e| e.0 == "history.json").unwrap();
    h.1 = String::from_utf8(h.1.clone()).unwrap().replace("\"id\":1", "\"id\":4294967295").into_bytes();
    std::fs::write(&p, zip(&parts)).unwrap();
    save(&Document::new("b"), &p).unwrap();
    assert_eq!(load(&p).unwrap(), Document::new("b"));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn an_import_never_stops_the_design_from_being_saved_or_replaces_another() {
    let d = tmpdir("names");
    let mut doc = Document::new("t");
    let mut h = History::new();
    let mut import = |doc: &mut Document, p: &std::path::Path| h.apply_all(doc, "import", &import_commands_into(doc, p).unwrap()).map(|_| ()).unwrap();
    let p = d.join("rail..v2....stl");
    std::fs::write(&p, stl(1.0)).unwrap();
    import(&mut doc, &p);
    save(&doc, &d.join("a.construct")).unwrap();
    assert_eq!(load(&d.join("a.construct")).unwrap(), doc);
    // two different files of one name, and the first of them again
    for (k, x) in [("a", 2.0), ("b", 7.0), ("c", 2.0)] {
        std::fs::create_dir_all(d.join(k)).unwrap();
        std::fs::write(d.join(k).join("part.stl"), stl(x)).unwrap();
        import(&mut doc, &d.join(k).join("part.stl"));
    }
    assert_eq!(doc.attachments["part.stl"], stl(2.0).into_bytes());
    assert_eq!(doc.attachments["part-2.stl"], stl(7.0).into_bytes());
    let used: Vec<&str> = doc.features.iter().filter_map(|f| if let FeatureKind::ImportMesh { attachment } = &f.kind { Some(attachment.as_str()) } else { None }).collect();
    assert_eq!(used, ["rail.v2.stl", "part.stl", "part-2.stl", "part.stl"]);
    // a name that is refused on opening is refused when it is given
    assert!(h.apply(&mut doc, &Command::Attach { name: "a..stl".into(), bytes: vec![] }).is_err());
    std::fs::remove_dir_all(&d).unwrap();
}

fn threemf(objects: &str, items: &str) -> Vec<u8> {
    zip(&[("3D/3dmodel.model".into(), format!("<model><resources>{objects}</resources><build>{items}</build></model>").into_bytes())])
}

const TET: &str = "<mesh><vertices><vertex x='0' y='0' z='0'/><vertex x='1' y='0' z='0'/><vertex x='0' y='1' z='0'/><vertex x='0' y='0' z='1'/></vertices><triangles><triangle v1='0' v2='2' v3='1'/><triangle v1='0' v2='1' v3='3'/><triangle v1='1' v2='2' v3='3'/><triangle v1='0' v2='3' v3='2'/></triangles></mesh>";

fn volume(m: &construct_mesh::TriMesh) -> f64 {
    m.indices
        .chunks(3)
        .map(|t| {
            let [a, b, c] = [0, 1, 2].map(|k| glam::Vec3::from(m.positions[t[k] as usize]).as_dvec3());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

#[test]
fn unusual_and_hostile_3mf() {
    let object = format!("<object id='1'>{TET}</object>");
    let read = |o: &str, i: &str| threemf::read(&threemf(o, i));
    // mirrored, its outside still faces out
    for t in ["1 0 0 0 1 0 0 0 1 5 0 0", "-1 0 0 0 1 0 0 0 1 5 0 0", "0 1 0 1 0 0 0 0 1 0 0 0"] {
        let v = volume(&read(&object, &format!("<item objectid='1' transform='{t}'/>")).unwrap());
        assert!((v - 1.0 / 6.0).abs() < 1e-6, "{t}: {v}");
    }
    // a name may hold a `>`, and what is in a comment is not there
    let m = read(&format!("<!-- <object id='1'><vertex x='9'/> --><object name='a>b' id='1'>{TET}</object>"), "<item objectid='1'/>").unwrap();
    assert_eq!((m.positions.len(), m.indices.len()), (4, 12));
    // what is no number
    assert!(read(&object.replace("x='1'", "x='nan'"), "").is_err());
    assert!(read(&object.replace("x='1'", "x='1e99'"), "").is_err());
    for t in ["nan 0 0 0 1 0 0 0 1 0 0 0", "1 0 0", "1 0 0 0 1 0 0 0 1 0 0 x"] {
        assert!(read(&object, &format!("<item objectid='1' transform='{t}'/>")).is_err(), "{t}");
    }
    // a file of a few thousand bytes that asks for 20 000 triangles 100 000 times over
    let many = object.replace("</triangles>", &format!("{}</triangles>", "<triangle v1='0' v2='1' v3='2'/>".repeat(20_000)));
    let bomb = threemf(&many, &"<item objectid='1'/>".repeat(100_000));
    assert!(bomb.len() < 20_000, "{}", bomb.len());
    assert!(threemf::read(&bomb).is_err());
}

#[test]
fn inputs_of_an_add_in_cannot_grow_without_end() {
    // each input names the next one eight times
    let inputs: Vec<String> = (0..8).map(|i| format!(r#"{{"name":"a{i}","default":"{}"}}"#, if i < 7 { format!("{{{{a{}}}}}", i + 1).repeat(8) } else { "xxxxxxxx".into() })).collect();
    let text = format!(r#"{{"inputs":[{}],"commands":[{{"cmd":"set_param","name":"p","expr":"{{{{ {{{{a0}}}} {{{{b}}}}"}}]}}"#, inputs.join(","));
    let a = addin::AddIn::parse(&text, "x").unwrap();
    let Command::SetParam { expr, .. } = &a.commands(&a.defaults()).unwrap()[0] else { panic!() };
    assert_eq!(*expr, format!("{{{{ {} {{{{b}}}}", "{{a1}}".repeat(8)));
    // one long input in many places
    let text = format!(r#"{{"inputs":[{{"name":"a","default":"{}"}}],"commands":[{{"cmd":"set_param","name":"p","expr":"{}"}}]}}"#, "x".repeat(1_000_000), "{{a}}".repeat(1000));
    assert!(addin::AddIn::parse(&text, "x").unwrap_err().contains("too long"));
}

#[test]
fn a_design_with_damaged_curves_opens() {
    let nurbs = |ctrl: Vec<u32>, weights: usize, knots: usize, degree: usize| Geom::Nurbs { ctrl, weights: vec![1.0; weights], knots: (0..knots).map(|k| k as f64).collect(), degree };
    for g in [nurbs(vec![], 0, 0, 3), nurbs(vec![1, 2], 1, 2, 3), nurbs(vec![1, 2], 2, 3, 0), nurbs(vec![1], 1, 3, 1), nurbs(vec![1, 9, 2], 3, 4, 2)] {
        let mut s = Sketch2d::default();
        let (.., b) = s.add_line_xy([0.0, 0.0], [5.0, 5.0]);
        assert_eq!(b, 2);
        s.next_id = 10;
        s.curves.push(SCurve { id: 10, geom: g.clone(), construction: false });
        let mut doc = Document::new("t");
        let sketch = FeatureKind::Sketch { plane: PlaneRef::Origin(OriginPlane::XY), sketch: Sketch2d::default(), projected: vec![] };
        History::new().apply(&mut doc, &Command::AddFeature { name: None, kind: sketch, index: None }).unwrap();
        if let FeatureKind::Sketch { sketch, .. } = &mut doc.features[0].kind {
            *sketch = s.clone();
        }
        let doc = from_bytes(&to_bytes(&doc).unwrap()).unwrap();
        let mut e = engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        let scene = e.recompute(&doc);
        assert_eq!(scene.sketches.len(), 1, "{g:?}");
        s.inner_points();
    }
}

/// What stands in a comment is not on the plate, neither an object nor a copy of one.
#[test]
fn copies_in_a_comment_are_not_made() {
    let one = "<object id='1'><mesh><vertices><vertex x='0' y='0' z='0'/><vertex x='1' y='0' z='0'/><vertex x='0' y='1' z='0'/><vertex x='0' y='0' z='1'/></vertices><triangles><triangle v1='0' v2='2' v3='1'/><triangle v1='0' v2='1' v3='3'/><triangle v1='1' v2='2' v3='3'/><triangle v1='0' v2='3' v3='2'/></triangles></mesh></object>";
    let m = threemf::read(&threemf(one, "<item objectid='1'/><!-- <item objectid='1' transform='1 0 0 0 1 0 0 0 1 5 0 0'/> -->")).unwrap();
    assert_eq!(m.indices.len(), 12);
}
