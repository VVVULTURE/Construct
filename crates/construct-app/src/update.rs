//! Looks for a newer version among the project's releases on GitHub, and fetches it when the user says so.
//!
//! Nothing is fetched and nothing is started without a click. What is fetched has to come from the project's own releases,
//! and its bytes have to match the checksum GitHub gives for the file; else it is deleted.
use crate::app::App;
use eframe::egui::{self, RichText};
use sha2::Digest;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const LATEST: &str = "https://api.github.com/repos/VVVULTURE/Construct/releases/latest";
const FILES: &str = "https://github.com/VVVULTURE/Construct/releases/download/";
pub const PAGE: &str = "https://github.com/VVVULTURE/Construct/releases";
/// No file of a release is near this.
const MOST: u64 = 1 << 30;

/// How this copy of Construct came to the computer: that kind of file is offered.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Setup,
    Zip,
    Deb,
    AppImage,
    Tar,
}

impl Kind {
    fn here() -> Kind {
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
        if cfg!(windows) {
            // (the uninstaller lies beside what the installer put there)
            if dir.join("unins000.exe").exists() { Kind::Setup } else { Kind::Zip }
        } else if std::env::var_os("APPIMAGE").is_some() {
            Kind::AppImage
        } else if dir == Path::new("/usr/bin") {
            Kind::Deb
        } else {
            Kind::Tar
        }
    }

    fn file(self, version: &str) -> String {
        match self {
            Kind::Setup => format!("Construct-{version}-windows-x64-setup.exe"),
            Kind::Zip => format!("Construct-{version}-windows-x64-portable.zip"),
            Kind::Deb => format!("construct-cad_{version}_amd64.deb"),
            Kind::AppImage => format!("Construct-{version}-linux-x86_64.AppImage"),
            Kind::Tar => format!("Construct-{version}-linux-x86_64.tar.gz"),
        }
    }

    /// What to do with it once it is here.
    fn then(self) -> &'static str {
        match self {
            Kind::Setup => "Install now closes Construct and starts the installer. Your settings and designs stay.",
            Kind::Zip => "Close Construct, then unpack it over the folder you start it from.",
            Kind::Deb => "Install it with your package manager: sudo apt install ./ and the name of the file.",
            Kind::AppImage => "Make it executable, and start it in place of the one you have.",
            Kind::Tar => "Close Construct, then unpack it over the folder you start it from.",
        }
    }
}

/// A version that can be had.
#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    pub version: String,
    name: String,
    url: String,
    size: u64,
    sha: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Looking,
    Newest,
    Found(Release),
    Fetching(Release, u64),
    Here(Release, PathBuf),
    Failed(String),
}

#[derive(Default)]
pub struct Update {
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    /// Asked for by hand: then it also says that there is nothing newer, or why nobody knows.
    asked: bool,
    closed: bool,
}

/// The parts of a version, to compare two. None for anything but numbers and points.
fn parts(v: &str) -> Option<Vec<u64>> {
    v.split('.').map(|p| p.parse().ok()).collect()
}

fn newer(a: &str, than: &str) -> bool {
    matches!((parts(a), parts(than)), (Some(a), Some(b)) if a > b)
}

/// What GitHub says of the latest release: one to offer, if it is newer than `mine`.
fn read(json: &str, mine: &str, kind: Kind) -> Result<Option<Release>, String> {
    let odd = |what: &str| format!("the answer of GitHub is not understood ({what})");
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| odd("no JSON"))?;
    let version = v["tag_name"].as_str().and_then(|t| t.strip_prefix('v')).ok_or_else(|| odd("no version"))?;
    parts(version).ok_or_else(|| odd("the version"))?;
    if !newer(version, mine) {
        return Ok(None);
    }
    let name = kind.file(version);
    let file = v["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name.as_str()).ok_or_else(|| format!("version {version} is out, but it has no file for this computer yet"))?;
    let url = file["browser_download_url"].as_str().unwrap_or_default().to_string();
    if url != format!("{FILES}v{version}/{name}") {
        return Err(odd("the place of the file"));
    }
    let size = file["size"].as_u64().filter(|s| (1..=MOST).contains(s)).ok_or_else(|| odd("the size of the file"))?;
    let sha = file["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()));
    let sha = sha.ok_or_else(|| odd("no checksum"))?.to_lowercase();
    Ok(Some(Release { version: version.into(), name, url, size, sha }))
}

fn agent(only_https: bool) -> ureq::Agent {
    // (deprecated for having no key exchange that holds against quantum computers: what is read here is public, and the
    // other provider needs a C build of its own)
    #[allow(deprecated)]
    let safe = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(Arc::new(safe)).build();
    ureq::Agent::config_builder()
        .https_only(only_https)
        .tls_config(tls)
        .user_agent("Construct")
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .build()
        .into()
}

fn said(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(403 | 429) => "GitHub takes no more questions from here for a while".into(),
        ureq::Error::StatusCode(n) => format!("GitHub answered with error {n}"),
        e => format!("GitHub cannot be reached ({e})"),
    }
}

