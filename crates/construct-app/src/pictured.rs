//! The pictures on bodies and faces in the live view: read once, and packed for its shader.

use super::*;
use construct_io::Pictured;
use construct_render::{Cover, Layer, Picture, gpu as packing};

/// The longer side of a picture in the view.
const SIDE: usize = 1024;

/// The surfaces of a body with pictures: which face's decals it has, and whether the picture all
/// over the body, with what the shader knows it by.
type Surfaces = std::collections::HashMap<(Option<u32>, bool), u32>;

#[derive(Default)]
pub struct Shown {
    key: u64,
    /// What was read, and from which bytes: another design may have another of the same name.
    read: std::collections::HashMap<String, (Vec<u8>, Option<Arc<Picture>>)>,
    used: Vec<Arc<Picture>>,
    first: Vec<[u32; 2]>,
    pub pixels: Arc<Vec<[u32; 4]>>,
    pub rows: Vec<[u32; 4]>,
    bodies: std::collections::HashMap<BodyId, (Pictured, Surfaces)>,
}

impl Shown {
    /// Works out what is on the bodies, once for each state of the design. `most` is how many
    /// bytes of pixels the graphics card takes.
    pub fn update(&mut self, doc: &Document, scene: &construct_model::engine::Scene, rev: u64, most: usize) {
        if doc.decals.is_empty() && doc.body_pictures.is_empty() {
            if self.key != 0 {
                *self = Shown::default();
            }
            return;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (rev, format!("{:?}{:?}{:?}", doc.decals, doc.body_pictures, doc.face_looks)).hash(&mut h);
        let key = h.finish().max(1);
        if key == self.key {
            return;
        }
        self.key = key;
        let files: std::collections::BTreeSet<&String> = doc.decals.iter().map(|d| &d.picture).chain(doc.body_pictures.values().map(|p| &p.picture)).collect();
        self.read.retain(|n, (b, _)| files.contains(n) && doc.attachments.get(n) == Some(b));
        for n in files {
            if let Some(b) = doc.attachments.get(n).filter(|_| !self.read.contains_key(n)) {
                self.read.insert(n.clone(), (b.clone(), Picture::read(b).ok().map(|p| Arc::new(p.at_most(SIDE)))));
            }
        }
        // smaller until they fit, with a third more for the smaller sizes of each
        let mut side = SIDE;
        while side > 1 && self.read.values().flat_map(|r| &r.1).map(|p| p.size()[0] * p.size()[1] * 6).sum::<usize>() > most {
            side /= 2;
            for p in self.read.values_mut().flat_map(|r| &mut r.1) {
                *p = Arc::new(Picture::clone(p).at_most(side));
            }
        }
        let mut read: construct_io::Pictures = self.read.iter().map(|(n, (_, p))| (n.clone(), p.clone())).collect();
        self.bodies.clear();
        // every surface there is: with the picture of the body or without, and each face of decals
        let mut all: Vec<(BodyId, (Option<u32>, bool), Option<Cover>, Vec<Layer>)> = vec![];
        for b in scene.bodies.iter().filter(|b| b.visible) {
            let p = Pictured::of(b, doc, &mut read);
            let looks = doc.face_looks.get(&b.id);
            if p.cover.is_some() {
                all.push((b.id, (None, true), p.cover.clone(), vec![]));
            }
            let faces: std::collections::BTreeSet<u32> = p.layers.iter().map(|l| l.0).collect();
            for f in faces {
                let covered = p.cover.is_some() && b.face_names.get(f as usize).is_none_or(|n| looks.is_none_or(|l| !l.contains_key(n)));
                all.push((b.id, (Some(f), covered), p.cover.clone().filter(|_| covered), p.on(Some(f))));
            }
            if p.cover.is_some() || !p.layers.is_empty() {
                self.bodies.insert(b.id, (p, Surfaces::new()));
            }
        }
        let on: Vec<packing::On> = all.iter().map(|(_, _, c, l)| (c.as_ref(), l.as_slice())).collect();
        let used = packing::pictures(&on);
        if used.len() != self.used.len() || used.iter().zip(&self.used).any(|(a, b)| !Arc::ptr_eq(a, b)) {
            let (first, pixels) = packing::pixels(&used, 16);
            (self.used, self.first, self.pixels) = (used, first, Arc::new(pixels));
        }
        let packed = packing::pack(&on, &self.used, &self.first, 0, |_| 0);
        for ((b, s, ..), on) in all.iter().zip(&packed.on) {
            self.bodies.get_mut(b).expect("put in above").1.insert(*s, *on);
        }
        self.rows = packed.rows;
    }

    /// The pictures of a body, if it has any.
    pub fn body(&self, b: BodyId) -> Option<&(Pictured, Surfaces)> {
        self.bodies.get(&b)
    }
}
