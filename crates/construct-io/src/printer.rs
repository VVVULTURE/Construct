//! Sending a sliced program to a printer on the network: OctoPrint, Moonraker (Klipper) and
//! PrusaLink, each by the interface its makers describe. Plain HTTP, as these programs answer on a
//! home network; nothing is sent that was not asked for, no file there is replaced without a word,
//! and a print is only started where that is asked for.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrinterKind {
    #[default]
    OctoPrint,
    /// Klipper with Mainsail or Fluidd.
    Moonraker,
    PrusaLink,
}

impl PrinterKind {
    pub const ALL: [PrinterKind; 3] = [PrinterKind::OctoPrint, PrinterKind::Moonraker, PrinterKind::PrusaLink];

    pub fn label(self) -> &'static str {
        match self {
            PrinterKind::OctoPrint => "OctoPrint",
            PrinterKind::Moonraker => "Klipper (Moonraker)",
            PrinterKind::PrusaLink => "PrusaLink",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Printer {
    pub name: String,
    pub kind: PrinterKind,
    /// `octopi.local`, `192.168.1.20:7125`, `http://host/base`.
    pub address: String,
    /// Empty where it asks for none.
    pub key: String,
}

/// Why it was not sent.
#[derive(Debug, Clone, PartialEq)]
pub enum NotSent {
    /// There is a file of that name on it.
    Exists,
    Stopped,
    Other(String),
}

impl std::fmt::Display for NotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            NotSent::Exists => f.write_str("there is a file of that name on the printer already"),
            NotSent::Stopped => f.write_str("stopped"),
            NotSent::Other(t) => f.write_str(t),
        }
    }
}

fn other<T>(t: impl Into<String>) -> Result<T, NotSent> {
    Err(NotSent::Other(t.into()))
}

/// Where it answers: the host with its port, and what comes before every path.
struct Place {
    host: String,
    port: u16,
    base: String,
}

fn place(address: &str) -> Result<Place, NotSent> {
    let a = address.trim();
    if a.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) {
        return other("this needs an address that begins with http://, not https://: Construct talks to printers on your own network");
    }
    let a = if a.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) { &a[7..] } else { a };
    let (at, base) = a.split_once('/').map_or((a, ""), |(h, b)| (h, b));
    let wrong = || NotSent::Other(format!("'{address}' is no address: it is like octopi.local or 192.168.1.20:7125"));
    let ok = |c: char| c.is_ascii_graphic();
    // an address in brackets has colons of its own
    let (host, port) = match at.rsplit_once(':') {
        Some((h, p)) if !p.contains(']') => (h, p.parse().map_err(|_| wrong())?),
        _ => (at, 80),
    };
    if host.is_empty() || !host.chars().all(ok) || host.contains(['@', '?', '#']) || !base.chars().all(ok) || base.contains(['?', '#']) {
        return Err(wrong());
    }
    let base = base.trim_matches('/');
    Ok(Place { host: host.into(), port, base: if base.is_empty() { String::new() } else { format!("/{base}") } })
}

struct Answer {
    status: u16,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_default()
    }

    /// What went wrong, in its own words if it has some.
    fn why(&self, p: &Printer) -> String {
        let j = self.json();
        let own = [&j["error"]["message"], &j["error"], &j["message"], &j["text"]].iter().find_map(|v| v.as_str()).map(|s| s.chars().take(300).collect::<String>());
        let what = match self.status {
            401 | 403 if p.key.is_empty() => "it wants an API key".into(),
            401 | 403 => "it did not take the API key".into(),
            404 => format!("there is no {} at this address", p.kind.label()),
            409 => "it is busy, or not ready to print".into(),
            413 => "the file is too large for it".into(),
            415 => "it takes no G-code files".into(),
            507 => "it has no room left".into(),
            300..=399 => "it sends elsewhere, perhaps to https, which Construct does not speak".into(),
            n => format!("it answered with error {n}"),
        };
        own.filter(|o| !o.is_empty()).map_or(what.clone(), |o| format!("{what} (\"{o}\")"))
    }
}

