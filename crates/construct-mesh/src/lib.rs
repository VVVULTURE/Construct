//! Triangle meshes: reading, writing, analysing and repairing them.
//!
//! Readers treat files as untrusted data: sizes are checked against the file length before
//! anything is allocated, counts are capped, and malformed input is an error, never a panic.

pub mod compare;
pub mod cut;
pub mod groups;
pub mod lattice;
pub mod level;
pub mod simplify;

use glam::DVec3;
use std::collections::HashMap;
use std::fmt::Write as _;

/// Most triangles a reader accepts: as many as 32-bit vertex numbers can tell apart.
pub const MAX_TRIANGLES: usize = u32::MAX as usize / 3;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TriMesh {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl TriMesh {
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
    pub fn tri(&self, i: usize) -> [DVec3; 3] {
        let v = |k: u32| {
            let p = self.positions[k as usize];
            DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
        };
        [
            v(self.indices[3 * i]),
            v(self.indices[3 * i + 1]),
            v(self.indices[3 * i + 2]),
        ]
    }
    /// Merges vertices no farther apart than `eps` (only those at the same place when it is 0).
    pub fn welded(&self, eps: f32) -> TriMesh {
        let mut out = TriMesh::default();
        let mut remap = Vec::with_capacity(self.positions.len());
        // a cell holds every place its corners could be merged into, unless it lies within `eps`
        // of the next one; `+ 0.0` makes one zero of the two that floats have
        let eps = eps as f64;
        let cell = if eps > 0.0 { eps * 8.0 } else { 0.0 };
        let mut map: HashMap<[u64; 3], Vec<u32>> = HashMap::new();
        for p in &self.positions {
            let at = p.map(|v| if cell > 0.0 { v as f64 / cell } else { v as f64 });
            let key = |v: f64| (if cell > 0.0 { v.floor() } else { v } + 0.0).to_bits();
            let near = |i: u32| {
                let q: [f32; 3] = out.positions[i as usize];
                cell == 0.0 || (0..3).map(|k| (q[k] as f64 - p[k] as f64).powi(2)).sum::<f64>() <= eps * eps
            };
            let ways = at.map(|v| if cell > 0.0 { [key(v - 0.125), key(v), key(v + 0.125)] } else { [key(v); 3] });
            let own = ways.map(|w| w[1]);
            let mut found = map.get(&own).and_then(|l| l.iter().copied().find(|i| near(*i)));
            if found.is_none() && ways.iter().any(|w| w[0] != w[1] || w[2] != w[1]) {
                'all: for x in ways[0] {
                    for y in ways[1] {
                        for z in ways[2] {
                            found = map.get(&[x, y, z]).and_then(|l| l.iter().copied().find(|i| near(*i)));
                            if found.is_some() {
                                break 'all;
                            }
                        }
                    }
                }
            }
            remap.push(found.unwrap_or_else(|| {
                let i = out.positions.len() as u32;
                out.positions.push(*p);
                map.entry(own).or_default().push(i);
                i
            }));
        }
        out.indices = self.indices.iter().map(|i| remap[*i as usize]).collect();
        out
    }
    /// How far apart two corners may be and still be one: 0.00001 mm, or on a mesh so large that
    /// the stored coordinates are coarser than that, two of their steps.
    pub fn slack(&self) -> f32 {
        let far = self.positions.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
        if far.is_finite() { (far * 2.5e-7).max(1e-5) } else { 1e-5 }
    }
    fn check(&self) -> Result<(), String> {
        if self.indices.len() % 3 != 0 {
            return Err("index count is not a multiple of 3".into());
        }
        if let Some(bad) = self
            .indices
            .iter()
            .find(|i| **i as usize >= self.positions.len())
        {
            return Err(format!("index {bad} is out of range"));
        }
        if self
            .positions
            .iter()
            .any(|p| p.iter().any(|v| !v.is_finite()))
        {
            return Err("the mesh has non-finite coordinates".into());
        }
        Ok(())
    }
}

// ---- STL --------------------------------------------------------------------------------

pub fn read_stl(bytes: &[u8]) -> Result<TriMesh, String> {
    // Binary when the size matches the triangle count; some binary files start with "solid".
    if bytes.len() >= 84 {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        let whole = n.checked_mul(50).map(|b| b + 84);
        // ASCII has no zero bytes; every binary file does, and some have a byte or two too many
        let text = starts_solid(bytes) && !bytes.contains(&0);
        if whole.is_none_or(|w| w > bytes.len()) && !text && bytes.contains(&0) {
            return Err(format!("the STL file is cut short: it should have {n} triangles, and there is room for {}", (bytes.len() - 84) / 50));
        }
        if whole == Some(bytes.len()) || (!text && whole.is_some_and(|w| w <= bytes.len())) {
            if n == 0 {
                return Err("the STL file has no triangles".into());
            }
            let mut m = TriMesh {
                positions: Vec::with_capacity(n * 3),
                indices: Vec::with_capacity(n * 3),
            };
            for t in 0..n {
                let o = 84 + t * 50 + 12;
                for v in 0..3 {
                    let f = |k: usize| {
                        f32::from_le_bytes(
                            bytes[o + v * 12 + k * 4..o + v * 12 + k * 4 + 4]
                                .try_into()
                                .unwrap(),
                        )
                    };
                    m.positions.push([f(0), f(1), f(2)]);
                    m.indices.push((t * 3 + v) as u32);
                }
            }
            let m = m.welded(0.0);
            m.check()?;
            return Ok(m);
        }
    }
    if !starts_solid(bytes) {
        return Err("not a valid STL file".into());
    }
    // names and comments come in any encoding
    let text = String::from_utf8_lossy(bytes);
    let mut ended = false;
    let mut m = TriMesh::default();
    let mut cur: Vec<[f32; 3]> = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        match it.next().map(str::to_ascii_lowercase).as_deref() {
            Some("vertex") => {
                let mut v = [0f32; 3];
                for c in &mut v {
                    *c = it
                        .next()
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| format!("line {}: bad vertex", ln + 1))?;
                }
                cur.push(v);
            }
            Some("endsolid" | "end") => ended = true,
            Some("solid" | "facet") => ended = false,
            Some("endloop") => {
                if cur.len() != 3 {
                    return Err(format!("line {}: a facet must have 3 vertices", ln + 1));
                }
                for v in cur.drain(..) {
                    m.indices.push(m.positions.len() as u32);
                    m.positions.push(v);
                }
                if m.triangle_count() > MAX_TRIANGLES {
                    return Err("too many triangles".into());
                }
            }
            _ => {}
        }
    }
    let m = m.welded(0.0);
    m.check()?;
    if !ended || !cur.is_empty() {
        return Err(format!("the STL file is cut short: it stops after {} triangles without its last line (endsolid)", m.triangle_count()));
    }
    if m.indices.is_empty() {
        return Err("the STL file has no triangles".into());
    }
    Ok(m)
}

