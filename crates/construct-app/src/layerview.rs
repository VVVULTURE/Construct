//! The sliced print in the view: the lines the printer will lay, layer by layer, in place of the
//! bodies. Saving and sending take the very same print.

use super::*;
use construct_slice::{Path as Way, PathKind, Sliced, Stats};

/// How far a line on screen may be from the one printed (mm).
const LOOSE: f64 = 0.03;
/// How far apart the places are at which is asked whether the next layer covers them, and
/// how much of a line may stick out from under it without being drawn (mm).
const APART: f64 = 0.5;
const HIDDEN: f64 = 0.15;
/// The height of the rows by which an outline is looked up (mm).
const ROW: f64 = 0.1;

const KINDS: [(PathKind, &str, [f32; 3]); 6] = [
    (PathKind::ExternalPerimeter, "Outer walls", [0.36, 0.58, 0.88]),
    (PathKind::Perimeter, "Inner walls", [0.36, 0.74, 0.56]),
    (PathKind::SolidInfill, "Skin", [0.88, 0.74, 0.34]),
    (PathKind::Infill, "Infill", [0.80, 0.44, 0.36]),
    (PathKind::Support, "Supports", [0.62, 0.62, 0.68]),
    (PathKind::Skirt, "Brim and skirt", [0.80, 0.56, 0.80]),
];

fn colour(k: PathKind) -> [f32; 3] {
    KINDS.iter().find(|x| x.0 == k).map_or([1.0; 3], |x| x.2)
}

pub(super) struct Layers {
    sl: Sliced,
    pub gcode: String,
    pub stats: Stats,
    /// What was left out, in words.
    pub left: Option<String>,
    /// Of which bodies with which settings.
    of: u64,
    /// In the view, up to which layer.
    pub on: bool,
    pub at: usize,
    /// What is seen of the layers below the topmost shown, in order, and where each one's ends.
    seen: Vec<Vtx>,
    ends: Vec<usize>,
    /// From the bed to where the bodies are in the design.
    off: DVec3,
}

/// The places of a line, closed if it is, without those that change nothing to be seen.
fn thinned(p: &Way) -> Vec<DVec2> {
    let mut all = p.pts.clone();
    if p.closed {
        all.extend(p.pts.first());
    }
    let Some(&first) = all.first() else { return vec![] };
    let (mut out, mut from) = (vec![first], 0);
    for i in 2..all.len() {
        // everything since the last place kept is near the straight way to this one
        let (a, b) = (all[from], all[i]);
        let d = (b - a).normalize_or_zero();
        let near = |q: &DVec2| {
            let v = *q - a;
            (v - d * v.dot(d).clamp(0.0, a.distance(b))).length() <= LOOSE
        };
        if !all[from + 1..i].iter().all(near) || i - from > 64 {
            from = i - 1;
            out.push(all[from]);
        }
    }
    if all.len() > 1 {
        out.push(all[all.len() - 1]);
    }
    out
}

/// What closed lines go round: for rows of places, where the lines cross them.
struct Within(std::collections::HashMap<i64, Vec<f64>>);

impl Within {
    fn new<'a>(all: impl Iterator<Item = &'a Way>) -> Within {
        let mut rows: std::collections::HashMap<i64, Vec<f64>> = Default::default();
        for p in all.filter(|p| p.closed) {
            for (a, b) in p.pts.iter().zip(p.pts.iter().cycle().skip(1)) {
                let (lo, hi) = if a.y < b.y { (a, b) } else { (b, a) };
                // rows run through the middles of their height
                for k in (lo.y / ROW - 0.5).ceil() as i64..(hi.y / ROW - 0.5).ceil() as i64 {
                    let y = (k as f64 + 0.5) * ROW;
                    rows.entry(k).or_default().push(lo.x + (hi.x - lo.x) * (y - lo.y) / (hi.y - lo.y));
                }
            }
        }
        rows.values_mut().for_each(|v| v.sort_by(f64::total_cmp));
        Within(rows)
    }

    fn has(&self, p: DVec2) -> bool {
        self.0.get(&((p.y / ROW).floor() as i64)).is_some_and(|v| v.partition_point(|x| *x < p.x) % 2 == 1)
    }

    /// Some of a line is not under them, nor just beside.
    fn leaves(&self, a: DVec2, b: DVec2) -> bool {
        let n = (a.distance(b) / APART).ceil().max(1.0) as usize;
        let side = (b - a).perp().normalize_or_zero() * HIDDEN;
        (0..=n).map(|k| a.lerp(b, k as f64 / n as f64)).any(|q| !self.has(q + side) && !self.has(q - side))
    }
}

