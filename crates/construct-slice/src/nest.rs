//! Nesting: flat parts placed on a sheet for cutting, without overlaps, with a gap between
//! parts and from the sheet's edge.

use super::*;

/// A part to nest: its mesh (its outline is taken from above), and how many to cut.
#[derive(Debug, Clone)]
pub struct NestPart {
    pub name: String,
    pub mesh: TriMesh,
    pub qty: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NestSettings {
    /// Sheet width and height (mm).
    pub sheet: [f64; 2],
    /// Gap between parts, and from the sheet edge (mm).
    pub spacing: f64,
    /// Rotations to try (degrees).
    pub rotations: Vec<f64>,
    /// Grid cell (mm); 0 picks one from the sheet size.
    pub cell: f64,
}

impl Default for NestSettings {
    fn default() -> Self {
        NestSettings { sheet: [600.0, 400.0], spacing: 3.0, rotations: vec![0.0, 90.0, 180.0, 270.0], cell: 0.0 }
    }
}

/// One copy of a part on the sheet: `p ↦ R(rotation)·p + offset` takes model XY to sheet XY.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub part: usize,
    pub copy: usize,
    pub rotation: f64,
    pub offset: DVec2,
}

impl Placement {
    pub fn apply(&self, p: DVec2) -> DVec2 {
        let (s, c) = self.rotation.to_radians().sin_cos();
        DVec2::new(c * p.x - s * p.y, s * p.x + c * p.y) + self.offset
    }
}

#[derive(Debug, Clone)]
pub struct Nest {
    pub placements: Vec<Placement>,
    /// (part, copies) that did not fit.
    pub unplaced: Vec<(usize, usize)>,
    /// Part area over sheet area.
    pub utilisation: f64,
    pub cell: f64,
}

struct Mask {
    w: usize,
    h: usize,
    /// Filled cells (x, y) of the part grown by the spacing.
    cells: Vec<(usize, usize)>,
    /// Model-to-mask: rotated point minus this, over the cell, is the mask position.
    min: DVec2,
    rotation: f64,
}

fn rotate(p: DVec2, deg: f64) -> DVec2 {
    let (s, c) = deg.to_radians().sin_cos();
    DVec2::new(c * p.x - s * p.y, s * p.x + c * p.y)
}

/// The part's silhouette from above at `deg`, grown by `grow` mm, on cells of `cell`.
fn mask(mesh: &TriMesh, deg: f64, cell: f64, grow: f64) -> Mask {
    let pts: Vec<DVec2> = mesh.positions.iter().map(|p| rotate(DVec2::new(p[0] as f64, p[1] as f64), deg)).collect();
    let (lo, hi) = pts.iter().fold((DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)));
    // one cell beyond the growth keeps the raster on the safe side of the true outline
    let r = (grow / cell).ceil() as isize + 1;
    let min = lo - DVec2::splat(r as f64 * cell);
    let w = ((hi.x - min.x) / cell).ceil() as usize + r as usize + 1;
    let h = ((hi.y - min.y) / cell).ceil() as usize + r as usize + 1;
    let mut fill = vec![false; w * h];
    for t in mesh.indices.chunks_exact(3) {
        let (a, b, c) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
        let den = (b - a).perp_dot(c - a);
        let (tl, th) = (a.min(b).min(c), a.max(b).max(c));
        let i0 = ((tl.x - min.x) / cell).floor().max(0.0) as usize;
        let i1 = (((th.x - min.x) / cell).ceil() as usize).min(w - 1);
        let j0 = ((tl.y - min.y) / cell).floor().max(0.0) as usize;
        let j1 = (((th.y - min.y) / cell).ceil() as usize).min(h - 1);
        for j in j0..=j1 {
            for i in i0..=i1 {
                if fill[j * w + i] {
                    continue;
                }
                let q = min + DVec2::new((i as f64 + 0.5) * cell, (j as f64 + 0.5) * cell);
                let inside = if den.abs() < 1e-12 {
                    false
                } else {
                    let w1 = (q - a).perp_dot(c - a) / den;
                    let w2 = (b - a).perp_dot(q - a) / den;
                    w1 >= -1e-9 && w2 >= -1e-9 && w1 + w2 <= 1.0 + 1e-9
                };
                if inside {
                    fill[j * w + i] = true;
                }
            }
        }
        // thin triangles: their corners count too
        for p in [a, b, c] {
            let i = (((p.x - min.x) / cell) as usize).min(w - 1);
            let j = (((p.y - min.y) / cell) as usize).min(h - 1);
            fill[j * w + i] = true;
        }
    }
    // grow by r cells (a disc)
    let mut grown = vec![false; w * h];
    let offs: Vec<(isize, isize)> = (-r..=r).flat_map(|dy| (-r..=r).map(move |dx| (dx, dy))).filter(|(dx, dy)| dx * dx + dy * dy <= r * r).collect();
    for j in 0..h {
        for i in 0..w {
            if !fill[j * w + i] {
                continue;
            }
            for (dx, dy) in &offs {
                let (x, y) = (i as isize + dx, j as isize + dy);
                if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
                    grown[y as usize * w + x as usize] = true;
                }
            }
        }
    }
    let cells = (0..w * h).filter(|k| grown[*k]).map(|k| (k % w, k / w)).collect();
    Mask { w, h, cells, min, rotation: deg }
}