/// Whether a file starts with the word "solid", in capitals or not, as ASCII STL does.
fn starts_solid(bytes: &[u8]) -> bool {
    let b = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).trim_ascii_start();
    b.get(..5).is_some_and(|w| w.eq_ignore_ascii_case(b"solid"))
}

fn normal(t: &[DVec3; 3]) -> DVec3 {
    (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero()
}

pub fn write_stl_binary(m: &TriMesh, header: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + m.triangle_count() * 50);
    let mut h = [0u8; 80];
    for (i, b) in header.bytes().take(80).enumerate() {
        h[i] = b;
    }
    // A header must not start with "solid", or readers may take the file for ASCII.
    if h.starts_with(b"solid") {
        h[0] = b'S';
    }
    out.extend_from_slice(&h);
    out.extend_from_slice(&(m.triangle_count() as u32).to_le_bytes());
    for i in 0..m.triangle_count() {
        let t = m.tri(i);
        let n = normal(&t);
        for v in [n, t[0], t[1], t[2]] {
            for c in [v.x, v.y, v.z] {
                out.extend_from_slice(&(c as f32).to_le_bytes());
            }
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

pub fn write_stl_ascii(m: &TriMesh, name: &str) -> String {
    let name: String = name.chars().filter(|c| c.is_ascii_graphic()).collect();
    let mut s = format!("solid {name}\n");
    for i in 0..m.triangle_count() {
        let t = m.tri(i);
        let n = normal(&t);
        let _ = writeln!(
            s,
            "  facet normal {:e} {:e} {:e}\n    outer loop",
            n.x, n.y, n.z
        );
        for v in t {
            let _ = writeln!(
                s,
                "      vertex {:e} {:e} {:e}",
                v.x as f32, v.y as f32, v.z as f32
            );
        }
        s.push_str("    endloop\n  endfacet\n");
    }
    let _ = writeln!(s, "endsolid {name}");
    s
}

// ---- OBJ --------------------------------------------------------------------------------

pub fn read_obj(bytes: &[u8]) -> Result<TriMesh, String> {
    // names and comments come in any encoding
    let text = String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes));
    let mut m = TriMesh::default();
    let mut lines = text.lines().enumerate();
    while let Some((ln, line)) = lines.next() {
        // a backslash at the end carries a record on in the next line
        let mut line = std::borrow::Cow::Borrowed(line);
        while !line.starts_with('#') && line.trim_end().ends_with('\\') {
            let l = line.trim_end().trim_end_matches('\\').to_string();
            line = (l + " " + lines.next().map_or("", |n| n.1)).into();
        }
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => {
                let mut v = [0f32; 3];
                for c in &mut v {
                    *c = it
                        .next()
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| format!("line {}: bad vertex", ln + 1))?;
                }
                m.positions.push(v);
            }
            Some("f") => {
                let n = m.positions.len() as i64;
                let idx: Result<Vec<u32>, String> = it
                    .map(|tok| {
                        let i: i64 = tok
                            .split('/')
                            .next()
                            .and_then(|s| s.parse().ok())
                            .ok_or_else(|| format!("line {}: bad face index", ln + 1))?;
                        let k = if i < 0 { n + i } else { i - 1 };
                        if k < 0 || k >= n {
                            return Err(format!("line {}: face index {i} out of range", ln + 1));
                        }
                        Ok(k as u32)
                    })
                    .collect();
                let idx = idx?;
                if idx.len() < 3 {
                    return Err(format!("line {}: a face needs 3 vertices", ln + 1));
                }
                let at: Vec<DVec3> = idx.iter().map(|i| DVec3::from(m.positions[*i as usize].map(f64::from))).collect();
                for t in polygon(&at) {
                    m.indices.extend(t.map(|k| idx[k]));
                }
                if m.triangle_count() > MAX_TRIANGLES {
                    return Err("too many triangles".into());
                }
            }
            _ => {}
        }
    }
    m.check()?;
    if m.indices.is_empty() {
        return Err("the OBJ file has no faces".into());
    }
    Ok(m)
}

/// The triangles of a polygon with `p` as corners, facing as it does: all from the first corner
/// where that covers it, else cut off corner by corner.
fn polygon(p: &[DVec3]) -> Vec<[usize; 3]> {
    let n = p.len();
    let fan = || (1..n - 1).map(|k| [0, k, k + 1]).collect::<Vec<_>>();
    let cross = |t: [usize; 3]| (p[t[1]] - p[t[0]]).cross(p[t[2]] - p[t[0]]);
    let up = fan().into_iter().map(cross).sum::<DVec3>().normalize_or_zero();
    let size = p.iter().map(|q| q.distance(p[0])).fold(0.0, f64::max);
    let flat = 1e-12 * size * size;
    if n == 3 || up == DVec3::ZERO || fan().into_iter().all(|t| cross(t).dot(up) > flat) {
        return fan();
    }
    let mut left: Vec<usize> = (0..n).collect();
    let mut out = Vec::with_capacity(n - 2);
    while left.len() > 3 {
        let m = left.len();
        let at = |i: usize| [left[(i + m - 1) % m], left[i], left[(i + 1) % m]];
        let ear = |i: &usize| {
            let t = at(*i);
            cross(t).dot(up) > flat
                && left.iter().all(|&q| {
                    t.iter().any(|&c| c == q || p[c] == p[q]) || (0..3).any(|k| cross([t[k], t[(k + 1) % 3], q]).dot(up) < -flat)
                })
        };
        // a polygon that crosses itself may have none left; corners in a line go last
        let i = (0..m).find(ear).or_else(|| (0..m).find(|i| cross(at(*i)).dot(up).abs() <= flat)).unwrap_or(0);
        out.push(at(i));
        left.remove(i);
    }
    out.push([left[0], left[1], left[2]]);
    out
}

