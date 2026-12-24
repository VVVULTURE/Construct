//! Boxes round the triangles and edges of display meshes, a few dozen in each in the order they
//! are in, so that finding what is under the pointer passes by nearly all of a large design.

use construct_geom::BodyMesh;
use glam::{DMat4, DVec2, DVec3, DVec4};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Weak};

/// Triangles, or pieces of edges, to a box, and boxes to a larger one.
const EACH: usize = 64;

/// The lowest and the highest of some places.
#[derive(Clone, Copy, Debug)]
pub struct Bounds(DVec3, DVec3);

impl Bounds {
    const NONE: Bounds = Bounds(DVec3::INFINITY, DVec3::NEG_INFINITY);

    fn with(self, o: Bounds) -> Bounds {
        Bounds(self.0.min(o.0), self.1.max(o.1))
    }

    fn of<'a>(p: impl Iterator<Item = &'a [f32; 3]>) -> Bounds {
        p.fold(Bounds::NONE, |b, p| {
            let p = DVec3::from_array(p.map(f64::from));
            Bounds(b.0.min(p), b.1.max(p))
        })
    }

    /// Whether a ray may meet something in it: never a wrong no, so with room for rounding.
    pub fn met(&self, o: DVec3, d: DVec3) -> bool {
        if self.0.x > self.1.x {
            return false;
        }
        let room = 1e-7 * (self.0.abs().max(self.1.abs()).max_element() + (self.1 - self.0).max_element() + o.abs().max_element()) + 1e-9;
        let (lo, hi) = (self.0 - room - o, self.1 + room - o);
        let (mut from, mut to) = (0f64, f64::INFINITY);
        for i in 0..3 {
            if d[i] == 0.0 {
                if lo[i] > 0.0 || hi[i] < 0.0 {
                    return false;
                }
                continue;
            }
            let (a, b) = (lo[i] / d[i], hi[i] / d[i]);
            (from, to) = (from.max(a.min(b)), to.min(a.max(b)));
        }
        from <= to
    }
}

/// How a view puts places on the screen.
pub struct Onto {
    pub m: DMat4,
    pub size: DVec2,
}

impl Onto {
    /// As `Camera::project`.
    pub fn at(&self, p: DVec3) -> Option<DVec2> {
        let c = self.m * DVec4::new(p.x, p.y, p.z, 1.0);
        if c.w <= 1e-9 {
            return None;
        }
        let ndc = c.truncate() / c.w;
        Some(DVec2::new((ndc.x + 1.0) * 0.5 * self.size.x, (1.0 - ndc.y) * 0.5 * self.size.y))
    }

    /// Whether something in the box may be within `room` pixels of a place on the screen.
    pub fn close(&self, b: &Bounds, px: DVec2, room: f64) -> bool {
        if b.0.x > b.1.x {
            return false;
        }
        let (mut lo, mut hi) = (DVec2::INFINITY, DVec2::NEG_INFINITY);
        for i in 0..8 {
            let pick = |bit: usize, a: f64, b: f64| if i >> bit & 1 == 0 { a } else { b };
            // partly behind the eye, it may be anywhere
            let Some(q) = self.at(DVec3::new(pick(0, b.0.x, b.1.x), pick(1, b.0.y, b.1.y), pick(2, b.0.z, b.1.z))) else { return true };
            (lo, hi) = (lo.min(q), hi.max(q));
        }
        let room = room + 1.0;
        px.cmpge(lo - room).all() && px.cmple(hi + room).all()
    }
}

pub struct Near {
    /// Round the triangles, and round the edges.
    pub whole: Bounds,
    pub lines: Bounds,
    tris: Vec<Bounds>,
    more: Vec<Bounds>,
    edges: Vec<(Range<usize>, Bounds)>,
}

impl Near {
    fn new(m: &BodyMesh) -> Near {
        let tris: Vec<Bounds> = m.indices.chunks(3 * EACH).map(|c| Bounds::of(c.iter().map(|i| &m.positions[*i as usize]))).collect();
        let more: Vec<Bounds> = tris.chunks(EACH).map(|c| c.iter().fold(Bounds::NONE, |a, b| a.with(*b))).collect();
        let mut edges: Vec<(Range<usize>, Bounds)> = vec![];
        let mut held = EACH;
        for (i, (_, pts)) in m.edges.iter().enumerate() {
            if held >= EACH {
                edges.push((i..i, Bounds::NONE));
                held = 0;
            }
            held += pts.len();
            let last = edges.last_mut().expect("one was just put there");
            *last = (last.0.start..i + 1, last.1.with(Bounds::of(pts.iter())));
        }
        let all = |b: &mut dyn Iterator<Item = &Bounds>| b.fold(Bounds::NONE, |a, b| a.with(*b));
        Near { whole: all(&mut more.iter()), lines: all(&mut edges.iter().map(|e| &e.1)), tris, more, edges }
    }

    /// The triangles a ray may meet, in their order.
    pub fn triangles(&self, o: DVec3, d: DVec3) -> impl Iterator<Item = usize> + '_ {
        let boxes = self.more.iter().enumerate().filter(move |b| b.1.met(o, d)).flat_map(|(i, _)| i * EACH..((i + 1) * EACH).min(self.tris.len()));
        boxes.filter(move |i| self.tris[*i].met(o, d)).flat_map(|i| i * EACH..(i + 1) * EACH)
    }

    /// The edges that may be within `room` pixels of a place on the screen, in their order.
    pub fn edges<'a>(&'a self, on: &'a Onto, px: DVec2, room: f64) -> impl Iterator<Item = usize> + 'a {
        self.edges.iter().filter(move |e| on.close(&e.1, px, room)).flat_map(|e| e.0.clone())
    }
}

thread_local! {
    /// By the mesh's address, which nothing else gets as long as the weak reference is kept.
    static KEPT: RefCell<HashMap<usize, (Weak<BodyMesh>, Arc<Near>)>> = Default::default();
}

/// The boxes of a mesh, made when they are first asked for.
pub fn near(m: &Arc<BodyMesh>) -> Arc<Near> {
    let key = Arc::as_ptr(m) as usize;
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if let Some((_, n)) = k.get(&key) {
            return n.clone();
        }
        // those of meshes that are gone go when there are twice as many as there were
        if k.len() == k.capacity() {
            k.retain(|_, (of, _)| of.strong_count() > 0);
        }
        let n = Arc::new(Near::new(m));
        k.insert(key, (Arc::downgrade(m), n.clone()));
        n
    })
}