impl Layers {
    pub fn new(sl: Sliced, off: DVec3, of: u64) -> Layers {
        let (gcode, stats) = construct_slice::gcode(&sl);
        let said: Vec<String> = sl.left_out_text().into_iter().chain(sl.inside_text.clone()).collect();
        let mut me = Layers { at: sl.layers.len().saturating_sub(1), sl, gcode, stats, left: (!said.is_empty()).then(|| said.join("; ")), of, on: false, seen: vec![], ends: vec![], off };
        for i in 0..me.sl.layers.len() {
            let next = me.sl.layers.get(i + 1).map_or(&[][..], |l| &l.paths);
            let part = Within::new(next.iter().filter(|p| p.kind == PathKind::ExternalPerimeter));
            let props = Within::new(next.iter().filter(|p| p.kind == PathKind::Support));
            let l = &me.sl.layers[i];
            let mut out = vec![];
            for p in &l.paths {
                let pts = thinned(p);
                for w in pts.windows(2) {
                    if matches!(p.kind, PathKind::ExternalPerimeter | PathKind::Support) {
                        me.side(&mut out, w, l.z, l.height, colour(p.kind));
                    }
                    if part.leaves(w[0], w[1]) && (p.kind != PathKind::Support || props.leaves(w[0], w[1])) {
                        me.flat(&mut out, w, p.width.unwrap_or(me.sl.settings.line_width), l.z, colour(p.kind));
                    }
                }
            }
            me.seen.extend(out);
            me.ends.push(me.seen.len());
        }
        me
    }

    fn put(&self, out: &mut Vec<Vtx>, corners: [(DVec3, DVec3); 4], col: [f32; 3]) {
        out.extend([0, 1, 2, 0, 2, 3].map(|k| Vtx { pos: (corners[k].0 + self.off).as_vec3().to_array(), nrm: corners[k].1.as_vec3().to_array(), col, fin: crate::gpu::NO_FINISH }));
    }

    /// A line from the side, round as it is: lit from above at its top, and dark below.
    fn side(&self, out: &mut Vec<Vtx>, w: &[DVec2], z: f64, h: f64, col: [f32; 3]) {
        let n = (w[1] - w[0]).perp().normalize_or_zero();
        let at = |p: DVec2, up: bool| (p.extend(if up { z } else { z - h }), n.extend(if up { 0.7 } else { -0.7 }).normalize());
        self.put(out, [at(w[0], false), at(w[1], false), at(w[1], true), at(w[0], true)], col);
    }

    /// A line from above, as wide as it is printed.
    fn flat(&self, out: &mut Vec<Vtx>, w: &[DVec2], wide: f64, z: f64, col: [f32; 3]) {
        let d = (w[1] - w[0]).normalize_or_zero() * wide / 2.0;
        let n = d.perp();
        let at = |p: DVec2, side: f64| ((p + n * side).extend(z), (n.normalize_or_zero() * side * 0.5).extend(1.0).normalize());
        self.put(out, [at(w[0] - d, 1.0), at(w[0] - d, -1.0), at(w[1] + d, -1.0), at(w[1] + d, 1.0)], col);
    }

    /// The print up to the topmost layer shown: of that one every line.
    pub fn draw(&self, tris: &mut Vec<Vtx>, dd: &mut DrawData) {
        let below = if self.at == 0 { 0 } else { self.ends[self.at - 1] };
        tris.extend_from_slice(&self.seen[..below]);
        let l = &self.sl.layers[self.at];
        for p in &l.paths {
            for w in thinned(p).windows(2) {
                self.flat(tris, w, p.width.unwrap_or(self.sl.settings.line_width), l.z, colour(p.kind));
                self.side(tris, w, l.z, l.height, colour(p.kind));
            }
        }
        let bed = self.sl.settings.bed;
        let c = [[0.0, 0.0], [bed[0], 0.0], bed, [0.0, bed[1]]].map(|p| (DVec3::new(p[0], p[1], 0.0) + self.off).as_vec3().to_array());
        dd.lines.extend((0..4).flat_map(|i| [c[i], c[(i + 1) % 4]]).map(|pos| Vtx { pos, nrm: [0.0; 3], fin: crate::gpu::NO_FINISH, col: [0.6, 0.63, 0.7] }));
    }