pub fn write_obj(m: &TriMesh, name: &str) -> String {
    let mut s = format!(
        "# Construct\no {}\n",
        name.replace(char::is_whitespace, "_")
    );
    for p in &m.positions {
        let _ = writeln!(s, "v {} {} {}", p[0], p[1], p[2]);
    }
    for t in m.indices.chunks_exact(3) {
        let _ = writeln!(s, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1);
    }
    s
}

/// Reads STL or OBJ by file extension.
pub fn read_any(name: &str, bytes: &[u8]) -> Result<TriMesh, String> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".stl") {
        read_stl(bytes)
    } else if lower.ends_with(".obj") {
        read_obj(bytes)
    } else {
        Err(format!(
            "{name}: unsupported mesh format (STL and OBJ are read here; 3MF via construct-io)"
        ))
    }
}

// ---- analysis ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Analysis {
    pub triangles: usize,
    pub vertices: usize,
    /// Edges used by exactly one triangle (holes).
    pub boundary_edges: usize,
    /// Edges used by more than two triangles.
    pub non_manifold_edges: usize,
    /// Edges whose two triangles traverse them the same way (flipped neighbours).
    pub inconsistent_edges: usize,
    pub degenerate_triangles: usize,
    pub components: usize,
    /// Signed volume (positive when outward-facing); meaningful only when watertight.
    pub volume: f64,
    pub area: f64,
    pub bbox_min: DVec3,
    pub bbox_max: DVec3,
    /// Area of downward faces steeper than the overhang limit, excluding faces on the bed.
    pub overhang_area: f64,
}

impl Analysis {
    pub fn watertight(&self) -> bool {
        self.boundary_edges == 0 && self.non_manifold_edges == 0
    }
    pub fn printable(&self) -> bool {
        self.watertight() && self.inconsistent_edges == 0 && self.volume > 0.0
    }
}

/// Analyses a mesh for 3D printing. `overhang_deg` is the steepest overhang printable without
/// support, measured from vertical (45° is typical); the build plate is the lowest Z.
pub fn analyse(m: &TriMesh, overhang_deg: f64) -> Analysis {
    let w = m.welded(m.slack());
    let mut a = Analysis {
        triangles: w.triangle_count(),
        vertices: w.positions.len(),
        ..Default::default()
    };
    let mut edges: HashMap<(u32, u32), (u32, i32)> = HashMap::new();
    let (mut mn, mut mx) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for p in &w.positions {
        let v = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
        mn = mn.min(v);
        mx = mx.max(v);
    }
    let cos_limit = (overhang_deg.to_radians()).sin(); // downward normal z below -sin(limit) → overhang
    for i in 0..w.triangle_count() {
        let t = w.tri(i);
        let c = (t[1] - t[0]).cross(t[2] - t[0]);
        let area = c.length() * 0.5;
        let ids = &w.indices[3 * i..3 * i + 3];
        if area < 1e-12 {
            a.degenerate_triangles += 1;
            // three corners in a line have no area, and yet close the mesh between a long edge
            // and the two halves of it
            if ids[0] == ids[1] || ids[1] == ids[2] || ids[2] == ids[0] {
                continue;
            }
        } else {
            a.area += area;
            a.volume += t[0].dot(t[1].cross(t[2])) / 6.0;
            let n = c / (2.0 * area);
            let on_bed = t.iter().all(|p| (p.z - mn.z).abs() < 1e-4);
            if n.z < -cos_limit && !on_bed {
                a.overhang_area += area;
            }
        }
        for k in 0..3 {
            let (u, v) = (ids[k], ids[(k + 1) % 3]);
            let key = (u.min(v), u.max(v));
            let e = edges.entry(key).or_insert((0, 0));
            e.0 += 1;
            e.1 += if u < v { 1 } else { -1 };
        }
    }
    for (_, (count, dir)) in &edges {
        match count {
            1 => a.boundary_edges += 1,
            2 => {
                if *dir != 0 {
                    a.inconsistent_edges += 1;
                }
            }
            _ => a.non_manifold_edges += 1,
        }
    }
    // connected components by shared vertices
    let mut parent: Vec<u32> = (0..w.positions.len() as u32).collect();
    fn find(p: &mut [u32], x: u32) -> u32 {
        let mut r = x;
        while p[r as usize] != r {
            r = p[r as usize];
        }
        let mut y = x;
        while p[y as usize] != r {
            let n = p[y as usize];
            p[y as usize] = r;
            y = n;
        }
        r
    }
    for t in w.indices.chunks_exact(3) {
        for k in 1..3 {
            let (ra, rb) = (find(&mut parent, t[0]), find(&mut parent, t[k]));
            if ra != rb {
                parent[ra as usize] = rb;
            }
        }
    }
    let mut roots = std::collections::HashSet::new();
    for t in w.indices.chunks_exact(3) {
        roots.insert(find(&mut parent, t[0]));
    }
    a.components = roots.len();
    a.bbox_min = mn;
    a.bbox_max = mx;
    a
}

/// Repairs what can be repaired safely: welds near-coincident vertices, drops degenerate and
/// duplicate triangles, and makes every shell consistent, facing out, or in where it is the wall
/// of a hollow. Holes are not filled.
pub fn repair(m: &TriMesh) -> TriMesh {
    let mut w = m.welded(m.slack());
    let mut seen = std::collections::HashSet::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for t in w.indices.chunks_exact(3) {
        let [a, b, c] = [t[0], t[1], t[2]];
        if a == b || b == c || a == c {
            continue;
        }
        let mut k = [a, b, c];
        k.sort();
        if seen.insert(k) {
            tris.push([a, b, c]);
        }
    }
    let at = |k: u32| DVec3::from(w.positions[k as usize].map(f64::from));
    without_slivers(&mut tris, m.slack() as f64, &at);
    face_right(&mut tris, &at);
    w.indices = tris.into_iter().flatten().collect();
    w
}

