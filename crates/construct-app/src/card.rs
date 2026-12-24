//! What goes wrong on the graphics card: a fault it reports is a message, and one that is lost,
//! which nothing can be drawn without, leaves the work safe behind.

use super::*;
use std::sync::Mutex;

#[derive(Clone, Default)]
pub struct Watch {
    faults: Arc<Mutex<Vec<String>>>,
    lost: Arc<Mutex<Option<String>>>,
    said: Vec<String>,
}

impl Watch {
    /// Listens to the window's device. Without this wgpu ends the program with its first fault.
    pub fn over(rs: &egui_wgpu::RenderState, ctx: &egui::Context) -> Watch {
        let w = Watch::default();
        let (faults, c) = (w.faults.clone(), ctx.clone());
        rs.device.on_uncaptured_error(Arc::new(move |e: egui_wgpu::wgpu::Error| {
            let mut f = faults.lock().unwrap_or_else(|e| e.into_inner());
            // the first few say it; one in every frame would fill the memory
            if f.len() < 20 {
                f.push(e.to_string());
            }
            c.request_repaint();
        }));
        let (lost, c) = (w.lost.clone(), ctx.clone());
        rs.device.set_device_lost_callback(move |why, says| {
            *lost.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{why:?} {says}").trim().to_string());
            c.request_repaint();
        });
        w
    }

    #[cfg(test)]
    pub fn lose(&self, why: &str) {
        *self.lost.lock().unwrap() = Some(why.into());
    }

    #[cfg(test)]
    pub fn fault(&self, says: &str) {
        self.faults.lock().unwrap().push(says.into());
    }
}

/// The first lines of a fault, which say it; what follows is where in wgpu it was.
fn short(f: &str) -> String {
    f.lines().map(str::trim).filter(|l| !l.is_empty()).take(3).collect::<Vec<_>>().join(" ")
}

impl App {
    /// Each frame, before anything is drawn.
    pub(super) fn mind_card(&mut self) {
        let lost = self.watch.lost.lock().unwrap_or_else(|e| e.into_inner()).take();
        let faults = std::mem::take(&mut *self.watch.faults.lock().unwrap_or_else(|e| e.into_inner()));
        if let Some(why) = lost {
            self.allow_close = true;
            let says = self.farewell(&format!("The graphics card stopped working for Construct ({why}), which cannot draw without it and has to close."));
            self.error(says.clone());
            self.last_words(&says);
            // not by way of the window, as painting it is what fails now
            #[cfg(not(test))]
            std::process::exit(1);
            #[cfg(test)]
            return;
        }
        for f in faults {
            let short = short(&f);
            if !self.watch.said.contains(&short) {
                self.error(format!("The graphics card reports a fault: {short}"));
                self.watch.said.push(short);
            }
        }
    }

    /// Writes the recovery copy at once, if there is anything unsaved.
    pub(super) fn keep_work(&mut self) -> Option<Result<(), String>> {
        if !self.dirty() || self.shot.is_some() {
            return None;
        }
        let of = self.path.as_deref().or(self.came_from.as_deref());
        Some(self.recovery.write(&with_sketch(&self.doc, self.sketch.as_ref().map(|se| (se.fid, &se.sketch))), of))
    }

    /// Keeps the work, and what to say of it.
    fn farewell(&mut self, why: &str) -> String {
        match self.keep_work() {
            None => why.into(),
            Some(Ok(())) => format!("{why} Your unsaved work is kept: start Construct again, and it is offered on the home page."),
            Some(Err(e)) => format!("{why} Your unsaved work could not be kept: {e}"),
        }
    }

    /// Said in a window of the system's, as Construct's own shows nothing any more.
    #[cfg(not(test))]
    fn last_words(&self, says: &str) {
        eprintln!("{says}");
        if self.shot.is_none() {
            ::rfd::MessageDialog::new().set_level(::rfd::MessageLevel::Error).set_title("Construct").set_description(says).show();
        }
    }
    #[cfg(test)]
    fn last_words(&self, _: &str) {}
}

/// The app in its window. Should it come down in the middle of something, unsaved work is written
/// to the recovery copy on the way out.
pub struct Kept(pub App);

impl Drop for Kept {
    fn drop(&mut self) {
        if std::thread::panicking() {
            // painting without the card is where most of these come from
            let lost = self.0.watch.lost.lock().unwrap_or_else(|e| e.into_inner()).take();
            // it is told of the loss later than of the calls that failed for it
            let fault = self.0.watch.faults.lock().unwrap_or_else(|e| e.into_inner()).first().map(|f| short(f));
            let why = match lost.or(fault) {
                Some(why) => format!("The graphics card stopped working for Construct ({why}), which has to close."),
                None => "Construct ran into a fault of its own and has to close.".into(),
            };
            let says = self.0.farewell(&why);
            self.0.last_words(&says);
        }
    }
}

impl eframe::App for Kept {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.0.raw_input_hook(ctx, raw);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.0.ui(ui, frame);
    }
}
