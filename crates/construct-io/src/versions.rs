//! Earlier versions of a design, kept inside its own file so they travel with it.
//!
//! `history.json` lists them; each names the archive entries holding its document and embedded
//! files. Content that several versions share, or that the current design has, is stored once.

use crate::*;
use construct_drawing::Revision;
use std::sync::Arc;

/// Versions without a name that are kept; named ones stay until they are removed.
pub const KEEP: usize = 50;
/// Characters a revision may have.
const MOST_REV: usize = 12;
/// Unnamed versions are dropped, oldest first, to hold the stored history under this.
const KEEP_BYTES: usize = 256 * 1024 * 1024;
/// Most that is read for a whole history.
const READ_BYTES: usize = 2 * 1024 * 1024 * 1024;

type Blob = Arc<Vec<u8>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    /// Counts up from 1 and is never used again in the same file.
    pub id: u32,
    /// Seconds since 1970, UTC.
    pub saved: u64,
    /// A milestone's name; empty for an ordinary save.
    pub name: String,
    /// Released under this revision, which is never dropped to make room.
    pub release: Option<Revision>,
    document: Blob,
    files: BTreeMap<String, Blob>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: u32,
    saved: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release: Option<Revision>,
    document: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    files: BTreeMap<String, String>,
}

impl Version {
    fn same_design(&self, o: &Version) -> bool {
        self.document == o.document && self.files == o.files
    }

    fn may_go(&self) -> bool {
        self.name.is_empty() && self.release.is_none()
    }

    /// The design as it was.
    pub fn design(&self) -> Result<Document, IoError> {
        let text = std::str::from_utf8(&self.document).map_err(|_| fmt_err("the version is not UTF-8"))?;
        let mut d = Document::from_json(text).map_err(fmt_err)?;
        d.attachments = self.files.iter().map(|(k, v)| (k.clone(), v.to_vec())).collect();
        Ok(d)
    }
}

/// Adds the history's entries to an archive that already holds `doc`.
pub(crate) fn write<W: Write + std::io::Seek>(z: &mut zip::ZipWriter<W>, doc: &Document, json: &str, versions: &[Version]) -> Result<(), IoError> {
    if versions.is_empty() {
        return Ok(());
    }
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut at: std::collections::HashMap<&[u8], String> = doc.attachments.iter().map(|(n, b)| (b.as_slice(), format!("attachments/{n}"))).collect();
    at.insert(json.as_bytes(), "document.json".into());
    let mut n = 0;
    let mut list = Vec::new();
    for v in versions {
        let mut place = |b: &'_ Blob| -> Result<String, IoError> {
            if let Some(p) = at.get(b.as_slice()) {
                return Ok(p.clone());
            }
            n += 1;
            let p = format!("history/{n}");
            z.start_file(&p, opts)?;
            z.write_all(b)?;
            Ok(p)
        };
        let document = place(&v.document)?;
        let files = v.files.iter().map(|(k, b)| Ok((k.clone(), place(b)?))).collect::<Result<_, IoError>>()?;
        at.entry(&v.document).or_insert_with(|| document.clone());
        for (k, b) in &v.files {
            let p: &BTreeMap<String, String> = &files;
            at.entry(b).or_insert_with(|| p[k].clone());
        }
        list.push(Entry { id: v.id, saved: v.saved, name: v.name.clone(), release: v.release.clone(), document, files });
    }
    z.start_file("history.json", opts)?;
    z.write_all(&serde_json::to_vec(&list).map_err(|e| fmt_err(e.to_string()))?)?;
    Ok(())
}

/// The versions in an archive, oldest first; none when it has no history.
pub fn from_archive(bytes: &[u8]) -> Result<Vec<Version>, IoError> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| fmt_err(format!("not a Construct file: {e}")))?;
    if z.len() > MAX_ENTRIES {
        return Err(fmt_err("the archive has too many entries"));
    }
    if z.index_for_name("history.json").is_none() {
        return Ok(vec![]);
    }
    let list: Vec<Entry> = serde_json::from_slice(&read_entry(&mut z, "history.json")?).map_err(|e| fmt_err(format!("history.json is invalid: {e}")))?;
    let mut read: std::collections::HashMap<String, Blob> = Default::default();
    let mut total = 0;
    let mut get = |p: &str| -> Result<Blob, IoError> {
        if let Some(b) = read.get(p) {
            return Ok(b.clone());
        }
        let b: Blob = Arc::new(read_entry(&mut z, p)?);
        total += b.len();
        if total > READ_BYTES {
            return Err(fmt_err("the history expands past the size limit"));
        }
        read.insert(p.into(), b.clone());
        Ok(b)
    };
    let mut out: Vec<Version> = Vec::new();
    for e in list {
        if out.last().is_some_and(|l| l.id >= e.id) {
            return Err(fmt_err("history.json has its versions out of order"));
        }
        // there must be a number left for the next one
        if e.id == u32::MAX {
            return Err(fmt_err("history.json has a version numbered too high"));
        }
        if let Some(n) = e.files.keys().find(|n| !safe_attachment_name(n)) {
            return Err(fmt_err(format!("refusing attachment with unsafe name {n:?}")));
        }
        let files = e.files.iter().map(|(k, p)| Ok((k.clone(), get(p)?))).collect::<Result<_, IoError>>()?;
        out.push(Version { id: e.id, saved: e.saved, name: e.name, release: e.release, document: get(&e.document)?, files });
    }
    Ok(out)
}