/// Turns the triangles that face the wrong way: every shell consistent, facing out, or in where it
/// is the wall of a hollow.
fn face_right(tris: &mut [[u32; 3]], at: &dyn Fn(u32) -> DVec3) {
    // Orientation: flood fill across manifold edges, flipping to agree with the seed.
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            by_edge.entry((u.min(v), u.max(v))).or_default().push(i);
        }
    }
    let mut done = vec![false; tris.len()];
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for s in 0..tris.len() {
        if done[s] {
            continue;
        }
        done[s] = true;
        let mut turned = 0;
        let mut comp = vec![s];
        let mut stack = vec![s];
        while let Some(i) = stack.pop() {
            let t = tris[i];
            for k in 0..3 {
                let (u, v) = (t[k], t[(k + 1) % 3]);
                let Some(ns) = by_edge.get(&(u.min(v), u.max(v))) else {
                    continue;
                };
                if ns.len() != 2 {
                    continue;
                }
                for &j in ns {
                    if j == i || done[j] {
                        continue;
                    }
                    let tj = tris[j];
                    // consistent if tj traverses the edge v->u
                    let same_dir = (0..3).any(|q| tj[q] == u && tj[(q + 1) % 3] == v);
                    if same_dir {
                        tris[j] = [tj[0], tj[2], tj[1]];
                        turned += 1;
                    }
                    done[j] = true;
                    comp.push(j);
                    stack.push(j);
                }
            }
        }
        // the way most of it faced is the way it is meant to
        if 2 * turned > comp.len() {
            comp.iter().for_each(|&i| tris[i].swap(1, 2));
        }
        comps.push(comp);
    }
    let shells = whole(comps.into_iter().map(|c| Shell::new(c, tris, at)).collect(), tris, at);
    // the larger first: which way each looks is judged by what is round it, as that is by then
    let mut order: Vec<usize> = (0..shells.len()).filter(|&i| shells[i].shut && shells[i].volume != 0.0).collect();
    if order.iter().all(|&i| shells[i].volume > 0.0) {
        return;
    }
    order.sort_by(|&a, &b| shells[b].volume.abs().total_cmp(&shells[a].volume.abs()));
    let mut now: Vec<f64> = shells.iter().map(|s| s.volume.signum()).collect();
    for (n, &i) in order.iter().enumerate() {
        let round: Vec<usize> = order[..n].iter().copied().filter(|&j| shells[j].surrounds(&shells[i], tris, at)).collect();
        let (was, is) = (round.iter().map(|&j| shells[j].volume.signum()).sum::<f64>(), round.iter().map(|&j| now[j]).sum::<f64>());
        // facing in, it is the wall of a hollow if there is material round it, else inside out;
        // facing out, it is such a wall if what is round it was inside out as a whole
        if if now[i] < 0.0 { is <= 0.0 } else { was < 0.0 } {
            now[i] = -now[i];
        }
    }
    for i in order.into_iter().filter(|&i| now[i] != shells[i].volume.signum()) {
        shells[i].tris.iter().for_each(|&t| tris[t].swap(1, 2));
    }
}

/// The same mesh with the triangles turned that face the wrong way, as [`repair`] turns them.
/// Nothing else changes: no corner moves, nothing goes and nothing is added.
pub fn facing(m: &TriMesh) -> TriMesh {
    let w = m.welded(m.slack());
    let mut of = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for (i, t) in w.indices.chunks_exact(3).enumerate().filter(|(_, t)| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]) {
        of.push(i);
        tris.push([t[0], t[1], t[2]]);
    }
    let was = tris.clone();
    face_right(&mut tris, &|k| DVec3::from(w.positions[k as usize].map(f64::from)));
    let mut out = m.clone();
    for (_, i) in of.into_iter().enumerate().filter(|(n, _)| tris[*n] != was[*n]) {
        out.indices.swap(3 * i + 1, 3 * i + 2);
    }
    out
}

/// How many closed surfaces lie inside another with material all round and yet face out: a solid
/// in a solid, or a hollow that was drawn facing the wrong way. Not looked for among thousands.
pub fn solids_inside(m: &TriMesh) -> usize {
    let w = facing(m).welded(m.slack());
    let tris: Vec<[u32; 3]> = w.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).collect();
    let mut up: Vec<usize> = (0..w.positions.len()).collect();
    fn root(up: &mut [usize], mut x: usize) -> usize {
        while up[x] != x {
            up[x] = up[up[x]];
            x = up[x];
        }
        x
    }
    for t in &tris {
        for k in 1..3 {
            let (a, b) = (root(&mut up, t[0] as usize), root(&mut up, t[k] as usize));
            up[a] = b;
        }
    }
    let mut of: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for (i, t) in tris.iter().enumerate() {
        of.entry(root(&mut up, t[0] as usize)).or_default().push(i);
    }
    if of.len() < 2 || of.len() > 3000 {
        return 0;
    }
    let at = |k: u32| DVec3::from(w.positions[k as usize].map(f64::from));
    let shells: Vec<Shell> = of.into_values().map(|l| Shell::new(l, &tris, &at)).filter(|s| s.shut && s.volume != 0.0).collect();
    let inside = |s: &Shell, o: &Shell| s.min.cmpgt(o.min).all() && s.max.cmplt(o.max).all() && s.tris.iter().step_by(s.tris.len().div_ceil(50)).all(|&t| o.holds(tris[t].iter().map(|&k| at(k)).sum::<DVec3>() / 3.0, &tris, &at));
    shells.iter().enumerate().filter(|(i, s)| s.volume > 0.0 && shells.iter().enumerate().filter(|(j, o)| j != i && inside(s, o)).map(|(_, o)| o.volume.signum()).sum::<f64>() > 0.0).count()
}