fn ask(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut r = agent.get(url).header("Accept", "application/vnd.github+json").call().map_err(said)?;
    r.body_mut().with_config().limit(4 << 20).read_to_string().map_err(said)
}

fn sum(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = sha2::Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// Fetches a file into a folder, beside whatever is there: no file is written over. None when it was stopped.
fn fetch(agent: &ureq::Agent, r: &Release, dir: &Path, stop: &AtomicBool, mut on: impl FnMut(u64)) -> Result<Option<PathBuf>, String> {
    let disk = |e: std::io::Error| format!("it cannot be saved in {}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(disk)?;
    let (stem, end) = r.name.split_at(r.name.rfind('.').unwrap_or(r.name.len()));
    let named = |n: u32| dir.join(if n == 0 { r.name.clone() } else { format!("{stem} ({n}){end}") });
    // fetched before
    if named(0).is_file() && sum(&named(0)).is_ok_and(|s| s == r.sha) {
        return Ok(Some(named(0)));
    }
    let part = dir.join(format!("{}.{}.part", r.name, std::process::id()));
    let mut out = std::fs::File::options().write(true).create_new(true).open(&part).map_err(disk)?;
    let mut run = || -> Result<bool, String> {
        let mut from = agent.get(&r.url).call().map_err(said)?.into_body().into_with_config().limit(r.size + 1).reader();
        let (mut h, mut got, mut buf) = (sha2::Sha256::new(), 0, vec![0; 1 << 16]);
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let n = from.read(&mut buf).map_err(|e| format!("the connection broke off ({e})"))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(disk)?;
            h.update(&buf[..n]);
            got += n as u64;
            on(got);
        }
        out.sync_all().map_err(disk)?;
        if got != r.size || hex(&h.finalize()) != r.sha {
            return Err("the file is not the one GitHub describes: it was deleted".into());
        }
        Ok(true)
    };
    let done = run();
    drop(out);
    let done = match done {
        Ok(true) => (0..100).map(named).find(|p| !p.exists()).ok_or_else(|| format!("{} is full of files of that name", dir.display())).and_then(|to| std::fs::rename(&part, &to).map_err(disk).map(|()| Some(to))),
        Ok(false) => Ok(None),
        Err(e) => Err(e),
    };
    if !matches!(done, Ok(Some(_))) {
        // (its own, unfinished)
        let _ = std::fs::remove_file(&part);
    }
    done
}

impl Update {
    /// Looks for a newer version, beside everything else. Whoever built it himself has no number to compare.
    fn look(&mut self, ctx: &egui::Context, asked: bool) {
        if matches!(self.now(), State::Looking | State::Fetching(..) | State::Here(..)) {
            (self.asked, self.closed) = (self.asked || asked, false);
            return;
        }
        (self.asked, self.closed) = (asked, false);
        let Some(mine) = construct_model::BUILD.map(|_| construct_model::version()) else {
            self.set(State::Failed("this copy was built from the source and has no number to compare".into()));
            return;
        };
        self.start(ctx, State::Looking, move |_, _| match ask(&agent(true), LATEST).and_then(|t| read(&t, &mine, Kind::here())) {
            Ok(Some(r)) => State::Found(r),
            Ok(None) => State::Newest,
            Err(e) => State::Failed(e),
        });
    }

    fn get(&mut self, ctx: &egui::Context, r: Release) {
        // (this was asked for: when it fails that is told)
        self.asked = true;
        let wake = ctx.clone();
        self.start(ctx, State::Fetching(r.clone(), 0), move |stop, state| {
            let Some(dir) = dirs::download_dir().or_else(dirs::home_dir) else { return State::Failed("there is no folder for downloads".into()) };
            let on = |got| {
                if !stop.load(Ordering::Relaxed) && let State::Fetching(_, n) = &mut *state.lock().unwrap_or_else(|e| e.into_inner()) {
                    *n = got;
                }
                wake.request_repaint_after(Duration::from_millis(100));
            };
            match fetch(&agent(true), &r, &dir, stop, on) {
                Ok(Some(p)) => State::Here(r, p),
                Ok(None) => State::Found(r),
                Err(e) => State::Failed(e),
            }
        });
    }

    /// Does something on a thread of its own. What was stopped has nothing to say any more.
    fn start(&mut self, ctx: &egui::Context, first: State, f: impl FnOnce(&AtomicBool, &Mutex<State>) -> State + Send + 'static) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.state = Arc::new(Mutex::new(first));
        let (stop, state, wake) = (self.stop.clone(), self.state.clone(), ctx.clone());
        let run = move || {
            let last = f(&stop, &state);
            if !stop.load(Ordering::Relaxed) {
                *state.lock().unwrap_or_else(|e| e.into_inner()) = last;
                wake.request_repaint();
            }
        };
        if std::thread::Builder::new().name("construct-update".into()).spawn(run).is_err() {
            self.set(State::Failed("no thread could be started".into()));
        }
    }

    pub(crate) fn now(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn set(&mut self, s: State) {
        self.stop.store(true, Ordering::Relaxed);
        self.state = Arc::new(Mutex::new(s));
    }
}

impl App {
    /// Looks for a newer version: at the start unless that is switched off, or asked for in the menu.
    pub(crate) fn look_for_update(&mut self, ctx: &egui::Context, asked: bool) {
        if asked || (self.ui_cfg.look_for_updates && construct_model::BUILD.is_some()) {
            self.update.look(ctx, asked);
        }
    }

    /// The small window that tells of a newer version. It is in nobody's way: nothing waits for an answer.
    pub(crate) fn update_window(&mut self, ctx: &egui::Context) {
        let (now, asked) = (self.update.now(), self.update.asked);
        let skipped = |r: &Release| !asked && self.ui_cfg.skip_version.as_ref() == Some(&r.version);
        let quiet = match &now {
            State::Idle => true,
            State::Looking | State::Newest | State::Failed(_) => !asked,
            State::Found(r) => skipped(r),
            _ => false,
        };
        if self.update.closed || quiet {
            return;
        }
        let mut marks = vec![];
        let mut act = None;
        let shown = egui::Window::new("Updates").title_bar(false).collapsible(false).resizable(false).anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -90.0]).show(ctx, |ui| {
            ui.set_width(340.0);
            let mut row = |ui: &mut egui::Ui, all: &[(&'static str, &str, &str)]| {
                ui.horizontal(|ui| {
                    for (key, label, tip) in all {
                        let r = ui.button(*label).on_hover_text(*tip);
                        marks.push((format!("update-{key}"), r.rect));
                        if r.clicked() {
                            act = Some(*key);
                        }
                    }
                });
            };
            match &now {
                State::Idle => {}
                State::Looking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Looking for a newer version…");
                    });
                    row(ui, &[("close", "Close", "")]);
                }
                State::Newest => {
                    ui.label(format!("Construct {} is the newest version.", construct_model::version()));
                    row(ui, &[("close", "Close", "")]);
                }
                State::Failed(e) => {
                    ui.label(format!("No update: {e}."));
                    row(ui, &[("close", "Close", ""), ("page", "Open the download page", PAGE)]);
                }
                State::Found(r) => {
                    ui.label(RichText::new(format!("Construct {} is out", r.version)).strong().size(16.0));
                    ui.label(format!("You have {}. Download {} into your Downloads folder?", construct_model::version(), megabytes(r.size)));
                    ui.add_space(4.0);
                    row(ui, &[("get", "Download", "Nothing is installed by this"), ("page", "What is new", "Opens its page on GitHub"), ("close", "Not now", "Asks again at the next start"), ("skip", "Skip it", "Says nothing until there is a version after this one")]);
                }
                State::Fetching(r, got) => {
                    ui.label(format!("Downloading Construct {}: {} of {}", r.version, megabytes(*got), megabytes(r.size)));
                    ui.add(egui::ProgressBar::new(*got as f32 / r.size as f32).desired_width(330.0));
                    row(ui, &[("stop", "Stop", "Deletes what has come so far")]);
                }
                State::Here(r, p) => {
                    ui.label(RichText::new(format!("Construct {} is downloaded", r.version)).strong().size(16.0));
                    ui.label(RichText::new(p.display().to_string()).weak().small());
                    ui.label(Kind::here().then());
                    ui.add_space(4.0);
                    let folder = ("folder", "Show in folder", "");
                    let close = ("close", "Later", "The file stays where it is");
                    match Kind::here() {
                        Kind::Setup => row(ui, &[("install", "Install now", "Asks first whether to save your work"), folder, close]),
                        _ => row(ui, &[folder, close]),
                    }
                }
            }
        });
        if shown.is_some() {
            self.mark_handles(marks);
        }
        match (act, now) {
            (Some("get"), State::Found(r)) => self.update.get(ctx, r),
            (Some("stop"), State::Fetching(r, _)) => self.update.set(State::Found(r)),
            (Some("skip"), State::Found(r)) => {
                self.ui_cfg.skip_version = Some(r.version);
                self.save_ui();
                self.update.closed = true;
            }
            (Some("page"), State::Found(r)) => ctx.open_url(egui::OpenUrl::new_tab(format!("{PAGE}/tag/v{}", r.version))),
            (Some("page"), _) => ctx.open_url(egui::OpenUrl::new_tab(PAGE)),
            (Some("folder"), State::Here(_, p)) => {
                if let Err(e) = crate::home::reveal(&p) {
                    self.error(format!("The folder could not be opened: {e}"));
                }
            }
            (Some("install"), State::Here(r, p)) => self.guard(move |a| a.install(&r, &p)),
            (Some("close"), _) => self.update.closed = true,
            _ => {}
        }
    }

    /// Starts the installer that was fetched, and closes the program for it.
    fn install(&mut self, r: &Release, p: &Path) {
        // it may have lain there for a while
        if !sum(p).is_ok_and(|s| s == r.sha) {
            self.update.set(State::Failed("the downloaded file has changed since: it was not started".into()));
            return;
        }
        match open_file(p) {
            Ok(()) => self.close_now(),
            Err(e) => self.error(format!("The installer could not be started: {e}")),
        }
    }
}