/// The versions kept in a file, oldest first.
pub fn list(path: &Path) -> Result<Vec<Version>, IoError> {
    from_archive(&std::fs::read(path)?)
}

/// The history a file gets when `doc` is saved over it.
pub(crate) fn after_save(old: Option<&[u8]>, old_time: u64, doc: &Document, json: &str, now: u64) -> Result<Vec<Version>, IoError> {
    let mut v = vec![];
    // one that cannot be read may still hold every version: refused here, it is kept whole
    if let Some(bytes) = old.filter(|b| !b.is_empty()) {
        let d = from_bytes(bytes)?;
        v = from_archive(bytes)?;
        // a file from before versions, or saved without them: what it holds is one too
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        add(&mut v, old_time, Arc::new(read_entry(&mut z, "document.json")?), &d);
    }
    add(&mut v, now, Arc::new(json.as_bytes().to_vec()), doc);
    thin(&mut v, KEEP, KEEP_BYTES);
    Ok(v)
}

fn add(v: &mut Vec<Version>, saved: u64, document: Blob, doc: &Document) {
    let files = doc.attachments.iter().map(|(k, b)| (k.clone(), Arc::new(b.clone()))).collect();
    let new = Version { id: v.last().map_or(1, |l| l.id + 1), saved, name: String::new(), release: None, document, files };
    if !v.last().is_some_and(|l| l.same_design(&new)) {
        v.push(new);
    }
}

/// Drops the oldest versions over the limits that are neither named nor released; the newest
/// always stays.
fn thin(v: &mut Vec<Version>, keep: usize, bytes: usize) {
    loop {
        let unnamed = v.iter().filter(|x| x.may_go()).count();
        let mut seen = std::collections::HashSet::new();
        let size: usize = v.iter().flat_map(|x| std::iter::once(&x.document).chain(x.files.values())).filter(|b| seen.insert(b.as_slice())).map(|b| b.len()).sum();
        if unnamed <= keep && size <= bytes {
            return;
        }
        let last = v.len() - 1;
        let Some(i) = v[..last].iter().position(Version::may_go) else { return };
        v.remove(i);
    }
}

/// Changes a file's history and nothing else in it.
fn change(path: &Path, f: impl FnOnce(&mut Vec<Version>) -> Result<(), IoError>) -> Result<Vec<Version>, IoError> {
    let bytes = std::fs::read(path)?;
    let doc = from_bytes(&bytes)?;
    let mut v = from_archive(&bytes)?;
    f(&mut v)?;
    let out = archive(&doc, &v)?;
    check(&out, &doc, &v)?;
    replace_file(path, &out)?;
    Ok(v)
}

/// Names a version, which makes it a milestone that is never dropped; an empty name undoes that.
pub fn name(path: &Path, id: u32, name: &str) -> Result<Vec<Version>, IoError> {
    change(path, |v| {
        let x = v.iter_mut().find(|x| x.id == id).ok_or_else(|| fmt_err(format!("there is no version {id}")))?;
        x.name = name.trim().to_string();
        Ok(())
    })
}

/// Releases a version under a revision, such as "B", that no other one has.
pub fn release(path: &Path, id: u32, r: Revision) -> Result<Vec<Version>, IoError> {
    let r = Revision { rev: r.rev.trim().into(), what: r.what.trim().into(), by: r.by.trim().into(), date: r.date.trim().into() };
    if r.rev.is_empty() || r.rev.chars().count() > MOST_REV {
        return Err(fmt_err(format!("a revision needs a letter or number, of {MOST_REV} characters at most")));
    }
    change(path, |v| {
        if let Some(x) = v.iter().find(|x| x.release.as_ref().is_some_and(|o| o.rev.eq_ignore_ascii_case(&r.rev))) {
            return Err(fmt_err(format!("revision {} is released already, as version {}", r.rev, x.id)));
        }
        let x = v.iter_mut().find(|x| x.id == id).ok_or_else(|| fmt_err(format!("there is no version {id}")))?;
        if let Some(o) = &x.release {
            return Err(fmt_err(format!("version {id} is released already, as revision {}", o.rev)));
        }
        x.release = Some(r);
        Ok(())
    })
}

