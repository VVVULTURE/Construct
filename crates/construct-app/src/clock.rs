//! How long the graphics card itself takes for the view and its shadows, by its own clock. One
//! frame at a time is timed, and read some frames later, so that nothing waits for it.

use egui_wgpu::wgpu;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// What the app asks for and gets.
#[derive(Default)]
pub struct Asked {
    /// The next frame is to be timed.
    pub want: AtomicBool,
    /// Seconds, and whether the frame had shadows.
    pub took: Mutex<Vec<(f32, bool)>>,
}

const VIEW: u8 = 1;
const MAPS: u8 = 2;

#[derive(PartialEq)]
enum At {
    Idle,
    /// This frame is timed.
    Drawn,
    /// Its times are on their way to where they can be read.
    Mapped,
}

pub struct Timer {
    /// The begin and the end of the view, then of the maps of its shadows.
    pub times: wgpu::QuerySet,
    whole: wgpu::Buffer,
    read: wgpu::Buffer,
    /// Seconds to a tick.
    tick: f32,
    at: At,
    /// Which of the two were there.
    seen: AtomicU8,
    shadows: bool,
    /// 1: can be read, 2: cannot.
    ready: Arc<AtomicU8>,
}

/// What a device needs to have for it, of what the card offers.
pub fn features(card: wgpu::Features) -> wgpu::Features {
    let need = wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES;
    if card.contains(need) { need } else { wgpu::Features::empty() }
}

impl Timer {
    /// None: the device has no such clock.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Timer> {
        if features(device.features()).is_empty() {
            return None;
        }
        let times = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("times"), ty: wgpu::QueryType::Timestamp, count: 4 });
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some("times"), size: 32, usage, mapped_at_creation: false });
        Some(Timer {
            times,
            whole: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST),
            read: buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
            tick: queue.get_timestamp_period() * 1e-9,
            at: At::Idle,
            seen: AtomicU8::new(0),
            shadows: false,
            ready: Default::default(),
        })
    }

    /// Before a frame is drawn: goes on with the one timed last, or times this one.
    pub fn before(&mut self, device: &wgpu::Device, enc: &mut wgpu::CommandEncoder, asked: &Asked, shadows: bool) {
        match self.at {
            At::Idle => {}
            At::Drawn => {
                let seen = self.seen.load(Relaxed);
                // (a view that was not painted has no times, and is not asked for them)
                self.at = if seen & VIEW == 0 { At::Idle } else { At::Mapped };
                if self.at == At::Mapped {
                    enc.clear_buffer(&self.whole, 0, None);
                    enc.resolve_query_set(&self.times, 0..if seen & MAPS == 0 { 2 } else { 4 }, &self.whole, 0);
                    enc.copy_buffer_to_buffer(&self.whole, 0, &self.read, 0, 32);
                    self.ready.store(0, Relaxed);
                    let ready = self.ready.clone();
                    enc.map_buffer_on_submit(&self.read, wgpu::MapMode::Read, .., move |r| ready.store(if r.is_ok() { 1 } else { 2 }, Relaxed));
                }
            }
            At::Mapped => {
                let _ = device.poll(wgpu::PollType::Poll);
                match self.ready.load(Relaxed) {
                    0 => {}
                    1 => {
                        let t: [u64; 4] = bytemuck::pod_read_unaligned(&self.read.slice(..).get_mapped_range().expect("it is mapped"));
                        self.read.unmap();
                        let took = (t[1].saturating_sub(t[0]) + t[3].saturating_sub(t[2])) as f32 * self.tick;
                        asked.took.lock().unwrap_or_else(|e| e.into_inner()).push((took, self.shadows));
                        self.at = At::Idle;
                    }
                    _ => self.at = At::Idle,
                }
            }
        }
        if self.at == At::Idle && asked.want.swap(false, Relaxed) {
            self.at = At::Drawn;
            self.shadows = shadows;
            self.seen.store(0, Relaxed);
        }
    }

    /// The maps of the shadows are drawn in this frame: where their times go, if it is timed.
    pub fn maps(&self) -> Option<&wgpu::QuerySet> {
        (self.at == At::Drawn).then(|| {
            self.seen.fetch_or(MAPS, Relaxed);
            &self.times
        })
    }

    /// At the begin and at the end of the view.
    pub fn view(&self, pass: &mut wgpu::RenderPass<'static>, end: bool) {
        if self.at == At::Drawn {
            pass.write_timestamp(&self.times, u32::from(end));
            if end {
                self.seen.fetch_or(VIEW, Relaxed);
            }
        }
    }
}
