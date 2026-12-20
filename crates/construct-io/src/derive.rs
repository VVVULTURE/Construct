//! Derive: bodies and parameters of another Construct design, held as a copy with the place
//! it came from, and brought up to date when that file changes.

use std::path::{Path, PathBuf};

use construct_model::command::Command;
use construct_model::{DerivedParam, DerivedSource, Document, FeatureId, FeatureKind};
use construct_params::{Dim, Quantity};

/// The embedded copy of a source document for a Derive feature.
pub fn derived_copy(src: &Document) -> Result<Vec<u8>, String> {
    serde_json::to_vec(&DerivedSource { document: src.clone(), attachments: src.attachments.clone() }).map_err(|e| e.to_string())
}

/// The copy a Derive feature holds.
pub fn embedded(host: &Document, attachment: &str) -> Result<Document, String> {
    let bytes = host.attachments.get(attachment).ok_or_else(|| format!("the derived document {attachment} is missing"))?;
    let s: DerivedSource = serde_json::from_slice(bytes).map_err(|e| format!("the derived document {attachment} is unreadable: {e}"))?;
    Ok(Document { attachments: s.attachments, ..s.document })
}

/// A value as an expression that gives it back; none for a kind there is no unit to write in.
fn written(q: Quantity) -> Option<String> {
    Some(match q.dim {
        Dim::NONE => format!("{}", q.value),
        Dim::LENGTH => format!("{} mm", q.value),
        Dim::ANGLE => format!("{} deg", q.value.to_degrees()),
        _ => return None,
    })
}

/// A design's parameters, each with its value as an expression.
pub fn parameters(src: &Document) -> Vec<(String, String)> {
    let ev = src.params.evaluate(src.units);
    src.params.params.iter().filter_map(|p| Some((p.name.clone(), written(ev.get(&p.name)?)?))).collect()
}

fn stem(path: &Path) -> String {
    path.file_stem().and_then(|s| s.to_str()).unwrap_or("source").chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

/// What a derived parameter is called in `host`: as in its own design, or with that design's
/// name before it when the name is taken.
pub fn free_name(host: &Document, taken: &[DerivedParam], source: &str, name: &str) -> String {
    let free = |n: &str| host.params.get(n).is_none() && !taken.iter().any(|t| t.to == n) && construct_params::is_valid_name(n);
    if free(name) {
        return name.to_string();
    }
    let file = source.rsplit(['/', '\\']).next().unwrap_or(source);
    let long = format!("{}_{name}", stem(Path::new(file)));
    let long = if construct_params::is_valid_name(&long) { long } else { format!("_{long}") };
    (1..).map(|n| if n == 1 { long.clone() } else { format!("{long}_{n}") }).find(|n| free(n)).expect("some number is free")
}

/// Commands that write the parameters a Derive feature brings into its host: all of them, or
/// those the host does not have yet. With them, what could not be brought.
pub fn parameter_commands(host: &Document, src: &Document, source: &str, params: &[DerivedParam], only_new: bool) -> (Vec<Command>, Vec<String>) {
    let (has, mut cmds, mut notes) = (parameters(src), vec![], vec![]);
    let file = source.rsplit(['/', '\\']).next().unwrap_or(source);
    for p in params {
        let now = host.params.get(&p.to);
        if only_new && now.is_some() {
            continue;
        }
        match has.iter().find(|h| h.0 == p.from) {
            Some((_, v)) => {
                // a number without a unit is a length in the design's own unit, or just a number
                if src.units != host.units && src.params.evaluate(src.units).get(&p.from).is_some_and(|q| q.dim == Dim::NONE) {
                    notes.push(format!("{} is {v} without a unit: as a length that is {} in {file} and {} here", p.to, src.units.symbol(), host.units.symbol()));
                }
                if now.is_none_or(|n| n.expr != *v) {
                    cmds.push(Command::SetParam { name: p.to.clone(), expr: v.clone(), comment: now.map_or_else(|| format!("{} of {file}", p.from), |n| n.comment.clone()) });
                }
            }
            None => notes.push(format!("{file} has no value for a parameter called {} any more: {} keeps its last value", p.from, p.to)),
        }
    }
    (cmds, notes)
}

/// Commands that embed another Construct document in `host` and derive its bodies (all, or
/// those named) and the parameters named, with anything to be told about them.
pub fn derive_commands(host: &Document, path: &Path, bodies: Vec<String>, params: &[String]) -> Result<(Vec<Command>, Vec<String>), String> {
    let src = crate::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let stem: String = path.file_stem().and_then(|s| s.to_str()).unwrap_or("source").chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    let mut key = format!("derive-{stem}.json");
    let mut n = 2;
    while host.attachments.contains_key(&key) {
        key = format!("derive-{stem}-{n}.json");
        n += 1;
    }
    let source = std::fs::canonicalize(path).map(|p| p.display().to_string()).unwrap_or_else(|_| path.display().to_string());
    let source = source.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(source);
    let has = parameters(&src);
    let mut take: Vec<DerivedParam> = vec![];
    for p in params {
        if !has.iter().any(|h| h.0 == *p) {
            return Err(format!("{} has no parameter {p} with a number, a length or an angle", path.display()));
        }
        if !take.iter().any(|t| t.from == *p) {
            take.push(DerivedParam { from: p.clone(), to: free_name(host, &take, &source, p) });
        }
    }
    let mut cmds = vec![Command::Attach { name: key.clone(), bytes: derived_copy(&src)? }];
    let (c, notes) = parameter_commands(host, &src, &source, &take, false);
    cmds.extend(c);
    cmds.push(Command::AddFeature { name: Some(format!("Derive {stem}")), kind: FeatureKind::Derive { attachment: key, bodies, source, place: None, params: take }, index: None });
    Ok((cmds, notes))
}

/// The source file: where it was, or beside the host when both have moved together.
pub fn find_source(host: Option<&Path>, source: &str) -> Option<PathBuf> {
    if source.is_empty() {
        return None;
    }
    let was = PathBuf::from(source);
    if was.is_file() {
        return Some(was);
    }
    let beside = host?.parent()?.join(source.rsplit(['/', '\\']).next()?);
    // not the host itself
    (beside.is_file() && Some(beside.as_path()) != host).then_some(beside)
}

/// How a Derive feature's copy stands to its source file.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Same,
    Changed,
    /// Not found, or not to be read: the copy goes on as it is.
    Gone(String),
}

