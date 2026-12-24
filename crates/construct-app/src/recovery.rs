//! Copies of unsaved work, for after a crash.
//!
//! Every running app has one of its own, beside a lock file it holds: the system lets go of the
//! lock however the app ends, so a copy whose lock is free was left behind.
use construct_model::Document;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

const KIND: &str = "construct";

pub struct Copies {
    dir: Option<PathBuf>,
    /// Where versions before this one put them, without a lock.
    old: PathBuf,
    own: Option<(PathBuf, File)>,
}

/// A copy that nobody is working on any more.
pub struct Left {
    pub at: PathBuf,
    /// The design's name, or why it cannot be read.
    pub name: Result<String, String>,
    /// When it was written (seconds since 1970).
    pub time: u64,
    /// The file the design was open from.
    pub of: Option<PathBuf>,
    /// None for one of an earlier version, which cannot be told from one still in use.
    lock: Option<File>,
}

fn lock_of(copy: &Path) -> PathBuf {
    copy.with_extension("lock")
}

/// The lock of a copy, unless it is held.
fn hold(copy: &Path) -> Option<File> {
    let f = File::options().read(true).write(true).create(true).truncate(false).open(lock_of(copy)).ok()?;
    f.try_lock().is_ok().then_some(f)
}

fn remove(copy: &Path, mut lock: Option<File>) {
    let _ = std::fs::remove_file(copy);
    let _ = std::fs::remove_file(copy.with_extension(format!("{KIND}.bak")));
    if lock.take().is_some() {
        let _ = std::fs::remove_file(lock_of(copy));
    }
}

impl Copies {
    pub fn new(dir: Option<PathBuf>, old: PathBuf) -> Copies {
        Copies { dir, old, own: None }
    }

    /// Writes the design over the copy before.
    pub fn write(&mut self, doc: &Document, of: Option<&Path>) -> Result<(), String> {
        let dir = self.dir.as_ref().ok_or("no settings folder")?;
        if self.own.is_none() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            let at = dir.join(format!("{time}-{}.{KIND}", std::process::id()));
            let lock = hold(&at).ok_or_else(|| format!("{} cannot be written", lock_of(&at).display()))?;
            self.own = Some((at, lock));
        }
        let Some((at, lock)) = &mut self.own else { return Ok(()) };
        let note = of.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        lock.set_len(0).and_then(|_| lock.rewind()).and_then(|_| lock.write_all(note.as_bytes())).map_err(|e| e.to_string())?;
        construct_io::save_fresh(doc, at).map(|_| ()).map_err(|e| e.to_string())
    }

    /// The work is saved, or not wanted: its copy goes.
    pub fn forget(&mut self) {
        if let Some((at, lock)) = self.own.take() {
            remove(&at, Some(lock));
        }
    }

    /// Goes on with a copy that was left, as the one of this app. One of an earlier version is
    /// given back: it stays where it is.
    pub fn take_over(&mut self, mut l: Left) -> Option<Left> {
        self.forget();
        let Some(lock) = l.lock.take() else { return Some(l) };
        self.own = Some((l.at, lock));
        None
    }

    /// What was left behind, newest first.
    pub fn left(&self) -> Vec<Left> {
        let files = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == KIND)).collect::<Vec<_>>();
        let of_now = self.dir.iter().flat_map(|d| files(d)).filter_map(|at| hold(&at).map(|l| (at, Some(l))));
        let mut all: Vec<Left> = of_now
            .chain(files(&self.old).into_iter().map(|at| (at, None)))
            .map(|(at, mut lock)| {
                let mut of = String::new();
                if let Some(l) = &mut lock {
                    let _ = l.read_to_string(&mut of);
                }
                let time = std::fs::metadata(&at).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                // whatever is wrong with a copy, the app has to start
                let name = std::panic::catch_unwind(|| construct_io::load(&at)).map_err(|_| "it cannot be read".to_string()).and_then(|r| r.map(|d| d.meta.name).map_err(|e| e.to_string()));
                Left { name, time, of: (!of.is_empty()).then(|| of.into()), at, lock }
            })
            .collect();
        all.sort_by_key(|l| std::cmp::Reverse(l.time));
        all
    }

    pub fn delete(l: Left) {
        remove(&l.at, l.lock);
    }
}