/// Takes out triangles whose corners lie in a line: the triangle beyond the long side is parted at
/// the corner in the middle instead, so the surface stays as closed as it was.
fn without_slivers(tris: &mut Vec<[u32; 3]>, slack: f64, at: &dyn Fn(u32) -> DVec3) {
    // the corner nearest the opposite side, turned to the front, if it is on that side
    let sliver = |t: [u32; 3]| -> Option<[u32; 3]> {
        let k = (0..3).max_by(|&i, &j| {
            let far = |k: usize| at(t[(k + 1) % 3]).distance_squared(at(t[(k + 2) % 3]));
            far(i).total_cmp(&far(j))
        })?;
        let [m, a, b] = [t[k], t[(k + 1) % 3], t[(k + 2) % 3]];
        let long = at(b) - at(a);
        (long.cross(at(m) - at(a)).length() <= slack * long.length()).then_some([m, a, b])
    };
    let mut todo: Vec<usize> = (0..tris.len()).filter(|&i| sliver(tris[i]).is_some()).collect();
    if todo.is_empty() {
        return;
    }
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        (0..3).for_each(|k| by_edge.entry(key(t[k], t[(k + 1) % 3])).or_default().push(i));
    }
    let mut gone = vec![false; tris.len()];
    let mut left = 10 * todo.len() + 100;
    while let Some(i) = todo.pop().filter(|_| left > 0) {
        left -= 1;
        let Some([m, a, b]) = sliver(tris[i]).filter(|_| !gone[i]) else { continue };
        let beyond: Vec<usize> = by_edge[&key(a, b)].iter().copied().filter(|j| *j != i).collect();
        // at a rim there is none; where more than two meet it is not clear which to part
        if beyond.len() > 1 {
            continue;
        }
        let mut out = vec![i];
        let mut new = Vec::new();
        if let Some(&j) = beyond.first() {
            let t = tris[j];
            let k = (0..3).find(|&k| t[k] != a && t[k] != b).unwrap_or(0);
            let [x, u, v] = [t[k], t[(k + 1) % 3], t[(k + 2) % 3]];
            if x == m {
                // the two lie on each other: both go
            } else {
                new = vec![[x, u, m], [x, m, v]];
            }
            out.push(j);
        }
        for j in out {
            gone[j] = true;
            let t = tris[j];
            (0..3).for_each(|k| by_edge.entry(key(t[k], t[(k + 1) % 3])).or_default().retain(|q| *q != j));
        }
        for t in new {
            let j = tris.len();
            (0..3).for_each(|k| by_edge.entry(key(t[k], t[(k + 1) % 3])).or_default().push(j));
            tris.push(t);
            gone.push(false);
            if sliver(t).is_some() {
                todo.push(j);
            }
        }
    }
    let mut gone = gone.into_iter();
    tris.retain(|_| !gone.next().unwrap());
}