/// So long nothing may come or go.
const PATIENCE: Duration = Duration::from_secs(60);

fn ask(p: &Printer, method: &str, path: &str, more: &[(&str, String)], body: &[&[u8]], sent: &AtomicUsize, stop: &AtomicBool) -> Result<Answer, NotSent> {
    let at = place(&p.address)?;
    if !p.key.chars().all(|c| c.is_ascii_graphic()) {
        return other("the API key has a character in it that no key has");
    }
    let name = if p.name.is_empty() { &p.address } else { &p.name };
    let gone = |e: std::io::Error| NotSent::Other(format!("{name}: the connection broke: {e}"));
    let bare = at.host.trim_start_matches('[').trim_end_matches(']');
    let all: Vec<_> = (bare, at.port).to_socket_addrs().map_err(|_| NotSent::Other(format!("nothing on the network is called {}", at.host)))?.collect();
    let mut line = None;
    for a in &all {
        if stop.load(Relaxed) {
            return Err(NotSent::Stopped);
        }
        line = TcpStream::connect_timeout(a, Duration::from_secs(5)).ok();
        if line.is_some() {
            break;
        }
    }
    let Some(mut line) = line else { return other(format!("{name} does not answer at {}:{}: is it on, and on this network?", at.host, at.port)) };
    line.set_write_timeout(Some(PATIENCE)).map_err(gone)?;
    line.set_read_timeout(Some(Duration::from_millis(200))).map_err(gone)?;
    let long: usize = body.iter().map(|b| b.len()).sum();
    let host = if at.port == 80 { at.host.clone() } else { format!("{}:{}", at.host, at.port) };
    let mut head = format!("{method} {}{path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Construct/{}\r\nAccept: application/json\r\nConnection: close\r\n", at.base, env!("CARGO_PKG_VERSION"));
    if !p.key.is_empty() {
        head += &format!("X-Api-Key: {}\r\n", p.key);
    }
    for (k, v) in more {
        head += &format!("{k}: {v}\r\n");
    }
    if method != "GET" {
        head += &format!("Content-Length: {long}\r\n");
    }
    head += "\r\n";
    line.write_all(head.as_bytes()).map_err(gone)?;
    let mut broke = None;
    'all: for part in body {
        for piece in part.chunks(1 << 16) {
            if stop.load(Relaxed) {
                return Err(NotSent::Stopped);
            }
            if let Err(e) = line.write_all(piece) {
                // it may have said why before it hung up
                broke = Some(e);
                break 'all;
            }
            sent.fetch_add(piece.len(), Relaxed);
        }
    }
    let _ = line.flush();
    let mut got = Vec::new();
    let mut last = Instant::now();
    let mut buf = [0u8; 8192];
    let answer = loop {
        if stop.load(Relaxed) {
            return Err(NotSent::Stopped);
        }
        match line.read(&mut buf) {
            Ok(0) => break whole(&got, true),
            Ok(n) => {
                got.extend_from_slice(&buf[..n]);
                last = Instant::now();
                if let Some(a) = whole(&got, false) {
                    break Some(a);
                }
                if got.len() > 8 << 20 {
                    return other(format!("{name} answers without end"));
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {
                if last.elapsed() > PATIENCE {
                    return other(format!("{name} took the request and says nothing"));
                }
            }
            Err(e) => match whole(&got, true) {
                Some(a) => break Some(a),
                None => return Err(gone(broke.take().unwrap_or(e))),
            },
        }
    };
    match (answer, broke) {
        (Some(a), _) => Ok(a),
        (None, Some(e)) => Err(gone(e)),
        (None, None) => other(format!("what answers at {}:{} is no web server", at.host, at.port)),
    }
}

/// An answer once it is there as a whole; at the `end` with what there is.
fn whole(got: &[u8], end: bool) -> Option<Answer> {
    let cut = got.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&got[..cut]).into_owned();
    let rest = &got[cut + 4..];
    let mut lines = head.lines();
    let first = lines.next()?;
    if !first.starts_with("HTTP/1.") {
        return None;
    }
    let status: u16 = first.split_whitespace().nth(1)?.parse().ok()?;
    // (that it may go on, before the answer itself)
    if (100..200).contains(&status) {
        return whole(rest, end);
    }
    let field = |name: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string());
    let body = if status == 204 || status == 304 {
        vec![]
    } else if field("Transfer-Encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        match unchunked(rest) {
            Some(b) => b,
            None if end => vec![],
            None => return None,
        }
    } else if let Some(n) = field("Content-Length").and_then(|v| v.parse::<usize>().ok()) {
        if rest.len() < n && !end {
            return None;
        }
        rest[..n.min(rest.len())].to_vec()
    } else if end {
        rest.to_vec()
    } else {
        return None;
    };
    Some(Answer { status, body })
}