fn compare(host: &Document, at: Option<&Path>, attachment: &str, source: &str) -> Result<Option<Document>, String> {
    let p = find_source(at, source).ok_or_else(|| if source.is_empty() { "its source is not known".to_string() } else { format!("{source} was not found") })?;
    let src = crate::load(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok((embedded(host, attachment).ok().as_ref() != Some(&src)).then_some(src))
}

/// Each Derive feature with the state of its source.
pub fn sources(host: &Document, at: Option<&Path>) -> Vec<(FeatureId, Source)> {
    let one = |f: &construct_model::Feature| match &f.kind {
        FeatureKind::Derive { attachment, source, .. } => Some((
            f.id,
            match compare(host, at, attachment, source) {
                Ok(None) => Source::Same,
                Ok(Some(_)) => Source::Changed,
                Err(e) => Source::Gone(e),
            },
        )),
        _ => None,
    };
    host.features.iter().filter_map(one).collect()
}

/// Commands that bring Derive features (one, or all) up to date with their source files, and
/// what there is to say about each.
pub fn update_commands(host: &Document, at: Option<&Path>, only: Option<FeatureId>) -> Result<(Vec<Command>, Vec<String>), String> {
    let (mut cmds, mut notes) = (vec![], vec![]);
    for f in host.features.iter().filter(|f| only.is_none_or(|o| o == f.id)) {
        let FeatureKind::Derive { attachment, source, params, .. } = &f.kind else { continue };
        match compare(host, at, attachment, source) {
            Err(e) => notes.push(format!("{}: {e}; kept the copy", f.name)),
            Ok(None) => notes.push(format!("{}: up to date", f.name)),
            Ok(Some(src)) => {
                cmds.push(Command::Attach { name: attachment.clone(), bytes: derived_copy(&src)? });
                // one that was deleted here stays deleted
                let linked: Vec<DerivedParam> = params.iter().filter(|p| host.params.get(&p.to).is_some()).cloned().collect();
                let (c, n) = parameter_commands(host, &src, source, &linked, false);
                notes.push(format!("{}: updated{}", f.name, if c.is_empty() { String::new() } else { format!(", with {} parameter{}", c.len(), if c.len() == 1 { "" } else { "s" }) }));
                cmds.extend(c);
                notes.extend(n);
            }
        }
    }
    Ok((cmds, notes))
}