/// Opens a file as a double-click does: Windows asks then whether the installer may change the computer.
fn open_file(p: &Path) -> Result<(), String> {
    if cfg!(test) {
        return Err("no test starts a program".into());
    }
    std::process::Command::new("explorer").arg(p).spawn().map(|_| ()).map_err(|e| e.to_string())
}

fn megabytes(b: u64) -> String {
    format!("{:.1} MB", b as f64 / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::logic::Run;

    fn answer(version: &str, change: impl Fn(&mut serde_json::Value)) -> String {
        let files: Vec<_> = [Kind::Setup, Kind::Zip, Kind::Deb, Kind::AppImage, Kind::Tar]
            .map(|k| k.file(version))
            .iter()
            .map(|n| serde_json::json!({ "name": n, "size": 43433134, "digest": format!("sha256:{}", "ab".repeat(32)), "browser_download_url": format!("{FILES}v{version}/{n}") }))
            .collect();
        let mut v = serde_json::json!({ "tag_name": format!("v{version}"), "assets": files });
        change(&mut v);
        v.to_string()
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        for (a, b, yes) in [("0.1.0.246", "0.1.0.245", true), ("0.1.0.1000", "0.1.0.999", true), ("0.2.0.1", "0.1.0.999", true), ("0.1.0.245", "0.1.0.245", false), ("0.1.0.240", "0.1.0.245", false), ("0.1.0.9", "0.1.0.10", false), ("0.1.0.x", "0.1.0.1", false), ("", "0.1", false)] {
            assert_eq!(newer(a, b), yes, "{a} {b}");
        }
    }

    /// The file that fits how the program came here is offered, and only one of the project's own releases with a checksum.
    #[test]
    fn a_release_is_read_with_care() {
        for kind in [Kind::Setup, Kind::Zip, Kind::Deb, Kind::AppImage, Kind::Tar] {
            let r = read(&answer("0.1.0.250", |_| ()), "0.1.0.245", kind).unwrap().unwrap();
            assert_eq!((r.version.as_str(), r.name, r.size), ("0.1.0.250", kind.file("0.1.0.250"), 43433134));
        }
        for mine in ["0.1.0.250", "0.1.0.251"] {
            assert_eq!(read(&answer("0.1.0.250", |_| ()), mine, Kind::Setup), Ok(None));
        }
        type Change = fn(&mut serde_json::Value);
        let bad: [(Change, &str); 9] = [
            (|v| v["tag_name"] = "v0.1.0.250/../x".into(), "the version"),
            (|v| v["tag_name"] = serde_json::Value::Null, "no version"),
            (|v| v["assets"] = serde_json::json!([]), "no file for this computer"),
            (|v| v["assets"][0]["browser_download_url"] = "https://github.com/somebody/else/releases/download/v0.1.0.250/x.exe".into(), "the place"),
            (|v| v["assets"][0]["browser_download_url"] = "http://github.com/VVVULTURE/Construct/releases/download/v0.1.0.250/Construct-0.1.0.250-windows-x64-setup.exe".into(), "the place"),
            (|v| v["assets"][0]["digest"] = serde_json::Value::Null, "no checksum"),
            (|v| v["assets"][0]["digest"] = "sha256:12".into(), "no checksum"),
            (|v| v["assets"][0]["size"] = 0.into(), "the size"),
            (|v| v["assets"][0]["size"] = (MOST + 1).into(), "the size"),
        ];
        for (change, why) in bad {
            let e = read(&answer("0.1.0.250", change), "0.1.0.245", Kind::Setup).unwrap_err();
            assert!(e.contains(why), "{e}, not {why}");
        }
        assert!(read("<html>", "0.1.0.245", Kind::Setup).is_err());
    }

    /// Answers each connection with the next of these, and ends.
    fn serve(all: Vec<(&'static str, Vec<u8>)>) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/file", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for (head, body) in all {
                let (mut s, _) = l.accept().unwrap();
                let mut asked = vec![];
                while !asked.ends_with(b"\r\n\r\n") {
                    let mut b = [0];
                    if s.read(&mut b).unwrap_or(0) == 0 { break }
                    asked.push(b[0]);
                }
                let _ = s.write_all(format!("HTTP/1.1 {head}\r\nConnection: close\r\n\r\n").as_bytes());
                let _ = s.write_all(&body);
            }
        });
        at
    }

    #[test]
    fn a_file_is_fetched_whole_or_not_at_all() {
        let dir = std::env::temp_dir().join(format!("construct-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: Vec<u8> = (0..300_000u32).flat_map(|n| n.to_le_bytes()).collect();
        let good = Release { version: "0.1.0.250".into(), name: "Construct-x.exe".into(), url: String::new(), size: bytes.len() as u64, sha: hex(&sha2::Sha256::digest(&bytes)) };
        let left = || { let mut n: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect(); n.sort(); n };
        let get = |r: &Release, stop: bool| fetch(&agent(false), r, &dir, &AtomicBool::new(stop), |_| ());
        // another file, a cut one, one that is too long, no file, and nobody there
        let (mut other, mut long) = (bytes.clone(), bytes.clone());
        other[1000] ^= 1;
        long.push(0);
        for (head, body, why) in [("200 OK", other, "not the one"), ("200 OK", bytes[..5000].to_vec(), "not the one"), ("200 OK", long, "not the one"), ("404 Not Found", vec![], "error 404")] {
            let e = get(&Release { url: serve(vec![(head, body)]), ..good.clone() }, false).unwrap_err();
            assert!(e.contains(why) || e.contains("broke off"), "{e}");
            assert_eq!(left(), Vec::<String>::new());
        }
        assert!(get(&Release { url: "http://127.0.0.1:1/".into(), ..good.clone() }, false).unwrap_err().contains("cannot be reached"));
        assert_eq!(get(&Release { url: serve(vec![("200 OK", bytes.clone())]), ..good.clone() }, true), Ok(None));
        assert_eq!(left(), Vec::<String>::new());
        // a file of that name is somebody's: it stays
        std::fs::write(dir.join(&good.name), b"mine").unwrap();
        let p = get(&Release { url: serve(vec![("200 OK", bytes.clone())]), ..good.clone() }, false).unwrap().unwrap();
        assert_eq!((left(), std::fs::read(dir.join(&good.name)).unwrap()), (vec!["Construct-x (1).exe".to_string(), good.name.clone()], b"mine".to_vec()));
        assert_eq!(std::fs::read(&p).unwrap(), bytes);
        // the right one is there already: nobody is asked
        std::fs::write(dir.join(&good.name), &bytes).unwrap();
        assert_eq!(get(&good, false), Ok(Some(dir.join(&good.name))));
        std::fs::remove_dir_all(&dir).unwrap();
        // the program itself takes nothing that is not encrypted
        assert!(ask(&agent(true), &serve(vec![("200 OK", b"{}".to_vec())])).is_err());
    }

    /// Nothing is said at the start when there is nothing to say; a newer version is told, put off, skipped for good; and
    /// what is downloaded stays offered when another design is opened.
    #[test]
    fn a_newer_version_is_offered_by_clicks() {
        let mut r = Run::new();
        let new = read(&answer("0.1.0.250", |_| ()), "0.1.0.245", Kind::here()).unwrap().unwrap();
        let shown = |r: &mut Run| { r.a.handle_rects.retain(|k, _| !k.starts_with("update-")); (0..4).for_each(|_| r.frame(vec![])); let mut k: Vec<String> = r.a.handle_rects.keys().filter_map(|k| k.strip_prefix("update-").map(String::from)).collect(); k.sort(); k };
        assert_eq!(shown(&mut r), Vec::<String>::new());
        for quiet in [State::Looking, State::Newest, State::Failed("offline".into())] {
            r.a.update.set(quiet.clone());
            r.a.update.asked = false;
            assert_eq!(shown(&mut r), Vec::<String>::new());
            r.a.update.asked = true;
            assert!(shown(&mut r).contains(&"close".to_string()), "{quiet:?}");
        }
        r.a.update.asked = false;
        r.a.update.set(State::Found(new.clone()));
        assert_eq!(shown(&mut r), ["close", "get", "page", "skip"]);
        r.click("update-close");
        assert_eq!(shown(&mut r), Vec::<String>::new());
        r.a.update.closed = false;
        shown(&mut r);
        r.click("update-skip");
        r.a.update.closed = false;
        assert_eq!((shown(&mut r), r.a.ui_cfg.skip_version.as_deref()), (vec![], Some("0.1.0.250")));
        // but whoever asks is told, and the one after it is told anyway
        r.a.update.asked = true;
        assert!(shown(&mut r).contains(&"get".to_string()));
        r.a.update.asked = false;
        r.a.update.set(State::Found(Release { version: "0.1.0.251".into(), ..new.clone() }));
        assert!(shown(&mut r).contains(&"get".to_string()));
        r.a.update.set(State::Fetching(new.clone(), 1000));
        assert_eq!(shown(&mut r), ["stop"]);
        r.click("update-stop");
        assert_eq!(r.a.update.now(), State::Found(new.clone()));
        r.a.update.set(State::Here(new.clone(), "nowhere".into()));
        r.a.start_design();
        assert!(shown(&mut r).contains(&"folder".to_string()));
        // a file that is not what was fetched is not started
        r.a.install(&new, Path::new("nowhere"));
        assert!(matches!(r.a.update.now(), State::Failed(e) if e.contains("has changed")) && !r.a.allow_close);
    }
}
