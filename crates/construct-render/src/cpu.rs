//! The path tracer on the processor, a few samples at a time in threads of its own: for
//! computers without a graphics card, or with one that failed.

use crate::{Camera, Image, Scene, Settings, Tally};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

struct Shared {
    stop: AtomicBool,
    samples: AtomicU32,
    /// The picture so far, by how many samples it has.
    image: Mutex<Option<Arc<Image>>>,
}

/// A render that refines in the background until it has its samples, is stopped or dropped.
pub struct CpuRender {
    shared: Arc<Shared>,
    size: (u32, u32),
}

/// How long a round of samples may take, so that the picture is seen to refine.
const ROUND: f64 = 0.4;

impl CpuRender {
    /// Starts rendering to `target` samples per pixel, or on and on; `each` is called after
    /// every round. The size is that of `s`.
    pub fn start(scene: Scene, cam: Camera, s: Settings, target: Option<u32>, each: impl Fn() + Send + 'static) -> Result<CpuRender, String> {
        let shared = Arc::new(Shared { stop: AtomicBool::new(false), samples: AtomicU32::new(0), image: Mutex::new(None) });
        let of = shared.clone();
        let mut tally = Tally::new(&s);
        std::thread::Builder::new()
            .name("render".into())
            .spawn(move || {
                let mut round = 1;
                while target.is_none_or(|t| tally.samples < t) && tally.samples < u32::MAX / 2 {
                    let n = target.map_or(round, |t| round.min(t - tally.samples));
                    let since = Instant::now();
                    if !tally.add(&scene, &cam, &s, n, None, Some(&of.stop)) {
                        return;
                    }
                    let one = since.elapsed().as_secs_f64() / f64::from(n);
                    round = ((ROUND / one.max(1e-6)) as u32).clamp(1, 64);
                    *of.image.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(tally.image(&s)));
                    of.samples.store(tally.samples, Ordering::Release);
                    each();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(CpuRender { shared, size: (s.width.max(1) as u32, s.height.max(1) as u32) })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Samples per pixel of the picture so far.
    pub fn samples(&self) -> u32 {
        self.shared.samples.load(Ordering::Acquire)
    }

    /// The picture so far; none before the first round is done.
    pub fn image(&self) -> Option<Arc<Image>> {
        self.shared.image.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Ends it within a row or so of pixels; what there is stays.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for CpuRender {
    fn drop(&mut self) {
        self.stop();
    }
}