fn unchunked(mut rest: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let cut = rest.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(&rest[..cut]).ok()?.split(';').next()?.trim();
        let n = usize::from_str_radix(size, 16).ok()?;
        rest = &rest[cut + 2..];
        if n == 0 {
            return Some(out);
        }
        out.extend_from_slice(rest.get(..n)?);
        rest = rest.get(n.checked_add(2)?..)?;
    }
}

/// A name every one of them takes, that ends in `.gcode`.
pub fn file_name(design: &str) -> String {
    let clean: String = design.chars().map(|c| if c.is_ascii_alphanumeric() || "-_".contains(c) { c } else { '_' }).take(60).collect();
    let clean = clean.trim_matches('_');
    format!("{}.gcode", if clean.is_empty() { "design" } else { clean })
}

fn get(p: &Printer, path: &str, stop: &AtomicBool) -> Result<Answer, NotSent> {
    ask(p, "GET", path, &[], &[], &AtomicUsize::new(0), stop)
}

/// Asks who is there, without changing anything: its name and version.
pub fn hello(p: &Printer, stop: &AtomicBool) -> Result<String, NotSent> {
    let a = get(p, match p.kind { PrinterKind::Moonraker => "/server/info", _ => "/api/version" }, stop)?;
    if a.status != 200 {
        return other(a.why(p));
    }
    let j = a.json();
    let text = |v: &serde_json::Value| v.as_str().map(|s| s.chars().take(100).collect::<String>());
    match p.kind {
        PrinterKind::Moonraker => match (text(&j["result"]["moonraker_version"]), text(&j["result"]["klippy_state"])) {
            (None, None) => other("what answers there is not Moonraker"),
            (v, state) => Ok(format!("Moonraker {}, printer: {}", v.unwrap_or_default(), state.unwrap_or_else(|| "unknown".into()))),
        },
        _ => text(&j["text"]).map_or_else(|| other(format!("what answers there is not {}", p.kind.label())), Ok),
    }
}

/// Where PrusaLink keeps files: the first storage that is there and can be written.
fn storage(p: &Printer, stop: &AtomicBool) -> Result<String, NotSent> {
    let a = get(p, "/api/v1/storage", stop)?;
    if a.status != 200 {
        return other(a.why(p));
    }
    let j = a.json();
    let all = j["storage_list"].as_array().cloned().unwrap_or_default();
    // (one version says "ro" for "read_only")
    let fit = all.iter().find(|s| s["available"].as_bool() != Some(false) && s["read_only"].as_bool() != Some(true) && s["ro"].as_bool() != Some(true));
    match fit.and_then(|s| s["path"].as_str()) {
        Some(s) if s.chars().all(|c| c.is_ascii_alphanumeric() || "/_-".contains(c)) => Ok(format!("/{}", s.trim_matches('/'))),
        _ => other("it has no storage that could take a file: is there a drive in it?"),
    }
}

