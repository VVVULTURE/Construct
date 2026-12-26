//! Hand-drawn vector icons for the toolbar, the dropdowns and the workspace switcher.
//! Each is drawn on a unit square (0,0 top-left .. 1,1 bottom-right) with a small set of
//! pens: shaded solids in cool greys, new geometry in blue, actions in orange.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};

pub const INK: Color32 = Color32::from_rgb(208, 214, 224);
pub const BLUE: Color32 = Color32::from_rgb(70, 165, 255);
pub const ORANGE: Color32 = Color32::from_rgb(255, 160, 64);
const TOP: Color32 = Color32::from_rgb(178, 190, 208);
const FRONT: Color32 = Color32::from_rgb(132, 146, 168);
const SIDE: Color32 = Color32::from_rgb(98, 110, 132);
const EDGE: Color32 = Color32::from_rgb(34, 38, 46);
const RED: Color32 = Color32::from_rgb(235, 80, 70);
const GREEN: Color32 = Color32::from_rgb(90, 200, 120);

struct Pen<'a> {
    p: &'a Painter,
    r: Rect,
    w: f32,
}

impl Pen<'_> {
    fn pt(&self, x: f32, y: f32) -> Pos2 {
        Pos2::new(self.r.min.x + x * self.r.width(), self.r.min.y + y * self.r.height())
    }
    fn pts(&self, v: &[(f32, f32)]) -> Vec<Pos2> {
        v.iter().map(|(x, y)| self.pt(*x, *y)).collect()
    }
    fn line(&self, v: &[(f32, f32)], c: Color32) {
        self.p.add(Shape::line(self.pts(v), Stroke::new(self.w, c)));
    }
    fn thin(&self, v: &[(f32, f32)], c: Color32) {
        self.p.add(Shape::line(self.pts(v), Stroke::new(self.w * 0.7, c)));
    }
    fn closed(&self, v: &[(f32, f32)], c: Color32) {
        self.p.add(Shape::closed_line(self.pts(v), Stroke::new(self.w, c)));
    }
    fn fill(&self, v: &[(f32, f32)], f: Color32) {
        self.p.add(Shape::convex_polygon(self.pts(v), f, Stroke::new(self.w * 0.6, EDGE)));
    }
    fn fill_plain(&self, v: &[(f32, f32)], f: Color32) {
        self.p.add(Shape::convex_polygon(self.pts(v), f, Stroke::NONE));
    }
    fn dashed(&self, a: (f32, f32), b: (f32, f32), c: Color32) {
        let n = 6;
        for i in (0..n).step_by(2) {
            let t0 = i as f32 / n as f32;
            let t1 = (i + 1) as f32 / n as f32;
            self.thin(&[(a.0 + (b.0 - a.0) * t0, a.1 + (b.1 - a.1) * t0), (a.0 + (b.0 - a.0) * t1, a.1 + (b.1 - a.1) * t1)], c);
        }
    }
    fn circle(&self, x: f32, y: f32, rad: f32, fill: Option<Color32>, c: Color32) {
        let r = rad * self.r.width();
        match fill {
            Some(f) => self.p.circle(self.pt(x, y), r, f, Stroke::new(self.w * 0.7, c)),
            None => self.p.circle_stroke(self.pt(x, y), r, Stroke::new(self.w, c)),
        };
    }
    fn ellipse_pts(&self, x: f32, y: f32, rx: f32, ry: f32, a0: f32, a1: f32) -> Vec<(f32, f32)> {
        let n = 28;
        (0..=n)
            .map(|i| {
                let t = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
                (x + rx * t.cos(), y + ry * t.sin())
            })
            .collect()
    }
    fn ellipse(&self, x: f32, y: f32, rx: f32, ry: f32, c: Color32) {
        self.closed(&self.ellipse_pts(x, y, rx, ry, 0.0, 360.0), c);
    }
    fn arc(&self, x: f32, y: f32, rx: f32, ry: f32, a0: f32, a1: f32, c: Color32) {
        self.line(&self.ellipse_pts(x, y, rx, ry, a0, a1), c);
    }
    fn arrow(&self, a: (f32, f32), b: (f32, f32), c: Color32) {
        self.line(&[a, b], c);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (ux, uy) = (dx / l, dy / l);
        let h = 0.13;
        self.p.add(Shape::convex_polygon(
            self.pts(&[b, (b.0 - ux * h - uy * h * 0.6, b.1 - uy * h + ux * h * 0.6), (b.0 - ux * h + uy * h * 0.6, b.1 - uy * h - ux * h * 0.6)]),
            c,
            Stroke::NONE,
        ));
    }
    /// A shaded box seen from above-right: front face at (x, y+d)..(x+s, y+d+h).
    fn cube(&self, x: f32, y: f32, s: f32, h: f32) {
        let d = s * 0.38;
        self.fill(&[(x, y + d), (x + d, y), (x + s + d, y), (x + s, y + d)], TOP);
        self.fill(&[(x + s, y + d), (x + s + d, y), (x + s + d, y + h), (x + s, y + d + h)], SIDE);
        self.fill(&[(x, y + d), (x + s, y + d), (x + s, y + d + h), (x, y + d + h)], FRONT);
    }
    fn plate(&self, x: f32, y: f32, w: f32, d: f32, c: Color32) {
        self.fill(&[(x, y + d), (x + d, y), (x + w + d, y), (x + w, y + d)], c);
    }
    fn sheet(&self, c: Color32) {
        let v = [(0.12, 0.70), (0.30, 0.52), (0.48, 0.62), (0.66, 0.44), (0.84, 0.56)];
        self.line(&v, c);
        let up: Vec<(f32, f32)> = v.iter().map(|(x, y)| (*x, y - 0.32)).collect();
        self.line(&up, c);
        self.thin(&[v[0], up[0]], c);
        self.thin(&[v[4], up[4]], c);
    }
}

