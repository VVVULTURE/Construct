//! Edges and what is known of them, quickly found: a cage cut fine has hundreds of thousands.

use super::Edge;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Index;

/// For keys of a few small numbers. They are the design's own, so nobody can choose them to be slow.
#[derive(Default, Clone, Copy)]
pub struct Quick(u64);

impl Quick {
    fn mix(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        // the map goes by the lowest and the highest bits
        self.0 ^ (self.0 >> 32)
    }
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.mix(u64::from(*b)));
    }
    fn write_u32(&mut self, v: u32) {
        self.mix(u64::from(v));
    }
    fn write_i64(&mut self, v: i64) {
        self.mix(v as u64);
    }
    fn write_usize(&mut self, v: usize) {
        self.mix(v as u64);
    }
}

pub type HashMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<Quick>>;

/// Each edge of a cage with the faces beside it, in the order of the edges.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Edges {
    keys: Vec<Edge>,
    /// Where the faces of each edge begin, and the end of the last.
    from: Vec<u32>,
    faces: Vec<u32>,
    /// Where the edges begin whose lower point is this one, and the end of the last.
    low: Vec<u32>,
}

impl Edges {
    /// From each side of each face, the faces in their order.
    pub(crate) fn new(points: usize, sides: Vec<(Edge, u32)>) -> Edges {
        // by the lower point first, then those few by the other: the sides stay in order
        let mut low = vec![0u32; points + 1];
        for (e, _) in &sides {
            low[e[0] as usize + 1] += 1;
        }
        for i in 0..points {
            low[i + 1] += low[i];
        }
        let mut at = low.clone();
        let mut all = vec![([0; 2], 0); sides.len()];
        for s in sides {
            let to = &mut at[s.0[0] as usize];
            all[*to as usize] = s;
            *to += 1;
        }
        let mut out = Edges { keys: Vec::with_capacity(all.len() / 2 + 1), from: Vec::with_capacity(all.len() / 2 + 2), faces: Vec::with_capacity(all.len()), low: Vec::with_capacity(points + 1) };
        for p in 0..points {
            out.low.push(out.keys.len() as u32);
            let some = &mut all[low[p] as usize..low[p + 1] as usize];
            some.sort_by_key(|s| s.0[1]);
            for (e, f) in some {
                if out.keys.last() != Some(e) {
                    out.keys.push(*e);
                    out.from.push(out.faces.len() as u32);
                }
                out.faces.push(*f);
            }
        }
        out.low.push(out.keys.len() as u32);
        out.from.push(out.faces.len() as u32);
        out
    }

    /// Which one of them an edge is.
    pub fn place(&self, e: &Edge) -> Option<usize> {
        let (a, b) = (*self.low.get(e[0] as usize)? as usize, *self.low.get(e[0] as usize + 1)? as usize);
        self.keys[a..b].iter().position(|k| k == e).map(|i| a + i)
    }

    fn beside(&self, i: usize) -> &[u32] {
        &self.faces[self.from[i] as usize..self.from[i + 1] as usize]
    }

    pub fn get(&self, e: &Edge) -> Option<&[u32]> {
        self.place(e).map(|i| self.beside(i))
    }

    pub fn contains_key(&self, e: &Edge) -> bool {
        self.place(e).is_some()
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn keys(&self) -> std::slice::Iter<'_, Edge> {
        self.keys.iter()
    }

    pub fn into_keys(self) -> std::vec::IntoIter<Edge> {
        self.keys.into_iter()
    }

    pub fn values(&self) -> impl Iterator<Item = &[u32]> {
        (0..self.len()).map(|i| self.beside(i))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Edge, &[u32])> {
        self.keys.iter().zip(self.values())
    }
}

impl Index<&Edge> for Edges {
    type Output = [u32];
    fn index(&self, e: &Edge) -> &[u32] {
        self.get(e).expect("an edge of the cage")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Cage, edge};
    use std::collections::BTreeMap;

    #[test]
    fn edges_are_as_a_map_has_them() {
        for c in [Cage::ball(5.0, 3), Cage::torus(9.0, 2.0, 7, 5), Cage::plane([4.0, 6.0], [3, 5])] {
            let mut map: BTreeMap<Edge, Vec<u32>> = BTreeMap::new();
            for (k, f) in c.faces.iter().enumerate() {
                for i in 0..f.len() {
                    map.entry(edge(f[i], f[(i + 1) % f.len()])).or_default().push(k as u32);
                }
            }
            let l = c.links().edges;
            assert!(l.iter().map(|(e, f)| (*e, f.to_vec())).eq(map.clone()) && l.len() == map.len());
            for (i, (e, f)) in map.iter().enumerate() {
                assert!(l[e] == f[..] && l.place(e) == Some(i));
            }
            assert!(!l.contains_key(&[0, 0]) && l.get(&[u32::MAX - 1, u32::MAX]).is_none());
        }
    }
}