/// Area of a part seen from above (mm²), from its upward-facing triangles.
fn top_area(mesh: &TriMesh) -> f64 {
    let p = |i: u32| {
        let v = mesh.positions[i as usize];
        DVec2::new(v[0] as f64, v[1] as f64)
    };
    mesh.indices.chunks_exact(3).map(|t| (p(t[1]) - p(t[0])).perp_dot(p(t[2]) - p(t[0])) / 2.0).filter(|a| *a > 0.0).sum()
}

/// Places every copy of every part on one sheet: biggest parts first, each where it sits
/// lowest and then furthest left, trying each rotation. Parts grown by half the spacing
/// never touch another grown part or the sheet's edge band.
pub fn nest(parts: &[NestPart], s: &NestSettings) -> Result<Nest, String> {
    let [sw, sh] = s.sheet;
    if !(sw > 0.0 && sh > 0.0) {
        return Err("the sheet needs a positive size".into());
    }
    if !(s.spacing >= 0.0) {
        return Err("the spacing cannot be negative".into());
    }
    if parts.iter().all(|p| p.qty == 0 || p.mesh.indices.is_empty()) {
        return Err("nothing to nest".into());
    }
    let cell = if s.cell > 0.0 { s.cell } else { (sw * sh / 1.0e6).sqrt().max(0.25) };
    let gw = (sw / cell).floor() as usize;
    let gh = (sh / cell).floor() as usize;
    let rots: Vec<f64> = if s.rotations.is_empty() { vec![0.0] } else { s.rotations.clone() };
    let half = s.spacing / 2.0;
    // the sheet's edge band (half the spacing wide, plus the raster's own cell) counts as taken
    let band = ((half / cell).ceil() as usize).max(0);
    let mut occ = vec![false; gw * gh];
    for j in 0..gh {
        for i in 0..gw {
            if i < band || j < band || i + band >= gw || j + band >= gh {
                occ[j * gw + i] = true;
            }
        }
    }
    let masks: Vec<Vec<Mask>> = parts.iter().map(|p| rots.iter().map(|r| mask(&p.mesh, *r, cell, half)).collect()).collect();
    let mut order: Vec<usize> = (0..parts.len()).collect();
    let areas: Vec<f64> = parts.iter().map(|p| top_area(&p.mesh)).collect();
    order.sort_by(|a, b| areas[*b].partial_cmp(&areas[*a]).unwrap());
    let mut placements = Vec::new();
    let mut unplaced = Vec::new();
    let mut used = 0.0;
    for &pi in &order {
        let mut missing = 0;
        for copy in 0..parts[pi].qty {
            // prefix sums of the occupancy for O(1) box tests
            let mut sat = vec![0u32; (gw + 1) * (gh + 1)];
            for j in 0..gh {
                for i in 0..gw {
                    sat[(j + 1) * (gw + 1) + i + 1] = occ[j * gw + i] as u32 + sat[j * (gw + 1) + i + 1] + sat[(j + 1) * (gw + 1) + i] - sat[j * (gw + 1) + i];
                }
            }
            let boxsum = |x: usize, y: usize, w: usize, h: usize| sat[(y + h) * (gw + 1) + x + w] + sat[y * (gw + 1) + x] - sat[y * (gw + 1) + x + w] - sat[(y + h) * (gw + 1) + x];
            let mut best: Option<(usize, usize, usize)> = None; // (y, x, rotation index)
            for (ri, m) in masks[pi].iter().enumerate() {
                if m.w > gw || m.h > gh {
                    continue;
                }
                'scan: for y in 0..=gh - m.h {
                    if best.is_some_and(|b| y > b.0) {
                        break;
                    }
                    for x in 0..=gw - m.w {
                        if best.is_some_and(|b| (y, x) >= (b.0, b.1)) {
                            break 'scan;
                        }
                        let fits = boxsum(x, y, m.w, m.h) == 0 || m.cells.iter().all(|(cx, cy)| !occ[(y + cy) * gw + x + cx]);
                        if fits {
                            best = Some((y, x, ri));
                            break 'scan;
                        }
                    }
                }
            }
            match best {
                None => missing += 1,
                Some((y, x, ri)) => {
                    let m = &masks[pi][ri];
                    for (cx, cy) in &m.cells {
                        occ[(y + cy) * gw + x + cx] = true;
                    }
                    // mask cell (0, 0) sits at grid (x, y): rotated point q goes to q − min + (x, y)·cell
                    let offset = DVec2::new(x as f64 * cell, y as f64 * cell) - m.min;
                    placements.push(Placement { part: pi, copy, rotation: m.rotation, offset });
                    used += areas[pi];
                }
            }
        }
        if missing > 0 {
            unplaced.push((pi, missing));
        }
    }
    Ok(Nest { placements, unplaced, utilisation: used / (sw * sh), cell })
}

