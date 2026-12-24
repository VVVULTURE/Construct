//! Sending a sliced print to a printer on the network: the printers kept in the settings, a check
//! that the right one answers, and the sending itself, which can be stopped.
use super::App;
use construct_io::printer::{self, NotSent, Printer, PrinterKind};
use eframe::egui::{self, Color32, RichText};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, channel};

/// A sliced print, about to be sent.
pub struct Printing {
    gcode: Arc<Vec<u8>>,
    /// How large it is and how long it takes, and what is to be known of it.
    about: String,
    warning: Option<String>,
    name: String,
    /// Starting it is asked for each time.
    start: bool,
    /// A printer being set up: which one it was, and what it is to be.
    edit: Option<(Option<usize>, Printer)>,
    said: Option<Result<String, String>>,
    /// There is a file of that name.
    exists: bool,
    busy: Option<Busy>,
}

struct Busy {
    answer: Receiver<Result<String, NotSent>>,
    /// Bytes gone; none while it is only asked who is there.
    sent: Option<Arc<AtomicUsize>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

impl Printing {
    pub fn new(design: &str, gcode: String, about: String, warning: Option<String>) -> Printing {
        Printing { gcode: Arc::new(gcode.into_bytes()), about, warning, name: printer::file_name(design).trim_end_matches(".gcode").into(), start: false, edit: None, said: None, exists: false, busy: None }
    }

    fn ask(&mut self, ctx: &egui::Context, p: Printer) {
        let (tx, answer) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (own, ctx) = (stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(printer::hello(&p, &own));
            ctx.request_repaint();
        });
        self.said = None;
        self.busy = Some(Busy { answer, sent: None, stop });
    }

    fn send(&mut self, ctx: &egui::Context, p: Printer, replace: bool) {
        let (tx, answer) = channel();
        let (stop, sent) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (own, count, ctx) = (stop.clone(), sent.clone(), ctx.clone());
        let (gcode, name, start) = (self.gcode.clone(), printer::file_name(&self.name), self.start);
        std::thread::spawn(move || {
            let _ = tx.send(printer::send(&p, &name, &gcode, start, replace, &count, &own));
            ctx.request_repaint();
        });
        (self.said, self.exists) = (None, false);
        self.busy = Some(Busy { answer, sent: Some(sent), stop });
    }
}