    pub fn about(&self) -> String {
        let st = &self.stats;
        format!("{} layers, {:.2} m of filament ({:.1} cm³), about {:.0} min", st.layers, st.filament_length / 1000.0, st.volume / 1000.0, st.time / 60.0)
    }
}

impl App {
    /// What a print would be made from.
    pub(super) fn print_key(&mut self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.drawn_of().hash(&mut h);
        format!("{:?}{}{}{:?}", self.print_settings, self.auto_orient, self.arrange, self.plate_settings).hash(&mut h);
        h.finish()
    }

    /// The print is in the view, in place of the bodies.
    pub(super) fn layers_shown(&self) -> Option<&Layers> {
        let here = self.ui_cfg.space == Space::Manufacture && self.camlib.tab == 0 && self.sketch.is_none() && self.dialog.is_none();
        self.layers.as_ref().filter(|l| l.on && here)
    }

    /// The print made last, while it is still what would come out.
    pub(super) fn fresh_print(&mut self) -> Option<&mut Layers> {
        let key = self.print_key();
        self.layers.as_mut().filter(|l| l.of == key)
    }

    pub(super) fn layers_ui(&mut self, ui: &mut egui::Ui) {
        let fresh = self.fresh_print().is_some();
        let Some(l) = &mut self.layers else { return };
        if !fresh {
            // what is on screen is never something else than what would be saved
            l.on = false;
            ui.label(RichText::new("Changed since it was sliced.").weak());
            return;
        }
        let mut marks = vec![];
        let was = (l.on, l.at);
        ui.label(l.about());
        if let Some(t) = &l.left {
            ui.colored_label(Color32::from_rgb(255, 180, 80), t);
        }
        let r = ui.checkbox(&mut l.on, "Show the layers").on_hover_text("the lines the printer lays, in place of the bodies");
        marks.push(("layers-on".to_string(), r.rect));
        if l.on {
            let last = l.sl.layers.len() - 1;
            ui.horizontal(|ui| {
                for (key, text, by) in [("layers-down", "-", -1isize), ("layers-up", "+", 1)] {
                    let b = ui.small_button(text);
                    marks.push((key.to_string(), b.rect));
                    if b.clicked() {
                        l.at = l.at.saturating_add_signed(by).min(last);
                    }
                }
                let mut n = l.at + 1;
                let r = ui.add(egui::Slider::new(&mut n, 1..=last + 1).text("layer"));
                marks.push(("layers-at".to_string(), r.rect));
                l.at = n - 1;
            });
            ui.label(format!("up to {:.2} mm", l.sl.layers[l.at].z));
            ui.horizontal_wrapped(|ui| {
                for (k, name, c) in KINDS {
                    if l.sl.layers.iter().any(|l| l.paths.iter().any(|p| p.kind == k)) {
                        let [r, g, b] = c.map(|x| (x * 255.0) as u8);
                        ui.colored_label(Color32::from_rgb(r, g, b), name);
                    }
                }
            });
        }
        if was != (l.on, l.at) {
            self.cam_rev += 1;
        }
        self.mark_handles(marks);
    }
}

#[cfg(test)]
mod tests {
    use super::super::logic::Run;
    use super::*;

