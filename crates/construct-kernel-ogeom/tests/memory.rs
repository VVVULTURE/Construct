//! What one operation may ask for at once. A fault here must not take the machine down with it:
//! the test ends itself before the memory is given.
use construct_geom::*;
use construct_kernel_ogeom::OgeomSession;
use glam::DVec3;
use std::alloc::{GlobalAlloc, Layout, System};

struct Watched;

fn look(bytes: usize) {
    if bytes > 500 << 20 {
        eprintln!("{} MB were asked for at once", bytes >> 20);
        std::process::exit(7);
    }
}

// SAFETY: every call goes to the system's allocator as it came.
unsafe impl GlobalAlloc for Watched {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        look(l.size());
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, bytes: usize) -> *mut u8 {
        look(bytes);
        unsafe { System.realloc(p, l, bytes) }
    }
}

#[global_allocator]
static WATCHED: Watched = Watched;

/// A box with a torus on it and one edge to round, where the kernel asks in a band of a millionth
/// of a millimetre on which side a point lies. It drew the torus as fine as that: over 60 GB.
#[test]
fn rounding_an_edge_at_a_torus_takes_little_memory() {
    let mut s = OgeomSession::new();
    let a = s.primitive(&Primitive::Box { dx: 30.0, dy: 30.0, dz: 30.0 }, &Frame3 { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Y }).unwrap().body;
    let on = Frame3 { origin: DVec3::new(28.2, 0.0, 0.5), x: DVec3::X, y: DVec3::Z };
    let b = s.primitive(&Primitive::Torus { major: 20.0, minor: 5.0 }, &on).unwrap().body;
    let one = s.boolean(a, b, BoolOp::Union).unwrap().body;
    let middle = DVec3::new(30.0, 5.0, 20.4152);
    let edge = s.edges(one).unwrap().into_iter().find(|e| (s.edge_info(*e).unwrap().mid - middle).length() < 1e-3).unwrap();
    // it may be refused, as it is now; what comes out has to be sound
    if let Ok(round) = s.fillet(one, &[edge], 1.0) {
        assert_eq!(s.check(round.body).unwrap(), Vec::<String>::new());
    }
}
