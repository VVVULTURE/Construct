//! Shadows in the view that are too much for the graphics card: they are switched off by
//! themselves, and that is told once. What counts is what the card takes for the view, by its own
//! clock, over some seconds, against the same without them, and once more with them: so that a
//! card which another program keeps busy for a while is not taken for a slow one.

use super::*;
use std::sync::atomic::Ordering::Relaxed;

/// A view that takes the card longer than this, in seconds, is slow.
const SLOW: f32 = 0.05;
/// At least so many in each step, and for so many seconds: slow ones without a quick one between,
/// some without shadows, and slow ones again.
const ENOUGH: usize = 3;
const LONG: [f64; 3] = [2.0, 0.3, 1.0];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Step {
    #[default]
    Watch,
    Without,
    Again,
    /// Known, until the app is started again.
    Settled,
}

#[derive(Default)]
pub(super) struct Slow {
    step: Step,
    /// When the first of this step was.
    since: f64,
    with: Vec<f32>,
    without: Vec<f32>,
    again: usize,
}

fn middle(v: &[f32]) -> f32 {
    let mut v = v.to_vec();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

impl Slow {
    /// Whether they are off for a moment, to see what the view takes without.
    pub fn trying(&self) -> bool {
        self.step == Step::Without
    }

    /// Whether more frames are wanted at once, until it is known.
    fn asks(&self) -> bool {
        self.step != Step::Settled && !self.with.is_empty()
    }

    /// The view took the card so long, at a time in seconds. Gives what it takes with shadows and
    /// without where they are to be off.
    fn took(&mut self, took: f32, shadows: bool, at: f64) -> Option<(f32, f32)> {
        if match self.step {
            Step::Watch => self.with.is_empty(),
            Step::Without => self.without.is_empty() && !shadows,
            Step::Again => self.again == 0 && shadows,
            Step::Settled => false,
        } {
            self.since = at;
        }
        let long = at - self.since;
        let least = |v: &[f32]| v.iter().copied().fold(f32::INFINITY, f32::min);
        match self.step {
            Step::Watch if shadows => {
                if took <= SLOW {
                    *self = Slow::default();
                    return None;
                }
                self.with.push(took);
                if self.with.len() >= ENOUGH && long >= LONG[0] {
                    self.step = Step::Without;
                }
            }
            Step::Without if !shadows => {
                self.without.push(took);
                if self.without.len() >= ENOUGH && long >= LONG[1] {
                    // (what is slow without them too is slow for another reason)
                    self.step = if middle(&self.without) < 0.7 * least(&self.with) { Step::Again } else { Step::Settled };
                }
            }
            Step::Again if shadows => {
                if took <= SLOW || 0.7 * took <= middle(&self.without) {
                    // it was something else, and that is over
                    *self = Slow::default();
                    return None;
                }
                self.with.push(took);
                self.again += 1;
                if self.again >= ENOUGH && long >= LONG[2] {
                    self.step = Step::Settled;
                    return Some((least(&self.with), middle(&self.without)));
                }
            }
            _ => {}
        }
        None
    }
}

impl App {
    /// Whether the model has its shadows in this frame.
    pub(super) fn shadows_now(&self) -> bool {
        self.ui_cfg.live_shadows && !self.slow.trying()
    }

    /// Each frame that shows the model.
    pub(super) fn mind_shadows(&mut self, ctx: &egui::Context) {
        let c = &self.ui_cfg;
        let shown = c.live_light && c.live_shadows && c.finishes && !c.zebra && c.analysis == 0 && c.visual_style != crate::gpu::Style::Wireframe.index();
        // a picture that is traced has the card to itself
        let busy = self.raytrace.session.is_some() || self.raytrace.turntable.is_some();
        let took = std::mem::take(&mut *self.clock.took.lock().unwrap_or_else(|e| e.into_inner()));
        if self.slow.step == Step::Settled {
            return;
        }
        if !shown || busy || c.live_shadows_kept {
            self.slow = Slow::default();
            return;
        }
        let at = self.started.elapsed().as_secs_f64();
        for (t, shadows) in took {
            if let Some((with, without)) = self.slow.took(t, shadows, at) {
                self.ui_cfg.live_shadows = false;
                self.info(format!(
                    "Shadows in the view are switched off: with them the graphics card takes {:.0} ms for it, without them {:.0} ms. \"Shadows in that light\" in the style menu switches them on again, and then they stay on.",
                    with * 1e3,
                    without * 1e3
                ));
                self.save_ui();
            }
        }
        self.clock.want.store(self.slow.step != Step::Settled, Relaxed);
        if self.slow.asks() {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Views of so many milliseconds, one each 0.1 s: `with(n)` with shadows, `without(n)` without
    /// them. What comes of it, and after how many.
    fn run(with: impl Fn(usize) -> f32, without: impl Fn(usize) -> f32) -> (Option<(f32, f32)>, usize) {
        let mut s = Slow::default();
        for n in 0..500 {
            let on = !s.trying();
            let out = s.took(if on { with(n) } else { without(n) } / 1e3, on, n as f64 * 0.1);
            if s.step == Step::Settled {
                return (out, n + 1);
            }
        }
        (None, 500)
    }

    #[test]
    fn only_a_slow_card_has_them_switched_off() {
        // 2 seconds of slow ones, 0.3 without and 1 more with them, both ends counted
        assert_eq!(run(|_| 140.0, |_| 30.0), (Some((0.14, 0.03)), 21 + 4 + 11));
        // as slow without: they stay, and it is not tried again
        assert_eq!(run(|_| 140.0, |_| 120.0), (None, 21 + 4));
        // fast enough
        assert_eq!(run(|_| 45.0, |_| 5.0), (None, 500));
        // a quick card that another program keeps busy: now and then, or for 1.9 seconds, or up to
        // any moment, also just when it is tried without
        assert_eq!(run(|n| if n % 10 == 9 { 2.0 } else { 300.0 }, |_| 1.0), (None, 500));
        for until in 1..35 {
            let busy = |quick: f32| move |n: usize| if n < until { 300.0 } else { quick };
            let (out, _) = run(busy(2.0), busy(1.0));
            assert_eq!(out, None, "busy for {until}");
        }
        // one frame that was still on its way when they went off or on does not count
        let mut s = Slow { step: Step::Without, with: vec![0.1; 10], ..Default::default() };
        s.took(0.1, true, 0.0);
        assert!(s.without.is_empty() && s.with.len() == 10);
        // on a very slow one it takes no more than needed: three of 0.7 s each make 2 s
        let mut s = Slow::default();
        let mut at = 0.0;
        let told = (0..20).find(|_| {
            let on = !s.trying();
            at += if on { 1.4 } else { 0.06 };
            s.took(if on { 0.7 } else { 0.03 }, on, at).is_some()
        });
        assert!(told.is_some() && at < 9.0, "{told:?} {at}");
    }
}