    #[test]
    fn lines_on_screen_stay_near_those_printed() {
        let pts: Vec<DVec2> = (0..400).map(|k| DVec2::from_angle(k as f64 * 0.005 * std::f64::consts::PI) * 20.0).collect();
        let few = thinned(&Way { kind: PathKind::Perimeter, pts: pts.clone(), closed: true, width: None });
        assert!(few.len() < 100 && few.first() == few.last());
        let off = |q: &DVec2| few.windows(2).map(|w| {
            let (v, d) = (*q - w[0], w[1] - w[0]);
            (v - d * (v.dot(d) / d.length_squared()).clamp(0.0, 1.0)).length()
        }).fold(f64::INFINITY, f64::min);
        assert!(pts.iter().all(|p| off(p) <= LOOSE + 1e-9));
        let line = Way { kind: PathKind::Infill, pts: vec![DVec2::ZERO, DVec2::X], closed: false, width: None };
        assert_eq!(thinned(&line), [DVec2::ZERO, DVec2::X]);
    }

    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_step_of_the_slider_takes() {
        // 60 x 60 x 60 mm with a round hole, 300 layers
        let mut m = construct_mesh::TriMesh { positions: vec![], indices: vec![] };
        let n = 180u32;
        for (r, z) in [(30.0f32, 0.0f32), (30.0, 60.0), (20.0, 60.0), (20.0, 0.0)] {
            m.positions.extend((0..n).map(|k| glam::Vec2::from_angle(std::f32::consts::TAU * k as f32 / n as f32) * (r + (k % 2) as f32)).map(|p| [p.x, p.y, z]));
        }
        for i in 0..4 {
            for k in 0..n {
                let (a, b) = (i * n + k, i * n + (k + 1) % n);
                let (c, d) = ((i + 1) % 4 * n + (k + 1) % n, (i + 1) % 4 * n + k);
                m.indices.extend([a, b, c, a, c, d]);
            }
        }
        let sl = construct_slice::slice(&m, &Default::default()).unwrap();
        let t = Instant::now();
        let l = Layers::new(sl, DVec3::ZERO, 0);
        let made = t.elapsed();
        let t = Instant::now();
        let (mut tris, mut dd) = (vec![], DrawData::default());
        l.draw(&mut tris, &mut dd);
        println!("made in {made:?}; {} corners, {} MB, put together in {:?}", tris.len(), tris.len() * size_of::<Vtx>() / 1_000_000, t.elapsed());
    }

    #[test]
    fn what_the_next_layer_leaves_open_is_seen() {
        let ring = |r: f64| Way { kind: PathKind::ExternalPerimeter, pts: (0..90).map(|k| DVec2::from_angle(k as f64 * std::f64::consts::PI / 45.0) * r).collect(), closed: true, width: None };
        let all = [ring(10.0), ring(4.0)];
        let w = Within::new(all.iter());
        assert!(w.has(DVec2::new(7.0, 0.0)) && !w.has(DVec2::ZERO) && !w.has(DVec2::new(0.0, 11.0)));
        // the wall right under the outline is covered, one that sticks out is not
        let on = |r: f64| (DVec2::from_angle(0.4) * r, DVec2::from_angle(0.42) * r);
        assert!(!w.leaves(on(10.0).0, on(10.0).1) && w.leaves(on(10.3).0, on(10.3).1));
        // a line across the hole is seen though its ends are not
        assert!(w.leaves(DVec2::new(-7.0, 0.0), DVec2::new(7.0, 0.0)) && !w.leaves(DVec2::new(-6.0, 7.0), DVec2::new(6.0, 7.0)));
    }

    /// The print stands where the body is, goes when something changes, and is saved as shown.
    #[test]
    fn the_layers_are_shown_by_clicks_where_the_body_is() {
        let mut r = Run::new();
        let id = r.add("20");
        r.shown();
        r.a.run_tool("print");
        (0..5).for_each(|_| r.frame(vec![]));
        r.click("layers-slice");
        for _ in 0..1000 {
            r.frame(vec![]);
            if r.a.layers.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        (0..3).for_each(|_| r.frame(vec![]));
        assert!(r.a.layers_shown().is_some());
        let around = |r: &Run| {
            let l = r.a.layers_shown().unwrap();
            let (mut tris, mut dd) = (vec![], DrawData::default());
            l.draw(&mut tris, &mut dd);
            crate::gpu::box_of(&tris.iter().map(|v| v.pos).collect::<Vec<_>>()).unwrap()
        };
        let (lo, hi) = around(&r);
        assert!((lo - glam::Vec3::ZERO).abs().max_element() < 0.1 && (hi - glam::Vec3::splat(20.0)).abs().max_element() < 0.1, "{lo} {hi}");
        // one layer less
        r.click("layers-down");
        (0..2).for_each(|_| r.frame(vec![]));
        assert!((around(&r).1.z - 19.8).abs() < 0.01);
        // nothing of the body can be picked meanwhile
        r.click_on(DVec3::new(10.0, 0.0, 10.0));
        assert!(r.a.sel.is_empty());
        // another size: the old print is not shown for it
        r.a.apply(Command::EditFeature { id, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "10".into(), y: "10".into(), z: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] } });
        r.shown();
        (0..3).for_each(|_| r.frame(vec![]));
        assert!(r.a.layers_shown().is_none() && r.a.fresh_print().is_none());
    }
}
