//! What a version writes for older ones, and what it does with what only newer ones know.

use construct_model::command::{Command, History};
use construct_model::generative::{JoinStudy, LightestStudy};
use construct_model::*;
use serde_json::{Value, json};
use std::io::{Read, Write};

fn entry(file: &[u8], name: &str) -> Value {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(file)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    serde_json::from_str(&s).unwrap()
}

/// A file with this document.json.
fn file(document: &Value, version: u32) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let plain = zip::write::SimpleFileOptions::default();
    z.start_file("manifest.json", plain).unwrap();
    write!(z, r#"{{"format":"construct","format_version":{version},"writer":"x","attachments":[]}}"#).unwrap();
    z.start_file("document.json", plain).unwrap();
    z.write_all(document.to_string().as_bytes()).unwrap();
    z.finish().unwrap().into_inner()
}

fn versions(doc: &Document) -> (u64, u64) {
    let bytes = construct_io::to_bytes(doc).unwrap();
    let of = |n: &str| entry(&bytes, n)["format_version"].as_u64().unwrap();
    (of("manifest.json"), of("document.json"))
}

#[test]
fn only_what_an_older_version_would_drop_needs_a_newer_format() {
    let mut doc = Document::new("d");
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "a".into(), expr: "3 mm".into(), comment: String::new() }).unwrap();
    assert_eq!(versions(&doc), (1, 1));
    h.apply(&mut doc, &Command::SetJoins { joins: vec![JoinStudy { name: "J".into(), ..Default::default() }] }).unwrap();
    assert_eq!(versions(&doc), (2, 2));
    // and no longer when it is gone
    h.undo(&mut doc).unwrap();
    assert_eq!(versions(&doc), (1, 1));
    h.apply(&mut doc, &Command::SetLightest { study: Some(LightestStudy::default()) }).unwrap();
    assert_eq!(versions(&doc), (2, 2));
    // the number is changed in its own place only, and it is the same design again
    h.apply(&mut doc, &Command::SetMeta { name: "\"format_version\": 2".into(), description: String::new() }).unwrap();
    let back = construct_io::from_bytes(&construct_io::to_bytes(&doc).unwrap()).unwrap();
    assert_eq!(back, doc);
}

#[test]
fn fields_of_a_newer_version_are_kept_and_told_of() {
    let made_up = json!({ "holograms": [{ "at": [1.5, -2, 1e300], "of": null }, "text"], "zeta": { "deep": { "3": true } }, "flag": false });
    let mut plain = serde_json::to_value(Document::new("d")).unwrap();
    plain["format_version"] = json!(1);
    let mut document = plain.clone();
    document.as_object_mut().unwrap().extend(made_up.as_object().unwrap().clone());
    let kept = |doc: &Document| {
        let d = entry(&construct_io::to_bytes(doc).unwrap(), "document.json");
        made_up.as_object().unwrap().iter().all(|(k, v)| d.get(k) == Some(v))
    };

    let mut doc = construct_io::from_bytes(&file(&document, 1)).unwrap();
    let note = doc.unknown_note().unwrap();
    assert!(note.contains("flag, holograms, zeta") && note.contains("kept"), "{note}");
    // open, a change, save, open
    let mut h = History::new();
    h.apply(&mut doc, &Command::SetParam { name: "a".into(), expr: "3 mm".into(), comment: String::new() }).unwrap();
    assert!(kept(&doc));
    let mut again = construct_io::from_bytes(&construct_io::to_bytes(&doc).unwrap()).unwrap();
    assert_eq!(again, doc);
    assert!(kept(&again));
    // and back and forth
    h.undo(&mut doc).unwrap();
    assert!(kept(&doc) && doc.params.params.is_empty());
    h.redo(&mut doc).unwrap();
    assert!(kept(&doc));
    History::new().apply(&mut again, &Command::SetMeta { name: "e".into(), description: String::new() }).unwrap();
    assert!(kept(&again));
    // an older version would drop them, so it has to refuse
    assert_eq!(versions(&doc), (2, 2));

    // nothing is said of a design with nothing unknown, and one of a newer format is refused
    assert_eq!(construct_io::from_bytes(&file(&plain, 1)).unwrap().unknown_note(), None);
    let next = FORMAT_VERSION + 1;
    plain["format_version"] = json!(next);
    let e = construct_io::from_bytes(&file(&plain, next)).unwrap_err().to_string();
    assert!(e.contains(&format!("newer Construct (format {next}; this build reads up to {FORMAT_VERSION})")), "{e}");
}