/// Puts surfaces together that meet along edges more than two triangles share, where that closes
/// them: each by itself is only a piece, and which way it looks says nothing.
fn whole(shells: Vec<Shell>, tris: &[[u32; 3]], at: &dyn Fn(u32) -> DVec3) -> Vec<Shell> {
    let mut first: HashMap<(u32, u32), usize> = HashMap::new();
    let mut of: Vec<usize> = (0..shells.len()).collect();
    let root = |of: &[usize], mut i: usize| {
        while of[i] != i {
            i = of[i];
        }
        i
    };
    for (i, s) in shells.iter().enumerate() {
        for e in &s.open {
            let j = *first.entry(*e).or_insert(i);
            let (a, b) = (root(&of, i), root(&of, j));
            of[a.max(b)] = a.min(b);
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<Shell>> = Default::default();
    for (i, s) in shells.into_iter().enumerate() {
        groups.entry(root(&of, i)).or_default().push(s);
    }
    groups
        .into_values()
        .flat_map(|g| {
            if g.len() > 1 {
                let all = Shell::new(g.iter().flat_map(|s| s.tris.iter().copied()).collect(), tris, at);
                if all.open.is_empty() {
                    return vec![all];
                }
            }
            g
        })
        .collect()
}

/// Triangles of one connected surface.
struct Shell {
    tris: Vec<usize>,
    /// Its edges that are not gone along both ways.
    open: Vec<(u32, u32)>,
    /// Closed, or open by no more than holes that are small beside it.
    shut: bool,
    /// Signed, with flat lids on what is open.
    volume: f64,
    min: DVec3,
    max: DVec3,
}

impl Shell {
    fn new(list: Vec<usize>, tris: &[[u32; 3]], at: &dyn Fn(u32) -> DVec3) -> Shell {
        let mut net: HashMap<(u32, u32), i32> = HashMap::new();
        let (mut min, mut max, mut area) = (DVec3::INFINITY, DVec3::NEG_INFINITY, 0.0);
        for &i in &list {
            let t = tris[i];
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                *net.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
                (min, max) = (min.min(at(a)), max.max(at(a)));
            }
            area += (at(t[1]) - at(t[0])).cross(at(t[2]) - at(t[0])).length() / 2.0;
        }
        let mut open: Vec<(u32, u32)> = net.into_iter().filter(|(_, n)| *n != 0).map(|(e, _)| e).collect();
        open.sort();
        let round: f64 = open.iter().map(|(a, b)| at(*a).distance(at(*b))).sum();
        // measured from the middle of the rim, the lids add nothing
        let o = if open.is_empty() { (min + max) / 2.0 } else { open.iter().map(|(a, b)| at(*a) + at(*b)).sum::<DVec3>() / (2 * open.len()) as f64 };
        let volume = list.iter().map(|&i| tris[i].map(|k| at(k) - o)).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum();
        Shell { shut: round * round < 5.0 * area, volume, min, max, tris: list, open }
    }

    /// Whether `other` is inside: most of some of its triangles are, as one may lie on this surface.
    fn surrounds(&self, other: &Shell, tris: &[[u32; 3]], at: &dyn Fn(u32) -> DVec3) -> bool {
        if other.max.cmplt(self.min).any() || other.min.cmpgt(self.max).any() {
            return false;
        }
        let step = other.tris.len().div_ceil(9);
        let some: Vec<DVec3> = other.tris.iter().step_by(step).map(|&t| tris[t].iter().map(|&k| at(k)).sum::<DVec3>() / 3.0).collect();
        2 * some.iter().filter(|p| self.holds(**p, tris, at)).count() > some.len()
    }

    /// Whether `p` is inside: seen from there, the surface goes all the way round.
    fn holds(&self, p: DVec3, tris: &[[u32; 3]], at: &dyn Fn(u32) -> DVec3) -> bool {
        if p.cmplt(self.min).any() || p.cmpgt(self.max).any() {
            return false;
        }
        let angle: f64 = self
            .tris
            .iter()
            .map(|&i| {
                let [a, b, c] = tris[i].map(|k| at(k) - p);
                let (la, lb, lc) = (a.length(), b.length(), c.length());
                2.0 * a.dot(b.cross(c)).atan2(la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb)
            })
            .sum();
        angle.abs() > 2.0 * std::f64::consts::PI
    }
}

/// The cross-section of a mesh with the plane `z = h`, as closed or open polylines.
pub fn section_z(m: &TriMesh, h: f64) -> Vec<Vec<[f64; 2]>> {
    let mut segs: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for i in 0..m.triangle_count() {
        let t = m.tri(i);
        let mut pts = Vec::new();
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let (da, db) = (a.z - h, b.z - h);
            if (da < 0.0) != (db < 0.0) {
                let s = da / (da - db);
                let p = a + (b - a) * s;
                pts.push([p.x, p.y]);
            }
        }
        if pts.len() == 2 {
            segs.push((pts[0], pts[1]));
        }
    }
    // chain segments end to end
    let key = |p: [f64; 2]| ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64);
    let mut starts: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, s) in segs.iter().enumerate() {
        starts.entry(key(s.0)).or_default().push(i);
        starts.entry(key(s.1)).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut out = Vec::new();
    for i in 0..segs.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut line = vec![segs[i].0, segs[i].1];
        loop {
            let end = *line.last().unwrap();
            let next = starts
                .get(&key(end))
                .and_then(|v| v.iter().copied().find(|j| !used[*j]));
            let Some(j) = next else { break };
            used[j] = true;
            let (a, b) = segs[j];
            line.push(if key(a) == key(end) { b } else { a });
        }
        out.push(line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> TriMesh {
        let p = [
            [0., 0., 0.],
            [10., 0., 0.],
            [10., 10., 0.],
            [0., 10., 0.],
            [0., 0., 10.],
            [10., 0., 10.],
            [10., 10., 10.],
            [0., 10., 10.],
        ];
        let f: [[u32; 4]; 6] = [
            [0, 3, 2, 1],
            [4, 5, 6, 7],
            [0, 1, 5, 4],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 0, 4, 7],
        ];
        let mut m = TriMesh {
            positions: p.to_vec(),
            indices: vec![],
        };
        for q in f {
            m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
        m
    }

    #[test]
    fn cube_is_printable() {
        let a = analyse(&cube(), 45.0);
        assert!(a.printable(), "{a:?}");
        assert!((a.volume - 1000.0).abs() < 1e-9);
        assert!((a.area - 600.0).abs() < 1e-9);
        assert_eq!(a.components, 1);
        assert_eq!(a.overhang_area, 0.0); // bottom face lies on the bed
    }

    #[test]
    fn stl_round_trips_binary_and_ascii() {
        let m = cube();
        let b = write_stl_binary(&m, "solid-looking header");
        assert!(!b.starts_with(b"solid"));
        let r = read_stl(&b).unwrap();
        assert_eq!(r.triangle_count(), 12);
        assert_eq!(r.positions.len(), 8);
        let t = write_stl_ascii(&m, "cube");
        let r2 = read_stl(t.as_bytes()).unwrap();
        assert!((analyse(&r2, 45.0).volume - 1000.0).abs() < 1e-3);
        let o = write_obj(&m, "cube");
        assert!((analyse(&read_obj(o.as_bytes()).unwrap(), 45.0).volume - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn hostile_files_are_errors() {
        // claims 4 billion triangles in a tiny file
        let mut b = vec![0u8; 84];
        b[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_stl(&b).is_err());
        assert!(read_stl(b"garbage").is_err());
        assert!(read_obj(b"v 0 0 0\nf 1 2 3\n").is_err());
        assert!(read_obj(b"v nan 0 0\nv 0 0 0\nv 1 1 1\nf 1 2 3\n").is_err());
    }

    #[test]
    fn repair_fixes_orientation_and_holes_are_detected() {
        let mut m = cube();
        // flip two triangles and invert everything else: repair must restore +1000
        m.indices.swap(0, 1);
        m.indices.swap(3, 4);
        let a = analyse(&m, 45.0);
        assert!(a.inconsistent_edges > 0);
        let r = repair(&m);
        let ar = analyse(&r, 45.0);
        assert_eq!(ar.inconsistent_edges, 0);
        assert!((ar.volume - 1000.0).abs() < 1e-9);
        let mut holed = cube();
        holed.indices.truncate(30);
        let ah = analyse(&holed, 45.0);
        assert!(!ah.watertight() && ah.boundary_edges > 0);
    }

    #[test]
    fn section_of_cube_is_a_square() {
        let s = section_z(&cube(), 5.0);
        assert_eq!(s.len(), 1);
        let l = &s[0];
        assert!(
            (l[0][0] - l[l.len() - 1][0]).abs() < 1e-9
                && (l[0][1] - l[l.len() - 1][1]).abs() < 1e-9,
            "closed"
        );
        let area: f64 = l
            .windows(2)
            .map(|w| w[0][0] * w[1][1] - w[1][0] * w[0][1])
            .sum::<f64>()
            .abs()
            / 2.0;
        assert!((area - 100.0).abs() < 1e-9);
    }
}

/// A way to stand a part on the build plate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Orientation {
    /// Rotation (unit quaternion x, y, z, w) taking the part from its model pose to print pose.
    pub rotation: [f64; 4],
    /// The model direction that ends up pointing down.
    pub down: DVec3,
    /// Area needing support (mm²) at the overhang limit, excluding the bed.
    pub overhang_area: f64,
    /// Area touching the plate (mm²).
    pub base_area: f64,
    pub height: f64,
}

/// Scores a candidate: the part turned so `down` points at the plate.
pub fn orientation_of(m: &TriMesh, down: DVec3, overhang_deg: f64) -> Orientation {
    let q = glam::DQuat::from_rotation_arc(down.normalize(), DVec3::NEG_Z);
    let pts: Vec<DVec3> = m.positions.iter().map(|p| q * DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p.z), b.max(p.z)));
    let limit = overhang_deg.to_radians().sin();
    let (mut over, mut base) = (0.0, 0.0);
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
        let cr = (b - a).cross(c - a);
        let area = cr.length() / 2.0;
        if area < 1e-12 {
            continue;
        }
        let nz = cr.z / (2.0 * area);
        let on_bed = [a, b, c].iter().all(|p| p.z - lo < 1e-3);
        if on_bed && nz < -0.999 {
            base += area;
        } else if nz < -limit {
            over += area;
        }
    }
    Orientation { rotation: q.to_array(), down: down.normalize(), overhang_area: over, base_area: base, height: hi - lo }
}

