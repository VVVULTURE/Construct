//! The version history window: the versions kept in the design's file, what changed in each, and
//! opening, naming or clearing them.
use crate::app::App;
use construct_io::versions::{self, Version};
use construct_drawing::Revision;
use eframe::egui::{self, RichText};

pub struct Versions {
    /// Newest first, each with what it changed.
    list: Vec<(Version, Vec<String>)>,
    /// The version being named, and the text so far.
    naming: Option<(u32, String)>,
    /// The version being released, and what is told about it.
    releasing: Option<(u32, Revision)>,
    clearing: bool,
}

impl Versions {
    fn new(list: &[Version]) -> Versions {
        let designs: Vec<_> = list.iter().map(|v| v.design().ok()).collect();
        let changed = |i: usize| match (i.checked_sub(1).and_then(|j| designs[j].as_ref()), &designs[i]) {
            (Some(a), Some(b)) => versions::changes(a, b),
            (_, None) => vec!["This version cannot be read".into()],
            _ => vec![],
        };
        Versions { list: list.iter().cloned().enumerate().map(|(i, v)| (v, changed(i))).rev().collect(), naming: None, releasing: None, clearing: false }
    }
}

/// How long ago a time was, in words.
fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    let of = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match s {
        0..60 => "just now".into(),
        60..3600 => of(s / 60, "minute"),
        3600..86_400 => of(s / 3600, "hour"),
        _ => of(s / 86_400, "day"),
    }
}

impl App {
    /// Adds what was released to the revisions of a drawing, those it has not yet: how many.
    pub(crate) fn add_releases(&self, rows: &mut Vec<Revision>) -> Result<usize, String> {
        let p = self.file().ok_or("the design has not been saved yet")?;
        let new: Vec<Revision> = versions::releases(&versions::list(&p).map_err(|e| e.to_string())?).into_iter().filter(|r| !rows.iter().any(|x| x.rev.eq_ignore_ascii_case(&r.rev))).collect();
        rows.extend(new.iter().cloned());
        Ok(new.len())
    }

    pub(crate) fn open_versions(&mut self) {
        let Some(p) = self.file() else { return };
        match versions::list(&p) {
            Ok(v) => self.versions = Some(Versions::new(&v)),
            Err(e) => self.error(format!("Version history: {e}")),
        }
    }

