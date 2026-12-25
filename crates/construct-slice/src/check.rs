//! Programs for turning, 3D finishing and cutting read back as they are written: what the
//! machine would do, line by line, against the part. Milling has its own in [`cam::check`].

use super::*;
use cam::CutSettings;
use cam3d::{Cutter, Dropper, Path3d};
use nest::{Nest, NestPart, NestSettings};
use tabs::Tab;

/// One move of a program.
struct Step<'a> {
    line: usize,
    text: &'a str,
    from: DVec3,
    to: DVec3,
    rapid: bool,
    /// After M3 and before M5.
    on: bool,
}

impl Step<'_> {
    fn at(&self, t: f64) -> DVec3 {
        self.from.lerp(self.to, t)
    }
    /// The places along the move, `apart` from each other at most, both ends included.
    fn places(&self, apart: f64) -> impl Iterator<Item = DVec3> + '_ {
        let n = ((self.to - self.from).length() / apart).ceil().max(1.0) as usize;
        (0..=n).map(move |k| self.at(k as f64 / n as f64))
    }
    fn says(&self, what: String) -> String {
        format!("line {} ({}) {what}", self.line, self.text)
    }
}

/// The moves of a program. `known` are the G words besides G0 and G1 that change nothing about
/// the way; any other is refused, as what it does would go unseen.
fn steps<'a>(code: &'a str, known: &[f64]) -> Result<Vec<Step<'a>>, String> {
    let mut at = DVec3::NAN;
    let (mut rapid, mut on) = (true, false);
    let mut out = Vec::new();
    for (n, text) in code.lines().enumerate() {
        let (line, text) = (n + 1, text.trim());
        let words = text.split(['(', ';']).next().unwrap_or("");
        let (mut to, mut moves) = (at, false);
        for w in words.split_whitespace() {
            let letter = w.chars().next().unwrap_or(' ');
            let v: f64 = w.get(1..).and_then(|v| v.parse().ok()).filter(|v: &f64| v.is_finite()).ok_or_else(|| format!("line {line} ({text}) cannot be read"))?;
            match letter {
                'G' if v == 0.0 || v == 1.0 => rapid = v == 0.0,
                'G' if known.contains(&v) => {}
                'G' => return Err(format!("line {line} ({text}): G{v} is not known here, so the program cannot be checked")),
                'M' if v == 3.0 => on = true,
                'M' if v == 5.0 => on = false,
                'X' => (to.x, moves) = (v, true),
                'Y' => (to.y, moves) = (v, true),
                'Z' => (to.z, moves) = (v, true),
                _ => {}
            }
        }
        if moves {
            // from a place not known yet only the end counts
            let from = DVec3::from_array(std::array::from_fn(|k| if at[k].is_nan() { to[k] } else { at[k] }));
            out.push(Step { line, text, from, to, rapid, on });
            at = to;
        }
    }
    cam::turns(code)?;
    Ok(out)
}

/// Follows a turning program with the tool's round nose. An error says why it must not be run.
pub fn turned(t: &turn::TurnPath, code: &str) -> Result<(), String> {
    let nose = t.settings.nose_radius;
    let (z0, z1) = (t.zs[0], t.zs[t.zs.len() - 1]);
    let cell = ((t.z_end - z0) / 40_000.0).max(0.02);
    let n = ((t.z_end - z0) / cell).ceil() as usize;
    let middle = |k: usize| z0 + (k as f64 + 0.5) * cell;
    // the smallest radius of the part near each cell
    let mut part = vec![f64::INFINITY; n];
    for w in t.zs.iter().zip(&t.profile).collect::<Vec<_>>().windows(2) {
        let k = |z: f64| ((z - z0) / cell).floor().max(0.0) as usize;
        for p in &mut part[k(*w[0].0 - 1.5 * cell).min(n)..(k(*w[1].0 + 1.5 * cell) + 1).min(n)] {
            *p = p.min(*w[0].1).min(*w[1].1);
        }
    }
    // beyond its ends there is no part to cut into
    part.iter_mut().filter(|p| p.is_infinite()).for_each(|p| *p = 0.0);
    let mut stock = vec![t.stock_radius; n];
    for s in steps(code, &[7.0, 18.0, 21.0, 90.0, 95.0, 97.0])? {
        if s.from.x.is_nan() || s.from.z.is_nan() {
            continue;
        }
        // X is a diameter; a face cut takes all there is ahead of the edge
        if !s.rapid && s.from.z == s.to.z && s.to.x <= 0.0 {
            if s.to.z < z1 - 1e-3 {
                return Err(s.says(format!("faces {:.3} mm into the part", z1 - s.to.z)));
            }
            (0..n).filter(|k| middle(*k) > s.to.z).for_each(|k| stock[k] = 0.0);
            continue;
        }
        let flat = Step { from: DVec3::new(s.from.x / 2.0, 0.0, s.from.z), to: DVec3::new(s.to.x / 2.0, 0.0, s.to.z), text: s.text, ..s };
        for p in flat.places(cell) {
            // the corner the program goes by touches the nose on two sides
            let (cx, cz) = (p.x + nose, p.z + nose);
            if cx - nose >= t.stock_radius || cz - nose > t.z_end {
                continue;
            }
            // every cell it stands in, if only partly
            let first = ((cz - nose - z0) / cell).floor().max(0.0) as usize;
            for k in first..n {
                let off = middle(k) - cz;
                if off > nose + cell * 0.51 {
                    break;
                }
                let r = (cx - (nose * nose - off * off).max(0.0).sqrt()).max(0.0);
                if r >= stock[k] {
                    continue;
                }
                if s.rapid && stock[k] - r > 0.02 && k > first && stock[k - 1] - r > 0.02 {
                    return Err(s.says(format!("is a rapid move {:.2} mm deep into the material", stock[k] - r)));
                }
                if s.rapid {
                    continue;
                }
                stock[k] = r;
                if part[k] - r > 0.01 {
                    return Err(s.says(format!("cuts {:.3} mm into the part", part[k] - r)));
                }
            }
        }
    }
    Ok(())
}

