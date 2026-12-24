//! Holding the mouse while the view cube is dragged: the pointer is hidden and kept inside the
//! window, and put back to the middle when it leaves the middle part, so a drag never runs out
//! of room and never reaches anything else. Let go, and it is where it was taken.
//!
//! The pointer says how far to turn, as it has the user's own speed. Around the moments it is put
//! back, or when it was stopped by an edge, it cannot say; then the mouse itself does, by the
//! ratio the two have shown so far (X11 reports every movement of the mouse twice, and systems
//! speed up fast ones).
use egui::{CursorGrab, Pos2, Rect, Vec2, ViewportCommand};

/// Less room than this on both sides of the middle is not worth putting the pointer back, in points.
const LEAST: f32 = 80.0;
/// How long the system may take to move the pointer before it counts as unable to, in seconds.
const PATIENCE: f64 = 0.25;

pub(super) struct Hold {
    /// Where it was taken, and goes back to.
    from: Pos2,
    last: Pos2,
    /// Sent to a place but not seen there yet.
    sent: Option<Sent>,
    /// How far the pointer and the mouse went while both could say, in points.
    gone: [f32; 2],
    /// The system does not move the pointer (Wayland): it is locked, and the mouse itself is read.
    locked: bool,
}

struct Sent {
    from: Pos2,
    to: Pos2,
    at: f64,
    /// How far the mouse itself went since.
    raw: Vec2,
}

/// How far the mouse went, and what the window is to do.
#[derive(Default)]
pub(super) struct Moved {
    pub by: Vec2,
    pub tell: Vec<ViewportCommand>,
}

impl Hold {
    /// On Windows winit pins a confined pointer that is hidden to the middle, and the button being
    /// down already sends everything here, so it is not confined there.
    pub fn take(at: Pos2) -> (Hold, Vec<ViewportCommand>) {
        (Hold { from: at, last: at, sent: None, gone: [0.0; 2], locked: false }, if cfg!(windows) { vec![] } else { vec![ViewportCommand::CursorGrab(CursorGrab::Confined)] })
    }

    /// The pointer was here before the first step, on its way from where it was taken.
    pub fn seen(mut self, at: Pos2) -> Hold {
        self.last = at;
        self
    }

    /// One frame: the pointer in a window `room`, the mouse's own movement `raw`, and the time.
    pub fn step(&mut self, at: Option<Pos2>, raw: Vec2, room: Rect, now: f64) -> Moved {
        if self.locked {
            return Moved { by: raw, tell: vec![] };
        }
        let Some(at) = at else { return Moved::default() };
        let mut by = at - self.last;
        self.last = at;
        // half as far on X11, until they have shown it
        let first = if cfg!(target_os = "linux") { 0.5 } else { 1.0 };
        let ratio = if self.gone[1] > 20.0 { (self.gone[0] / self.gone[1]).clamp(0.1, 10.0) } else { first };
        let raw = raw * ratio;
        let instead = |v: Vec2| if raw == Vec2::ZERO { v } else { raw };
        if let Some(sent) = &mut self.sent {
            sent.raw += raw;
            // seen where it was sent, or still where it came from, each and on from there
            if at.distance(sent.to + sent.raw) < at.distance(sent.from + sent.raw) {
                by = instead(at - sent.to);
                self.sent = None;
            } else if now - sent.at < PATIENCE {
                return Moved { by: instead(by), tell: vec![] };
            } else {
                self.sent = None;
                self.locked = true;
                return Moved { by: instead(by), tell: vec![ViewportCommand::CursorGrab(CursorGrab::Locked)] };
            }
        } else if !room.shrink(2.0).contains(at) {
            by = instead(by);
        } else {
            self.gone[0] += by.length();
            self.gone[1] += raw.length() / ratio;
        }
        let mut tell = vec![];
        let half = room.size() / 4.0;
        if !room.shrink2(half).contains(at) && half.min_elem() > LEAST / 2.0 {
            self.sent = Some(Sent { from: at, to: room.center(), at: now, raw: Vec2::ZERO });
            tell.push(ViewportCommand::CursorPosition(room.center()));
        }
        Moved { by, tell }
    }

    /// Lets go. `back` puts the pointer where it was taken, which is wrong if the user has gone to
    /// another window meanwhile.
    pub fn release(self, back: bool) -> Vec<ViewportCommand> {
        // Wayland only takes a position while it is locked, so this comes first
        let mut tell = if back { vec![ViewportCommand::CursorPosition(self.from)] } else { vec![] };
        tell.push(ViewportCommand::CursorGrab(CursorGrab::None));
        tell
    }
}