    pub(crate) fn versions_window(&mut self, ctx: &egui::Context) {
        let Some(mut w) = self.versions.take() else { return };
        let Some(path) = self.file() else { return };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let dirty = self.dirty();
        let mut shown = true;
        let mut open = None;
        let mut result = None;
        let mut marks = Vec::new();
        egui::Window::new("Version history").open(&mut shown).collapsible(false).default_width(420.0).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.label(RichText::new(format!("Every save keeps a version inside the file. The last {} are kept, and named and released ones for good.", versions::KEEP)).weak());
            if let Some((i, r)) = w.list.iter().enumerate().find_map(|(i, x)| x.0.release.as_ref().map(|r| (i, r))) {
                ui.horizontal(|ui| {
                    ui.label(format!("Released: revision {}{}", r.rev, if i == 0 && !dirty { ", which is what you see" } else { ", changed since" }));
                    let b = ui.small_button("Take back").on_hover_text("undoes the last release; the version stays");
                    marks.push(("version-take-back".into(), b.rect));
                    if b.clicked() {
                        result = Some(versions::take_back(&path));
                    }
                });
            }
            ui.separator();
            if w.list.is_empty() {
                ui.label("None yet. The next save adds the first.");
            }
            egui::ScrollArea::vertical().max_height(380.0).show(ui, |ui| {
                for (i, (v, changed)) in w.list.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let title = if v.name.is_empty() { format!("Version {}", v.id) } else { format!("{}: {}", v.id, v.name) };
                        ui.strong(title);
                        if let Some(r) = &v.release {
                            let by = if r.by.is_empty() { String::new() } else { format!(" by {}", r.by) };
                            ui.colored_label(egui::Color32::from_rgb(120, 220, 120), format!("Rev {}", r.rev)).on_hover_text(format!("{}\nreleased {}{by}", r.what, r.date).trim().to_string());
                        }
                        ui.label(RichText::new(ago(v.saved, now)).weak()).on_hover_text(versions::date(v.saved));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if i == 0 {
                                ui.label(RichText::new("last saved").weak());
                            }
                            let b = ui.button("Open").on_hover_text("puts this version on screen; the file changes only when you save");
                            marks.push((format!("version-open{}", v.id), b.rect));
                            if b.clicked() {
                                open = Some(v.clone());
                            }
                            let b = ui.button("Name…").on_hover_text("marks it as a milestone, which is never dropped");
                            marks.push((format!("version-name{}", v.id), b.rect));
                            if b.clicked() {
                                w.naming = Some((v.id, v.name.clone()));
                            }
                            if v.release.is_none() {
                                let b = ui.button("Release…").on_hover_text("says that this version is the one to make, under a revision of its own");
                                marks.push((format!("version-release{}", v.id), b.rect));
                                if b.clicked() {
                                    let last = w.list.iter().find_map(|x| x.0.release.as_ref());
                                    w.releasing = Some((v.id, Revision {
                                        rev: construct_drawing::next_rev(last.map(|r| r.rev.as_str())),
                                        by: last.map(|r| r.by.clone()).unwrap_or_default(),
                                        date: chrono::Local::now().format("%Y-%m-%d").to_string(),
                                        what: String::new(),
                                    }));
                                }
                            }
                        });
                    });
                    if let Some((id, text)) = &mut w.naming
                        && *id == v.id
                    {
                        let r = ui.add(egui::TextEdit::singleline(text).hint_text("a name, then Enter; empty for none"));
                        if r.lost_focus() {
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                result = Some(versions::name(&path, v.id, text));
                            } else {
                                w.naming = None;
                            }
                        } else {
                            r.request_focus();
                        }
                    }
                    if let Some((id, r)) = &mut w.releasing
                        && *id == v.id
                    {
                        let mut done = None;
                        ui.group(|ui| {
                            if i == 0 && dirty {
                                ui.colored_label(egui::Color32::from_rgb(255, 180, 80), "What you changed since the last save is not in it. Save first to release that too.");
                            }
                            egui::Grid::new("version-release").num_columns(2).show(ui, |ui| {
                                for (key, label, hint, text) in [("rev", "Revision", "A, B … or 1, 2 …", &mut r.rev), ("what", "What changed", "", &mut r.what), ("by", "Approved by", "", &mut r.by), ("date", "Date", "", &mut r.date)] {
                                    ui.label(label);
                                    marks.push((format!("release-{key}"), ui.add(egui::TextEdit::singleline(text).desired_width(240.0).hint_text(hint)).rect));
                                    ui.end_row();
                                }
                            });
                            ui.horizontal(|ui| {
                                let b = ui.add_enabled(!r.rev.trim().is_empty(), egui::Button::new("Release"));
                                marks.push(("release-ok".into(), b.rect));
                                if b.clicked() {
                                    done = Some(true);
                                }
                                if ui.button("Cancel").clicked() {
                                    done = Some(false);
                                }
                            });
                        });
                        match done {
                            Some(true) => result = Some(versions::release(&path, v.id, r.clone())),
                            Some(false) => w.releasing = None,
                            None => {}
                        }
                    }
                    const LINES: usize = 4;
                    for l in changed.iter().take(LINES) {
                        ui.label(RichText::new(format!("   {l}")).small());
                    }
                    if changed.len() > LINES {
                        ui.label(RichText::new(format!("   and {} more", changed.len() - LINES)).small().weak()).on_hover_text(changed[LINES..].join("\n"));
                    }
                    ui.add_space(4.0);
                }
            });
            if w.list.len() > 1 {
                ui.separator();
                if w.clearing {
                    ui.label(format!("Remove the {} earlier versions, named and released ones too? This cannot be undone.", w.list.len() - 1));
                    ui.horizontal(|ui| {
                        let b = ui.button("Remove them");
                        marks.push(("version-clear-yes".into(), b.rect));
                        if b.clicked() {
                            result = Some(versions::clear(&path));
                        }
                        if ui.button("Keep them").clicked() {
                            w.clearing = false;
                        }
                    });
                } else {
                    let b = ui.button("Remove earlier versions…").on_hover_text("for passing the file on without its past");
                    marks.push(("version-clear".into(), b.rect));
                    w.clearing = b.clicked();
                }
            }
        });
        self.mark_handles(marks);
        match result {
            Some(Ok(v)) => w = Versions::new(&v),
            Some(Err(e)) => self.error(format!("Version history: {e}")),
            None => {}
        }
        if let Some(v) = open {
            match v.design() {
                Ok(d) => return self.open_version(v.id, d),
                Err(e) => self.error(format!("Version {}: {e}", v.id)),
            }
        }
        if shown {
            self.versions = Some(w);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn times_in_words() {
        let t = |s: u64| super::ago(1_000_000, 1_000_000 + s);
        assert_eq!([t(5), t(60), t(7200), t(86_400 * 3)], ["just now", "1 minute ago", "2 hours ago", "3 days ago"]);
        assert_eq!(super::ago(10, 5), "just now");
    }
}
