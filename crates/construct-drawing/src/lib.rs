//! Technical drawings: views laid out on a sheet with a border, title block and overall
//! dimensions, written as SVG, DXF (R12) or PDF. Pure 2D: the views' curves come from the
//! kernel's hidden-line projection, so a drawing is regenerated from the model every time and
//! always matches it.
//!
//! Sheet coordinates are millimetres with the origin at the sheet's lower-left corner, y up.

use construct_geom::ViewCurve;
use glam::DVec2;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

pub mod pdf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SheetSize {
    A4,
    A3,
    A2,
    A1,
    Letter,
    Tabloid,
}

impl SheetSize {
    /// Landscape width and height in mm.
    pub fn mm(self) -> DVec2 {
        match self {
            SheetSize::A4 => DVec2::new(297.0, 210.0),
            SheetSize::A3 => DVec2::new(420.0, 297.0),
            SheetSize::A2 => DVec2::new(594.0, 420.0),
            SheetSize::A1 => DVec2::new(841.0, 594.0),
            SheetSize::Letter => DVec2::new(279.4, 215.9),
            SheetSize::Tabloid => DVec2::new(431.8, 279.4),
        }
    }
    pub fn parse(s: &str) -> Option<SheetSize> {
        Some(match s.to_ascii_lowercase().as_str() {
            "a4" => SheetSize::A4,
            "a3" => SheetSize::A3,
            "a2" => SheetSize::A2,
            "a1" => SheetSize::A1,
            "letter" => SheetSize::Letter,
            "tabloid" | "b" => SheetSize::Tabloid,
            _ => return None,
        })
    }
}

/// Where the top and side views go relative to the front view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Projection {
    /// ANSI: top view above the front, right view to its right.
    ThirdAngle,
    /// ISO: top view below the front, right view to its left.
    FirstAngle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewKind {
    Front,
    Top,
    Right,
    Iso,
}