/// Follows a 3D finishing program with the cutter over the part. An error says why it must not
/// be run.
pub fn finished(mesh: &TriMesh, p: &Path3d, code: &str) -> Result<(), String> {
    let s = &p.settings;
    // a hair less than the cutter's radius, as the last digit may round to either side of a wall
    let less = 0.005f64.min(s.diameter / 20.0);
    let part = Dropper::new(mesh, s, s.diameter / 2.0 - less)?;
    let up = if s.cutter == Cutter::Ball { less } else { 0.0 };
    for m in steps(code, &[17.0, 21.0, 90.0, 94.0])? {
        if m.from.is_nan() {
            continue;
        }
        let deep = m.places(0.1).map(|q| part.drop(q.truncate()) - q.z - up).fold(0.0, f64::max);
        if deep > s.tolerance + 0.005 {
            return Err(m.says(format!("{} {deep:.3} mm into the part", if m.rapid { "is a rapid move" } else { "cuts" })));
        }
    }
    Ok(())
}

/// Follows a beam over material with this outline: half the cut's width off it all the way, and
/// off when it goes from one cut to the next. Nothing is cut in a piece that has been cut out already: it lies loose, or
/// stands up into the way. `sheet` is what it may not leave, and `tabs` have to stand.
fn beam(code: &str, segs: &[(DVec2, DVec2)], kerf: f64, tabs: &[Tab], sheet: Option<[f64; 2]>) -> Result<(), String> {
    let level = kerf / 2.0;
    let part = Outline::new(segs, level + 0.1);
    let mut free: Vec<Vec<DVec2>> = Vec::new();
    let mut round: Vec<DVec2> = Vec::new();
    for mut m in steps(code, &[4.0, 17.0, 21.0, 90.0, 94.0])? {
        // a height is never said, and without one a way has no length
        (m.from.z, m.to.z) = (0.0, 0.0);
        if m.rapid && m.on {
            return Err(m.says("is a rapid move with the beam on".into()));
        }
        if !m.on {
            // (one that is broken off at tabs does not come back to where it began)
            if round.len() > 2 && (round[0] - round[round.len() - 1]).length() < 0.002 {
                free.push(std::mem::take(&mut round));
            }
            round.clear();
            continue;
        }
        let from = m.from.truncate();
        if round.is_empty() && free.iter().any(|l| tabs::within(l, from)) {
            return Err(m.says("cuts in a piece that is cut out already and lies loose".into()));
        }
        if round.is_empty() {
            round.push(from);
        }
        round.push(m.to.truncate());
        for q in m.places(0.1).map(|q| q.truncate()) {
            let near = part.nearest(q).map_or(f64::INFINITY, |o| (o - q).length());
            let deep = if part.holds(q) { level + near.min(1e3) } else { level - near };
            if deep > 0.015 {
                return Err(m.says(format!("cuts {deep:.3} mm into a part")));
            }
            if let Some(t) = tabs.iter().find(|t| (q - t.at).dot(t.out).abs() < t.width.min(2.0 * kerf + 0.1) && (q - t.at).dot(t.along).abs() < t.half() - 0.015) {
                return Err(m.says(format!("cuts into the tab at X{:.1} Y{:.1}", t.at.x, t.at.y)));
            }
            if let Some([w, h]) = sheet
                && (q.min_element() < level - 0.015 || q.x > w - level + 0.015 || q.y > h - level + 0.015)
            {
                return Err(m.says("goes over the edge of the sheet".into()));
            }
        }
    }
    Ok(())
}

/// Follows a program from [`cam::profile_cut`]. An error says why it must not be run.
pub fn cut(mesh: &TriMesh, s: &CutSettings, code: &str) -> Result<(), String> {
    let tabs = if s.tabs.count > 0 { cam::cut_tabs(mesh, s, &cam::profile_cut(mesh, s)?.0)?.concat() } else { vec![] };
    beam(code, &cam::cut_section(mesh, s), s.kerf, &tabs, None)
}

/// Follows a program from [`nest::nest_gcode`]: no cut goes into any part on the sheet, nor over
/// the sheet's edge.
pub fn nested(parts: &[NestPart], n: &Nest, s: &NestSettings, c: &CutSettings, code: &str) -> Result<(), String> {
    let of: Vec<Vec<(DVec2, DVec2)>> = parts.iter().map(|p| if p.qty > 0 && !p.mesh.indices.is_empty() { cam::cut_section(&p.mesh, c) } else { vec![] }).collect();
    let segs: Vec<(DVec2, DVec2)> = n.placements.iter().flat_map(|pl| of[pl.part].iter().map(|(a, b)| (pl.apply(*a), pl.apply(*b)))).collect();
    let mut tabs = Vec::new();
    if c.tabs.count > 0 {
        let of = parts.iter().map(|p| if p.qty > 0 { Ok(cam::cut_tabs(&p.mesh, c, &cam::profile_cut(&p.mesh, c)?.0)?.concat()) } else { Ok(vec![]) }).collect::<Result<Vec<_>, String>>()?;
        for pl in &n.placements {
            let turned = |d: DVec2| pl.apply(d) - pl.apply(DVec2::ZERO);
            tabs.extend(of[pl.part].iter().map(|t| Tab { at: pl.apply(t.at), along: turned(t.along), out: turned(t.out), ..*t }));
        }
    }
    beam(code, &segs, c.kerf, &tabs, Some(s.sheet))
}
