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

/// Where on a network a path leads: the server and the share. `Some(None)` where it is some
/// other place that is no drive of this computer, `None` for a path on this computer.
fn network(path: &str) -> Option<Option<(String, String)>> {
    // Windows takes either slash for the other
    let p = path.replace('/', "\\").to_lowercase();
    // \\?\, \\.\ and \??\ go before a drive, a share or a device
    let rest = match [r"\\?\", r"\\.\", r"\??\"].iter().find_map(|d| p.strip_prefix(d)) {
        Some(r) => match r.strip_prefix(r"unc\") {
            Some(r) => r,
            None => {
                let b = r.as_bytes();
                let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b.get(2).is_none_or(|c| *c == b'\\');
                return if drive { None } else { Some(None) };
            }
        },
        None => p.strip_prefix(r"\\")?,
    };
    let mut parts = rest.split('\\').filter(|s| !s.is_empty());
    Some(parts.next().zip(parts.next()).map(|(a, b)| (a.to_string(), b.to_string())))
}

/// Whether to look at a source without being asked to. A design says itself where its sources
/// are, and looking at a place on a network makes this computer sign in to the server named
/// there; so only where the design was opened from the same share.
pub fn may_look(host: Option<&Path>, source: &str) -> bool {
    match network(source) {
        None => true,
        Some(None) => false,
        Some(at) => host.and_then(|h| network(&h.to_string_lossy())) == Some(at),
    }
}

/// The source file: where it was, or beside the host when both have moved together. It looks
/// at whatever place the design names: ask [`may_look`] first unless the user asked for it.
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
    /// On another computer, where nobody looks unless the user asks for it.
    Unseen,
    /// Not found, or not to be read: the copy goes on as it is.
    Gone(String),
}

fn compare(host: &Document, at: Option<&Path>, attachment: &str, source: &str) -> Result<Option<Document>, String> {
    let p = find_source(at, source).ok_or_else(|| if source.is_empty() { "its source is not known".to_string() } else { format!("{source} was not found") })?;
    let src = crate::load(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    Ok((embedded(host, attachment).ok().as_ref() != Some(&src)).then_some(src))
}

/// Each Derive feature with the state of its source, as far as [`may_look`] allows.
pub fn sources(host: &Document, at: Option<&Path>) -> Vec<(FeatureId, Source)> {
    let one = |f: &construct_model::Feature| match &f.kind {
        FeatureKind::Derive { attachment, source, .. } => Some((
            f.id,
            match if may_look(at, source) { compare(host, at, attachment, source) } else { return Some((f.id, Source::Unseen)) } {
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

#[cfg(test)]
mod tests {
    use super::*;

    // only names are looked at here: nothing asks any server
    #[test]
    fn a_design_cannot_send_this_computer_to_another() {
        let look = |host: &str, source: &str| may_look((!host.is_empty()).then(|| Path::new(host)), source);
        let away = [
            r"\\server\share\a.construct",
            "//server/share/a.construct",
            r"/\server\share\a.construct",
            r"\/server/share/a.construct",
            r"\\?\UNC\server\share\a.construct",
            r"//?/unc/server/share/a.construct",
            r"\\.\UNC\server\share\a.construct",
            r"\??\UNC\server\share\a.construct",
            r"\\server@SSL\DavWWWRoot\a.construct",
        ];
        for s in away {
            for host in ["", r"C:\parts\host.construct", r"\\?\C:\parts\host.construct", r"\\other\share\host.construct", r"\\server.evil\share\host.construct"] {
                assert!(!look(host, s), "{host} {s}");
            }
        }
        // from the same share, however it is written, but not from another one of that server
        for s in &away[..8] {
            assert!(look(r"\\SERVER\Share\sub\host.construct", s) && look(r"\\?\UNC\server\share\host.construct", s), "{s}");
            assert!(!look(r"\\server\share2\host.construct", s), "{s}");
        }
        // no share at all, or a device
        for s in [r"\\server", r"\\", r"\\?\GLOBALROOT\Device\Mup\server\share\a", r"\\.\pipe\a", r"\\?\C", r"\\?\C:evil"] {
            assert!(!look(r"\\server\share\host.construct", s) && !look("", s), "{s}");
        }
        // this computer and mapped drives
        for s in [r"C:\parts\a.construct", "Z:/a.construct", r"\\?\C:\parts\a.construct", "/home/me/a.construct", r"\parts\a.construct", "a.construct", ""] {
            assert!(look("", s), "{s}");
        }
    }

    #[test]
    fn a_source_elsewhere_is_told_without_looking() {
        let mut host = Document::new("t");
        let kind = FeatureKind::Derive { attachment: "d.json".into(), bodies: vec![], source: r"\\server\share\a.construct".into(), place: None, params: vec![] };
        host.attachments.insert("d.json".into(), derived_copy(&Document::new("a")).unwrap());
        construct_model::command::History::new().apply(&mut host, &Command::AddFeature { name: None, kind, index: None }).unwrap();
        // had it looked, this would be `Gone`
        assert_eq!(sources(&host, Some(Path::new(r"C:\host.construct")))[0].1, Source::Unseen);
    }
}
