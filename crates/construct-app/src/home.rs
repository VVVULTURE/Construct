//! The Home page's data: the list of recently used designs (kept next to the app's settings),
//! their cached thumbnail pictures, and the file actions the page offers. Nothing here deletes
//! a design, and no action replaces an existing file.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The most designs the list keeps.
pub const MAX_RECENT: usize = 60;

/// A folder that replaces the settings folder (tests and screenshot runs, which must never
/// touch the user's own list). Set once, before the app starts.
static DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

pub fn set_dir_override(dir: PathBuf) {
    let _ = DIR_OVERRIDE.set(dir);
}

/// The folder holding recent.json and the thumbs folder.
pub fn data_dir() -> Option<PathBuf> {
    if let Some(d) = DIR_OVERRIDE.get() {
        return Some(d.clone());
    }
    if let Some(d) = std::env::var_os("CONSTRUCT_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    crate::workspace::UiSettings::path().and_then(|p| p.parent().map(Path::to_path_buf))
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Recent {
    pub path: PathBuf,
    /// The design's own name (from inside the file) when it was last opened or saved.
    pub name: String,
    /// When it was last opened or saved (seconds since 1970).
    pub used: u64,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RecentList {
    pub items: Vec<Recent>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A full path without Windows' `\\?\` prefix (which `canonicalize` adds and Explorer and
/// people do not expect).
pub fn full_path(p: &Path) -> PathBuf {
    strip_verbatim(&p.canonicalize().unwrap_or_else(|_| p.to_path_buf()))
}

fn strip_verbatim(c: &Path) -> PathBuf {
    let s = c.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        c.to_path_buf()
    }
}

/// The same file, however its path was written (case and separators on Windows).
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => {
            let n = |p: &Path| p.to_string_lossy().replace('\\', "/").to_lowercase();
            if cfg!(windows) { n(a) == n(b) } else { a == b }
        }
    }
}

impl RecentList {
    pub fn load(dir: &Path) -> RecentList {
        let mut l: RecentList = std::fs::read(dir.join("recent.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        for r in &mut l.items {
            r.path = strip_verbatim(&r.path);
        }
        l
    }

    /// Writes the list (write then rename, so a crash never leaves half a file).
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let p = dir.join("recent.json");
        let tmp = dir.join("recent.json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
    }

    /// Puts a design at the front (opened or saved just now), keeping the list short.
    pub fn touch(&mut self, path: &Path, name: &str) {
        let path = full_path(path);
        self.items.retain(|r| !same_file(&r.path, &path));
        self.items.insert(0, Recent { path, name: name.to_string(), used: now() });
        self.items.truncate(MAX_RECENT);
    }

    pub fn remove(&mut self, path: &Path) {
        self.items.retain(|r| !same_file(&r.path, path));
    }

    /// Follows a design to its new path, keeping its place in the list.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        for r in &mut self.items {
            if same_file(&r.path, from) || r.path == from {
                r.path = full_path(to);
            }
        }
    }
}

/// Where a design's thumbnail is cached: named by a hash of its path.
pub fn thumb_path(dir: &Path, design: &Path) -> PathBuf {
    let key = full_path(design).to_string_lossy().replace('\\', "/").to_lowercase();
    // FNV-1a: stable across runs and platforms
    let mut h: u64 = 0xcbf29ce484222325;
    for b in key.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    dir.join("thumbs").join(format!("{h:016x}.png"))
}

/// True when the cached thumbnail is at least as new as the design file.
pub fn thumb_fresh(thumb: &Path, design: &Path) -> bool {
    let m = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    match (m(thumb), m(design)) {
        (Some(t), Some(d)) => t >= d,
        _ => false,
    }
}

/// Writes a thumbnail PNG (write then rename).
pub fn write_thumb(dir: &Path, design: &Path, png: &[u8]) -> Result<PathBuf, String> {
    let p = thumb_path(dir, design);
    let parent = p.parent().ok_or("no thumbnail folder")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("png.tmp");
    std::fs::write(&tmp, png).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    Ok(p)
}