impl ViewKind {
    pub fn label(self) -> &'static str {
        match self {
            ViewKind::Front => "FRONT",
            ViewKind::Top => "TOP",
            ViewKind::Right => "RIGHT",
            ViewKind::Iso => "ISOMETRIC",
        }
    }
    /// (toward the eye, up) in model space, Z up.
    pub fn camera(self) -> (glam::DVec3, glam::DVec3) {
        use glam::DVec3;
        match self {
            ViewKind::Front => (-DVec3::Y, DVec3::Z),
            ViewKind::Top => (DVec3::Z, DVec3::Y),
            ViewKind::Right => (DVec3::X, DVec3::Z),
            ViewKind::Iso => (DVec3::new(1.0, -1.0, 1.0).normalize(), DVec3::Z),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spec {
    pub sheet: SheetSize,
    pub projection: Projection,
    /// Model-to-sheet scale (sheet mm per model mm); `None` picks a standard scale that fits.
    pub scale: Option<f64>,
    pub show_hidden: bool,
    pub dimensions: bool,
    pub title: String,
    pub drawn_by: String,
    pub date: String,
    /// Rows of the parts list, drawn above the title block.
    #[serde(default)]
    pub parts: Vec<PartRow>,
    /// Item balloons on the isometric view, at model points.
    #[serde(default)]
    pub balloons: Vec<Balloon>,
    /// Exploded isometric view: each part moved away from the assembly's centre by this
    /// times its distance (0 = not exploded).
    #[serde(default)]
    pub explode: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PartRow {
    pub item: u32,
    pub name: String,
    pub material: String,
    pub qty: u32,
    /// Mass of one, in grams.
    pub mass_g: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Balloon {
    pub item: u32,
    /// The model point the leader points at.
    pub at: glam::DVec3,
}

impl ViewKind {
    /// Where a model point lands in this view's own 2D coordinates (as the projected curves).
    pub fn project(self, p: glam::DVec3) -> DVec2 {
        let (eye, up) = self.camera();
        let eye = eye.normalize();
        let right = up.cross(eye).normalize();
        let y = eye.cross(right);
        DVec2::new(p.dot(right), p.dot(y))
    }
}

impl Default for Spec {
    fn default() -> Self {
        Spec {
            sheet: SheetSize::A3,
            projection: Projection::ThirdAngle,
            scale: None,
            show_hidden: true,
            dimensions: true,
            title: "Untitled".into(),
            drawn_by: String::new(),
            date: String::new(),
            parts: Vec::new(),
            balloons: Vec::new(),
            explode: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pen {
    /// Visible outlines, 0.5 mm.
    Visible,
    /// Hidden lines, 0.25 mm dashed.
    Hidden,
    /// Dimensions, leaders, hatching, 0.25 mm.
    Thin,
    /// Sheet border and title block, 0.7 mm.
    Frame,
}

impl Pen {
    pub fn width(self) -> f64 {
        match self {
            Pen::Visible => 0.5,
            Pen::Hidden | Pen::Thin => 0.25,
            Pen::Frame => 0.7,
        }
    }
    pub fn layer(self) -> &'static str {
        match self {
            Pen::Visible => "VISIBLE",
            Pen::Hidden => "HIDDEN",
            Pen::Thin => "DIMENSION",
            Pen::Frame => "FRAME",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Line { pts: Vec<DVec2>, pen: Pen },
    /// A filled triangle (arrowheads).
    Fill { pts: Vec<DVec2> },
    Text { at: DVec2, height: f64, text: String, anchor: Anchor },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub size: DVec2,
    pub scale: f64,
    pub items: Vec<Item>,
}

/// Standard drawing scales, largest first.
const SCALES: [f64; 17] = [10.0, 5.0, 4.0, 2.0, 1.0, 0.5, 0.4, 0.25, 0.2, 0.1, 0.05, 0.04, 0.025, 0.02, 0.01, 0.005, 0.002];

pub fn scale_label(k: f64) -> String {
    if k >= 1.0 {
        format!("{}:1", trim(k))
    } else {
        format!("1:{}", trim(1.0 / k))
    }
}

fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn bounds(curves: &[ViewCurve]) -> Option<(DVec2, DVec2)> {
    let mut it = curves.iter().flat_map(|c| c.points.iter().copied());
    let first = it.next()?;
    Some(it.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p))))
}

const MARGIN: f64 = 10.0;
const TITLE_H: f64 = 32.0;
const TITLE_W: f64 = 170.0;
const GAP: f64 = 25.0;

/// Lays out views (model-space curves, mm) on the sheet.
pub fn layout(views: &[(ViewKind, Vec<ViewCurve>)], spec: &Spec) -> Result<Page, String> {
    let size = spec.sheet.mm();
    let get = |k: ViewKind| views.iter().find(|(v, _)| *v == k).and_then(|(_, c)| bounds(c).map(|b| (b, c)));
    let front = get(ViewKind::Front).ok_or("the front view is empty: nothing to draw")?;
    let ext = |k: ViewKind| get(k).map(|((lo, hi), _)| hi - lo).unwrap_or(DVec2::ZERO);
    let (ef, et, er, ei) = (ext(ViewKind::Front), ext(ViewKind::Top), ext(ViewKind::Right), ext(ViewKind::Iso));
    // the area for views: the sheet inside the border, above the title block (and the parts
    // list over it)
    const ROW: f64 = 6.0;
    let table_h = if spec.parts.is_empty() { 0.0 } else { ROW * (spec.parts.len() + 1) as f64 };
    let area_lo = DVec2::new(MARGIN + 5.0, MARGIN + TITLE_H + table_h + 5.0);
    let area = size - DVec2::new(2.0 * MARGIN + 10.0, 2.0 * MARGIN + TITLE_H + table_h + 10.0);
    // grid: [side or iso] columns, [top] rows. Room needed at scale k:
    let need = |k: f64| -> DVec2 {
        let w = (ef.x + er.x.max(0.0) + ei.x.max(0.0)) * k + GAP * 2.0 + if spec.dimensions { 30.0 } else { 0.0 };
        let h = (ef.y + et.y).max(ei.y) * k + GAP + if spec.dimensions { 30.0 } else { 0.0 };
        DVec2::new(w, h)
    };
    let k = match spec.scale {
        Some(k) if k > 0.0 => k,
        Some(_) => return Err("the scale must be positive".into()),
        None => SCALES.iter().copied().find(|k| {
            let n = need(*k);
            n.x <= area.x && n.y <= area.y
        }).unwrap_or(*SCALES.last().unwrap()),
    };
    let mut items = Vec::new();
    // frame and title block
    let rect = |lo: DVec2, hi: DVec2, pen: Pen| Item::Line { pts: vec![lo, DVec2::new(hi.x, lo.y), hi, DVec2::new(lo.x, hi.y), lo], pen };
    items.push(rect(DVec2::splat(MARGIN), size - DVec2::splat(MARGIN), Pen::Frame));
    let tb_lo = DVec2::new(size.x - MARGIN - TITLE_W, MARGIN);
    let tb_hi = DVec2::new(size.x - MARGIN, MARGIN + TITLE_H);
    items.push(rect(tb_lo, tb_hi, Pen::Frame));
    let row = TITLE_H / 3.0;
    for i in 1..3 {
        let y = MARGIN + row * i as f64;
        items.push(Item::Line { pts: vec![DVec2::new(tb_lo.x, y), DVec2::new(tb_hi.x, y)], pen: Pen::Thin });
    }
    let split = tb_lo.x + TITLE_W * 0.6;
    items.push(Item::Line { pts: vec![DVec2::new(split, MARGIN), DVec2::new(split, MARGIN + 2.0 * row)], pen: Pen::Thin });
    let text = |items: &mut Vec<Item>, at: DVec2, h: f64, s: String| items.push(Item::Text { at, height: h, text: s, anchor: Anchor::Start });
    text(&mut items, DVec2::new(tb_lo.x + 3.0, MARGIN + 2.0 * row + 3.0), 5.0, spec.title.clone());
    text(&mut items, DVec2::new(tb_lo.x + 3.0, MARGIN + row + 3.5), 3.0, format!("DRAWN {}", spec.drawn_by));
    text(&mut items, DVec2::new(tb_lo.x + 3.0, MARGIN + 3.5), 3.0, format!("DATE {}", spec.date));
    text(&mut items, DVec2::new(split + 3.0, MARGIN + row + 3.5), 3.0, format!("SCALE {}", scale_label(k)));
    text(&mut items, DVec2::new(split + 3.0, MARGIN + 3.5), 3.0, format!("UNITS mm  {}", match spec.projection {
        Projection::ThirdAngle => "3RD ANGLE",
        Projection::FirstAngle => "1ST ANGLE",
    }));

    // place: front at lower left of the area (leaving room for dimensions)
    let dim_room = if spec.dimensions { 15.0 } else { 0.0 };
    let third = spec.projection == Projection::ThirdAngle;
    let front_lo = DVec2::new(
        area_lo.x + dim_room + if third { 0.0 } else { er.x * k + GAP },
        area_lo.y + dim_room + if third { 0.0 } else { et.y * k + GAP },
    );
    let place = |kind: ViewKind, lo_sheet: DVec2, items: &mut Vec<Item>| {
        let Some(((lo, hi), curves)) = get(kind) else { return };
        let map = |p: DVec2| lo_sheet + (p - lo) * k;
        for c in curves.iter() {
            if c.hidden && (!spec.show_hidden || kind == ViewKind::Iso) {
                continue;
            }
            items.push(Item::Line { pts: c.points.iter().map(|p| map(*p)).collect(), pen: if c.hidden { Pen::Hidden } else { Pen::Visible } });
        }
        let e = (hi - lo) * k;
        items.push(Item::Text { at: lo_sheet + DVec2::new(e.x / 2.0, -dim_room - 7.0), height: 3.5, text: if kind == ViewKind::Iso && spec.explode != 0.0 { "EXPLODED ISOMETRIC".into() } else { kind.label().into() }, anchor: Anchor::Middle });
        if spec.dimensions && kind != ViewKind::Iso {
            dimension(items, lo_sheet, lo_sheet + DVec2::new(e.x, 0.0), -8.0, hi.x - lo.x, true);
            dimension(items, lo_sheet, lo_sheet + DVec2::new(0.0, e.y), -8.0, hi.y - lo.y, false);
        }
    };
    place(ViewKind::Front, front_lo, &mut items);
    let top_y = if third { front_lo.y + ef.y * k + GAP } else { front_lo.y - GAP - et.y * k };
    place(ViewKind::Top, DVec2::new(front_lo.x, top_y), &mut items);
    let right_x = if third { front_lo.x + ef.x * k + GAP } else { front_lo.x - GAP - er.x * k };
    place(ViewKind::Right, DVec2::new(right_x, front_lo.y), &mut items);
    // isometric in the upper right of the area
    // (leaving room around it for balloons)
    let room = if spec.balloons.is_empty() { 0.0 } else { 20.0 };
    let iso_lo = DVec2::new(area_lo.x + area.x - ei.x * k - room, area_lo.y + area.y - ei.y * k - room);
    place(ViewKind::Iso, iso_lo, &mut items);
    // balloons on the isometric view: a leader from the point out to a numbered circle
    if let Some(((lo, hi), _)) = get(ViewKind::Iso) {
        let map = |p: DVec2| iso_lo + (p - lo) * k;
        let centre = map((lo + hi) / 2.0);
        for b in &spec.balloons {
            let a = map(ViewKind::Iso.project(b.at));
            let out = (a - centre).normalize_or(DVec2::new(1.0, 1.0).normalize());
            let c = a + out * 14.0;
            let rad = 4.0;
            items.push(Item::Line { pts: vec![a, c - out * rad], pen: Pen::Thin });
            items.push(Item::Fill { pts: vec![a + DVec2::new(0.7, 0.0), a + DVec2::new(-0.35, 0.6), a + DVec2::new(-0.35, -0.6)] });
            let circle: Vec<DVec2> = (0..=24).map(|i| c + DVec2::from_angle(i as f64 / 24.0 * std::f64::consts::TAU) * rad).collect();
            items.push(Item::Line { pts: circle, pen: Pen::Thin });
            items.push(Item::Text { at: c - DVec2::new(0.0, 1.2), height: 3.5, text: b.item.to_string(), anchor: Anchor::Middle });
        }
    }
    // the parts list: a table above the title block, header at the bottom, items reading up
    if !spec.parts.is_empty() {
        let widths = [14.0, 62.0, 50.0, 14.0, 30.0];
        let x0 = tb_lo.x;
        let y0 = MARGIN + TITLE_H;
        let rows = spec.parts.len() + 1;
        let top = y0 + ROW * rows as f64;
        items.push(rect(DVec2::new(x0, y0), DVec2::new(tb_hi.x, top), Pen::Frame));
        for i in 1..rows {
            let y = y0 + ROW * i as f64;
            items.push(Item::Line { pts: vec![DVec2::new(x0, y), DVec2::new(tb_hi.x, y)], pen: Pen::Thin });
        }
        let mut x = x0;
        for w in &widths[..widths.len() - 1] {
            x += w;
            items.push(Item::Line { pts: vec![DVec2::new(x, y0), DVec2::new(x, top)], pen: Pen::Thin });
        }
        let row_text = |items: &mut Vec<Item>, r: usize, cells: [String; 5]| {
            let mut x = x0;
            for (c, w) in cells.into_iter().zip(widths) {
                // keep text inside its cell: about 0.6 × height per character
                let max = ((w - 3.0) / (3.0 * 0.6)) as usize;
                let c = if c.chars().count() > max { c.chars().take(max.saturating_sub(1)).collect::<String>() + "…" } else { c };
                items.push(Item::Text { at: DVec2::new(x + 1.5, y0 + ROW * r as f64 + 1.8), height: 3.0, text: c, anchor: Anchor::Start });
                x += w;
            }
        };
        row_text(&mut items, 0, ["ITEM".into(), "NAME".into(), "MATERIAL".into(), "QTY".into(), "MASS g".into()]);
        for (i, p) in spec.parts.iter().enumerate() {
            row_text(
                &mut items,
                i + 1,
                [p.item.to_string(), p.name.clone(), p.material.clone(), p.qty.to_string(), p.mass_g.map(|m| format!("{m:.1}")).unwrap_or_default()],
            );
        }
    }
    let _ = front;
    Ok(Page { size, scale: k, items })
}

/// A linear dimension between two sheet points along x (`horizontal`) or y, offset by `off`
/// (negative: below / left), labelled with the model value.
fn dimension(items: &mut Vec<Item>, a: DVec2, b: DVec2, off: f64, value: f64, horizontal: bool) {
    let n = if horizontal { DVec2::new(0.0, off) } else { DVec2::new(off, 0.0) };
    let (da, db) = (a + n, b + n);
    let gap = n.normalize_or_zero() * 1.5;
    let over = n.normalize_or_zero() * 2.0;
    items.push(Item::Line { pts: vec![a + gap, da + over], pen: Pen::Thin });
    items.push(Item::Line { pts: vec![b + gap, db + over], pen: Pen::Thin });
    items.push(Item::Line { pts: vec![da, db], pen: Pen::Thin });
    let u = (db - da).normalize_or_zero();
    let w = DVec2::new(-u.y, u.x);
    for (tip, dirn) in [(da, u), (db, -u)] {
        items.push(Item::Fill { pts: vec![tip, tip + dirn * 3.0 + w * 0.8, tip + dirn * 3.0 - w * 0.8] });
    }
    let mid = (da + db) / 2.0;
    let label = trim(value);
    let at = if horizontal { mid + DVec2::new(0.0, 1.0) } else { mid + DVec2::new(-1.0, 0.0) };
    items.push(Item::Text { at, height: 3.5, text: label, anchor: if horizontal { Anchor::Middle } else { Anchor::End } });
}

fn esc_xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// SVG with mm units, y flipped so the sheet reads upright.
pub fn to_svg(page: &Page) -> String {
    let (w, h) = (page.size.x, page.size.y);
    let mut o = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\">\n<rect width=\"{w}\" height=\"{h}\" fill=\"white\"/>\n<g fill=\"none\" stroke=\"black\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n"
    );
    let y = |v: f64| h - v;
    for it in &page.items {
        match it {
            Item::Line { pts, pen } if pts.len() >= 2 => {
                let d: Vec<String> = pts.iter().map(|p| format!("{:.3},{:.3}", p.x, y(p.y))).collect();
                let dash = if *pen == Pen::Hidden { " stroke-dasharray=\"2,1\"" } else { "" };
                let _ = writeln!(o, "<polyline points=\"{}\" stroke-width=\"{}\"{dash}/>", d.join(" "), pen.width());
            }
            Item::Fill { pts } => {
                let d: Vec<String> = pts.iter().map(|p| format!("{:.3},{:.3}", p.x, y(p.y))).collect();
                let _ = writeln!(o, "<polygon points=\"{}\" fill=\"black\" stroke=\"none\"/>", d.join(" "));
            }
            Item::Text { at, height, text, anchor } => {
                let a = match anchor {
                    Anchor::Start => "start",
                    Anchor::Middle => "middle",
                    Anchor::End => "end",
                };
                let _ = writeln!(
                    o,
                    "<text x=\"{:.3}\" y=\"{:.3}\" font-family=\"Arial, Helvetica, sans-serif\" font-size=\"{height}\" text-anchor=\"{a}\" fill=\"black\" stroke=\"none\">{}</text>",
                    at.x,
                    y(at.y),
                    esc_xml(text)
                );
            }
            _ => {}
        }
    }
    o += "</g>\n</svg>\n";
    o
}

/// AutoCAD R12 ASCII DXF, mm, layers VISIBLE / HIDDEN (dashed) / DIMENSION / FRAME.
pub fn to_dxf(page: &Page) -> String {
    let mut o = String::new();
    let mut g = |code: i32, v: &str| {
        let _ = writeln!(o, "{code:>3}\n{v}");
    };
    g(0, "SECTION");
    g(2, "HEADER");
    g(9, "$ACADVER");
    g(1, "AC1009");
    g(9, "$EXTMIN");
    g(10, "0.0");
    g(20, "0.0");
    g(9, "$EXTMAX");
    g(10, &format!("{:.3}", page.size.x));
    g(20, &format!("{:.3}", page.size.y));
    g(0, "ENDSEC");
    g(0, "SECTION");
    g(2, "TABLES");
    g(0, "TABLE");
    g(2, "LTYPE");
    g(70, "2");
    g(0, "LTYPE");
    g(2, "CONTINUOUS");
    g(70, "0");
    g(3, "Solid line");
    g(72, "65");
    g(73, "0");
    g(40, "0.0");
    g(0, "LTYPE");
    g(2, "DASHED");
    g(70, "0");
    g(3, "__ __ __");
    g(72, "65");
    g(73, "2");
    g(40, "3.0");
    g(49, "2.0");
    g(49, "-1.0");
    g(0, "ENDTAB");
    g(0, "TABLE");
    g(2, "LAYER");
    g(70, "4");
    for (name, lt, col) in [("VISIBLE", "CONTINUOUS", "7"), ("HIDDEN", "DASHED", "8"), ("DIMENSION", "CONTINUOUS", "3"), ("FRAME", "CONTINUOUS", "7")] {
        g(0, "LAYER");
        g(2, name);
        g(70, "0");
        g(62, col);
        g(6, lt);
    }
    g(0, "ENDTAB");
    g(0, "ENDSEC");
    g(0, "SECTION");
    g(2, "ENTITIES");
    for it in &page.items {
        match it {
            Item::Line { pts, pen } => {
                for w in pts.windows(2) {
                    g(0, "LINE");
                    g(8, pen.layer());
                    g(10, &format!("{:.4}", w[0].x));
                    g(20, &format!("{:.4}", w[0].y));
                    g(30, "0.0");
                    g(11, &format!("{:.4}", w[1].x));
                    g(21, &format!("{:.4}", w[1].y));
                    g(31, "0.0");
                }
            }
            Item::Fill { pts } if pts.len() == 3 => {
                g(0, "SOLID");
                g(8, "DIMENSION");
                for (i, p) in [pts[0], pts[1], pts[2], pts[2]].iter().enumerate() {
                    g(10 + i as i32, &format!("{:.4}", p.x));
                    g(20 + i as i32, &format!("{:.4}", p.y));
                    g(30 + i as i32, "0.0");
                }
            }
            Item::Text { at, height, text, anchor } => {
                g(0, "TEXT");
                g(8, "DIMENSION");
                g(10, &format!("{:.4}", at.x));
                g(20, &format!("{:.4}", at.y));
                g(30, "0.0");
                g(40, &format!("{height}"));
                g(1, &text.replace(['\n', '\r'], " "));
                let h = match anchor {
                    Anchor::Start => 0,
                    Anchor::Middle => 1,
                    Anchor::End => 2,
                };
                if h != 0 {
                    g(72, &h.to_string());
                    g(11, &format!("{:.4}", at.x));
                    g(21, &format!("{:.4}", at.y));
                    g(31, "0.0");
                }
            }
            _ => {}
        }
    }
    g(0, "ENDSEC");
    g(0, "EOF");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64, hidden: bool) -> Vec<ViewCurve> {
        vec![ViewCurve { points: vec![DVec2::ZERO, DVec2::new(w, 0.0), DVec2::new(w, h), DVec2::new(0.0, h), DVec2::ZERO], hidden }]
    }

    fn views() -> Vec<(ViewKind, Vec<ViewCurve>)> {
        vec![
            (ViewKind::Front, rect(100.0, 30.0, false)),
            (ViewKind::Top, [rect(100.0, 60.0, false), rect(10.0, 60.0, true)].concat()),
            (ViewKind::Right, rect(60.0, 30.0, false)),
            (ViewKind::Iso, rect(120.0, 80.0, false)),
        ]
    }

    #[test]
    fn layout_scales_aligns_and_dimensions() {
        let page = layout(&views(), &Spec::default()).unwrap();
        assert!(page.scale == 1.0, "A3 fits 1:1, got {}", page.scale);
        // everything is on the sheet, inside the border
        for it in &page.items {
            if let Item::Line { pts, .. } = it {
                for p in pts {
                    assert!(p.x >= MARGIN - 1e-9 && p.y >= MARGIN - 1e-9 && p.x <= page.size.x - MARGIN + 1e-9 && p.y <= page.size.y - MARGIN + 1e-9, "{p}");
                }
            }
        }
        // overall dimensions show model values
        let texts: Vec<&str> = page.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
        for v in ["100", "30", "60", "SCALE 1:1", "FRONT", "TOP", "RIGHT"] {
            assert!(texts.contains(&v) || texts.iter().any(|t| t.contains(v)), "{v} missing from {texts:?}");
        }
        // third angle: top view above front, aligned in x
        let visible: Vec<&Vec<DVec2>> = page.items.iter().filter_map(|i| if let Item::Line { pts, pen: Pen::Visible } = i { Some(pts) } else { None }).collect();
        let (f, t) = (visible[0], visible[1]);
        assert!((f[0].x - t[0].x).abs() < 1e-9 && t[0].y > f[2].y);
        assert!(page.items.iter().any(|i| matches!(i, Item::Line { pen: Pen::Hidden, .. })));
        // a small sheet forces a smaller standard scale
        let small = layout(&views(), &Spec { sheet: SheetSize::A4, ..Spec::default() }).unwrap();
        assert!(small.scale < 1.0 && SCALES.contains(&small.scale));
        // first angle flips the top view below the front
        let fa = layout(&views(), &Spec { projection: Projection::FirstAngle, ..Spec::default() }).unwrap();
        let v: Vec<&Vec<DVec2>> = fa.items.iter().filter_map(|i| if let Item::Line { pts, pen: Pen::Visible } = i { Some(pts) } else { None }).collect();
        assert!(v[1][2].y < v[0][0].y);
    }

    #[test]
    fn writers_are_well_formed() {
        // a parts list and a balloon: the table sits on the title block, the balloon's leader
        // starts at the projected point
        let spec = Spec {
            parts: vec![PartRow { item: 1, name: "Bracket".into(), material: "Steel".into(), qty: 2, mass_g: Some(12.5) }],
            balloons: vec![Balloon { item: 1, at: glam::DVec3::ZERO }],
            ..Spec::default()
        };
        let pl = layout(&views(), &spec).unwrap();
        let texts: Vec<&str> = pl.items.iter().filter_map(|i| if let Item::Text { text, .. } = i { Some(text.as_str()) } else { None }).collect();
        for t in ["ITEM", "Bracket", "Steel", "2", "12.5", "1"] {
            assert!(texts.contains(&t), "{t} missing: {texts:?}");
        }
        let iso = ViewKind::Iso.project(glam::DVec3::new(1.0, -1.0, 1.0));
        assert!(iso.length() < 1e-12, "the eye direction projects to the view centre: {iso}");
        assert!((ViewKind::Front.project(glam::DVec3::new(3.0, 7.0, 5.0)) - DVec2::new(3.0, 5.0)).length() < 1e-12);
        let page = layout(&views(), &Spec { title: "Bracket <A&B>".into(), ..Spec::default() }).unwrap();
        let svg = to_svg(&page);
        assert!(svg.starts_with("<?xml") && svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("Bracket &lt;A&amp;B&gt;") && svg.contains("stroke-dasharray"));
        let dxf = to_dxf(&page);
        let lines: Vec<&str> = dxf.lines().collect();
        assert_eq!(lines.len() % 2, 0, "DXF is code/value pairs");
        for pair in lines.chunks(2) {
            assert!(pair[0].trim().parse::<i32>().is_ok(), "bad group code {:?}", pair[0]);
        }
        assert_eq!(lines[lines.len() - 1], "EOF");
        assert!(dxf.contains("HIDDEN") && dxf.contains("DASHED"));
        let pdf = pdf::to_pdf(&page);
        pdf::check(&pdf).unwrap();
    }
}