/// Sends a program under a name from [`file_name`]; `start`: and prints it. `sent` counts what has
/// gone. Says what the printer made of it.
pub fn send(p: &Printer, name: &str, gcode: &[u8], start: bool, replace: bool, sent: &AtomicUsize, stop: &AtomicBool) -> Result<String, NotSent> {
    if name != file_name(name.trim_end_matches(".gcode")) {
        return other(format!("'{name}' is no name for a file there"));
    }
    if gcode.is_empty() {
        return other("there is nothing to send");
    }
    let done = |started: bool| match (start, started) {
        (true, true) => format!("{name} is printing"),
        (true, false) => format!("{name} is on the printer, but it did not start: start it there"),
        _ => format!("{name} is on the printer"),
    };
    if p.kind == PrinterKind::PrusaLink {
        let to = format!("/api/v1/files{}/{name}", storage(p, stop)?);
        let mut more = vec![("Content-Type", "text/x.gcode".to_string())];
        if replace {
            more.push(("Overwrite", "?1".into()));
        }
        // (left out where it is not wanted: some versions take any value of it for a yes)
        if start {
            more.push(("Print-After-Upload", "?1".into()));
        }
        let a = ask(p, "PUT", &to, &more, &[gcode], sent, stop)?;
        return match a.status {
            200 | 201 | 204 => Ok(done(start)),
            409 if !replace && get(p, &to, stop).is_ok_and(|a| a.status == 200) => Err(NotSent::Exists),
            _ => other(a.why(p)),
        };
    }
    let octo = p.kind == PrinterKind::OctoPrint;
    if !replace {
        let a = get(p, &if octo { format!("/api/files/local/{name}") } else { "/server/files/list?root=gcodes".into() }, stop)?;
        match a.status {
            200 if octo => return Err(NotSent::Exists),
            // (its description of a single file can be missing though the file is there)
            200 => match a.json()["result"].as_array() {
                Some(all) if all.iter().any(|f| f["path"].as_str() == Some(name)) => return Err(NotSent::Exists),
                Some(_) => {}
                None => return other("what answers there is not Moonraker"),
            },
            // no such file, as it should be
            404 if octo => {}
            _ => return other(a.why(p)),
        }
    }
    let line = "----ConstructPrint7d1f0a5c94be";
    if gcode.windows(line.len()).any(|w| w == line.as_bytes()) {
        return other("the program holds the line that would mark its end");
    }
    let mut head = String::new();
    // before the file, so that it is known when the file has come
    if start {
        head += &format!("--{line}\r\nContent-Disposition: form-data; name=\"print\"\r\n\r\ntrue\r\n");
    }
    head += &format!("--{line}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n");
    let tail = format!("\r\n--{line}--\r\n");
    let a = ask(p, "POST", if octo { "/api/files/local" } else { "/server/files/upload" }, &[("Content-Type", format!("multipart/form-data; boundary={line}"))], &[head.as_bytes(), gcode, tail.as_bytes()], sent, stop)?;
    if !(200..300).contains(&a.status) {
        return other(a.why(p));
    }
    let j = a.json();
    let started = if octo { j["effectivePrint"].as_bool().unwrap_or(start) } else { j["print_started"].as_bool().or(j["result"]["print_started"].as_bool()).unwrap_or(false) };
    Ok(done(started))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A stand-in that answers each request as `with` says, and keeps what it was asked: the first
    /// line, the fields and the body.
    fn server(with: impl Fn(&str, &str) -> String + Send + 'static) -> (String, Arc<Mutex<Vec<(String, String, Vec<u8>)>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap().to_string();
        let kept = Arc::new(Mutex::new(vec![]));
        let own = kept.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let (mut got, mut buf) = (vec![], [0u8; 4096]);
                let (head, body) = loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    got.extend_from_slice(&buf[..n]);
                    if let Some(cut) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&got[..cut]).into_owned();
                        let long = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).map_or(0, |v| v.parse().unwrap());
                        if got.len() >= cut + 4 + long {
                            break (head, got[cut + 4..].to_vec());
                        }
                    }
                    if n == 0 {
                        break (String::new(), vec![]);
                    }
                };
                let (first, rest) = head.split_once("\r\n").unwrap_or((&head, ""));
                let answer = with(first, rest);
                own.lock().unwrap().push((first.into(), rest.into(), body));
                let _ = s.write_all(answer.as_bytes());
            }
        });
        (at, kept)
    }

    fn json(status: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    }

    fn go(kind: PrinterKind, address: &str, start: bool, replace: bool) -> Result<String, NotSent> {
        let p = Printer { name: String::new(), kind, address: address.into(), key: "k3y".into() };
        send(&p, "Part_1.gcode", b"G28\nM84\n", start, replace, &AtomicUsize::new(0), &AtomicBool::new(false))
    }

    #[test]
    fn octoprint_gets_the_file_and_starts_only_when_asked() {
        let (at, kept) = server(|first, _| if first.starts_with("GET") { json("404 NOT FOUND", "") } else { json("201 CREATED", r#"{"done":true,"effectivePrint":true}"#) });
        assert_eq!(go(PrinterKind::OctoPrint, &at, false, false).unwrap(), "Part_1.gcode is on the printer");
        assert_eq!(go(PrinterKind::OctoPrint, &format!("http://{at}/octo/"), true, true).unwrap(), "Part_1.gcode is printing");
        let k = kept.lock().unwrap();
        let firsts: Vec<&str> = k.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(firsts, ["GET /api/files/local/Part_1.gcode HTTP/1.1", "POST /api/files/local HTTP/1.1", "POST /octo/api/files/local HTTP/1.1"]);
        assert!(k.iter().all(|r| r.1.contains("X-Api-Key: k3y")));
        let body = |n: usize| String::from_utf8(k[n].2.clone()).unwrap();
        assert!(body(1).contains("name=\"file\"; filename=\"Part_1.gcode\"\r\n") && body(1).contains("\r\n\r\nG28\nM84\n\r\n--"));
        assert!(!body(1).contains("print") && body(2).contains("name=\"print\"\r\n\r\ntrue\r\n"));
    }

    #[test]
    fn a_file_that_is_there_stays_unless_told_otherwise() {
        let list = |p: &str| json("200 OK", &format!(r#"{{"result":[{{"path":"{p}"}}]}}"#));
        let (octo, a) = server(|_, _| json("200 OK", "{}"));
        let (moon, b) = server(move |_, _| list("Part_1.gcode"));
        let (prusa, c) = server(|f, _| if f.contains("/storage ") { json("200 OK", r#"{"storage_list":[{"path":"/local","ro":true,"available":true},{"path":"/usb","read_only":false,"available":true}]}"#) } else if f.starts_with("PUT") { json("409 Conflict", "") } else { json("200 OK", "{}") });
        for (kind, at) in [(PrinterKind::OctoPrint, &octo), (PrinterKind::Moonraker, &moon), (PrinterKind::PrusaLink, &prusa)] {
            assert_eq!(go(kind, at, true, false), Err(NotSent::Exists), "{kind:?}");
        }
        // the first two were not even sent it
        assert!(a.lock().unwrap().iter().chain(b.lock().unwrap().iter()).all(|r| r.0.starts_with("GET")));
        let c = c.lock().unwrap();
        assert!(c[1].0.starts_with("PUT /api/v1/files/usb/Part_1.gcode ") && !c[1].1.contains("Overwrite"));
        assert_eq!(c[1].2, b"G28\nM84\n");
    }

    #[test]
    fn prusalink_never_reads_a_no_as_a_yes() {
        let (at, kept) = server(|f, _| if f.starts_with("PUT") { json("201 Created", "") } else { json("200 OK", r#"{"storage_list":[{"path":"/local","type":"LOCAL","available":true}]}"#) });
        go(PrinterKind::PrusaLink, &at, false, true).unwrap();
        go(PrinterKind::PrusaLink, &at, true, true).unwrap();
        let k = kept.lock().unwrap();
        // the field is not there at all, whatever it would say
        assert!(!k[1].1.contains("Print-After-Upload") && k[1].1.contains("Overwrite: ?1"));
        assert!(k[3].1.contains("Print-After-Upload: ?1"));
    }

    #[test]
    fn moonraker_says_whether_it_started() {
        let (at, _) = server(|f, _| if f.starts_with("GET") { json("200 OK", r#"{"result":[]}"#) } else { json("201 Created", r#"{"item":{"path":"Part_1.gcode"},"print_started":false}"#) });
        assert!(go(PrinterKind::Moonraker, &at, true, false).unwrap().contains("did not start"));
    }

    #[test]
    fn it_says_who_is_there_and_what_is_wrong() {
        let stop = AtomicBool::new(false);
        let ask = |kind, address: &str, key: &str| hello(&Printer { name: "P".into(), kind, address: address.into(), key: key.into() }, &stop).map_err(|e| e.to_string());
        // in chunks, after a word that it goes on
        let (at, _) = server(|_, _| "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n10\r\n{\"text\":\"OctoPri\r\n9;x=1\r\nnt 2.0\"}\n\r\n0\r\n\r\n".into());
        assert_eq!(ask(PrinterKind::OctoPrint, &at, ""), Ok("OctoPrint 2.0".into()));
        assert!(ask(PrinterKind::Moonraker, &at, "").unwrap_err().contains("not Moonraker"));
        let (at, _) = server(|_, _| json("200 OK", r#"{"result":{"klippy_state":"ready","moonraker_version":"v0.9"}}"#));
        assert_eq!(ask(PrinterKind::Moonraker, &at, ""), Ok("Moonraker v0.9, printer: ready".into()));
        let (at, _) = server(|_, _| json("403 FORBIDDEN", r#"{"error":"You do not have the permission"}"#));
        assert!(ask(PrinterKind::OctoPrint, &at, "").unwrap_err().contains("wants an API key"));
        assert!(ask(PrinterKind::OctoPrint, &at, "no").unwrap_err().contains("did not take the API key (\"You do not"));
        let (at, _) = server(|_, _| "SSH-2.0-x\r\n".into());
        assert!(ask(PrinterKind::OctoPrint, &at, "").unwrap_err().contains("no web server"));
        for (address, says) in [("https://octopi.local", "not https"), ("", "no address"), ("a b", "no address"), ("host:99999", "no address"), ("me:pw@host", "no address"), ("no-such-host.invalid", "nothing on the network")] {
            let e = ask(PrinterKind::OctoPrint, address, "").unwrap_err();
            assert!(e.contains(says), "{address}: {e}");
        }
        // a key cannot bring lines of its own into the request
        assert!(ask(PrinterKind::OctoPrint, "127.0.0.1", "a\r\nX: y").unwrap_err().contains("API key"));
        // nobody there: a port that was free a moment ago
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        assert!(ask(PrinterKind::OctoPrint, &free, "").unwrap_err().contains("does not answer"));
    }

    #[test]
    fn it_can_be_stopped() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let own = stop.clone();
        std::thread::spawn(move || {
            // takes it and never answers
            let held = l.accept();
            std::thread::sleep(Duration::from_millis(300));
            own.store(true, Relaxed);
            std::thread::sleep(Duration::from_secs(5));
            drop(held);
        });
        let from = Instant::now();
        let p = Printer { address: at, ..Default::default() };
        assert_eq!(hello(&p, &stop), Err(NotSent::Stopped));
        assert!(from.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn names_are_plain() {
        assert_eq!(file_name("Bügel (v2)/links"), "B_gel__v2__links.gcode");
        assert_eq!(file_name("../.."), "design.gcode");
        assert_eq!(file_name(file_name("a b").trim_end_matches(".gcode")), "a_b.gcode");
    }
}
