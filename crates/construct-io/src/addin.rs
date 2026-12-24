//! Add-ins: named, reusable command scripts with inputs.
//!
//! An add-in is a JSON file. It is data, never code: its commands are the same `Command`s
//! the app's own tools issue, checked and applied as one undoable step, and refused as a
//! whole if any one fails. Either a bare list of commands, or:
//!
//! ```json
//! { "name": "Mounting plate", "description": "A plate with four holes",
//!   "inputs": [ { "name": "w", "label": "Width", "default": "60 mm" } ],
//!   "commands": [ { "cmd": "set_param", "name": "plate_w", "expr": "{{w}}" } ] }
//! ```
//!
//! `{{name}}` inside any string of the commands is replaced by that input's text. The
//! substitution happens on the parsed JSON tree, so an input can never change its structure.

use construct_model::command::Command;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Input {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub default: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AddIn {
    pub name: String,
    pub description: String,
    pub inputs: Vec<Input>,
    /// The commands before substitution.
    pub commands: Value,
    pub path: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Full {
    name: Option<String>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    inputs: Vec<Input>,
    commands: Value,
}

/// Largest add-in file read (they are short scripts).
const MAX_BYTES: u64 = 4 << 20;

impl AddIn {
    pub fn parse(text: &str, fallback_name: &str) -> Result<AddIn, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let a = if v.is_array() {
            AddIn { name: fallback_name.into(), description: String::new(), inputs: vec![], commands: v, path: None }
        } else {
            let f: Full = serde_json::from_value(v).map_err(|e| e.to_string())?;
            if !f.commands.is_array() {
                return Err("\"commands\" must be a list".into());
            }
            AddIn { name: f.name.unwrap_or_else(|| fallback_name.into()), description: f.description, inputs: f.inputs, commands: f.commands, path: None }
        };
        for (i, inp) in a.inputs.iter().enumerate() {
            if inp.name.is_empty() || !inp.name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                return Err(format!("input {} needs a name of letters, digits and _", i + 1));
            }
        }
        // the commands must parse with the defaults filled in
        a.commands(&a.defaults())?;
        Ok(a)
    }

    pub fn load(path: &Path) -> Result<AddIn, String> {
        let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
        if meta.len() > MAX_BYTES {
            return Err("larger than 4 MB; not an add-in".into());
        }
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Add-in".into());
        let mut a = AddIn::parse(&text, &stem)?;
        a.path = Some(path.to_path_buf());
        Ok(a)
    }

    pub fn defaults(&self) -> Vec<String> {
        self.inputs.iter().map(|i| i.default.clone()).collect()
    }

    /// The commands with `values` (one per input, in order) substituted.
    pub fn commands(&self, values: &[String]) -> Result<Vec<Command>, String> {
        // each place once: what an input says is its text, not places for others to be put in,
        // which could grow without end
        fn fill(s: &str, pairs: &[(&str, &str)], left: &mut usize) -> Result<String, String> {
            let mut out = String::new();
            let mut rest = s;
            while let Some(i) = rest.find("{{") {
                let known = pairs.iter().find(|(k, _)| rest[i + 2..].strip_prefix(*k).is_some_and(|r| r.starts_with("}}")));
                let (upto, val, skip) = match known {
                    Some((k, v)) => (i, *v, i + k.len() + 4),
                    None => (i + 1, "", i + 1),
                };
                out += &rest[..upto];
                *left = left.checked_sub(val.len()).ok_or("the inputs make the commands too long")?;
                out += val;
                rest = &rest[skip..];
            }
            Ok(out + rest)
        }
        fn subst(v: &mut Value, pairs: &[(&str, &str)], left: &mut usize) -> Result<(), String> {
            match v {
                Value::String(s) if s.contains("{{") => *s = fill(s, pairs, left)?,
                Value::Array(a) => a.iter_mut().try_for_each(|x| subst(x, pairs, left))?,
                Value::Object(o) => o.values_mut().try_for_each(|x| subst(x, pairs, left))?,
                _ => {}
            }
            Ok(())
        }
        let pairs: Vec<(&str, &str)> = self
            .inputs
            .iter()
            .zip(values.iter().map(String::as_str).chain(std::iter::repeat("")))
            .map(|(i, v)| (i.name.as_str(), v))
            .collect();
        let mut v = self.commands.clone();
        subst(&mut v, &pairs, &mut (MAX_BYTES as usize * 4))?;
        serde_json::from_value(v).map_err(|e| e.to_string())
    }
}