/// Characters a file name may not contain on Windows (kept everywhere, so designs move freely).
fn bad_name(name: &str) -> Option<String> {
    let t = name.trim();
    if t.is_empty() {
        return Some("the name is empty".into());
    }
    if t.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control()) {
        return Some("a name cannot contain < > : \" / \\ | ? *".into());
    }
    if t.ends_with('.') {
        return Some("a name cannot end with a dot".into());
    }
    let upper = t.to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    if matches!(stem, "CON" | "PRN" | "AUX" | "NUL") || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit()) {
        return Some(format!("{t} is reserved by Windows"));
    }
    None
}

/// Copies a design next to itself as "NAME copy.construct" (then "NAME copy 2", ...),
/// never replacing a file. Returns the new path.
pub fn duplicate(path: &Path) -> Result<PathBuf, String> {
    if !path.is_file() {
        return Err(format!("{} no longer exists", path.display()));
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "design".into());
    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| "construct".into());
    for k in 1..1000 {
        let name = if k == 1 { format!("{stem} copy.{ext}") } else { format!("{stem} copy {k}.{ext}") };
        let to = dir.join(name);
        // create_new: fails if something appeared there meanwhile, so nothing is replaced
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
            Ok(mut out) => {
                let mut src = std::fs::File::open(path).map_err(|e| e.to_string())?;
                if let Err(e) = std::io::copy(&mut src, &mut out).and_then(|_| out.sync_all()) {
                    drop(out);
                    let _ = std::fs::remove_file(&to);
                    return Err(e.to_string());
                }
                return Ok(to);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("too many copies already".into())
}

/// Renames a design's file to `new_name` (no folder; ".construct" added when missing) in the
/// same folder. Refuses a name that is taken or not allowed. Returns the new path.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    if let Some(e) = bad_name(new_name) {
        return Err(e);
    }
    if !path.is_file() {
        return Err(format!("{} no longer exists", path.display()));
    }
    let mut name = new_name.trim().to_string();
    if !name.to_lowercase().ends_with(".construct") {
        name.push_str(".construct");
    }
    let to = path.parent().unwrap_or(Path::new(".")).join(&name);
    if to == path {
        return Ok(to);
    }
    // a different file already there (a change of letter case alone is the same file on Windows)
    if to.exists() && !same_file(&to, path) {
        return Err(format!("{name} already exists in that folder"));
    }
    std::fs::rename(path, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

/// Shows a design in the system's file manager (its folder, with it selected on Windows).
pub fn reveal(path: &Path) -> Result<(), String> {
    if cfg!(test) {
        return Err("no test opens a window".into());
    }
    #[cfg(windows)]
    {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(path.as_os_str());
        std::process::Command::new("explorer").arg(arg).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let dir = path.parent().unwrap_or(Path::new("."));
        let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        std::process::Command::new(opener).arg(dir).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// "2 minutes ago", "3 days ago", or the date.
pub fn when(used: u64) -> String {
    let d = now().saturating_sub(used);
    match d {
        0..=59 => "just now".into(),
        60..=3599 => plural(d / 60, "minute"),
        3600..=86_399 => plural(d / 3600, "hour"),
        86_400..=2_591_999 => plural(d / 86_400, "day"),
        _ => {
            // a civil date from days since 1970 (Howard Hinnant's algorithm)
            let z = (used / 86_400) as i64 + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
            format!("{year}-{month:02}-{day:02}")
        }
    }
}

fn plural(n: u64, unit: &str) -> String {
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("construct-home-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The list: newest first, one entry per file however its path is written, capped,
    /// saved and loaded back, entries removed and followed through a rename.
    #[test]
    fn recent_list_orders_dedupes_caps_and_round_trips() {
        let d = tmp("list");
        let (a, b) = (d.join("a.construct"), d.join("b.construct"));
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&b, b"y").unwrap();
        let mut l = RecentList::default();
        l.touch(&a, "A");
        l.touch(&b, "B");
        l.touch(&d.join(".").join("a.construct"), "A2");
        assert_eq!(l.items.len(), 2);
        assert_eq!(l.items[0].name, "A2");
        // stored without Windows' verbatim prefix
        assert!(!l.items[0].path.to_string_lossy().starts_with(r"\\?\"), "{:?}", l.items[0].path);
        assert!(l.items[0].path.is_absolute());
        assert!(same_file(&l.items[0].path, &a));
        l.save(&d).unwrap();
        assert_eq!(RecentList::load(&d), l);
        l.remove(&b);
        assert_eq!(l.items.len(), 1);
        let c = d.join("c.construct");
        l.renamed(&l.items[0].path.clone(), &c);
        assert_eq!(l.items[0].path, full_path(&c));
        // a list written with verbatim paths reads back without them
        let raw = format!("{{\"items\":[{{\"path\":{:?},\"name\":\"v\",\"used\":1}}]}}", format!(r"\\?\{}", a.display()));
        std::fs::write(d.join("recent.json"), raw).unwrap();
        assert_eq!(RecentList::load(&d).items[0].path, a);
        for k in 0..(MAX_RECENT + 5) {
            l.touch(&d.join(format!("n{k}.construct")), "n");
        }
        assert_eq!(l.items.len(), MAX_RECENT);
        // a missing or broken list reads as empty
        std::fs::write(d.join("recent.json"), b"not json").unwrap();
        assert!(RecentList::load(&d).items.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Duplicate never replaces a file; rename refuses taken and bad names and keeps the
    /// folder; thumbnails are cached per design and go stale when the design changes.
    #[test]
    fn file_actions_never_overwrite() {
        let d = tmp("files");
        let a = d.join("Part.construct");
        std::fs::write(&a, b"design").unwrap();
        let c1 = duplicate(&a).unwrap();
        assert_eq!(c1.file_name().unwrap(), "Part copy.construct");
        let c2 = duplicate(&a).unwrap();
        assert_eq!(c2.file_name().unwrap(), "Part copy 2.construct");
        assert_eq!(std::fs::read(&c2).unwrap(), b"design");
        assert!(duplicate(&d.join("missing.construct")).is_err());

        // rename: taken, bad and reserved names are refused and nothing moves
        assert!(rename(&c1, "Part copy 2").unwrap_err().contains("already exists"));
        for bad in ["", "  ", "a/b", "x:y", "what?", "CON", "com1", "end."] {
            assert!(rename(&c1, bad).is_err(), "{bad:?}");
        }
        assert!(c1.is_file());
        let r = rename(&c1, "Bracket v2").unwrap();
        assert_eq!(r, d.join("Bracket v2.construct"));
        assert!(r.is_file() && !c1.exists());
        assert_eq!(rename(&r, "Bracket v2.construct").unwrap(), r);

        // thumbnails
        let t = thumb_path(&d, &a);
        assert_eq!(t, thumb_path(&d, &d.join(".").join("Part.construct")));
        assert_ne!(t, thumb_path(&d, &r));
        assert!(!thumb_fresh(&t, &a));
        write_thumb(&d, &a, b"png").unwrap();
        assert!(thumb_fresh(&t, &a));
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(&a, b"changed").unwrap();
        assert!(!thumb_fresh(&t, &a));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn when_reads_naturally() {
        let n = now();
        assert_eq!(when(n), "just now");
        assert_eq!(when(n - 120), "2 minutes ago");
        assert_eq!(when(n - 3600), "1 hour ago");
        assert_eq!(when(n - 3 * 86_400), "3 days ago");
        assert_eq!(when(0), "1970-01-01");
        assert_eq!(when(1_700_000_000), "2023-11-14");
    }
}
