//! Threads the kernel keeps for the life of the program. Left to itself it starts new ones for
//! every stage, thousands a second in a rounding: each costs more than the work it takes over,
//! and programs that keep a record of what is started cannot keep up.

use ogeom::core::parallel::{self, Pool};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

struct Kept {
    threads: rayon::ThreadPool,
    /// How many of them have nothing to do.
    free: AtomicUsize,
}

impl Kept {
    fn new(n: usize) -> Option<Kept> {
        let threads = rayon::ThreadPoolBuilder::new().num_threads(n).thread_name(|i| format!("kernel {i}")).build().ok()?;
        Some(Kept { threads, free: AtomicUsize::new(n) })
    }
}

/// Gives the helpers taken back, whatever happens.
struct Taken<'a>(&'a AtomicUsize, usize);

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        self.0.fetch_add(self.1, SeqCst);
    }
}

impl Pool for Kept {
    fn workers(&self) -> usize {
        // the one who calls works too
        self.threads.current_num_threads() + 1
    }

    fn broadcast(&self, copies: usize, job: &(dyn Fn() + Sync)) {
        // only those that are free: nobody waits for the end of somebody else's work
        let mut got = 0;
        // (newer compilers call it `try_update`, which Rust 1.90 does not have)
        #[allow(deprecated)]
        let _ = self.free.fetch_update(SeqCst, SeqCst, |free| {
            got = free.min(copies.saturating_sub(1));
            Some(free - got)
        });
        let _back = Taken(&self.free, got);
        if got == 0 {
            return job();
        }
        // (called from inside another rayon pool, this may do other work of that pool while it
        // waits: hold no lock over a call of the kernel there)
        self.threads.in_place_scope(|s| {
            (0..got).for_each(|_| s.spawn(|_| job()));
            job();
        });
    }
}

/// Lends the kernel the threads kept here; once is enough.
pub(crate) fn lend() {
    static KEPT: OnceLock<Option<Kept>> = OnceLock::new();
    let kept = KEPT.get_or_init(|| {
        let n = std::thread::available_parallelism().map_or(1, usize::from);
        Kept::new(n.saturating_sub(1)).filter(|_| n > 1)
    });
    if let Some(k) = kept {
        parallel::set_pool(k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Mutex;

    #[test]
    fn the_same_threads_work_again_and_again() {
        lend();
        let seen = Mutex::new(HashSet::new());
        let items: Vec<u64> = (0..64).collect();
        for _ in 0..200 {
            let out = parallel::map_ordered(&items, |i, x| {
                seen.lock().unwrap().insert(std::thread::current().id());
                std::hint::black_box((0..200).sum::<u64>());
                x * 2 + i as u64
            });
            assert!(out.iter().enumerate().all(|(i, v)| *v == 3 * i as u64));
        }
        assert!(seen.lock().unwrap().len() <= std::thread::available_parallelism().unwrap().get());
    }

    #[test]
    fn many_at_once_and_a_panic_leave_it_whole() {
        let k = Kept::new(3).unwrap();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..200 {
                        let n = AtomicUsize::new(0);
                        k.broadcast(4, &|| {
                            n.fetch_add(1, SeqCst);
                        });
                        assert!((1..=4).contains(&n.load(SeqCst)));
                    }
                });
            }
        });
        assert_eq!(k.free.load(SeqCst), 3);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| k.broadcast(4, &|| panic!("meant"))));
        assert_eq!(k.free.load(SeqCst), 3);
        k.broadcast(4, &|| {});
    }
}