/// Every add-in in a folder (`*.json`), sorted by name; files that fail to load come back
/// as errors beside their path so the user can see why.
pub fn scan(dir: &Path) -> Vec<Result<AddIn, (PathBuf, String)>> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")) && p.is_file()).collect();
    paths.sort();
    paths.into_iter().map(|p| AddIn::load(&p).map_err(|e| (p, e))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use construct_model::{Document, command::History};

    #[test]
    fn inputs_fill_strings_and_cannot_change_structure() {
        let text = r#"{ "name": "Plate", "inputs": [ { "name": "w", "label": "Width", "default": "60 mm" } ],
            "commands": [ { "cmd": "set_param", "name": "plate_w", "expr": "{{w}}" } ] }"#;
        let a = AddIn::parse(text, "x").unwrap();
        assert_eq!(a.name, "Plate");
        let mut doc = Document::new("t");
        let mut h = History::new();
        h.apply_all(&mut doc, "Plate", &a.commands(&a.defaults()).unwrap()).unwrap();
        assert_eq!(doc.params.get("plate_w").map(|p| p.expr.as_str()), Some("60 mm"));
        // JSON-looking input stays a string
        let evil = r#"60", "x": {"#.to_string();
        let cmds = a.commands(&[evil.clone()]).unwrap();
        assert_eq!(cmds.len(), 1);
        match &cmds[0] {
            Command::SetParam { name, expr, .. } => {
                assert_eq!(name, "plate_w");
                assert_eq!(expr, &evil);
            }
            c => panic!("{c:?}"),
        }
    }

    #[test]
    fn a_bare_list_and_bad_files() {
        assert!(AddIn::parse(r#"[ { "cmd": "set_param", "name": "a", "expr": "5" } ]"#, "quick").is_ok());
        assert!(AddIn::parse(r#"{ "commands": { "not": "a list" } }"#, "x").is_err());
        assert!(AddIn::parse(r#"[ { "cmd": "no_such_command" } ]"#, "x").is_err());
        assert!(AddIn::parse(r#"{ "inputs": [ { "name": "a b" } ], "commands": [] }"#, "x").is_err());
        let dir = std::env::temp_dir().join(format!("construct-addins-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.json"), "[]").unwrap();
        std::fs::write(dir.join("a.json"), "not json").unwrap();
        std::fs::write(dir.join("c.txt"), "[]").unwrap();
        let r = scan(&dir);
        assert_eq!(r.len(), 2);
        assert!(r[0].is_err() && r[1].is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod example_tests {
    use super::*;
    use construct_model::{Document, command::History};

    /// The shipped example add-in builds a plate with four holes.
    #[test]
    fn mounting_plate_example_builds() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/addins/mounting-plate.json");
        let a = AddIn::load(&p).unwrap();
        assert_eq!(a.inputs.len(), 5);
        let mut doc = Document::new("t");
        let mut h = History::new();
        let mut vals = a.defaults();
        vals[0] = "100 mm".into();
        h.apply_all(&mut doc, &a.name, &a.commands(&vals).unwrap()).unwrap();
        let mut e = construct_model::engine::Engine::new(Box::new(|| Box::new(construct_kernel_ogeom::OgeomSession::new())));
        crate::wire_engine(&mut e);
        let scene = e.recompute(&doc);
        assert_eq!(scene.errors(), 0);
        let solids: Vec<_> = scene.bodies.iter().filter(|b| b.visible).collect();
        assert_eq!(solids.len(), 1);
        let vol = match &solids[0].kind {
            construct_model::engine::SceneBodyKind::Solid { mass: Some(m), .. } => m.volume,
            k => panic!("{k:?}"),
        };
        let expect = 100.0 * 50.0 * 4.0 - 4.0 * std::f64::consts::PI * 2.25f64.powi(2) * 4.0;
        assert!((vol - expect).abs() < expect * 0.01, "{vol} vs {expect}");
    }
}