/// Picks how to stand a part for printing: the least area needing support, then the largest
/// footprint, then the lowest height. Candidates are the 26 axis and diagonal directions and
/// the normals of the part's largest flat areas.
pub fn best_orientation(m: &TriMesh, overhang_deg: f64) -> Option<Orientation> {
    if m.indices.is_empty() {
        return None;
    }
    let mut cands: Vec<DVec3> = Vec::new();
    for x in -1..=1 {
        for y in -1..=1 {
            for z in -1..=1 {
                if (x, y, z) != (0, 0, 0) {
                    cands.push(DVec3::new(x as f64, y as f64, z as f64).normalize());
                }
            }
        }
    }
    // flat areas: triangle normals merged within about a degree, by total area
    let mut groups: Vec<(DVec3, f64)> = Vec::new();
    for t in m.indices.chunks_exact(3) {
        let p = |i: u32| DVec3::new(m.positions[i as usize][0] as f64, m.positions[i as usize][1] as f64, m.positions[i as usize][2] as f64);
        let cr = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
        let area = cr.length() / 2.0;
        if area < 1e-12 {
            continue;
        }
        let n = cr / (2.0 * area);
        match groups.iter_mut().find(|(g, _)| g.dot(n) > 0.9998) {
            Some(g) => g.1 += area,
            None => groups.push((n, area)),
        }
    }
    groups.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    for (n, _) in groups.iter().take(40) {
        if !cands.iter().any(|c| c.dot(*n) > 0.9998) {
            cands.push(*n);
        }
    }
    let total: f64 = groups.iter().map(|g| g.1).sum();
    let tol = 0.002 * total;
    cands
        .iter()
        .map(|d| orientation_of(m, *d, overhang_deg))
        .min_by(|a, b| {
            let oa = (a.overhang_area / tol.max(1e-12)).round();
            let ob = (b.overhang_area / tol.max(1e-12)).round();
            oa.partial_cmp(&ob)
                .unwrap()
                .then(b.base_area.partial_cmp(&a.base_area).unwrap())
                .then(a.height.partial_cmp(&b.height).unwrap())
        })
}

/// The mesh turned by `o.rotation`.
pub fn rotated(m: &TriMesh, o: &Orientation) -> TriMesh {
    let q = glam::DQuat::from_array(o.rotation);
    TriMesh {
        positions: m
            .positions
            .iter()
            .map(|p| {
                let v = q * DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
                [v.x as f32, v.y as f32, v.z as f32]
            })
            .collect(),
        indices: m.indices.clone(),
    }
}

/// Closes each hole (a loop of edges used by one triangle) with a fan of triangles about the
/// loop's centre, facing the same way as its neighbours. Returns the mesh and the holes closed.
pub fn fill_holes(m: &TriMesh) -> (TriMesh, usize) {
    let mut w = m.welded(m.slack());
    // directed boundary edges: an edge (a, b) of a triangle whose reverse (b, a) is not used
    let mut dir: HashMap<(u32, u32), usize> = HashMap::new();
    for t in w.indices.chunks_exact(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *dir.entry((a, b)).or_default() += 1;
        }
    }
    // the hole runs opposite to its neighbours' edges: follow (b, a) for every open (a, b)
    let mut next: std::collections::BTreeMap<u32, Vec<u32>> = Default::default();
    for &(a, b) in dir.keys() {
        if a != b && !dir.contains_key(&(b, a)) {
            next.entry(b).or_default().push(a);
        }
    }
    next.values_mut().for_each(|v| v.sort());
    // where holes meet at a corner, the way round comes back to it and one of them is whole
    let mut loops: Vec<Vec<u32>> = Vec::new();
    let starts: Vec<u32> = next.keys().copied().collect();
    for s in starts {
        let mut way = vec![s];
        let mut place = HashMap::from([(s, 0)]);
        while let Some(n) = next.get_mut(way.last().unwrap()).and_then(Vec::pop) {
            if let Some(&k) = place.get(&n) {
                let whole = way.split_off(k);
                for i in &whole {
                    place.remove(i);
                }
                loops.push(whole);
            }
            place.insert(n, way.len());
            way.push(n);
        }
    }
    let mut filled = 0;
    for lp in loops {
        if lp.len() < 3 {
            continue;
        }
        let at: Vec<DVec3> = lp.iter().map(|&i| DVec3::from(w.positions[i as usize].map(f64::from))).collect();
        let c = lp.iter().fold(DVec3::ZERO, |acc, &i| {
            let p = w.positions[i as usize];
            acc + DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
        }) / lp.len() as f64;
        // spokes from the middle, unless some would fold back over the rest
        let spokes: Vec<DVec3> = (0..at.len()).map(|k| (at[k] - c).cross(at[(k + 1) % at.len()] - c)).collect();
        let up = spokes.iter().sum::<DVec3>();
        if lp.len() == 3 || spokes.iter().any(|s| s.dot(up) < 0.0) {
            w.indices.extend(polygon(&at).into_iter().flat_map(|t| t.map(|k| lp[k])));
        } else {
            let ci = w.positions.len() as u32;
            w.positions.push([c.x as f32, c.y as f32, c.z as f32]);
            for k in 0..lp.len() {
                w.indices.extend([lp[k], lp[(k + 1) % lp.len()], ci]);
            }
        }
        filled += 1;
    }
    (w, filled)
}

/// Taubin λ|μ smoothing: shrink-free Laplacian smoothing over `iterations` passes.
/// Boundary vertices stay put.
pub fn smooth(m: &TriMesh, iterations: usize, lambda: f64) -> TriMesh {
    let w = m.welded(m.slack());
    let n = w.positions.len();
    let mut nb: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut use_count: HashMap<(u32, u32), u32> = HashMap::new();
    for t in w.indices.chunks_exact(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if !nb[a as usize].contains(&b) {
                nb[a as usize].push(b);
            }
            if !nb[b as usize].contains(&a) {
                nb[b as usize].push(a);
            }
            *use_count.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let mut fixed = vec![false; n];
    for (&(a, b), &c) in &use_count {
        if c != 2 {
            fixed[a as usize] = true;
            fixed[b as usize] = true;
        }
    }
    let mut p: Vec<DVec3> = w.positions.iter().map(|q| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64)).collect();
    let mu = -lambda / (1.0 - 0.1 * lambda); // pass band k ≈ 0.1
    for _ in 0..iterations {
        for f in [lambda, mu] {
            let q = p.clone();
            for i in 0..n {
                if fixed[i] || nb[i].is_empty() {
                    continue;
                }
                let avg = nb[i].iter().fold(DVec3::ZERO, |a, &j| a + q[j as usize]) / nb[i].len() as f64;
                p[i] = q[i] + (avg - q[i]) * f;
            }
        }
    }
    TriMesh { positions: p.iter().map(|v| [v.x as f32, v.y as f32, v.z as f32]).collect(), indices: w.indices }
}