/// How far `resp` was dragged in this frame, with the mouse held while it is, where it can be.
pub(super) fn dragged(hold: &mut Option<Hold>, ui: &egui::Ui, resp: &egui::Response, can: bool) -> Vec2 {
    // not before it is a drag: moving the pointer on the press would keep it from being a click
    if can && hold.is_none() && resp.drag_started_by(egui::PointerButton::Primary) && let Some((p, before)) = ui.input(|i| Some((i.pointer.press_origin()?, i.pointer.latest_pos()? - i.pointer.delta()))) {
        let (h, tell) = Hold::take(p);
        *hold = Some(h.seen(before));
        tell.into_iter().for_each(|t| ui.ctx().send_viewport_cmd(t));
    }
    let Some(h) = hold else { return resp.drag_delta() };
    let ppp = ui.ctx().pixels_per_point();
    let (at, raw, room, now) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.motion().unwrap_or_default() / ppp, i.viewport_rect(), i.time));
    let m = h.step(at, raw, room, now);
    m.tell.into_iter().for_each(|t| ui.ctx().send_viewport_cmd(t));
    m.by
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    /// A screen as the system runs it: the mouse moves the pointer, which stops at the edges.
    struct Screen {
        at: Pos2,
        room: Rect,
        moves: bool,
        locked: bool,
    }
    impl Screen {
        fn push(&mut self, by: Vec2) {
            if !self.locked {
                self.at = (self.at + by).clamp(self.room.min, self.room.max);
            }
        }
        fn told(&mut self, tell: &[ViewportCommand]) {
            for t in tell {
                match t {
                    ViewportCommand::CursorPosition(p) if self.moves => self.at = *p,
                    ViewportCommand::CursorGrab(g) => self.locked = *g == CursorGrab::Locked,
                    _ => {}
                }
            }
        }
    }

    /// egui with a cube in the corner of a window, and the mouse moving by `path` a frame between
    /// the button going down and up: whether it was a click, how far it turned, where the
    /// pointer ends.
    fn cube(path: &[Vec2]) -> (bool, Vec2, Pos2) {
        use egui::{Event, Modifiers, PointerButton, RawInput, Sense};
        let room = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        let from = pos2(1330.0, 72.0);
        let ctx = egui::Context::default();
        let mut s = Screen { at: from, room, moves: true, locked: false };
        let (mut hold, mut clicked, mut sum) = (None, false, Vec2::ZERO);
        let press = |at, pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for k in 0..path.len() + 5 {
            let mut events = vec![];
            if (3..path.len() + 3).contains(&k) {
                s.push(path[k - 3]);
                events.push(Event::MouseMoved(path[k - 3]));
            }
            events.push(Event::PointerMoved(s.at));
            if k == 2 || k == path.len() + 3 {
                events.push(press(s.at, k == 2));
            }
            let input = RawInput { screen_rect: Some(room), time: Some(k as f64 / 60.0), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let r = ui.interact(Rect::from_center_size(from, vec2(120.0, 120.0)), egui::Id::unique("cube"), Sense::click_and_drag());
                let by = dragged(&mut hold, ui, &r, true);
                if r.dragged() {
                    sum += by;
                }
                clicked |= r.clicked();
                if !ui.input(|i| i.pointer.primary_down()) && let Some(h) = hold.take() {
                    h.release(true).into_iter().for_each(|t| ui.ctx().send_viewport_cmd(t));
                }
            });
            out.textures_delta.clear();
            out.viewport_output.values().for_each(|v| s.told(&v.commands));
        }
        (clicked, sum, s.at)
    }

    /// A click stays a click, also with a hand that shakes a little; a drag turns by all of its
    /// way but the little that made it one, and leaves the pointer where it was.
    #[test]
    fn clicks_and_drags_on_the_cube() {
        let from = pos2(1330.0, 72.0);
        assert_eq!(cube(&[Vec2::ZERO; 6]), (true, Vec2::ZERO, from));
        assert_eq!(cube(&[vec2(1.0, 0.0), vec2(0.0, 2.0), Vec2::ZERO]), (true, Vec2::ZERO, from + vec2(1.0, 2.0)));
        for by in [vec2(3.0, 1.0), vec2(40.0, -5.0)] {
            let (clicked, sum, at) = cube(&[by; 60]);
            assert!(!clicked && at == from, "{by} {at:?}");
            assert!((by * 60.0 - sum).length() < 7.0, "{by} {sum:?}");
        }
    }

    #[test]
    fn a_drag_never_runs_out_of_room() {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        let from = pos2(1330.0, 72.0);
        let mut s = Screen { at: from, room, moves: true, locked: false };
        let (mut h, tell) = Hold::take(from);
        assert_eq!(tell.is_empty(), cfg!(windows));
        // 9,000 points to the right and 3,000 up, from beside the right edge, nothing lost
        let mut sum = Vec2::ZERO;
        for k in 0..300 {
            s.push(vec2(30.0, -10.0));
            assert!(room.shrink(1.0).contains(s.at) || k == 0, "{:?}", s.at);
            let m = h.step(Some(s.at), vec2(30.0, -10.0), room, k as f64 / 60.0);
            sum += m.by;
            s.told(&m.tell);
        }
        assert!((sum - vec2(9000.0, -3000.0)).length() < 0.5, "{sum:?}");
        s.told(&h.release(true));
        assert!(s.at == from && !s.locked);
    }

    /// Frames that take long, a fast mouse stopped by edges, and movement between what a frame
    /// saw and its moving the pointer: all of it counts, once.
    #[test]
    fn slow_frames_and_fast_mice_lose_nothing() {
        for twice in [1.0, 2.0] {
            slow_frames(twice);
        }
    }

    fn slow_frames(counts: f32) {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 768.0));
        let from = pos2(646.0, 305.0);
        let mut s = Screen { at: from, room, moves: true, locked: false };
        let (mut h, _) = Hold::take(from);
        let (mut sum, mut raw) = (Vec2::ZERO, Vec2::ZERO);
        let mut told: Vec<ViewportCommand> = vec![];
        for k in 0..160 {
            // slowly at first, which shows how the mouse counts
            let by = if k < 8 { vec2(5.0, 0.0) } else if k < 157 { vec2(157.0, 0.0) } else { Vec2::ZERO };
            s.push(by);
            raw += by * counts;
            // what the last frame asked for happens late, and a frame is every fourth step
            if k % 4 == 1 {
                s.told(&std::mem::take(&mut told));
            }
            if k % 4 == 3 {
                let m = h.step(Some(s.at), std::mem::take(&mut raw), room, k as f64 * 0.03);
                sum += m.by;
                told = m.tell;
            }
        }
        assert!((sum - vec2(8.0 * 5.0 + 149.0 * 157.0, 0.0)).length() < 0.5, "{sum:?}");
    }

    #[test]
    fn putting_it_back_does_not_jerk_the_view() {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        let (mut h, _) = Hold::take(pos2(1330.0, 300.0));
        // without the mouse's own movement the pointer has to do
        let m = h.step(Some(pos2(1380.0, 300.0)), Vec2::ZERO, room, 0.0);
        assert_eq!((m.by, m.tell.as_slice()), (vec2(50.0, 0.0), &[ViewportCommand::CursorPosition(room.center())][..]));
        // one from before it was moved, then one a little past the middle
        let m = h.step(Some(pos2(1390.0, 300.0)), Vec2::ZERO, room, 0.01);
        assert!(m.by == vec2(10.0, 0.0) && m.tell.is_empty());
        let m = h.step(Some(room.center() + vec2(7.0, 0.0)), Vec2::ZERO, room, 0.02);
        assert_eq!(m.by, vec2(7.0, 0.0));
        // in the middle part the pointer's own speed counts, not the mouse's
        let m = h.step(Some(room.center() + vec2(27.0, 0.0)), vec2(8.0, 0.0), room, 0.03);
        assert!(m.by == vec2(20.0, 0.0) && m.tell.is_empty());
        // nothing at all from the pointer is no movement
        assert_eq!(h.step(None, vec2(5.0, 5.0), room, 0.04).by, Vec2::ZERO);
    }

    #[test]
    fn a_system_that_moves_no_pointers_gets_it_locked() {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        let mut s = Screen { at: pos2(1330.0, 72.0), room, moves: false, locked: false };
        let (mut h, _) = Hold::take(s.at);
        let mut late = Vec2::ZERO;
        for k in 0..120 {
            s.push(vec2(30.0, 0.0));
            let m = h.step(Some(s.at), vec2(30.0, 0.0), room, k as f64 / 60.0);
            if k >= 60 {
                late += m.by;
            }
            s.told(&m.tell);
        }
        assert!(s.locked && late == vec2(1800.0, 0.0), "{late:?}");
        assert_eq!(h.release(false), [ViewportCommand::CursorGrab(CursorGrab::None)]);
    }
}