/// Draws the icon for a tool or workspace key into `r`. Unknown keys get a lettered tile.
pub fn paint(p: &Painter, r: Rect, key: &str) {
    let pen = Pen { p, r, w: (r.width() / 14.0).clamp(1.2, 2.4) };
    let s = &pen;
    match key {
        "sketch" => {
            s.closed(&[(0.12, 0.30), (0.70, 0.30), (0.70, 0.84), (0.12, 0.84)], BLUE);
            s.circle(0.12, 0.30, 0.04, Some(BLUE), BLUE);
            s.circle(0.70, 0.84, 0.04, Some(BLUE), BLUE);
            s.fill(&[(0.52, 0.62), (0.84, 0.10), (0.94, 0.18), (0.62, 0.70)], ORANGE);
            s.fill(&[(0.52, 0.62), (0.62, 0.70), (0.48, 0.76)], INK);
        }
        "extrude" => {
            s.plate(0.08, 0.66, 0.56, 0.22, Color32::from_rgba_unmultiplied(70, 165, 255, 90));
            s.cube(0.08, 0.28, 0.56, 0.38);
            s.arrow((0.50, 0.42), (0.50, 0.04), ORANGE);
        }
        "revolve" => {
            s.dashed((0.50, 0.04), (0.50, 0.96), INK);
            s.fill(&[(0.50, 0.24), (0.74, 0.24), (0.74, 0.76), (0.50, 0.76)], FRONT);
            s.closed(&[(0.50, 0.24), (0.74, 0.24), (0.74, 0.76), (0.50, 0.76)], BLUE);
            s.arc(0.50, 0.50, 0.40, 0.16, 200.0, 340.0, ORANGE);
            s.arrow((0.86, 0.42), (0.88, 0.50), ORANGE);
        }
        "sweep" | "pipe" => {
            s.arc(0.10, 0.90, 0.72, 0.72, 270.0, 360.0, if key == "sweep" { BLUE } else { INK });
            s.arc(0.10, 0.90, 0.52, 0.52, 270.0, 360.0, INK);
            s.ellipse(0.10, 0.28, 0.06, 0.10, if key == "sweep" { ORANGE } else { INK });
            s.ellipse(0.72, 0.90, 0.10, 0.05, INK);
        }
        "loft" => {
            s.ellipse(0.50, 0.80, 0.36, 0.12, BLUE);
            s.closed(&[(0.36, 0.14), (0.64, 0.14), (0.64, 0.26), (0.36, 0.26)], BLUE);
            s.line(&[(0.14, 0.80), (0.36, 0.20)], INK);
            s.line(&[(0.86, 0.80), (0.64, 0.20)], INK);
        }
        "rib" => {
            s.cube(0.10, 0.52, 0.70, 0.18);
            s.fill(&[(0.40, 0.52), (0.50, 0.16), (0.56, 0.16), (0.46, 0.52)], BLUE);
        }
        "custom" => {
            s.fill(&[(0.14, 0.08), (0.70, 0.08), (0.86, 0.24), (0.86, 0.92), (0.14, 0.92)], EDGE);
            for (y, w) in [(0.34f32, 0.34f32), (0.50, 0.46), (0.66, 0.26)] {
                s.line(&[(0.26, y), (0.26 + w, y)], BLUE);
            }
        }
        "geopattern" => {
            for (j, row) in [[0.03f32, 0.045, 0.06], [0.05, 0.075, 0.095], [0.07, 0.10, 0.125]].iter().enumerate() {
                for (i, r) in row.iter().enumerate() {
                    let (x, y) = (0.20 + 0.29 * i as f32, 0.20 + 0.29 * j as f32);
                    let ring: Vec<(f32, f32)> = (0..=12).map(|k| { let (s, c) = (k as f32 * std::f32::consts::TAU / 12.0).sin_cos(); (x + r * c, y + r * s) }).collect();
                    s.line(&ring, if i + j > 2 { ORANGE } else { INK });
                }
            }
        }
        "lip" => {
            for (y, c) in [(0.14, EDGE), (0.54, BLUE)] {
                s.fill(&[(0.10, y), (0.84, y), (0.84, y + 0.28), (0.10, y + 0.28)], c);
            }
            s.fill(&[(0.34, 0.26), (0.60, 0.26), (0.60, 0.42), (0.34, 0.42)], BLUE);
            s.fill(&[(0.38, 0.40), (0.56, 0.40), (0.56, 0.56), (0.38, 0.56)], BLUE);
        }
        "snap" => {
            s.cube(0.06, 0.64, 0.80, 0.14);
            s.fill(&[(0.36, 0.68), (0.36, 0.12), (0.50, 0.12), (0.72, 0.34), (0.50, 0.34), (0.50, 0.68)], BLUE);
        }
        "emboss" => {
            s.cube(0.06, 0.52, 0.80, 0.24);
            s.fill(&[(0.30, 0.50), (0.42, 0.34), (0.74, 0.34), (0.62, 0.50)], BLUE);
            s.fill(&[(0.30, 0.50), (0.62, 0.50), (0.62, 0.60), (0.30, 0.60)], EDGE);
        }
        "rest" => {
            s.fill(&[(0.04, 0.80), (0.96, 0.34), (0.96, 0.48), (0.04, 0.94)], EDGE);
            s.fill(&[(0.26, 0.40), (0.74, 0.40), (0.74, 0.64), (0.64, 0.64), (0.64, 0.52), (0.36, 0.52), (0.36, 0.80), (0.26, 0.80)], BLUE);
        }
        "boss" => {
            s.cube(0.06, 0.60, 0.80, 0.16);
            s.fill(&[(0.18, 0.62), (0.36, 0.30), (0.60, 0.30), (0.78, 0.62)], EDGE);
            s.fill(&[(0.34, 0.62), (0.36, 0.14), (0.60, 0.14), (0.62, 0.62)], BLUE);
            s.circle(0.48, 0.14, 0.06, Some(INK), INK);
        }
        "web" => {
            s.cube(0.06, 0.56, 0.80, 0.16);
            for x in [0.22f32, 0.46, 0.70] {
                s.fill(&[(x, 0.56), (x + 0.08, 0.20), (x + 0.13, 0.20), (x + 0.05, 0.56)], BLUE);
            }
        }
        "hole" | "featpattern" | "facepattern" => {
            s.cube(0.08, 0.30, 0.66, 0.30);
            if key == "hole" {
                s.p.add(Shape::ellipse_filled(s.pt(0.46, 0.43), egui::vec2(0.16 * r.width(), 0.07 * r.height()), EDGE));
                s.arrow((0.46, 0.02), (0.46, 0.30), ORANGE);
            } else {
                for (x, y) in [(0.26, 0.40), (0.48, 0.40), (0.38, 0.50), (0.60, 0.50)] {
                    s.p.add(Shape::ellipse_filled(s.pt(x, y), egui::vec2(0.06 * r.width(), 0.03 * r.height()), BLUE));
                }
            }
        }
        "thread" => {
            s.fill(&[(0.28, 0.14), (0.72, 0.14), (0.72, 0.86), (0.28, 0.86)], FRONT);
            for i in 0..5 {
                let y = 0.20 + i as f32 * 0.14;
                s.line(&[(0.26, y + 0.07), (0.74, y)], ORANGE);
            }
        }
        "coil" => {
            for i in 0..4 {
                let y = 0.22 + i as f32 * 0.17;
                s.arc(0.50, y, 0.34, 0.08, 0.0, 180.0, if i % 2 == 0 { BLUE } else { INK });
                s.arc(0.50, y + 0.085, 0.34, 0.08, 180.0, 360.0, INK);
            }
        }
        "box" | "design" | "surf_box" => s.cube(0.08, 0.14, 0.58, 0.52),
        "cylinder" | "surf_cylinder" => {
            s.fill(&[(0.18, 0.26), (0.82, 0.26), (0.82, 0.76), (0.18, 0.76)], FRONT);
            s.p.add(Shape::ellipse_filled(s.pt(0.50, 0.76), egui::vec2(0.32 * r.width(), 0.10 * r.height()), FRONT));
            s.p.add(Shape::ellipse_filled(s.pt(0.50, 0.26), egui::vec2(0.32 * r.width(), 0.10 * r.height()), TOP));
            s.ellipse(0.50, 0.26, 0.32, 0.10, EDGE);
        }
        "sphere" | "surf_sphere" => {
            s.circle(0.50, 0.50, 0.38, Some(FRONT), EDGE);
            s.circle(0.40, 0.38, 0.12, Some(TOP), TOP);
            s.arc(0.50, 0.50, 0.38, 0.11, 0.0, 180.0, EDGE);
        }
        "cone" | "surf_cone" => {
            s.p.add(Shape::ellipse_filled(s.pt(0.50, 0.78), egui::vec2(0.34 * r.width(), 0.10 * r.height()), FRONT));
            s.fill(&[(0.50, 0.10), (0.84, 0.78), (0.16, 0.78)], FRONT);
            s.fill(&[(0.50, 0.10), (0.60, 0.78), (0.40, 0.78)], TOP);
        }
        "torus" | "surf_torus" => {
            s.p.add(Shape::ellipse_filled(s.pt(0.50, 0.52), egui::vec2(0.42 * r.width(), 0.26 * r.height()), FRONT));
            s.p.add(Shape::ellipse_filled(s.pt(0.50, 0.48), egui::vec2(0.16 * r.width(), 0.08 * r.height()), EDGE));
            s.arc(0.50, 0.52, 0.42, 0.26, 180.0, 360.0, TOP);
        }
        "text" => {
            s.line(&[(0.16, 0.86), (0.40, 0.14), (0.64, 0.86)], BLUE);
            s.line(&[(0.25, 0.60), (0.55, 0.60)], BLUE);
            s.line(&[(0.68, 0.40), (0.90, 0.40)], INK);
            s.line(&[(0.79, 0.40), (0.79, 0.86)], INK);
        }
        "pattern" => {
            for (x, y) in [(0.04, 0.10), (0.50, 0.10), (0.04, 0.54), (0.50, 0.54)] {
                s.cube(x, y, 0.28, 0.20);
            }
        }
        "circpattern" => {
            s.arc(0.50, 0.52, 0.34, 0.30, 0.0, 360.0, BLUE);
            for (x, y) in [(0.36, 0.06), (0.70, 0.36), (0.36, 0.66), (0.02, 0.36)] {
                s.cube(x, y, 0.20, 0.16);
            }
        }
        "pathpattern" => {
            let path: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0;
                    (0.06 + 0.88 * t, 0.62 - 0.30 * (t * std::f32::consts::TAU).sin())
                })
                .collect();
            s.line(&path, BLUE);
            for (x, y) in [(0.04, 0.42), (0.40, 0.48), (0.74, 0.62)] {
                s.cube(x, y, 0.20, 0.14);
            }
        }
        "mirror" | "featmirror" | "facemirror" => {
            s.dashed((0.50, 0.04), (0.50, 0.96), BLUE);
            s.fill(&[(0.08, 0.78), (0.42, 0.78), (0.42, 0.24)], FRONT);
            s.closed(&[(0.92, 0.78), (0.58, 0.78), (0.58, 0.24)], if key == "mirror" { ORANGE } else { BLUE });
        }
        "thicken" => {
            s.sheet(BLUE);
            s.arrow((0.50, 0.92), (0.50, 0.66), ORANGE);
        }
        "presspull" => {
            s.cube(0.10, 0.34, 0.56, 0.34);
            s.fill(&[(0.10, 0.55), (0.31, 0.34), (0.87, 0.34), (0.66, 0.55)], BLUE);
            s.arrow((0.48, 0.44), (0.48, 0.04), ORANGE);
        }
        "fillet" | "chamfer" => {
            s.fill(&[(0.12, 0.14), (0.40, 0.14), (0.40, 0.88), (0.12, 0.88)], FRONT);
            s.fill(&[(0.12, 0.60), (0.88, 0.60), (0.88, 0.88), (0.12, 0.88)], FRONT);
            if key == "fillet" {
                s.fill_plain(&[(0.40, 0.60), (0.40, 0.42), (0.58, 0.60)], FRONT);
                s.arc(0.58, 0.42, 0.18, 0.18, 90.0, 180.0, ORANGE);
            } else {
                s.fill_plain(&[(0.40, 0.60), (0.40, 0.40), (0.60, 0.60)], FRONT);
                s.line(&[(0.40, 0.40), (0.60, 0.60)], ORANGE);
            }
        }
        "shell" => {
            s.cube(0.08, 0.20, 0.60, 0.50);
            s.fill(&[(0.20, 0.36), (0.30, 0.28), (0.68, 0.28), (0.58, 0.36)], EDGE);
        }
        "draft" => {
            s.fill(&[(0.28, 0.18), (0.72, 0.18), (0.86, 0.84), (0.14, 0.84)], FRONT);
            s.dashed((0.72, 0.18), (0.72, 0.84), ORANGE);
            s.arc(0.72, 0.84, 0.14, 0.14, 270.0, 282.0, ORANGE);
        }
        "scale" => {
            s.closed(&[(0.10, 0.30), (0.70, 0.30), (0.70, 0.90), (0.10, 0.90)], INK);
            s.fill(&[(0.10, 0.62), (0.38, 0.62), (0.38, 0.90), (0.10, 0.90)], FRONT);
            s.arrow((0.40, 0.60), (0.86, 0.14), ORANGE);
        }
        "bfill" => {
            s.circle(0.38, 0.50, 0.28, None, EDGE);
            s.circle(0.62, 0.50, 0.28, None, EDGE);
            s.circle(0.50, 0.50, 0.11, Some(ORANGE), ORANGE);
        }
        "combine" => {
            s.circle(0.38, 0.50, 0.28, Some(FRONT), EDGE);
            s.circle(0.62, 0.50, 0.28, None, BLUE);
        }
        "align" => {
            s.cube(0.06, 0.56, 0.40, 0.30);
            s.cube(0.52, 0.14, 0.40, 0.30);
            s.arrow((0.40, 0.40), (0.56, 0.60), ORANGE);
        }
        "silhouette" => {
            s.arc(0.50, 0.46, 0.36, 0.36, 0.0, 360.0, INK);
            s.arc(0.50, 0.46, 0.36, 0.12, 0.0, 360.0, ORANGE);
            s.arrow((0.50, 0.98), (0.50, 0.70), BLUE);
        }
        "splitface" => {
            s.cube(0.08, 0.20, 0.70, 0.56);
            s.line(&[(0.30, 0.26), (0.56, 0.44), (0.40, 0.94)], ORANGE);
        }
        "split" => {
            s.cube(0.08, 0.20, 0.60, 0.50);
            s.line(&[(0.02, 0.86), (0.98, 0.20)], ORANGE);
        }
        "surf_offset" => {
            s.line(&[(0.10, 0.88), (0.36, 0.70), (0.64, 0.70), (0.90, 0.88)], INK);
            s.line(&[(0.10, 0.40), (0.36, 0.22), (0.64, 0.22), (0.90, 0.40)], BLUE);
            s.arrow((0.50, 0.64), (0.50, 0.30), ORANGE);
        }
        "offsetbody" => {
            s.fill(&[(0.24, 0.24), (0.76, 0.24), (0.76, 0.76), (0.24, 0.76)], FRONT);
            for (a, b) in [((0.10, 0.10), (0.90, 0.10)), ((0.90, 0.10), (0.90, 0.90)), ((0.90, 0.90), (0.10, 0.90)), ((0.10, 0.90), (0.10, 0.10))] {
                s.dashed(a, b, BLUE);
            }
        }
        "replaceface" => {
            s.fill(&[(0.18, 0.56), (0.76, 0.56), (0.76, 0.92), (0.18, 0.92)], FRONT);
            s.dashed((0.18, 0.56), (0.76, 0.56), INK);
            s.line(&[(0.06, 0.30), (0.30, 0.16), (0.60, 0.16), (0.90, 0.32)], BLUE);
            s.arrow((0.47, 0.52), (0.47, 0.22), ORANGE);
        }
        "deleteface" => {
            s.cube(0.08, 0.20, 0.60, 0.50);
            s.line(&[(0.20, 0.50), (0.56, 0.86)], RED);
            s.line(&[(0.56, 0.50), (0.20, 0.86)], RED);
        }
        "move" => {
            for (a, b) in [((0.5, 0.5), (0.5, 0.06)), ((0.5, 0.5), (0.5, 0.94)), ((0.5, 0.5), (0.06, 0.5)), ((0.5, 0.5), (0.94, 0.5))] {
                s.arrow(a, b, ORANGE);
            }
            s.circle(0.5, 0.5, 0.08, Some(INK), INK);
        }
        "parts" => {
            s.line(&[(0.10, 0.10), (0.90, 0.10), (0.90, 0.90), (0.10, 0.90), (0.10, 0.10)], INK);
            s.line(&[(0.10, 0.30), (0.90, 0.30)], INK);
            s.line(&[(0.34, 0.10), (0.34, 0.90)], INK);
            s.line(&[(0.44, 0.45), (0.80, 0.45)], ORANGE);
            s.line(&[(0.44, 0.61), (0.74, 0.61)], BLUE);
            s.line(&[(0.44, 0.77), (0.80, 0.77)], BLUE);
        }
        "sheet_rule" => {
            s.line(&[(0.08, 0.30), (0.52, 0.30), (0.52, 0.86)], INK);
            s.line(&[(0.08, 0.16), (0.66, 0.16), (0.66, 0.86)], INK);
            s.arrow((0.94, 0.50), (0.72, 0.50), ORANGE);
            s.arrow((0.26, 0.50), (0.48, 0.50), ORANGE);
        }
        "params" => {
            s.line(&[(0.48, 0.14), (0.38, 0.14), (0.32, 0.22), (0.24, 0.86), (0.16, 0.92)], INK);
            s.line(&[(0.18, 0.42), (0.46, 0.42)], INK);
            s.line(&[(0.56, 0.44), (0.86, 0.84)], BLUE);
            s.line(&[(0.86, 0.44), (0.56, 0.84)], BLUE);
        }
        "form" => {
            s.line(&[(0.10, 0.62), (0.16, 0.34), (0.38, 0.20), (0.66, 0.20), (0.86, 0.36), (0.90, 0.62), (0.76, 0.80), (0.50, 0.86), (0.24, 0.80), (0.10, 0.62)], BLUE);
            s.line(&[(0.38, 0.20), (0.44, 0.50), (0.50, 0.86)], INK);
            s.line(&[(0.10, 0.62), (0.44, 0.50), (0.90, 0.48)], INK);
            s.line(&[(0.38, 0.12), (0.46, 0.20), (0.38, 0.28), (0.30, 0.20), (0.38, 0.12)], ORANGE);
        }
        "form_box" => s.cube(0.16, 0.14, 0.66, 0.60),
        "form_plane" => {
            s.line(&[(0.08, 0.64), (0.34, 0.34), (0.92, 0.34), (0.66, 0.64), (0.08, 0.64)], INK);
            s.line(&[(0.21, 0.49), (0.79, 0.49)], BLUE);
            s.line(&[(0.37, 0.64), (0.63, 0.34)], BLUE);
        }
        "form_cylinder" => {
            for y in [0.20, 0.50, 0.80] {
                s.line(&[(0.20, y), (0.32, y + 0.08), (0.50, y + 0.11), (0.68, y + 0.08), (0.80, y)], if y == 0.50 { BLUE } else { INK });
            }
            s.line(&[(0.20, 0.20), (0.32, 0.12), (0.50, 0.09), (0.68, 0.12), (0.80, 0.20), (0.80, 0.80)], INK);
            s.line(&[(0.20, 0.20), (0.20, 0.80)], INK);
        }
        "form_ball" | "form_smooth" => {
            let ring: Vec<(f32, f32)> = (0..=24).map(|i| { let a = i as f32 / 24.0 * std::f32::consts::TAU; (0.5 + 0.38 * a.cos(), 0.5 + 0.38 * a.sin()) }).collect();
            s.line(&ring, INK);
            s.line(&[(0.13, 0.42), (0.36, 0.56), (0.64, 0.56), (0.87, 0.42)], BLUE);
            s.line(&[(0.42, 0.13), (0.56, 0.36), (0.56, 0.64), (0.42, 0.87)], BLUE);
        }
        "form_ring" => {
            for (r, c) in [(0.40, INK), (0.16, INK), (0.28, BLUE)] {
                let ring: Vec<(f32, f32)> = (0..=24).map(|i| { let a = i as f32 / 24.0 * std::f32::consts::TAU; (0.5 + r * a.cos(), 0.5 + r * 0.7 * a.sin()) }).collect();
                s.line(&ring, c);
            }
        }
        "form_pipe" => {
            s.line(&[(0.10, 0.70), (0.36, 0.66), (0.52, 0.40), (0.60, 0.14)], INK);
            s.line(&[(0.18, 0.92), (0.50, 0.84), (0.72, 0.52), (0.82, 0.20)], INK);
            s.line(&[(0.14, 0.81), (0.43, 0.75), (0.62, 0.46), (0.71, 0.17)], ORANGE);
        }
        "form_draw" => {
            s.line(&[(0.10, 0.84), (0.34, 0.66), (0.62, 0.90), (0.90, 0.72)], ORANGE);
            s.line(&[(0.10, 0.46), (0.34, 0.28), (0.62, 0.52), (0.90, 0.34)], INK);
            s.line(&[(0.10, 0.84), (0.10, 0.46)], INK);
            s.line(&[(0.90, 0.72), (0.90, 0.34)], INK);
            s.arrow((0.50, 0.60), (0.50, 0.10), BLUE);
        }
        "form_sweep" => {
            s.line(&[(0.16, 0.90), (0.16, 0.56), (0.24, 0.36), (0.44, 0.26), (0.92, 0.26)], BLUE);
            s.line(&[(0.04, 0.84), (0.28, 0.84), (0.28, 0.96), (0.04, 0.96), (0.04, 0.84)], ORANGE);
            s.line(&[(0.80, 0.12), (0.94, 0.12), (0.94, 0.40), (0.80, 0.40), (0.80, 0.12)], INK);
        }
        "form_loft" => {
            s.line(&[(0.14, 0.80), (0.50, 0.92), (0.86, 0.80), (0.50, 0.68), (0.14, 0.80)], ORANGE);
            s.line(&[(0.30, 0.48), (0.50, 0.55), (0.70, 0.48), (0.50, 0.41), (0.30, 0.48)], ORANGE);
            s.line(&[(0.20, 0.16), (0.50, 0.26), (0.80, 0.16), (0.50, 0.06), (0.20, 0.16)], ORANGE);
            s.line(&[(0.14, 0.80), (0.30, 0.48), (0.20, 0.16)], INK);
            s.line(&[(0.86, 0.80), (0.70, 0.48), (0.80, 0.16)], INK);
        }
        "form_turn" => {
            s.line(&[(0.50, 0.06), (0.50, 0.94)], BLUE);
            s.line(&[(0.62, 0.20), (0.84, 0.34), (0.70, 0.60), (0.88, 0.82)], ORANGE);
            s.line(&[(0.38, 0.20), (0.16, 0.34), (0.30, 0.60), (0.12, 0.82)], INK);
            s.line(&[(0.12, 0.82), (0.32, 0.92), (0.68, 0.92), (0.88, 0.82)], INK);
        }
        "form_extrude" => {
            s.line(&[(0.10, 0.60), (0.30, 0.60), (0.30, 0.30), (0.70, 0.30), (0.70, 0.60), (0.90, 0.60), (0.90, 0.86), (0.10, 0.86), (0.10, 0.60)], INK);
            s.arrow((0.50, 0.56), (0.50, 0.08), ORANGE);
        }
        "form_insert" => {
            s.line(&[(0.10, 0.20), (0.90, 0.20), (0.90, 0.80), (0.10, 0.80), (0.10, 0.20)], INK);
            s.line(&[(0.10, 0.50), (0.90, 0.50)], INK);
            s.line(&[(0.62, 0.12), (0.62, 0.88)], ORANGE);
        }
        "form_point" => {
            s.line(&[(0.10, 0.20), (0.90, 0.20), (0.90, 0.80), (0.10, 0.80), (0.10, 0.20)], INK);
            for y in [0.20, 0.80] {
                s.line(&[(0.50, y - 0.09), (0.59, y), (0.50, y + 0.09), (0.41, y), (0.50, y - 0.09)], ORANGE);
            }
        }
        "form_slide" => {
            s.line(&[(0.10, 0.14), (0.90, 0.14), (0.90, 0.86), (0.10, 0.86), (0.10, 0.14)], INK);
            s.line(&[(0.34, 0.14), (0.34, 0.86)], ORANGE);
            s.arrow((0.42, 0.50), (0.80, 0.50), BLUE);
        }
        "form_bevel" => {
            s.line(&[(0.10, 0.88), (0.10, 0.44), (0.44, 0.10), (0.88, 0.10)], INK);
            s.line(&[(0.10, 0.44), (0.44, 0.10)], ORANGE);
            s.line(&[(0.10, 0.10), (0.24, 0.10)], BLUE);
            s.line(&[(0.10, 0.10), (0.10, 0.24)], BLUE);
        }
        "form_interpolate" => {
            s.line(&[(0.08, 0.74), (0.22, 0.44), (0.36, 0.28), (0.50, 0.24), (0.64, 0.28), (0.78, 0.44), (0.92, 0.74)], INK);
            for (x, y) in [(0.22, 0.44), (0.50, 0.24), (0.78, 0.44)] {
                s.line(&[(x, y - 0.09), (x + 0.09, y), (x, y + 0.09), (x - 0.09, y), (x, y - 0.09)], ORANGE);
            }
        }
        "form_round" => {
            s.line(&[(0.44, 0.50), (0.56, 0.50)], BLUE);
            s.line(&[(0.50, 0.44), (0.50, 0.56)], BLUE);
            for (i, c) in [ORANGE, INK, INK, INK, INK].into_iter().enumerate() {
                let (b, a) = (i as f32 * std::f32::consts::TAU / 5.0).sin_cos();
                let (x, y) = (0.50 + 0.34 * b, 0.50 - 0.34 * a);
                s.line(&[(x - 0.09, y - 0.09), (x + 0.09, y - 0.09), (x + 0.09, y + 0.09), (x - 0.09, y + 0.09), (x - 0.09, y - 0.09)], c);
            }
        }
        "form_subdivide" => {
            s.line(&[(0.12, 0.12), (0.88, 0.12), (0.88, 0.88), (0.12, 0.88), (0.12, 0.12)], INK);
            s.line(&[(0.50, 0.12), (0.50, 0.88)], ORANGE);
            s.line(&[(0.12, 0.50), (0.88, 0.50)], ORANGE);
        }
        "form_bridge" => {
            s.line(&[(0.08, 0.20), (0.26, 0.20), (0.26, 0.80), (0.08, 0.80)], INK);
            s.line(&[(0.92, 0.20), (0.74, 0.20), (0.74, 0.80), (0.92, 0.80)], INK);
            s.line(&[(0.26, 0.36), (0.50, 0.42), (0.74, 0.36)], ORANGE);
            s.line(&[(0.26, 0.64), (0.50, 0.58), (0.74, 0.64)], ORANGE);
        }
        "form_fill" => {
            s.line(&[(0.10, 0.10), (0.90, 0.10), (0.90, 0.90), (0.10, 0.90), (0.10, 0.10)], INK);
            s.line(&[(0.34, 0.34), (0.66, 0.34), (0.66, 0.66), (0.34, 0.66), (0.34, 0.34)], ORANGE);
            s.line(&[(0.34, 0.66), (0.66, 0.34)], ORANGE);
        }
        "form_weld" => {
            s.arrow((0.08, 0.50), (0.42, 0.50), BLUE);
            s.arrow((0.92, 0.50), (0.58, 0.50), BLUE);
            s.line(&[(0.50, 0.40), (0.60, 0.50), (0.50, 0.60), (0.40, 0.50), (0.50, 0.40)], ORANGE);
        }
        "form_crease" => {
            s.line(&[(0.10, 0.80), (0.50, 0.20), (0.90, 0.80)], INK);
            s.line(&[(0.42, 0.12), (0.58, 0.12), (0.58, 0.28), (0.42, 0.28), (0.42, 0.12)], ORANGE);
        }
        "form_uncrease" => {
            s.line(&[(0.10, 0.80), (0.30, 0.48), (0.42, 0.36), (0.50, 0.34), (0.58, 0.36), (0.70, 0.48), (0.90, 0.80)], INK);
            s.line(&[(0.34, 0.24), (0.50, 0.18), (0.66, 0.24)], BLUE);
        }
        "form_flatten" => {
            s.line(&[(0.08, 0.70), (0.92, 0.70)], INK);
            for x in [0.24, 0.50, 0.76] {
                s.arrow((x, 0.20), (x, 0.62), ORANGE);
            }
        }
        "form_thicken" => {
            s.line(&[(0.10, 0.44), (0.34, 0.24), (0.66, 0.24), (0.90, 0.44)], BLUE);
            s.line(&[(0.10, 0.44), (0.10, 0.72), (0.34, 0.52), (0.66, 0.52), (0.90, 0.72), (0.90, 0.44)], INK);
        }
        "form_delete" => {
            s.line(&[(0.20, 0.20), (0.80, 0.80)], ORANGE);
            s.line(&[(0.80, 0.20), (0.20, 0.80)], ORANGE);
        }
        "form_mirror" => {
            s.line(&[(0.50, 0.08), (0.50, 0.92)], BLUE);
            s.line(&[(0.40, 0.26), (0.14, 0.50), (0.40, 0.74), (0.40, 0.26)], INK);
            s.line(&[(0.60, 0.26), (0.86, 0.50), (0.60, 0.74), (0.60, 0.26)], ORANGE);
        }
        "configs" => {
            for y in [0.14, 0.38, 0.62, 0.86] {
                s.line(&[(0.10, y), (0.90, y)], INK);
            }
            for x in [0.10, 0.40, 0.65, 0.90] {
                s.line(&[(x, 0.14), (x, 0.86)], INK);
            }
            s.line(&[(0.17, 0.50), (0.24, 0.57), (0.34, 0.43)], BLUE);
        }
        "component" => {
            s.cube(0.28, 0.10, 0.36, 0.28);
            s.cube(0.02, 0.48, 0.36, 0.28);
            s.cube(0.50, 0.48, 0.36, 0.28);
        }
        "occurrence" => {
            s.cube(0.02, 0.44, 0.40, 0.32);
            s.cube(0.52, 0.10, 0.40, 0.32);
            s.arrow((0.40, 0.84), (0.80, 0.60), ORANGE);
        }
        // a strip of film, and what is on it
        k if k.starts_with("anim") => {
            s.fill(&[(0.04, 0.20), (0.96, 0.20), (0.96, 0.80), (0.04, 0.80)], Color32::from_rgb(58, 63, 74));
            for x in [0.10, 0.28, 0.46, 0.64, 0.82] {
                for y in [0.23, 0.71] {
                    s.fill_plain(&[(x, y), (x + 0.08, y), (x + 0.08, y + 0.06), (x, y + 0.06)], INK);
                }
            }
            match k {
                "anim_new" => {
                    s.line(&[(0.50, 0.36), (0.50, 0.64)], GREEN);
                    s.line(&[(0.36, 0.50), (0.64, 0.50)], GREEN);
                }
                "anim_move" => {
                    s.cube(0.14, 0.44, 0.22, 0.18);
                    s.arrow((0.48, 0.52), (0.86, 0.52), ORANGE);
                }
                "anim_home" => {
                    s.cube(0.14, 0.44, 0.22, 0.18);
                    s.arrow((0.86, 0.52), (0.48, 0.52), BLUE);
                }
                "anim_explode" => {
                    s.cube(0.40, 0.44, 0.18, 0.14);
                    s.arrow((0.36, 0.52), (0.10, 0.52), ORANGE);
                    s.arrow((0.66, 0.52), (0.92, 0.52), ORANGE);
                }
                "anim_explode_all" => {
                    for x in [0.12, 0.42, 0.72] {
                        s.cube(x, 0.44, 0.15, 0.12);
                    }
                }
                "anim_show" | "anim_hide" => {
                    s.circle(0.50, 0.50, 0.15, Some(if k == "anim_show" { BLUE } else { Color32::from_rgb(58, 63, 74) }), INK);
                    if k == "anim_hide" {
                        s.line(&[(0.32, 0.66), (0.68, 0.34)], RED);
                    }
                }
                "anim_colour" => {
                    for (x, c) in [(0.30, RED), (0.50, GREEN), (0.70, BLUE)] {
                        s.circle(x, 0.50, 0.09, Some(c), EDGE);
                    }
                }
                "anim_view" => {
                    s.fill(&[(0.26, 0.38), (0.60, 0.38), (0.60, 0.64), (0.26, 0.64)], BLUE);
                    s.fill(&[(0.62, 0.51), (0.78, 0.38), (0.78, 0.64)], BLUE);
                }
                "anim_motion" => s.line(&[(0.14, 0.62), (0.38, 0.62), (0.58, 0.38), (0.86, 0.38)], ORANGE),
                _ => s.fill(&[(0.40, 0.36), (0.64, 0.50), (0.40, 0.64)], ORANGE),
            }
        }
        "motion" => {
            s.line(&[(0.08, 0.10), (0.08, 0.90), (0.94, 0.90)], INK);
            s.line(&[(0.08, 0.72), (0.36, 0.72), (0.62, 0.26), (0.92, 0.26)], BLUE);
            s.circle(0.36, 0.72, 0.07, Some(ORANGE), ORANGE);
            s.circle(0.62, 0.26, 0.07, Some(ORANGE), ORANGE);
        }
        "asbuilt" => {
            s.cube(0.06, 0.40, 0.70, 0.30);
            s.circle(0.30, 0.56, 0.12, Some(BLUE), EDGE);
            s.circle(0.30, 0.56, 0.04, Some(INK), INK);
            s.line(&[(0.52, 0.24), (0.68, 0.16), (0.84, 0.20)], ORANGE);
        }
        "drive" => {
            s.line(&[(0.14, 0.80), (0.62, 0.40)], BLUE);
            s.circle(0.14, 0.80, 0.10, Some(INK), EDGE);
            s.circle(0.62, 0.40, 0.08, Some(ORANGE), EDGE);
            s.line(&[(0.44, 0.12), (0.72, 0.18), (0.90, 0.40), (0.92, 0.68)], ORANGE);
        }
        "closeloop" => {
            // three bars on four pins
            let at = [(0.12, 0.78), (0.26, 0.30), (0.80, 0.16), (0.88, 0.78)];
            s.line(&at, BLUE);
            s.line(&[at[0], at[3]], INK);
            for (i, (x, y)) in at.into_iter().enumerate() {
                let c = if i == 2 { ORANGE } else { INK };
                s.circle(x, y, 0.09, Some(c), EDGE);
            }
        }
        "joint" | "constrain" => {
            s.cube(0.02, 0.44, 0.38, 0.30);
            s.cube(0.46, 0.14, 0.38, 0.30);
            if key == "joint" {
                s.circle(0.50, 0.50, 0.12, Some(BLUE), EDGE);
                s.circle(0.50, 0.50, 0.04, Some(INK), INK);
            } else {
                s.line(&[(0.30, 0.56), (0.62, 0.34)], ORANGE);
                s.circle(0.30, 0.56, 0.05, Some(ORANGE), ORANGE);
                s.circle(0.62, 0.34, 0.05, Some(ORANGE), ORANGE);
            }
        }
        "planepattern" => {
            for (i, x) in [0.02f32, 0.30, 0.58].into_iter().enumerate() {
                s.closed(&[(x, 0.34), (x + 0.36, 0.12), (x + 0.36, 0.66), (x, 0.88)], if i == 0 { ORANGE } else { BLUE });
            }
        }
        "plane" | "plane_angle" | "plane_3pt" | "midplane" | "plane_tangent" | "plane_path" => {
            let fill = Color32::from_rgba_unmultiplied(230, 170, 60, 70);
            match key {
                "plane_angle" => {
                    s.fill_plain(&[(0.10, 0.70), (0.40, 0.50), (0.94, 0.50), (0.64, 0.70)], Color32::from_rgba_unmultiplied(150, 160, 180, 80));
                    s.fill_plain(&[(0.30, 0.86), (0.30, 0.20), (0.74, 0.06), (0.74, 0.72)], fill);
                    s.closed(&[(0.30, 0.86), (0.30, 0.20), (0.74, 0.06), (0.74, 0.72)], ORANGE);
                }
                "plane_tangent" => {
                    s.p.add(Shape::ellipse_stroke(s.pt(0.36, 0.56), egui::vec2(0.24 * r.width(), 0.24 * r.height()), Stroke::new(1.5, BLUE)));
                    s.fill_plain(&[(0.60, 0.94), (0.60, 0.18), (0.80, 0.06), (0.80, 0.82)], fill);
                    s.closed(&[(0.60, 0.94), (0.60, 0.18), (0.80, 0.06), (0.80, 0.82)], ORANGE);
                }
                "plane_path" => {
                    s.line(&[(0.08, 0.80), (0.30, 0.52), (0.56, 0.46), (0.92, 0.20)], BLUE);
                    s.fill_plain(&[(0.40, 0.84), (0.40, 0.24), (0.62, 0.10), (0.62, 0.70)], fill);
                    s.closed(&[(0.40, 0.84), (0.40, 0.24), (0.62, 0.10), (0.62, 0.70)], ORANGE);
                }
                "midplane" => {
                    s.plate(0.06, 0.76, 0.60, 0.20, FRONT);
                    s.plate(0.06, 0.14, 0.60, 0.20, FRONT);
                    s.fill_plain(&[(0.06, 0.62), (0.26, 0.42), (0.86, 0.42), (0.66, 0.62)], fill);
                    s.closed(&[(0.06, 0.62), (0.26, 0.42), (0.86, 0.42), (0.66, 0.62)], ORANGE);
                }
                _ => {
                    s.fill_plain(&[(0.06, 0.78), (0.34, 0.30), (0.94, 0.30), (0.66, 0.78)], fill);
                    s.closed(&[(0.06, 0.78), (0.34, 0.30), (0.94, 0.30), (0.66, 0.78)], ORANGE);
                    if key == "plane_3pt" {
                        for (x, y) in [(0.30, 0.66), (0.50, 0.42), (0.72, 0.62)] {
                            s.circle(x, y, 0.05, Some(BLUE), BLUE);
                        }
                    }
                }
            }
        }
        "axis_cyl" | "axis_normal" => {
            if key == "axis_cyl" {
                s.fill(&[(0.26, 0.30), (0.74, 0.30), (0.74, 0.80), (0.26, 0.80)], Color32::from_rgb(170, 180, 196));
                s.p.add(Shape::ellipse_filled(s.pt(0.50, 0.30), egui::vec2(0.24 * r.width(), 0.08 * r.height()), Color32::from_rgb(206, 214, 226)));
            } else {
                s.cube(0.14, 0.56, 0.72, 0.30);
            }
            s.line(&[(0.50, 0.04), (0.50, 0.96)], ORANGE);
        }
        "point" => {
            s.dashed((0.50, 0.08), (0.50, 0.92), INK);
            s.dashed((0.08, 0.50), (0.92, 0.50), INK);
            s.circle(0.50, 0.50, 0.12, Some(ORANGE), ORANGE);
        }
        "axis_points" => {
            s.line(&[(0.12, 0.88), (0.88, 0.12)], ORANGE);
            for (x, y) in [(0.28, 0.72), (0.72, 0.28)] {
                s.circle(x, y, 0.07, Some(BLUE), BLUE);
            }
        }
        "axis" => {
            s.line(&[(0.12, 0.88), (0.88, 0.12)], ORANGE);
            s.circle(0.12, 0.88, 0.05, Some(ORANGE), ORANGE);
            s.circle(0.88, 0.12, 0.05, Some(ORANGE), ORANGE);
            s.dashed((0.30, 0.20), (0.80, 0.70), INK);
        }
        "measure" => {
            s.fill(&[(0.06, 0.40), (0.94, 0.40), (0.94, 0.66), (0.06, 0.66)], Color32::from_rgb(214, 186, 110));
            for i in 1..8 {
                let x = 0.06 + i as f32 * 0.11;
                s.thin(&[(x, 0.40), (x, if i % 2 == 0 { 0.54 } else { 0.48 })], EDGE);
            }
        }
        "import" | "derive" | "insert_design" | "import_sketch" => {
            s.fill(&[(0.22, 0.06), (0.66, 0.06), (0.80, 0.20), (0.80, 0.76), (0.22, 0.76)], Color32::from_rgb(196, 204, 216));
            match key {
                "import" => s.arrow((0.50, 0.20), (0.50, 0.66), BLUE),
                "derive" | "insert_design" => s.cube(0.30, 0.30, 0.28, 0.22),
                _ => s.arc(0.50, 0.50, 0.16, 0.16, 180.0, 450.0, BLUE),
            }
            s.line(&[(0.10, 0.74), (0.10, 0.94), (0.90, 0.94), (0.90, 0.74)], INK);
        }
        "findfeat" => {
            // a hole in a solid under a glass
            s.cube(0.10, 0.22, 0.42, 0.34);
            s.arc(0.62, 0.52, 0.22, 0.22, 0.0, 360.0, BLUE);
            s.arc(0.62, 0.52, 0.08, 0.06, 0.0, 360.0, INK);
            s.line(&[(0.78, 0.68), (0.94, 0.90)], BLUE);
        }
        "direct" => {
            // a solid pulled at one face, with no timeline below
            s.cube(0.14, 0.26, 0.42, 0.30);
            s.line(&[(0.62, 0.40), (0.94, 0.40)], BLUE);
            s.line(&[(0.84, 0.30), (0.94, 0.40), (0.84, 0.50)], BLUE);
        }
        "bake" => {
            // a solid above a timeline that is struck out
            s.cube(0.26, 0.10, 0.40, 0.30);
            for i in 0..4 {
                let x = 0.16 + i as f32 * 0.19;
                s.fill_plain(&[(x, 0.78), (x + 0.13, 0.78), (x + 0.13, 0.90), (x, 0.90)], BLUE);
            }
            s.line(&[(0.10, 0.96), (0.90, 0.72)], RED);
        }
        "surf_extrude" | "surface" => s.sheet(BLUE),
        "surf_revolve" => {
            s.dashed((0.20, 0.04), (0.20, 0.96), INK);
            s.arc(0.20, 0.50, 0.66, 0.40, 270.0, 450.0, BLUE);
            s.arc(0.20, 0.50, 0.40, 0.24, 270.0, 450.0, INK);
        }
        "surf_loft" => {
            s.arc(0.50, 0.24, 0.36, 0.12, 180.0, 360.0, BLUE);
            s.arc(0.50, 0.80, 0.36, 0.12, 0.0, 180.0, BLUE);
            s.thin(&[(0.14, 0.24), (0.14, 0.80)], INK);
            s.thin(&[(0.86, 0.24), (0.86, 0.80)], INK);
        }
        "surf_sweep" => {
            s.arc(0.10, 0.90, 0.70, 0.70, 270.0, 360.0, BLUE);
            s.thin(&[(0.10, 0.20), (0.10, 0.44)], INK);
            s.thin(&[(0.80, 0.90), (0.56, 0.90)], INK);
            s.arc(0.10, 0.90, 0.46, 0.46, 270.0, 360.0, INK);
        }
        "extend" => {
            // a curved sheet with its grown strip dashed on beyond the edge
            s.fill(&[(0.08, 0.80), (0.52, 0.80), (0.62, 0.30), (0.18, 0.30)], BLUE);
            s.dashed((0.62, 0.30), (0.92, 0.30), ORANGE);
            s.dashed((0.52, 0.80), (0.82, 0.80), ORANGE);
            s.line(&[(0.92, 0.30), (0.82, 0.80)], ORANGE);
        }
        "blend" => {
            // two sheets and the skin that swings from one to the other
            s.fill(&[(0.06, 0.84), (0.30, 0.94), (0.30, 0.62), (0.06, 0.52)], BLUE);
            s.fill(&[(0.70, 0.40), (0.94, 0.50), (0.94, 0.18), (0.70, 0.08)], BLUE);
            s.line(&[(0.30, 0.94), (0.44, 0.92), (0.54, 0.70), (0.60, 0.46), (0.70, 0.40)], ORANGE);
            s.line(&[(0.30, 0.62), (0.44, 0.60), (0.54, 0.38), (0.60, 0.14), (0.70, 0.08)], ORANGE);
        }
        "ruled" => {
            // a fan of straight lines standing on a bent edge
            s.fill(&[(0.10, 0.78), (0.46, 0.90), (0.88, 0.72), (0.94, 0.22), (0.50, 0.40), (0.06, 0.26)], BLUE);
            s.line(&[(0.10, 0.78), (0.46, 0.90), (0.88, 0.72)], ORANGE);
            for (a, b) in [((0.28, 0.84), (0.28, 0.33)), ((0.46, 0.90), (0.50, 0.40)), ((0.67, 0.81), (0.72, 0.31))] {
                s.thin(&[a, b], INK);
            }
        }
        "untrim" => {
            // a sheet with its hole dashed in again
            s.fill(&[(0.08, 0.82), (0.72, 0.82), (0.92, 0.22), (0.28, 0.22)], BLUE);
            let hole = [(0.40, 0.64), (0.58, 0.64), (0.64, 0.40), (0.46, 0.40)];
            for i in 0..4 {
                s.dashed(hole[i], hole[(i + 1) % 4], ORANGE);
            }
        }
        "patch" | "boundary_patch" => {
            let v = [(0.14, 0.60), (0.40, 0.16), (0.86, 0.30), (0.80, 0.80), (0.30, 0.88)];
            s.fill_plain(&v, Color32::from_rgba_unmultiplied(70, 165, 255, 80));
            if key == "patch" {
                s.closed(&v, BLUE);
            } else {
                for i in 0..5 {
                    s.dashed(v[i], v[(i + 1) % 5], ORANGE);
                }
            }
        }
        "trim" => {
            s.sheet(INK);
            s.line(&[(0.60, 0.04), (0.44, 0.96)], ORANGE);
        }
        "stitch" | "unstitch" => {
            let gap = if key == "stitch" { 0.0 } else { 0.08 };
            s.fill(&[(0.06, 0.30), (0.46 - gap, 0.30), (0.46 - gap, 0.78), (0.06, 0.78)], FRONT);
            s.fill(&[(0.54 + gap, 0.30), (0.94, 0.30), (0.94, 0.78), (0.54 + gap, 0.78)], FRONT);
            if key == "stitch" {
                s.line(&[(0.44, 0.36), (0.56, 0.44), (0.44, 0.52), (0.56, 0.60), (0.44, 0.68)], ORANGE);
            }
        }
        "repair" => {
            s.fill(&[(0.08, 0.30), (0.92, 0.30), (0.92, 0.86), (0.08, 0.86)], FRONT);
            s.line(&[(0.52, 0.30), (0.42, 0.44), (0.56, 0.56), (0.46, 0.70), (0.54, 0.86)], INK);
            s.line(&[(0.34, 0.58), (0.66, 0.58)], ORANGE);
            s.line(&[(0.50, 0.42), (0.50, 0.74)], ORANGE);
        }
        "reverse" => {
            s.sheet(INK);
            s.arrow((0.48, 0.48), (0.48, 0.10), ORANGE);
            s.arrow((0.56, 0.40), (0.56, 0.86), BLUE);
        }
        "flange" | "sheetmetal" => {
            s.fill(&[(0.10, 0.84), (0.62, 0.84), (0.62, 0.74), (0.10, 0.74)], FRONT);
            s.fill(&[(0.62, 0.84), (0.72, 0.84), (0.72, 0.14), (0.62, 0.14)], SIDE);
            s.fill(&[(0.62, 0.14), (0.72, 0.14), (0.92, 0.04), (0.82, 0.04)], TOP);
        }
        "edge_flange" => {
            s.plate(0.06, 0.70, 0.58, 0.24, FRONT);
            s.fill(&[(0.64, 0.70), (0.88, 0.46), (0.88, 0.10), (0.64, 0.34)], Color32::from_rgba_unmultiplied(70, 165, 255, 150));
            s.closed(&[(0.64, 0.70), (0.88, 0.46), (0.88, 0.10), (0.64, 0.34)], BLUE);
        }
        "bend" => {
            s.line(&[(0.08, 0.84), (0.46, 0.84)], INK);
            s.arc(0.46, 0.60, 0.24, 0.24, 0.0, 90.0, ORANGE);
            s.line(&[(0.70, 0.60), (0.70, 0.12)], INK);
            s.line(&[(0.08, 0.74), (0.46, 0.74)], INK);
            s.arc(0.46, 0.60, 0.14, 0.14, 0.0, 90.0, ORANGE);
            s.line(&[(0.60, 0.60), (0.60, 0.12)], INK);
        }
        "to_sheet" => {
            s.fill(&[(0.06, 0.30), (0.40, 0.30), (0.40, 0.70), (0.06, 0.70)], FRONT);
            s.fill(&[(0.06, 0.30), (0.18, 0.18), (0.52, 0.18), (0.40, 0.30)], TOP);
            s.fill(&[(0.40, 0.30), (0.52, 0.18), (0.52, 0.58), (0.40, 0.70)], SIDE);
            s.line(&[(0.50, 0.84), (0.90, 0.84), (0.90, 0.40)], ORANGE);
            s.line(&[(0.50, 0.76), (0.82, 0.76), (0.82, 0.40)], ORANGE);
        }
        "corner" => {
            s.fill(&[(0.06, 0.40), (0.44, 0.56), (0.44, 0.94), (0.06, 0.74)], FRONT);
            s.fill(&[(0.56, 0.56), (0.94, 0.40), (0.94, 0.74), (0.56, 0.94)], SIDE);
            s.line(&[(0.06, 0.40), (0.50, 0.18), (0.94, 0.40)], INK);
            s.line(&[(0.44, 0.56), (0.44, 0.94)], ORANGE);
            s.line(&[(0.56, 0.56), (0.56, 0.94)], ORANGE);
        }
        "join_bend" => {
            s.line(&[(0.06, 0.82), (0.44, 0.82)], INK);
            s.line(&[(0.06, 0.72), (0.44, 0.72)], INK);
            s.line(&[(0.82, 0.44), (0.82, 0.06)], INK);
            s.line(&[(0.72, 0.44), (0.72, 0.06)], INK);
            s.arc(0.44, 0.44, 0.38, 0.38, 0.0, 90.0, ORANGE);
            s.arc(0.44, 0.44, 0.28, 0.28, 0.0, 90.0, ORANGE);
        }
        "rip" => {
            // a square tube with a slot down its front
            s.fill(&[(0.08, 0.34), (0.40, 0.34), (0.40, 0.92), (0.08, 0.92)], FRONT);
            s.fill(&[(0.52, 0.34), (0.68, 0.34), (0.68, 0.92), (0.52, 0.92)], FRONT);
            s.fill(&[(0.68, 0.34), (0.92, 0.12), (0.92, 0.70), (0.68, 0.92)], SIDE);
            s.line(&[(0.08, 0.34), (0.32, 0.12), (0.92, 0.12)], INK);
            s.line(&[(0.40, 0.34), (0.40, 0.92)], ORANGE);
            s.line(&[(0.52, 0.34), (0.52, 0.92)], ORANGE);
        }
        "unfold" => {
            s.plate(0.04, 0.50, 0.70, 0.30, FRONT);
            s.dashed((0.30, 0.80), (0.60, 0.50), ORANGE);
            s.dashed((0.50, 0.80), (0.80, 0.50), ORANGE);
        }
        "facegroups" | "combinegroups" | "deletegroups" => {
            let v = [(0.10, 0.80), (0.40, 0.16), (0.62, 0.80), (0.90, 0.30)];
            if key == "deletegroups" {
                s.closed(&[v[0], v[1], v[2]], INK);
            } else {
                s.fill(&[v[0], v[1], v[2]], BLUE);
            }
            s.fill(&[v[1], v[3], v[2]], if key == "combinegroups" { BLUE } else { ORANGE });
        }
        "lattice" => {
            s.closed(&[(0.10, 0.10), (0.90, 0.10), (0.90, 0.90), (0.10, 0.90)], INK);
            for y in [0.30, 0.50, 0.70] {
                let wave: Vec<(f32, f32)> = (0..=12).map(|i| (0.10 + 0.8 * i as f32 / 12.0, y + 0.07 * (i as f32 * std::f32::consts::PI / 3.0).sin())).collect();
                s.line(&wave, if y == 0.50 { ORANGE } else { BLUE });
            }
        }
        "meshcut" => {
            s.fill(&[(0.50, 0.08), (0.73, 0.42), (0.27, 0.42)], BLUE);
            s.closed(&[(0.22, 0.62), (0.78, 0.62), (0.95, 0.90), (0.05, 0.90)], INK);
            s.line(&[(0.02, 0.52), (0.98, 0.52)], ORANGE);
        }
        "meshsection" => {
            let v = [(0.10, 0.85), (0.50, 0.12), (0.90, 0.85)];
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                s.thin(&[v[a], v[b]], INK);
            }
            s.line(&[(0.02, 0.55), (0.98, 0.55)], ORANGE);
        }
        "meshedit" | "mesh" => {
            let v = [(0.10, 0.80), (0.40, 0.16), (0.70, 0.80), (0.90, 0.30), (0.50, 0.52)];
            for (a, b) in [(0, 1), (1, 2), (2, 0), (1, 3), (3, 2), (0, 4), (4, 1), (4, 2), (4, 3)] {
                s.thin(&[v[a], v[b]], INK);
            }
            for p in v {
                s.circle(p.0, p.1, 0.04, Some(BLUE), BLUE);
            }
        }
        "organic" => {
            let v = [(0.04, 0.74), (0.22, 0.30), (0.40, 0.74)];
            s.closed(&v, INK);
            s.thin(&[(0.13, 0.52), (0.31, 0.52), (0.22, 0.74), (0.13, 0.52)], INK);
            s.arrow((0.42, 0.52), (0.56, 0.52), ORANGE);
            s.circle(0.76, 0.54, 0.19, Some(FRONT), EDGE);
        }
        "mesh2brep" => {
            let v = [(0.04, 0.74), (0.22, 0.30), (0.40, 0.74)];
            s.closed(&v, INK);
            s.thin(&[(0.13, 0.52), (0.31, 0.52), (0.22, 0.74), (0.13, 0.52)], INK);
            s.arrow((0.44, 0.52), (0.60, 0.52), ORANGE);
            s.cube(0.62, 0.34, 0.24, 0.30);
        }
        "stress" | "simulation" => {
            let cols = [Color32::from_rgb(50, 90, 230), Color32::from_rgb(40, 190, 220), GREEN, Color32::from_rgb(240, 210, 60), RED];
            for (i, c) in cols.iter().enumerate() {
                let x = 0.08 + i as f32 * 0.17;
                s.fill_plain(&[(x, 0.40), (x + 0.17, 0.40), (x + 0.17, 0.62), (x, 0.62)], *c);
            }
            s.closed(&[(0.08, 0.40), (0.93, 0.40), (0.93, 0.62), (0.08, 0.62)], EDGE);
            s.arrow((0.86, 0.08), (0.86, 0.38), ORANGE);
            s.line(&[(0.04, 0.28), (0.04, 0.74)], INK);
        }
        "thermal" => {
            s.circle(0.50, 0.78, 0.14, Some(RED), EDGE);
            s.fill(&[(0.42, 0.10), (0.58, 0.10), (0.58, 0.68), (0.42, 0.68)], Color32::from_rgb(230, 230, 236));
            s.fill_plain(&[(0.46, 0.40), (0.54, 0.40), (0.54, 0.72), (0.46, 0.72)], RED);
        }
        "lightest" => {
            s.fill(&[(0.06, 0.16), (0.94, 0.16), (0.94, 0.84), (0.06, 0.84)], FRONT);
            s.fill_plain(&[(0.18, 0.28), (0.44, 0.28), (0.18, 0.62)], BLUE);
            s.fill_plain(&[(0.82, 0.28), (0.56, 0.28), (0.82, 0.62)], BLUE);
            s.fill_plain(&[(0.50, 0.38), (0.72, 0.72), (0.28, 0.72)], BLUE);
        }
        "gen_bodies" | "gen_faces" | "gen_point" | "gen_clear" => {
            // a place with a strut that goes on from it, or one it keeps away from
            let clear = key == "gen_clear";
            if !clear {
                s.line(&[(0.34, 0.62), (0.88, 0.16)], ORANGE);
            }
            match key {
                "gen_faces" => s.fill(&[(0.10, 0.52), (0.52, 0.52), (0.62, 0.86), (0.20, 0.86)], FRONT),
                "gen_point" => s.circle(0.34, 0.64, 0.11, Some(BLUE), EDGE),
                _ => s.fill(&[(0.12, 0.44), (0.56, 0.44), (0.56, 0.88), (0.12, 0.88)], FRONT),
            }
            if clear {
                s.line(&[(0.70, 0.14), (0.70, 0.88)], RED);
                s.line(&[(0.82, 0.14), (0.82, 0.88)], RED);
            }
        }
        "joinplaces" | "generative" => {
            for (a, b) in [((0.18, 0.76), (0.50, 0.40)), ((0.82, 0.76), (0.50, 0.40)), ((0.50, 0.20), (0.50, 0.40))] {
                s.line(&[a, b], ORANGE);
            }
            for (x, y) in [(0.18, 0.78), (0.82, 0.78), (0.50, 0.18)] {
                s.circle(x, y, 0.13, Some(FRONT), EDGE);
            }
        }
        "interference" => {
            s.fill(&[(0.08, 0.30), (0.58, 0.30), (0.58, 0.80), (0.08, 0.80)], FRONT);
            s.fill(&[(0.40, 0.14), (0.90, 0.14), (0.90, 0.64), (0.40, 0.64)], Color32::from_rgba_unmultiplied(132, 146, 168, 170));
            s.fill_plain(&[(0.40, 0.30), (0.58, 0.30), (0.58, 0.64), (0.40, 0.64)], RED);
        }
        "print" | "manufacture" => {
            for i in 0..4 {
                let y = 0.86 - i as f32 * 0.09;
                s.fill(&[(0.14, y - 0.08), (0.86, y - 0.08), (0.86, y), (0.14, y)], if i == 3 { BLUE } else { FRONT });
            }
            s.fill(&[(0.40, 0.06), (0.60, 0.06), (0.60, 0.30), (0.50, 0.44), (0.40, 0.30)], INK);
        }
        "appearance" => {
            s.circle(0.50, 0.52, 0.40, Some(Color32::from_rgb(214, 196, 160)), EDGE);
            for (x, y, c) in [(0.32, 0.36, RED), (0.52, 0.28, BLUE), (0.70, 0.40, GREEN), (0.66, 0.62, ORANGE)] {
                s.circle(x, y, 0.08, Some(c), EDGE);
            }
            s.circle(0.36, 0.64, 0.09, Some(EDGE), EDGE);
        }
        "scene" | "render" => {
            s.fill_plain(&[(0.04, 0.10), (0.96, 0.10), (0.96, 0.62), (0.04, 0.62)], Color32::from_rgb(80, 120, 180));
            s.fill_plain(&[(0.04, 0.62), (0.96, 0.62), (0.96, 0.92), (0.04, 0.92)], Color32::from_rgb(90, 96, 108));
            s.circle(0.72, 0.30, 0.10, Some(Color32::from_rgb(255, 220, 120)), Color32::from_rgb(255, 220, 120));
            s.cube(0.16, 0.40, 0.30, 0.24);
        }
        "capture" => {
            s.fill(&[(0.08, 0.30), (0.92, 0.30), (0.92, 0.84), (0.08, 0.84)], Color32::from_rgb(120, 128, 142));
            s.fill(&[(0.34, 0.18), (0.62, 0.18), (0.68, 0.30), (0.28, 0.30)], Color32::from_rgb(120, 128, 142));
            s.circle(0.50, 0.57, 0.18, Some(EDGE), INK);
            s.circle(0.50, 0.57, 0.08, Some(BLUE), BLUE);
        }
        "draw_section" => {
            s.fill(&[(0.14, 0.20), (0.86, 0.20), (0.86, 0.66), (0.14, 0.66)], Color32::from_rgb(232, 234, 238));
            for x in [0.20, 0.38, 0.56] {
                s.thin(&[(x, 0.62), (x + 0.26, 0.24)], EDGE);
            }
            s.line(&[(0.04, 0.82), (0.96, 0.82)], ORANGE);
            s.arrow((0.10, 0.96), (0.10, 0.72), BLUE);
            s.arrow((0.90, 0.96), (0.90, 0.72), BLUE);
        }
        "draw_offset" => {
            s.line(&[(0.06, 0.30), (0.50, 0.30), (0.50, 0.66), (0.94, 0.66)], ORANGE);
            s.circle(0.26, 0.30, 0.12, None, INK);
            s.circle(0.74, 0.66, 0.12, None, INK);
            s.arrow((0.06, 0.30), (0.06, 0.04), BLUE);
            s.arrow((0.94, 0.66), (0.94, 0.40), BLUE);
        }
        "draw_aligned" => {
            s.circle(0.50, 0.50, 0.36, None, INK);
            s.circle(0.50, 0.50, 0.10, None, INK);
            s.line(&[(0.50, 0.04), (0.50, 0.50), (0.14, 0.86)], ORANGE);
            s.arrow((0.26, 0.06), (0.48, 0.06), BLUE);
        }
        "draw_aux" => {
            s.closed(&[(0.06, 0.92), (0.06, 0.40), (0.62, 0.92)], INK);
            s.line(&[(0.06, 0.40), (0.62, 0.92)], ORANGE);
            s.arrow((0.80, 0.20), (0.46, 0.58), BLUE);
        }
        "draw_detail" => {
            s.closed(&[(0.06, 0.40), (0.50, 0.40), (0.50, 0.92), (0.06, 0.92)], INK);
            s.circle(0.66, 0.36, 0.28, None, BLUE);
            s.line(&[(0.48, 0.36), (0.72, 0.36), (0.72, 0.56)], ORANGE);
        }
        "draw_holes" => {
            s.line(&[(0.10, 0.14), (0.90, 0.14), (0.90, 0.86), (0.10, 0.86), (0.10, 0.14)], INK);
            for y in [0.38f32, 0.62] {
                s.line(&[(0.10, y), (0.90, y)], INK);
            }
            s.line(&[(0.40, 0.14), (0.40, 0.86)], INK);
            for y in [0.26f32, 0.50, 0.74] {
                s.fill(&[(0.20, y - 0.05), (0.30, y - 0.05), (0.30, y + 0.05), (0.20, y + 0.05)], BLUE);
            }
        }
        "draw_table" => {
            s.fill(&[(0.10, 0.18), (0.90, 0.18), (0.90, 0.36), (0.10, 0.36)], BLUE);
            s.line(&[(0.10, 0.18), (0.90, 0.18), (0.90, 0.82), (0.10, 0.82), (0.10, 0.18)], INK);
            for y in [0.36f32, 0.59] {
                s.line(&[(0.10, y), (0.90, y)], INK);
            }
            s.line(&[(0.42, 0.18), (0.42, 0.82)], INK);
        }
        "draw_note" | "m_note" => {
            s.line(&[(0.10, 0.90), (0.36, 0.60), (0.92, 0.60)], BLUE);
            s.line(&[(0.40, 0.44), (0.88, 0.44)], INK);
            s.line(&[(0.40, 0.26), (0.74, 0.26)], INK);
        }
        "draw_frame" | "m_frame" => {
            s.closed(&[(0.06, 0.30), (0.94, 0.30), (0.94, 0.70), (0.06, 0.70)], INK);
            s.line(&[(0.38, 0.30), (0.38, 0.70)], INK);
            s.line(&[(0.70, 0.30), (0.70, 0.70)], INK);
            s.circle(0.22, 0.50, 0.10, None, ORANGE);
        }
        "draw_datum" | "m_datum" => {
            s.closed(&[(0.28, 0.08), (0.72, 0.08), (0.72, 0.50), (0.28, 0.50)], INK);
            s.line(&[(0.50, 0.50), (0.50, 0.72)], BLUE);
            s.closed(&[(0.50, 0.70), (0.66, 0.92), (0.34, 0.92)], BLUE);
        }
        "draw_texture" | "m_texture" => {
            s.line(&[(0.14, 0.52), (0.34, 0.90), (0.66, 0.16), (0.94, 0.16)], INK);
            s.line(&[(0.14, 0.52), (0.50, 0.52)], ORANGE);
        }
        "draw_revision" => {
            s.closed(&[(0.08, 0.10), (0.60, 0.10), (0.60, 0.44), (0.08, 0.44)], INK);
            s.circle(0.68, 0.66, 0.24, None, ORANGE);
            s.line(&[(0.58, 0.78), (0.68, 0.52), (0.78, 0.78)], INK);
        }
        "draw_weld" | "m_weld" => {
            s.line(&[(0.08, 0.90), (0.30, 0.50), (0.94, 0.50)], INK);
            s.closed(&[(0.52, 0.50), (0.52, 0.84), (0.82, 0.50)], ORANGE);
        }
        "draw_dim" | "m_size" => {
            s.closed(&[(0.16, 0.10), (0.84, 0.10), (0.84, 0.46), (0.16, 0.46)], INK);
            s.line(&[(0.16, 0.56), (0.16, 0.94)], BLUE);
            s.line(&[(0.84, 0.56), (0.84, 0.94)], BLUE);
            s.arrow((0.50, 0.78), (0.18, 0.78), BLUE);
            s.arrow((0.50, 0.78), (0.82, 0.78), BLUE);
        }
        "draw_break" => {
            for (a, b) in [(0.04, 0.36), (0.64, 0.96)] {
                s.line(&[(a, 0.30), (b, 0.30)], INK);
                s.line(&[(a, 0.70), (b, 0.70)], INK);
            }
            s.line(&[(0.04, 0.30), (0.04, 0.70)], INK);
            s.line(&[(0.96, 0.30), (0.96, 0.70)], INK);
            for x in [0.38, 0.62] {
                s.line(&[(x, 0.12), (x, 0.40), (x - 0.08, 0.46), (x + 0.08, 0.56), (x, 0.62), (x, 0.88)], BLUE);
            }
        }
        "draw_arc" => {
            let on = |r: f32, i: i32| {
                let a = std::f32::consts::PI * (0.25 + 0.5 * i as f32 / 10.0);
                (0.50 + r * a.cos(), 1.02 - r * a.sin())
            };
            s.line(&(0..=10).map(|i| on(0.48, i)).collect::<Vec<_>>(), INK);
            s.line(&(0..=10).map(|i| on(0.78, i)).collect::<Vec<_>>(), BLUE);
            for i in [0, 10] {
                s.line(&[on(0.54, i), on(0.88, i)], BLUE);
            }
        }
        "draw_chamfer" => {
            s.line(&[(0.06, 0.92), (0.06, 0.44), (0.34, 0.44)], INK);
            s.line(&[(0.34, 0.44), (0.60, 0.70)], ORANGE);
            s.line(&[(0.60, 0.70), (0.60, 0.92)], INK);
            s.line(&[(0.94, 0.16), (0.76, 0.16)], BLUE);
            s.arrow((0.76, 0.16), (0.50, 0.54), BLUE);
        }
        "draw_jog" => {
            let on = |i: i32| {
                let a = std::f32::consts::FRAC_PI_2 * i as f32 / 10.0;
                (0.08 + 0.80 * a.cos(), 0.92 - 0.80 * a.sin())
            };
            s.line(&(0..=10).map(on).collect::<Vec<_>>(), INK);
            s.line(&[(0.14, 0.78), (0.36, 0.56), (0.32, 0.72), (0.44, 0.60)], BLUE);
            s.arrow((0.44, 0.60), (0.63, 0.37), BLUE);
        }
        "draw_chain" => {
            for x in [0.10, 0.40, 0.90] {
                s.line(&[(x, 0.24), (x, 0.80)], INK);
            }
            s.arrow((0.25, 0.52), (0.12, 0.52), BLUE);
            s.arrow((0.25, 0.52), (0.38, 0.52), BLUE);
            s.arrow((0.65, 0.52), (0.42, 0.52), BLUE);
            s.arrow((0.65, 0.52), (0.88, 0.52), BLUE);
        }
        "draw_baseline" => {
            s.line(&[(0.10, 0.10), (0.10, 0.92)], INK);
            for (x, y) in [(0.46, 0.28), (0.68, 0.54), (0.92, 0.80)] {
                s.line(&[(x, 0.10), (x, y + 0.10)], INK);
                s.arrow((0.30, y), (0.12, y), BLUE);
                s.arrow((0.30, y), (x - 0.02, y), BLUE);
            }
        }
        "draw_ordinate" => {
            s.closed(&[(0.12, 0.10), (0.88, 0.10), (0.88, 0.36), (0.12, 0.36)], INK);
            for x in [0.12, 0.46, 0.88] {
                s.line(&[(x, 0.44), (x, 0.74)], BLUE);
                s.line(&[(x - 0.06, 0.86), (x + 0.06, 0.86)], ORANGE);
            }
        }
        "export_drawing" | "drawing" => {
            s.fill(&[(0.08, 0.14), (0.92, 0.14), (0.92, 0.86), (0.08, 0.86)], Color32::from_rgb(232, 234, 238));
            s.thin(&[(0.18, 0.66), (0.42, 0.66), (0.42, 0.30), (0.18, 0.30), (0.18, 0.66)], EDGE);
            s.thin(&[(0.54, 0.66), (0.80, 0.66), (0.80, 0.42), (0.54, 0.42), (0.54, 0.66)], EDGE);
            s.thin(&[(0.60, 0.80), (0.92, 0.80)], EDGE);
        }
        "export_exploded" => {
            s.cube(0.04, 0.56, 0.30, 0.20);
            s.cube(0.36, 0.30, 0.30, 0.20);
            s.cube(0.62, 0.04, 0.26, 0.18);
            s.dashed((0.30, 0.62), (0.44, 0.44), BLUE);
        }
        "fit" => {
            for (a, b, c) in [((0.10, 0.34), (0.10, 0.10), (0.34, 0.10)), ((0.66, 0.10), (0.90, 0.10), (0.90, 0.34)), ((0.90, 0.66), (0.90, 0.90), (0.66, 0.90)), ((0.34, 0.90), (0.10, 0.90), (0.10, 0.66))] {
                s.line(&[a, b, c], INK);
            }
            s.cube(0.26, 0.26, 0.36, 0.30);
        }
        "sk_select" => {
            s.fill(&[(0.24, 0.08), (0.24, 0.80), (0.42, 0.62), (0.72, 0.62)], INK);
            s.line(&[(0.46, 0.66), (0.62, 0.94)], INK);
        }
        "sk_line" => {
            s.line(&[(0.14, 0.84), (0.86, 0.16)], BLUE);
            s.circle(0.14, 0.84, 0.07, Some(INK), INK);
            s.circle(0.86, 0.16, 0.07, Some(INK), INK);
        }
        "sk_rect" | "sk_crect" => {
            s.closed(&[(0.12, 0.22), (0.88, 0.22), (0.88, 0.78), (0.12, 0.78)], BLUE);
            if key == "sk_rect" {
                s.circle(0.12, 0.78, 0.06, Some(INK), INK);
                s.circle(0.88, 0.22, 0.06, Some(INK), INK);
            } else {
                s.circle(0.50, 0.50, 0.06, Some(INK), INK);
                s.circle(0.88, 0.22, 0.06, Some(INK), INK);
            }
        }
        "sk_circle" | "sk_circle3" => {
            s.circle(0.50, 0.50, 0.36, None, BLUE);
            if key == "sk_circle" {
                s.circle(0.50, 0.50, 0.05, Some(INK), INK);
                s.thin(&[(0.50, 0.50), (0.76, 0.24)], INK);
            } else {
                for (x, y) in [(0.14, 0.50), (0.68, 0.19), (0.68, 0.81)] {
                    s.circle(x, y, 0.06, Some(INK), INK);
                }
            }
        }
        "sk_arc" | "sk_arc3" => {
            s.arc(0.50, 0.66, 0.38, 0.38, 180.0, 360.0, BLUE);
            s.circle(0.12, 0.66, 0.06, Some(INK), INK);
            s.circle(0.88, 0.66, 0.06, Some(INK), INK);
            if key == "sk_arc" {
                s.circle(0.50, 0.66, 0.05, Some(INK), INK);
            } else {
                s.circle(0.50, 0.28, 0.06, Some(INK), INK);
            }
        }
        "sk_polygon" => {
            let v: Vec<(f32, f32)> = (0..6).map(|i| {
                let t = (i as f32 * 60.0 + 30.0).to_radians();
                (0.5 + 0.38 * t.cos(), 0.5 + 0.38 * t.sin())
            }).collect();
            s.closed(&v, BLUE);
        }
        "sk_slot" => {
            s.arc(0.30, 0.50, 0.20, 0.20, 90.0, 270.0, BLUE);
            s.arc(0.70, 0.50, 0.20, 0.20, 270.0, 450.0, BLUE);
            s.line(&[(0.30, 0.30), (0.70, 0.30)], BLUE);
            s.line(&[(0.30, 0.70), (0.70, 0.70)], BLUE);
        }
        "nav_home" => {
            s.fill(&[(0.50, 0.12), (0.88, 0.46), (0.78, 0.46), (0.78, 0.86), (0.22, 0.86), (0.22, 0.46), (0.12, 0.46)], INK);
            s.fill(&[(0.42, 0.86), (0.42, 0.62), (0.58, 0.62), (0.58, 0.86)], Color32::from_rgb(40, 44, 52));
        }
        "nav_ortho" => {
            // a box drawn in perspective: the far face smaller
            s.closed(&[(0.12, 0.34), (0.62, 0.34), (0.62, 0.88), (0.12, 0.88)], INK);
            s.closed(&[(0.40, 0.12), (0.84, 0.12), (0.84, 0.60), (0.40, 0.60)], BLUE);
            for (a, b) in [((0.12, 0.34), (0.40, 0.12)), ((0.62, 0.34), (0.84, 0.12)), ((0.62, 0.88), (0.84, 0.60)), ((0.12, 0.88), (0.40, 0.60))] {
                s.thin(&[a, b], INK);
            }
        }
        "nav_style" => {
            s.cube(0.14, 0.18, 0.72, 0.62);
            s.dashed((0.14, 0.86), (0.50, 0.62), INK);
        }
        "zebra" => {
            s.circle(0.50, 0.50, 0.38, Some(Color32::from_rgb(235, 236, 240)), INK);
            for k in 0..3 {
                let y = 0.30 + k as f32 * 0.17;
                let half = (0.38f32 * 0.38 - (y - 0.5) * (y - 0.5)).max(0.0).sqrt();
                s.line(&[(0.50 - half + 0.02, y + 0.03), (0.50, y - 0.03), (0.50 + half - 0.02, y + 0.03)], Color32::from_rgb(30, 32, 38));
            }
        }
        "draftana" => {
            // a tapered block: green top, yellow walls, red underside, and the pull arrow
            s.fill_plain(&[(0.26, 0.30), (0.74, 0.30), (0.84, 0.70), (0.16, 0.70)], Color32::from_rgb(250, 214, 46));
            s.fill_plain(&[(0.26, 0.30), (0.74, 0.30), (0.66, 0.22), (0.34, 0.22)], Color32::from_rgb(51, 199, 77));
            s.fill_plain(&[(0.16, 0.70), (0.84, 0.70), (0.76, 0.80), (0.24, 0.80)], Color32::from_rgb(230, 56, 51));
            s.arrow((0.50, 0.20), (0.50, 0.02), BLUE);
        }
        "envana" => {
            s.circle(0.50, 0.50, 0.38, Some(Color32::from_rgb(90, 140, 205)), INK);
            s.fill_plain(&[(0.13, 0.54), (0.87, 0.54), (0.76, 0.77), (0.50, 0.87), (0.24, 0.77)], Color32::from_rgb(128, 106, 80));
            s.thin(&[(0.50, 0.12), (0.50, 0.88)], INK);
            s.thin(&[(0.13, 0.54), (0.87, 0.54)], INK);
            s.circle(0.64, 0.31, 0.07, Some(Color32::WHITE), Color32::WHITE);
        }
        "combana" | "isoana" => {
            let arc = |f: f32, r: f32| (0.50 - r * (f * 2.4 - 1.2).sin() * -1.0, 0.98 - r * (f * 2.4 - 1.2).cos());
            let at = |r: f32| (0..=12).map(|i| arc(i as f32 / 12.0, r)).collect::<Vec<_>>();
            if key == "combana" {
                for i in 0..=8 {
                    s.thin(&[arc(i as f32 / 8.0, 0.46), arc(i as f32 / 8.0, 0.80)], BLUE);
                }
                s.thin(&at(0.80), BLUE);
                s.line(&at(0.46), ORANGE);
            } else {
                s.fill(&[arc(0.0, 0.40), arc(0.25, 0.40), arc(0.5, 0.40), arc(0.75, 0.40), arc(1.0, 0.40), arc(1.0, 0.86), arc(0.75, 0.86), arc(0.5, 0.86), arc(0.25, 0.86), arc(0.0, 0.86)], BLUE);
                s.thin(&at(0.55), ORANGE);
                s.thin(&at(0.70), ORANGE);
                for f in [0.25, 0.5, 0.75] {
                    s.thin(&[arc(f, 0.40), arc(f, 0.86)], ORANGE);
                }
            }
        }
        "toolana" => {
            // a round tool that does not reach into a corner
            s.fill(&[(0.08, 0.10), (0.28, 0.10), (0.28, 0.72), (0.92, 0.72), (0.92, 0.90), (0.08, 0.90)], BLUE);
            s.circle(0.58, 0.42, 0.28, None, INK);
            s.line(&[(0.28, 0.54), (0.28, 0.72), (0.46, 0.72)], Color32::from_rgb(230, 56, 51));
        }
        "scan" => {
            // a part, and the scan of it a little off
            s.fill(&[(0.10, 0.40), (0.90, 0.40), (0.90, 0.86), (0.10, 0.86)], BLUE);
            s.fill_plain(&[(0.10, 0.40), (0.38, 0.40), (0.38, 0.33), (0.10, 0.36)], Color32::from_rgb(230, 56, 51));
            s.line(&[(0.10, 0.36), (0.24, 0.32), (0.38, 0.33), (0.52, 0.42), (0.68, 0.46), (0.80, 0.42), (0.90, 0.40)], INK);
            s.line(&[(0.10, 0.14), (0.90, 0.14)], Color32::from_rgb(230, 56, 51));
        }
        "adviceana" => {
            // a part between the two halves of a mould, a thick place marked
            s.fill(&[(0.08, 0.62), (0.92, 0.62), (0.92, 0.88), (0.08, 0.88)], EDGE);
            s.fill(&[(0.20, 0.30), (0.32, 0.30), (0.32, 0.52), (0.80, 0.52), (0.80, 0.62), (0.20, 0.62)], BLUE);
            s.fill_plain(&[(0.60, 0.38), (0.80, 0.38), (0.80, 0.62), (0.60, 0.62)], Color32::from_rgb(230, 56, 51));
            s.arrow((0.50, 0.30), (0.50, 0.06), INK);
        }
        "reachana" => {
            s.fill_plain(&[(0.08, 0.70), (0.92, 0.70), (0.92, 0.88), (0.08, 0.88)], Color32::from_rgb(51, 199, 77));
            s.fill_plain(&[(0.50, 0.70), (0.92, 0.70), (0.92, 0.88), (0.50, 0.88)], Color32::from_rgb(230, 56, 51));
            s.fill(&[(0.50, 0.30), (0.92, 0.30), (0.92, 0.46), (0.50, 0.46)], BLUE);
            s.arrow((0.28, 0.08), (0.28, 0.64), BLUE);
        }
        "curvana" => {
            // a bump coloured from flat blue to a tight red crown
            let cols = [(38, 89, 242), (38, 200, 210), (64, 217, 77), (250, 214, 46), (235, 56, 46)];
            for (i, c) in cols.iter().enumerate() {
                let w = 0.42 - i as f32 * 0.08;
                let y = 0.84 - i as f32 * 0.13;
                s.fill_plain(&[(0.50 - w, 0.84), (0.50 - w * 0.75, y), (0.50 + w * 0.75, y), (0.50 + w, 0.84)], Color32::from_rgb(c.0, c.1, c.2));
            }
        }
        "grid" => {
            for k in 0..4 {
                let t = 0.14 + k as f32 * 0.24;
                s.thin(&[(t, 0.14), (t, 0.86)], INK);
                s.thin(&[(0.14, t), (0.86, t)], INK);
            }
        }
        "sk_spline" => {
            let v: Vec<(f32, f32)> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0;
                    (0.10 + 0.80 * t, 0.55 - 0.30 * (t * std::f32::consts::TAU).sin() * (1.0 - 0.3 * t))
                })
                .collect();
            s.line(&v, BLUE);
            for (x, y) in [(0.10, 0.55), (0.30, 0.27), (0.62, 0.78), (0.90, 0.55)] {
                s.circle(x, y, 0.055, Some(INK), INK);
            }
        }
        "sk_cpspline" => {
            let c = [(0.10, 0.82), (0.26, 0.14), (0.72, 0.14), (0.90, 0.82)];
            s.thin(&c, INK);
            let v: Vec<(f32, f32)> = (0..=20)
                .map(|i| {
                    let t = i as f32 / 20.0;
                    let w = [(1.0 - t).powi(3), 3.0 * t * (1.0 - t).powi(2), 3.0 * t * t * (1.0 - t), t.powi(3)];
                    c.iter().zip(w).fold((0.0, 0.0), |a, (p, w)| (a.0 + p.0 * w, a.1 + p.1 * w))
                })
                .collect();
            s.line(&v, BLUE);
            for (x, y) in c {
                s.circle(x, y, 0.055, Some(INK), INK);
            }
        }
        "sk_conic" => {
            s.thin(&[(0.10, 0.85), (0.50, 0.08), (0.90, 0.85)], INK);
            let v: Vec<(f32, f32)> = (0..=20).map(|i| i as f32 / 20.0).map(|t| (0.10 + 0.80 * t, 0.85 - 1.54 * t * (1.0 - t))).collect();
            s.line(&v, BLUE);
        }
        "sk_ellipse" => {
            s.arc(0.50, 0.50, 0.40, 0.24, 0.0, 360.0, BLUE);
            s.circle(0.50, 0.50, 0.05, Some(INK), INK);
            s.thin(&[(0.50, 0.50), (0.90, 0.50)], INK);
        }
        "sk_ellipse_arc" => {
            s.arc(0.50, 0.50, 0.40, 0.24, 0.0, 200.0, BLUE);
            s.circle(0.50, 0.50, 0.05, Some(INK), INK);
            s.thin(&[(0.50, 0.50), (0.90, 0.50)], INK);
        }
        "sk_point" => {
            s.circle(0.50, 0.50, 0.09, Some(BLUE), BLUE);
            s.thin(&[(0.50, 0.16), (0.50, 0.34)], INK);
            s.thin(&[(0.50, 0.66), (0.50, 0.84)], INK);
            s.thin(&[(0.16, 0.50), (0.34, 0.50)], INK);
            s.thin(&[(0.66, 0.50), (0.84, 0.50)], INK);
        }
        "sk_fillet" => {
            s.line(&[(0.16, 0.90), (0.16, 0.50)], INK);
            s.arc(0.50, 0.50, 0.34, 0.34, 180.0, 270.0, BLUE);
            s.line(&[(0.50, 0.16), (0.90, 0.16)], INK);
        }
        "sk_chamfer" => {
            s.line(&[(0.16, 0.90), (0.16, 0.50)], INK);
            s.line(&[(0.16, 0.50), (0.50, 0.16)], BLUE);
            s.line(&[(0.50, 0.16), (0.90, 0.16)], INK);
        }
        "sk_extend" => {
            s.line(&[(0.84, 0.10), (0.84, 0.90)], INK);
            s.line(&[(0.10, 0.50), (0.44, 0.50)], INK);
            s.line(&[(0.44, 0.50), (0.84, 0.50)], BLUE);
            s.line(&[(0.70, 0.38), (0.84, 0.50), (0.70, 0.62)], BLUE);
        }
        "sk_trim" | "sk_break" => {
            s.line(&[(0.10, 0.50), (0.90, 0.50)], BLUE);
            s.line(&[(0.50, 0.10), (0.50, 0.90)], INK);
            if key == "sk_trim" {
                s.dashed((0.56, 0.50), (0.90, 0.50), RED);
                s.line(&[(0.66, 0.40), (0.80, 0.60)], RED);
                s.line(&[(0.80, 0.40), (0.66, 0.60)], RED);
            } else {
                s.circle(0.50, 0.50, 0.08, Some(ORANGE), ORANGE);
            }
        }
        _ => {
            s.fill(&[(0.10, 0.10), (0.90, 0.10), (0.90, 0.90), (0.10, 0.90)], Color32::from_rgb(70, 78, 92));
            let l: String = key.chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_default();
            p.text(r.center(), egui::Align2::CENTER_CENTER, l, egui::FontId::proportional(r.height() * 0.55), INK);
        }
    }
}