/// Fewer triangles by vertex clustering on a grid of `cell` mm: vertices in a cell merge at
/// their mean, and triangles that collapse are dropped.
pub fn reduce(m: &TriMesh, cell: f64) -> TriMesh {
    if !(cell > 0.0) {
        return m.clone();
    }
    let mut key_of: HashMap<(i64, i64, i64), u32> = HashMap::new();
    let mut sums: Vec<(DVec3, f64)> = Vec::new();
    let mut map = Vec::with_capacity(m.positions.len());
    for q in &m.positions {
        let p = DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64);
        let k = ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64, (p.z / cell).floor() as i64);
        let id = *key_of.entry(k).or_insert_with(|| {
            sums.push((DVec3::ZERO, 0.0));
            sums.len() as u32 - 1
        });
        sums[id as usize].0 += p;
        sums[id as usize].1 += 1.0;
        map.push(id);
    }
    let positions: Vec<[f32; 3]> = sums.iter().map(|(s, n)| {
        let v = *s / *n;
        [v.x as f32, v.y as f32, v.z as f32]
    }).collect();
    let mut seen = std::collections::HashSet::new();
    let mut indices = Vec::new();
    for t in m.indices.chunks_exact(3) {
        let [a, b, c] = [map[t[0] as usize], map[t[1] as usize], map[t[2] as usize]];
        if a == b || b == c || a == c {
            continue;
        }
        let mut k = [a, b, c];
        k.sort();
        if seen.insert(k) {
            indices.extend([a, b, c]);
        }
    }
    TriMesh { positions, indices }
}

#[cfg(test)]
mod edit_tests {
    use super::*;

    /// A UV sphere of radius r.
    fn sphere(r: f64, nu: usize, nv: usize) -> TriMesh {
        let mut positions = vec![[0.0, 0.0, r as f32]];
        for j in 1..nv {
            let th = std::f64::consts::PI * j as f64 / nv as f64;
            for i in 0..nu {
                let ph = std::f64::consts::TAU * i as f64 / nu as f64;
                positions.push([(r * th.sin() * ph.cos()) as f32, (r * th.sin() * ph.sin()) as f32, (r * th.cos()) as f32]);
            }
        }
        positions.push([0.0, 0.0, -r as f32]);
        let bottom = positions.len() as u32 - 1;
        let ring = |j: usize, i: usize| 1 + (j * nu + i % nu) as u32;
        let mut indices = Vec::new();
        for i in 0..nu {
            indices.extend([0, ring(0, i), ring(0, i + 1)]);
        }
        for j in 0..nv - 2 {
            for i in 0..nu {
                indices.extend([ring(j, i), ring(j + 1, i), ring(j + 1, i + 1)]);
                indices.extend([ring(j, i), ring(j + 1, i + 1), ring(j, i + 1)]);
            }
        }
        for i in 0..nu {
            indices.extend([bottom, ring(nv - 2, i + 1), ring(nv - 2, i)]);
        }
        TriMesh { positions, indices }
    }

    #[test]
    fn holes_are_filled_into_a_watertight_outward_mesh() {
        // a cube missing its top (two triangles): one square hole
        let s = 10.0f32;
        let positions = vec![[0., 0., 0.], [s, 0., 0.], [s, s, 0.], [0., s, 0.], [0., 0., s], [s, 0., s], [s, s, s], [0., s, s]];
        let mut indices = vec![0, 2, 1, 0, 3, 2, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        let open = TriMesh { positions: positions.clone(), indices: indices.clone() };
        assert!(!analyse(&open, 45.0).watertight());
        let (f, n) = fill_holes(&open);
        assert_eq!(n, 1);
        let a = analyse(&f, 45.0);
        assert!(a.printable(), "{a:?}");
        assert!((a.volume - 1000.0).abs() < 1e-3, "{}", a.volume);
        // a closed mesh is left alone
        indices.extend([4, 5, 6, 4, 6, 7]);
        let (g, n) = fill_holes(&TriMesh { positions, indices });
        assert_eq!(n, 0);
        assert_eq!(g.triangle_count(), 12);
        // a sphere with a band of triangles removed (two holes... one ring hole) closes up too
        let sp = sphere(10.0, 24, 12);
        let mut cut = sp.clone();
        cut.indices.drain(0..3 * 24); // the top cap fan
        let (c, n) = fill_holes(&cut);
        assert_eq!(n, 1);
        assert!(analyse(&c, 45.0).printable());
    }

    #[test]
    fn smoothing_removes_noise_without_shrinking() {
        let sp = sphere(10.0, 32, 16);
        let v0 = analyse(&sp, 45.0).volume;
        // push every other vertex out by 0.5 mm
        let mut noisy = sp.clone();
        for (i, p) in noisy.positions.iter_mut().enumerate() {
            if i % 2 == 1 {
                let v = DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64);
                let v = v * (1.0 + 0.5 / v.length());
                *p = [v.x as f32, v.y as f32, v.z as f32];
            }
        }
        // spread of the radii about their mean (the noise also moved the mean out by 0.25)
        let radius_err = |m: &TriMesh| {
            let r: Vec<f64> = m.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64).length()).collect();
            let mean = r.iter().sum::<f64>() / r.len() as f64;
            (r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / r.len() as f64).sqrt()
        };
        let before = radius_err(&noisy);
        let s = smooth(&noisy, 10, 0.5);
        let after = radius_err(&s);
        assert!(after < before * 0.3, "{before} → {after}");
        // Taubin keeps the volume (plain Laplacian would shrink it)
        let v = analyse(&s, 45.0).volume;
        let vn = analyse(&noisy, 45.0).volume;
        assert!((v - vn).abs() / vn < 0.02, "{v} vs noisy {vn} (clean {v0})");
    }

    #[test]
    fn reduction_cuts_triangles_and_keeps_the_shape() {
        let sp = sphere(10.0, 64, 32);
        let r = reduce(&sp, 2.0);
        assert!(r.triangle_count() * 3 < sp.triangle_count(), "{} of {}", r.triangle_count(), sp.triangle_count());
        let (a, b) = (analyse(&sp, 45.0), analyse(&r, 45.0));
        assert!((a.bbox_max - b.bbox_max).length() < 1.5 && (a.bbox_min - b.bbox_min).length() < 1.5);
        assert!((a.volume - b.volume).abs() / a.volume < 0.1, "{} vs {}", a.volume, b.volume);
    }
}