impl App {
    pub(super) fn printing_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.printing.take() else { return };
        if let Some(b) = &w.busy
            && let Ok(r) = b.answer.try_recv()
        {
            w.exists = r == Err(NotSent::Exists);
            w.said = Some(r.map_err(|e| e.to_string()));
            w.busy = None;
        }
        let mut shown = true;
        let mut marks: Vec<(String, egui::Rect)> = Vec::new();
        let mut mark = |n: &str, r: &egui::Response| marks.push((format!("printer-{n}"), r.rect));
        egui::Window::new("Send to printer").open(&mut shown).collapsible(false).resizable(false).default_width(360.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(&w.about);
            if let Some(t) = &w.warning {
                ui.colored_label(Color32::from_rgb(240, 180, 80), t);
            }
            ui.separator();
            let idle = w.busy.is_none();
            let cfg = &mut self.ui_cfg;
            if cfg.printers.is_empty() && w.edit.is_none() {
                w.edit = Some((None, Printer::default()));
            }
            if let Some((which, mut p)) = w.edit.take() {
                let (mut keep, mut back) = (false, false);
                egui::Grid::new("printer-grid").num_columns(2).show(ui, |ui| {
                    ui.label("Name");
                    let r = ui.add_enabled(idle, egui::TextEdit::singleline(&mut p.name).hint_text("My printer"));
                    mark("name", &r);
                    ui.end_row();
                    ui.label("It runs");
                    egui::ComboBox::from_id_salt("printer-kind").selected_text(p.kind.label()).show_ui(ui, |ui| {
                        for k in PrinterKind::ALL {
                            ui.selectable_value(&mut p.kind, k, k.label());
                        }
                    });
                    ui.end_row();
                    ui.label("Address");
                    let r = ui.add_enabled(idle, egui::TextEdit::singleline(&mut p.address).hint_text(match p.kind { PrinterKind::OctoPrint => "octopi.local", PrinterKind::Moonraker => "192.168.1.20:7125", PrinterKind::PrusaLink => "192.168.1.20" })).on_hover_text("What you type into a browser to see it, without https");
                    mark("address", &r);
                    ui.end_row();
                    ui.label("API key");
                    let r = ui.add_enabled(idle, egui::TextEdit::singleline(&mut p.key).password(true).hint_text("empty if it asks for none")).on_hover_text("Kept in Construct's settings on this computer, readable for whoever can read those. It is only sent to this printer, unencrypted, as all of this is");
                    mark("key", &r);
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    let can = idle && !p.address.trim().is_empty();
                    let r = ui.add_enabled(can, egui::Button::new("Check")).on_hover_text("Asks who is there. Nothing is sent or moved");
                    mark("check", &r);
                    if r.clicked() {
                        w.ask(ui.ctx(), p.clone());
                    }
                    let r = ui.add_enabled(can, egui::Button::new("Keep"));
                    mark("keep", &r);
                    keep = r.clicked();
                    if !cfg.printers.is_empty() {
                        back = ui.add_enabled(idle, egui::Button::new("Back")).clicked();
                    }
                });
                if keep {
                    if p.name.trim().is_empty() {
                        p.name = p.address.trim().into();
                    }
                    let at = which.unwrap_or(cfg.printers.len());
                    if at < cfg.printers.len() { cfg.printers[at] = p } else { cfg.printers.push(p) }
                    cfg.printer = at;
                    w.said = None;
                } else if !back {
                    w.edit = Some((which, p));
                }
            } else {
                cfg.printer = cfg.printer.min(cfg.printers.len() - 1);
                ui.horizontal(|ui| {
                    ui.label("Printer");
                    egui::ComboBox::from_id_salt("printer-pick").selected_text(cfg.printers[cfg.printer].name.clone()).show_ui(ui, |ui| {
                        for (n, p) in cfg.printers.iter().enumerate() {
                            ui.selectable_value(&mut cfg.printer, n, &p.name);
                        }
                    });
                    let r = ui.add_enabled(idle, egui::Button::new("Edit"));
                    mark("edit", &r);
                    if r.clicked() {
                        w.edit = Some((Some(cfg.printer), cfg.printers[cfg.printer].clone()));
                    }
                    let r = ui.add_enabled(idle, egui::Button::new("New"));
                    mark("new", &r);
                    if r.clicked() {
                        w.edit = Some((None, Printer::default()));
                    }
                    let r = ui.add_enabled(idle, egui::Button::new("Forget"));
                    mark("forget", &r);
                    if r.clicked() {
                        cfg.printers.remove(cfg.printer);
                        cfg.printer = 0;
                    }
                });
                if let Some(p) = cfg.printers.get(cfg.printer).cloned() {
                    ui.horizontal(|ui| {
                        ui.label("File");
                        let r = ui.add_enabled(idle, egui::TextEdit::singleline(&mut w.name).desired_width(200.0));
                        mark("file", &r);
                        w.exists &= !r.changed();
                        ui.label(".gcode");
                    });
                    let r = ui.add_enabled(idle, egui::Checkbox::new(&mut w.start, "Start printing right away")).on_hover_text("The printer heats up and moves as soon as the file is there. Only with a clear bed and someone near it");
                    mark("start", &r);
                    if idle {
                        ui.horizontal(|ui| {
                            let r = ui.button(if w.start { "Send and print" } else { "Send" });
                            mark("send", &r);
                            if r.clicked() {
                                w.send(ui.ctx(), p.clone(), false);
                            }
                            if w.exists {
                                let r = ui.button("Replace the one there");
                                mark("replace", &r);
                                if r.clicked() {
                                    w.send(ui.ctx(), p, true);
                                }
                            }
                        });
                    }
                }
            }
            if let Some(b) = &w.busy {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
                let mut stop = false;
                ui.horizontal(|ui| {
                    match &b.sent {
                        Some(n) => ui.add(egui::ProgressBar::new((n.load(Relaxed) as f32 / w.gcode.len().max(1) as f32).min(1.0)).desired_width(220.0).show_percentage()),
                        None => ui.spinner(),
                    };
                    let r = ui.button("Stop");
                    mark("stop", &r);
                    stop = r.clicked();
                });
                if stop {
                    b.stop.store(true, Relaxed);
                }
            }
            match &w.said {
                Some(Ok(t)) => {
                    ui.colored_label(Color32::from_rgb(120, 220, 120), t);
                }
                Some(Err(t)) => {
                    ui.colored_label(Color32::from_rgb(240, 120, 110), t);
                }
                None => {}
            }
            ui.label(RichText::new("OctoPrint, Klipper with Moonraker, and PrusaLink, on your own network.").weak().small());
        });
        self.mark_handles(marks);
        if shown {
            self.printing = Some(w);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use std::io::{Read, Write};
    use std::sync::{Arc, Mutex};

    /// A stand-in for an OctoPrint that keeps the files it is sent.
    fn octoprint() -> (String, Arc<Mutex<Vec<String>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap().to_string();
        let kept: Arc<Mutex<Vec<String>>> = Default::default();
        let own = kept.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let (mut got, mut buf) = (String::new(), [0u8; 65536]);
                let full = |g: &str| g.split_once("\r\n\r\n").is_some_and(|(h, b)| b.len() >= h.lines().find_map(|l| l.strip_prefix("Content-Length: ")).map_or(0, |v| v.parse().unwrap()));
                while !full(&got) {
                    let n = s.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    got += std::str::from_utf8(&buf[..n]).unwrap();
                }
                let mut kept = own.lock().unwrap();
                let (code, body) = if got.starts_with("GET /api/version ") {
                    ("200 OK", r#"{"text":"OctoPrint 2.0.3"}"#)
                } else if got.starts_with("GET") {
                    if kept.is_empty() { ("404 NOT FOUND", "{}") } else { ("200 OK", "{}") }
                } else {
                    kept.push(got);
                    ("201 CREATED", r#"{"done":true}"#)
                };
                let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            }
        });
        (at, kept)
    }

    #[test]
    fn a_print_is_sent_by_clicks_and_replaced_only_when_told() {
        let (at, kept) = octoprint();
        let mut r = Run::new();
        r.a.printing = Some(super::Printing::new("My part", "G28\nM84\n".into(), "2 layers".into(), None));
        let settle = |r: &mut Run| {
            for _ in 0..200 {
                r.frame(vec![]);
                if r.a.printing.as_ref().unwrap().busy.is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            (0..2).for_each(|_| r.frame(vec![]));
            r.a.printing.as_ref().unwrap().said.clone()
        };
        settle(&mut r);
        // the first time one has to be set up
        r.click("printer-address");
        r.frame(vec![eframe::egui::Event::Text(at.clone())]);
        settle(&mut r);
        r.click("printer-check");
        assert_eq!(settle(&mut r), Some(Ok("OctoPrint 2.0.3".into())));
        r.click("printer-keep");
        settle(&mut r);
        assert_eq!((r.a.ui_cfg.printers[0].address.as_str(), r.a.ui_cfg.printers[0].name.as_str()), (at.as_str(), at.as_str()));
        r.click("printer-send");
        assert_eq!(settle(&mut r), Some(Ok("My_part.gcode is on the printer".into())));
        r.click("printer-start");
        r.click("printer-send");
        assert!(settle(&mut r).unwrap().unwrap_err().contains("already"));
        assert_eq!(kept.lock().unwrap().len(), 1);
        r.click("printer-replace");
        assert_eq!(settle(&mut r), Some(Ok("My_part.gcode is printing".into())));
        let kept = kept.lock().unwrap();
        assert!(!kept[0].contains("name=\"print\"") && kept[1].contains("name=\"print\"") && kept[0].contains("\r\n\r\nG28\nM84\n\r\n"));
    }
}