/// Cut G-code for a nest: each part's outline (from `cam::profile_cut`) moved to its places,
/// holes before outlines within each part. Returns the program and the cut length (mm).
pub fn nest_gcode(parts: &[NestPart], n: &Nest, cut: &cam::CutSettings) -> Result<(String, f64), String> {
    let mut loops_of = Vec::new();
    for p in parts {
        loops_of.push(if p.qty > 0 { cam::profile_cut(&p.mesh, cut)?.0 } else { vec![] });
    }
    let mut o = String::new();
    let _ = writeln!(o, "(generated by Construct {}: nested profile cut, {} parts, kerf {} mm)", env!("CARGO_PKG_VERSION"), n.placements.len(), cut.kerf);
    o += "G21 G90 G17 G94\n";
    let mut len = 0.0;
    for pl in &n.placements {
        let _ = writeln!(o, "({} #{})", parts[pl.part].name.replace(['(', ')'], ""), pl.copy + 1);
        for l in &loops_of[pl.part] {
            let pts: Vec<DVec2> = l.iter().map(|q| pl.apply(*q)).collect();
            let _ = writeln!(o, "G0 X{:.3} Y{:.3}\nM3 S{:.0}\nG4 P{:.2}", pts[0].x, pts[0].y, cut.power, cut.pierce);
            for (i, q) in pts.iter().chain(std::iter::once(&pts[0])).enumerate().skip(1) {
                len += (*q - pts[i - 1]).length();
                if i == 1 {
                    let _ = writeln!(o, "G1 X{:.3} Y{:.3} F{:.0}", q.x, q.y, cut.feed);
                } else {
                    let _ = writeln!(o, "G1 X{:.3} Y{:.3}", q.x, q.y);
                }
            }
            o += "M5\n";
        }
    }
    let _ = writeln!(o, "M30\n(cut length {:.0} mm, about {:.1} min)", len, len / cut.feed);
    Ok((o, len))
}