/// Takes back the last release, as when something was found right after it. The version stays.
pub fn take_back(path: &Path) -> Result<Vec<Version>, IoError> {
    change(path, |v| {
        let x = v.iter_mut().rev().find(|x| x.release.is_some()).ok_or_else(|| fmt_err("nothing has been released"))?;
        x.release = None;
        Ok(())
    })
}

/// What was released, oldest first.
pub fn releases(v: &[Version]) -> Vec<Revision> {
    v.iter().filter_map(|x| x.release.clone()).collect()
}

/// Removes every version but the newest, for passing a design on without its past.
pub fn clear(path: &Path) -> Result<Vec<Version>, IoError> {
    change(path, |v| {
        v.drain(..v.len().saturating_sub(1));
        Ok(())
    })
}

/// What was changed going from one design to another, a line each.
pub fn changes(from: &Document, to: &Document) -> Vec<String> {
    let mut out = Vec::new();
    for p in &to.params.params {
        match from.params.get(&p.name) {
            None => out.push(format!("Added parameter {} = {}", p.name, p.expr)),
            Some(o) if o.expr != p.expr => out.push(format!("{}: {} to {}", p.name, o.expr, p.expr)),
            _ => {}
        }
    }
    out.extend(from.params.params.iter().filter(|p| to.params.get(&p.name).is_none()).map(|p| format!("Removed parameter {}", p.name)));
    for f in &to.features {
        match from.features.iter().find(|o| o.id == f.id) {
            None => out.push(format!("Added {}", f.name)),
            Some(o) => {
                if o.kind != f.kind {
                    out.push(format!("Edited {}", f.name));
                }
                if o.name != f.name {
                    out.push(format!("Renamed {} to {}", o.name, f.name));
                }
                if o.suppressed != f.suppressed {
                    out.push(format!("{} {}", if f.suppressed { "Suppressed" } else { "Brought back" }, f.name));
                }
            }
        }
    }
    out.extend(from.features.iter().filter(|f| !to.features.iter().any(|o| o.id == f.id)).map(|f| format!("Deleted {}", f.name)));
    let order = |d: &Document, o: &Document| d.features.iter().map(|f| f.id).filter(|i| o.features.iter().any(|f| f.id == *i)).collect::<Vec<_>>();
    if order(from, to) != order(to, from) {
        out.push("Moved features in the timeline".into());
    }
    if from.body_materials != to.body_materials || from.materials != to.materials {
        out.push("Changed materials".into());
    }
    if from.face_looks != to.face_looks || from.body_appearance != to.body_appearance || from.body_textures != to.body_textures || from.body_finishes != to.body_finishes || from.body_pictures != to.body_pictures {
        out.push("Changed appearances".into());
    }
    if from.rendering != to.rendering {
        out.push("Changed the render settings".into());
    }
    if from.decals != to.decals {
        out.push("Changed decals".into());
    }
    if from.components != to.components {
        out.push("Changed components".into());
    }
    if from.body_properties != to.body_properties {
        out.push("Changed body properties".into());
    }
    if from.extra_parts != to.extra_parts {
        out.push("Changed the parts added to the parts list".into());
    }
    if from.motions != to.motions {
        out.push("Changed the motion studies".into());
    }
    if from.named_views != to.named_views {
        out.push("Changed the named views".into());
    }
    if from.callouts != to.callouts {
        out.push("Changed the annotations on the model".into());
    }
    if from.mill_setups != to.mill_setups {
        out.push("Changed the milling setups".into());
    }
    if from.analyses != to.analyses {
        out.push("Changed the analyses".into());
    }
    if out.is_empty() && from != to {
        out.push("Changed settings outside the timeline".into());
    }
    out
}

/// Seconds since 1970 as "2026-12-18 23:20 UTC".
pub fn date(t: u64) -> String {
    let (days, s) = ((t / 86_400) as i64, t % 86_400);
    // days to a calendar date, counting years from March
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", s / 3600, s % 3600 / 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(id: u32, name: &str) -> Version {
        Version { id, saved: 0, name: name.into(), release: None, document: Arc::new(vec![id as u8; 100]), files: Default::default() }
    }

    #[test]
    fn old_unnamed_versions_go_first() {
        let ids = |v: &[Version]| v.iter().map(|x| x.id).collect::<Vec<_>>();
        let mut v: Vec<_> = (1..=6).map(|i| version(i, if i == 2 { "Sent" } else { "" })).collect();
        thin(&mut v, 3, usize::MAX);
        assert_eq!(ids(&v), [2, 4, 5, 6]);
        thin(&mut v, 3, 250);
        assert_eq!(ids(&v), [2, 6]);
        // the newest and the named stay whatever their size
        thin(&mut v, 3, 10);
        assert_eq!(ids(&v), [2, 6]);
    }

    #[test]
    fn dates() {
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
        assert_eq!(date(951_782_399), "2000-02-28 23:59 UTC");
        assert_eq!(date(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(date(4_107_542_400), "2100-03-01 00:00 UTC");
    }
}