/// An SVG picture of the nest: the sheet and each part's outline in place.
pub fn nest_svg(parts: &[NestPart], n: &Nest, s: &NestSettings) -> Result<String, String> {
    let cut = cam::CutSettings::default();
    let mut o = String::new();
    let [w, h] = s.sheet;
    let _ = writeln!(o, r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}">"#);
    let _ = writeln!(o, r##"<rect x="0" y="0" width="{w}" height="{h}" fill="#f4f1ea" stroke="#333" stroke-width="0.5"/>"##);
    let mut outlines = Vec::new();
    for p in parts {
        outlines.push(if p.qty > 0 { cam::profile_cut(&p.mesh, &cut)?.0 } else { vec![] });
    }
    for pl in &n.placements {
        let mut d = String::new();
        for l in &outlines[pl.part] {
            for (i, q) in l.iter().enumerate() {
                let q = pl.apply(*q);
                let _ = write!(d, "{}{:.2},{:.2} ", if i == 0 { "M" } else { "L" }, q.x, h - q.y);
            }
            d += "Z ";
        }
        let _ = writeln!(o, r##"<path d="{d}" fill="#9cc3e6" fill-opacity="0.6" fill-rule="evenodd" stroke="#1d4f80" stroke-width="0.3"/>"##);
    }
    o += "</svg>\n";
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate(w: f32, h: f32, t: f32) -> TriMesh {
        let p = |x: f32, y: f32, z: f32| [x * w, y * h, z * t];
        let positions = vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)];
        let indices = vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        TriMesh { positions, indices }
    }

    fn rect_on_sheet(parts: &[NestPart], pl: &Placement) -> (DVec2, DVec2) {
        let m = &parts[pl.part].mesh;
        let pts: Vec<DVec2> = m.positions.iter().map(|p| pl.apply(DVec2::new(p[0] as f64, p[1] as f64))).collect();
        pts.iter().fold((DVec2::splat(f64::INFINITY), DVec2::splat(f64::NEG_INFINITY)), |(a, b), p| (a.min(*p), b.max(*p)))
    }

    #[test]
    fn rectangles_fit_without_overlap_and_keep_their_gap() {
        // 6 of 40 × 20 and 3 of 70 × 15 on a 150 × 100 sheet with 4 mm gaps
        let parts = vec![
            NestPart { name: "a".into(), mesh: plate(40.0, 20.0, 3.0), qty: 6 },
            NestPart { name: "b".into(), mesh: plate(70.0, 15.0, 3.0), qty: 3 },
        ];
        let s = NestSettings { sheet: [150.0, 100.0], spacing: 4.0, cell: 0.5, ..Default::default() };
        let n = nest(&parts, &s).unwrap();
        assert!(n.unplaced.is_empty(), "{:?}", n.unplaced);
        assert_eq!(n.placements.len(), 9);
        let rects: Vec<(DVec2, DVec2)> = n.placements.iter().map(|p| rect_on_sheet(&parts, p)).collect();
        for (k, (lo, hi)) in rects.iter().enumerate() {
            // inside the sheet, at least half the gap from its edge
            assert!(lo.x >= 2.0 - 1e-9 && lo.y >= 2.0 - 1e-9 && hi.x <= 148.0 + 1e-9 && hi.y <= 98.0 + 1e-9, "{k}: {lo} {hi}");
            for (l, (lo2, hi2)) in rects.iter().enumerate().skip(k + 1) {
                // separated by at least the gap on x or on y
                let gx = (lo2.x - hi.x).max(lo.x - hi2.x);
                let gy = (lo2.y - hi.y).max(lo.y - hi2.y);
                assert!(gx.max(gy) >= 4.0 - 1e-9, "{k} and {l} are {gx} / {gy} apart");
            }
        }
        // right-angle rotations only, and the area adds up
        assert!(n.placements.iter().all(|p| p.rotation % 90.0 == 0.0));
        assert!((n.utilisation - (6.0 * 800.0 + 3.0 * 1050.0) / 15000.0).abs() < 1e-9);
        // the G-code cuts each copy's outline, with the kerf outside: 9 loops
        let (g, len) = nest_gcode(&parts, &n, &cam::CutSettings::default()).unwrap();
        assert_eq!(g.matches("M3 S").count(), 9);
        let perim = 6.0 * 120.0 + 3.0 * 170.0;
        assert!(len > perim && len < perim * 1.05, "{len} vs {perim}");
        assert!(nest_svg(&parts, &n, &s).unwrap().matches("<path").count() == 9);
    }

    #[test]
    fn what_does_not_fit_is_reported() {
        let parts = vec![
            NestPart { name: "big".into(), mesh: plate(200.0, 50.0, 3.0), qty: 1 },
            NestPart { name: "sq".into(), mesh: plate(45.0, 45.0, 3.0), qty: 5 },
        ];
        let s = NestSettings { sheet: [100.0, 100.0], spacing: 2.0, cell: 0.5, ..Default::default() };
        let n = nest(&parts, &s).unwrap();
        // the 200 mm part is wider than the sheet; four 45 squares fit, the fifth does not
        assert_eq!(n.placements.len(), 4);
        assert!(n.unplaced.contains(&(0, 1)) && n.unplaced.contains(&(1, 1)), "{:?}", n.unplaced);
        // a part that only fits turned: 90 × 30 on a 40 × 100 sheet stands up
        let tall = vec![NestPart { name: "t".into(), mesh: plate(90.0, 30.0, 3.0), qty: 1 }];
        let n = nest(&tall, &NestSettings { sheet: [40.0, 100.0], spacing: 2.0, cell: 0.5, ..Default::default() }).unwrap();
        assert_eq!(n.placements.len(), 1);
        assert!(n.placements[0].rotation == 90.0 || n.placements[0].rotation == 270.0);
    }
}
