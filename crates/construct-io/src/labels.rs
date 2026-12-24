//! The annotations on the model as they are seen: laid out over a view, and written into a
//! picture with the letters the app has.

use construct_drawing::sheet;
use construct_drawing::{Anchor, Item, Pen, Spec, Standard};
use construct_model::animation::Pose;
use construct_model::callout::{Callout, Placed, Says, SizeOf};
use construct_model::engine::Scene;
use construct_model::Document;
use construct_render::{Camera, Image};
use epaint::{Color32, FontId, Pos2, Shape, Stroke, TextureAtlas, pos2, vec2};
use glam::{DAffine3, DVec2, DVec3};

/// Pixels to a millimetre of the symbols in the app, which are as large as on a sheet.
pub const SCALE: f64 = 3.6;
/// How many of their millimetres a picture is high, whatever its size.
const TALL: f64 = 195.0;

/// In the app, the colour of those that point at the far side.
pub const FAINT: Color32 = Color32::from_rgb(122, 132, 148);

/// Their colours in a picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ink {
    line: Color32,
    /// Of those that point at the far side.
    faint: Color32,
    /// Under the words, and as a rim of the lines.
    under: Color32,
}

impl Ink {
    const LIGHT: Ink = Ink { line: Color32::from_rgb(214, 232, 255), faint: FAINT, under: Color32::from_rgba_premultiplied(15, 17, 21, 170) };
    const DARK: Ink = Ink { line: Color32::from_rgb(16, 34, 66), faint: Color32::from_rgb(112, 122, 138), under: Color32::from_rgba_premultiplied(196, 198, 201, 205) };

    /// Dark in a bright picture, light in a dark one.
    pub fn of(img: &Image) -> Ink {
        let some = img.rgba.chunks_exact(4).step_by(37);
        let (n, sum) = some.fold((0u64, 0u64), |(n, s), p| (n + 3, s + p[..3].iter().map(|c| u64::from(*c)).sum::<u64>()));
        if sum > n * 110 { Ink::DARK } else { Ink::LIGHT }
    }
}

/// One of them on a view: what to draw, in mm from where it points, up being up.
pub struct Label {
    pub items: Vec<Item>,
    /// Where that is on the view, down being up.
    pub tip: DVec2,
    /// The middle of its words, and half the room they take.
    pub centre: DVec2,
    pub half: DVec2,
    /// How far the end of its leader is from where it was put, in pixels, to keep clear of others.
    pub moved: DVec2,
    /// To the left of that end.
    left: bool,
}

/// Room between the words of two, in mm.
const GAP: f64 = 0.6;

/// How far each of these boxes, given by its middle and half its size, has to go so that none is
/// over another: from its own place, by the shortest way out of each other, so that they go on
/// steadily while the view turns. The one that is held stays. The middle of each stays between its
/// two corners in `limits`, also where they then find no room. Each keeps off the place in `off`,
/// a box too, if there is room for it on one side of that.
fn apart(boxes: &[(DVec2, DVec2)], held: Option<usize>, limits: &[[DVec2; 2]], off: &[Option<(DVec2, DVec2)>]) -> Vec<DVec2> {
    let within = |i: usize, by: DVec2| if held == Some(i) { by } else { (boxes[i].0 + by).max(limits[i][0]).min(limits[i][1]) - boxes[i].0 };
    let mut by: Vec<DVec2> = (0..boxes.len()).map(|i| within(i, DVec2::ZERO)).collect();
    // (a few rounds, but forty at one place are a stack that is pushed out from its middle)
    for _ in 0..2500 {
        let mut met = false;
        for i in (0..boxes.len()).filter(|i| held != Some(*i)) {
            let Some((at, half)) = off[i] else { continue };
            let (d, room) = (boxes[i].0 + by[i] - at, boxes[i].1 + half);
            if (room - d.abs()).min_element() <= 1e-6 {
                continue;
            }
            // to the nearest side where it is not over the limit
            let ways = [DVec2::new(room.x - d.x, 0.0), DVec2::new(-room.x - d.x, 0.0), DVec2::new(0.0, room.y - d.y), DVec2::new(0.0, -room.y - d.y)];
            let free = ways.into_iter().map(|w| by[i] + w * 1.001).filter(|b| within(i, *b).distance(*b) < 1e-9);
            if let Some(b) = free.min_by(|a, b| a.distance(by[i]).total_cmp(&b.distance(by[i]))) {
                (by[i], met) = (b, true);
            }
        }
        for i in 0..boxes.len() {
            for j in i + 1..boxes.len() {
                let d = boxes[j].0 + by[j] - boxes[i].0 - by[i];
                let over = boxes[i].1 + boxes[j].1 - d.abs();
                if over.min_element() <= 1e-6 {
                    continue;
                }
                met = true;
                // (a hair more, or the last bit is never over)
                let push = if over.y <= over.x { DVec2::new(0.0, over.y.copysign(d.y)) } else { DVec2::new(over.x.copysign(d.x), 0.0) } * 1.001;
                let (a, b) = match held {
                    Some(h) if h == i => (0.0, 1.0),
                    Some(h) if h == j => (1.0, 0.0),
                    _ => (0.5, 0.5),
                };
                by[i] = within(i, by[i] - push * a);
                by[j] = within(j, by[j] + push * b);
            }
        }
        if !met {
            break;
        }
    }
    by
}

/// Lays out several for one view, their words clear of each other; each is its number in the
/// list, itself, where it stands and its offset. The one with the number `held` stays put. None is
/// pushed out of the view between two corners; if `keep`, those that point at something in it are
/// wholly within it, wherever they were put.
#[allow(clippy::too_many_arguments)]
pub fn lay(all: &[(usize, &Callout, Placed, DVec3)], held: Option<usize>, spec: &Spec, scale: f64, view: [DVec2; 2], keep: bool, px: &dyn Fn(DVec3) -> Option<DVec2>) -> Vec<Option<Label>> {
    let one = |k: usize, by: DVec2, left| label(all[k].0, all[k].1, &all[k].2, all[k].3, by, left, spec, scale, px);
    let mut out: Vec<Option<Label>> = (0..all.len()).map(|k| one(k, DVec2::ZERO, None)).collect();
    let there: Vec<usize> = (0..all.len()).filter(|k| out[*k].is_some()).collect();
    let boxes: Vec<_> = there.iter().filter_map(|k| out[*k].as_ref()).map(|l| (l.tip + DVec2::new(l.centre.x, -l.centre.y) * scale, (l.half + GAP / 2.0) * scale)).collect();
    let limits: Vec<_> = there
        .iter()
        .zip(&boxes)
        .map(|(k, (at, half))| {
            // (one that is larger than the view is in its middle)
            let mid = (view[0] + view[1]) / 2.0;
            let [lo, hi] = [(view[0] + *half).min(mid), (view[1] - *half).max(mid)];
            let points = out[*k].as_ref().is_some_and(|l| l.tip.cmpge(view[0]).all() && l.tip.cmple(view[1]).all());
            if keep && points { [lo, hi] } else { [lo.min(*at), hi.max(*at)] }
        })
        .collect();
    // what it points at, unless it was put over that; so much of it that the arrow is to be told
    let off: Vec<_> = there
        .iter()
        .zip(&boxes)
        .map(|(k, (at, half))| {
            let (tip, much) = (out[*k].as_ref()?.tip, DVec2::splat(2.0 * scale));
            (tip - *at).abs().cmpge(*half + much).any().then_some((tip, much))
        })
        .collect();
    for (k, by) in there.iter().zip(apart(&boxes, there.iter().position(|k| Some(all[*k].0) == held), &limits, &off)) {
        let Some(own) = out[*k].as_ref().filter(|_| by != DVec2::ZERO) else { continue };
        // it goes on to the side of its leader where it is now, if it is wholly on one
        let to = own.centre + DVec2::new(by.x, -by.y) / scale;
        let left = if to.x.abs() > own.half.x { to.x < 0.0 } else { own.left };
        // (on the other side its words are elsewhere from the leader's end)
        let there = one(*k, by, Some(left)).map_or(DVec2::ZERO, |l| to - l.centre);
        out[*k] = one(*k, by + DVec2::new(there.x, -there.y) * scale, Some(left));
    }
    out
}

/// Where the line from `from` to the middle of a box comes to the box; none from inside it.
pub fn entry(from: DVec2, centre: DVec2, half: DVec2) -> Option<DVec2> {
    let d = from - centre;
    let t = (half / d.abs().max(DVec2::splat(1e-12))).min_element();
    (t < 1.0).then(|| centre + d * t)
}

/// Lays out the one with number `i` of the list, `offset` from what it stands on and `by` so many
/// pixels further, to the `left` of its leader or as its offset has it, for a view
/// where `px` says which pixel a place is at and a millimetre is `scale` pixels.
#[allow(clippy::too_many_arguments)]
fn label(i: usize, c: &Callout, p: &Placed, offset: DVec3, by: DVec2, left: Option<bool>, spec: &Spec, scale: f64, px: &dyn Fn(DVec3) -> Option<DVec2>) -> Option<Label> {
    // a distance is written on its line, which stands off square to it
    let from = p.span.map_or(p.tips[0], |[a, b]| (a + b) / 2.0);
    let (tip, at) = (px(from)?, px(from + offset)?);
    let mm = |q: DVec2| DVec2::new(q.x - tip.x, tip.y - q.y) / scale;
    let off = mm(at + by);
    let (items, centre, half) = match (&c.says, p.value) {
        (Says::Symbol(k), _) => sheet::mark_beside(Standard::Plain, Some(DVec2::ZERO), i, off, left.unwrap_or(off.x < 0.0), k).map(|(items, b)| (items, b.centre, b.half + 1.0)).ok()?,
        (Says::Size { of, prefix, suffix, tolerance }, Some(v)) => {
            let sign = match of { SizeOf::Diameter => "Ø", SizeOf::Radius => "R", _ => "" };
            let fits = matches!(of, SizeOf::Diameter | SizeOf::Distance);
            let (mut items, half) = sheet::size_text(spec, sign, v, *of == SizeOf::Angle, fits, prefix, suffix, tolerance, off).ok()?;
            let line = |a: DVec2, b: DVec2| Item::Line { pts: vec![a, b], pen: Pen::Thin };
            let arrow = |tip: DVec2, from: DVec2| {
                let d = (from - tip).normalize_or(DVec2::X);
                Item::Fill { pts: vec![tip, tip + d * 3.0 + d.perp() * 0.5, tip + d * 3.0 - d.perp() * 0.5] }
            };
            if let Some([a, b]) = p.span {
                let dir = (b - a).normalize_or_zero();
                let shift = offset - dir * offset.dot(dir);
                if let [Some(a), Some(b), Some(x), Some(y)] = [a, b, a + shift, b + shift].map(px) {
                    let [a, b, x, y] = [a, b, x, y].map(mm);
                    // the line goes along with its words, as far as they went from the part
                    let (out, dir) = ((x - a).normalize_or_zero(), (y - x).normalize_or_zero());
                    let far = out.perp_dot(dir);
                    let out = if far.abs() > 0.1 { out * (DVec2::new(by.x, -by.y) / scale).perp_dot(dir) / far } else { DVec2::ZERO };
                    let [x, y] = [x + out, y + out];
                    items.extend([line(a, x), line(b, y), arrow(x, y), arrow(y, x)]);
                    // the line, left open where the words are, and on to them where they are beside it
                    let ends = [x, y].into_iter().filter_map(|e| entry(e, off, half).map(|q| line(e, q)));
                    let beside = (off - x).dot(y - x) < 0.0 || (off - x).dot(y - x) > (y - x).length_squared();
                    if beside { items.push(line(x, y)) }
                    items.extend(ends);
                }
            } else {
                for t in p.tips.iter().filter_map(|t| px(*t)).map(mm) {
                    if let Some(q) = entry(t, off, half) {
                        items.extend([line(t, q), arrow(t, q)]);
                    }
                }
            }
            (items, off, half)
        }
        _ => return None,
    };
    Some(Label { items, tip, centre, half, moved: by, left: left.unwrap_or(off.x < 0.0) })
}

/// Writes annotations into a picture made by `cam` of `traced`: those of the design, or only
/// those of these numbers, on the bodies where `pose` has them. One on a body that is not shown
/// is left out, and one between two that are no longer to each other as they were: its figure
/// would not be true. How many there are in it.
pub fn annotate(img: &mut Image, traced: &construct_render::Scene, cam: &Camera, scene: &Scene, doc: &Document, shows: Option<&[u32]>, pose: &Pose, ink: Ink) -> usize {
    let size = DVec2::new(img.width as f64, img.height as f64);
    let scale = size.y / TALL;
    let px = |p: DVec3| cam.project(p.as_vec3(), img.width, img.height).map(|q| q.as_dvec2());
    let spec = Spec { unit: doc.units.symbol().into(), ..Default::default() };
    let mut pen = Pencil::new();
    let mut all = vec![];
    for (i, (c, p)) in doc.callouts.iter().zip(&scene.callouts).enumerate() {
        let Ok(p) = p else { continue };
        let bodies: Vec<_> = c.on.iter().map(|s| s.on.body()).collect();
        let seen = |b| pose.shown.get(&b).copied().or(scene.body(b).map(|x| x.visible)).unwrap_or(false);
        let place = |b| pose.places.get(&b).copied().unwrap_or(DAffine3::IDENTITY);
        let Some(to) = bodies.first().map(|b| place(*b)) else { continue };
        if shows.is_some_and(|s| !s.contains(&c.id)) || !bodies.iter().all(|b| seen(*b) && place(*b).abs_diff_eq(to, 1e-9)) {
            continue;
        }
        let at = |v: &DVec3| to.transform_point3(*v);
        let p = Placed { tips: p.tips.iter().map(at).collect(), out: to.transform_vector3(p.out), value: p.value, span: p.span.map(|s| s.map(|v| at(&v))) };
        all.push((i, c, p, to.transform_vector3(c.offset)));
    }
    let mut n = 0;
    for ((_, _, p, _), l) in all.iter().zip(lay(&all, None, &spec, scale, [DVec2::ZERO, size], true, &px)) {
        let Some(l) = l else { continue };
        let far = p.tips.iter().all(|t| traced.covers(cam, t.as_vec3()));
        pen.write(&l, if far { ink.faint } else { ink.line }, ink.under, scale);
        n += 1;
    }
    pen.onto(img);
    n
}

/// Shapes with the app's letters, for a picture.
struct Pencil {
    fonts: epaint::Fonts,
    shapes: Vec<Shape>,
}

impl Pencil {
    fn new() -> Pencil {
        Pencil { fonts: epaint::Fonts::new(Default::default(), epaint::text::FontDefinitions::default()), shapes: vec![] }
    }

    fn write(&mut self, l: &Label, ink: Color32, under: Color32, k: f64) {
        let to = |q: DVec2| pos2((l.tip.x + q.x * k) as f32, (l.tip.y - q.y * k) as f32);
        // the lines have a rim: what is behind them may be as light or dark as they are
        for (more, colour) in [((0.5 * k) as f32, under), (0.0, ink)] {
            for it in &l.items {
                let Item::Line { pts, pen } = it else { continue };
                let wide = ((pen.width(Standard::Plain) * k) as f32).max(1.0) + more;
                self.shapes.push(Shape::line(pts.iter().map(|p| to(*p)).collect(), Stroke::new(wide, colour)));
            }
            if more > 0.0 {
                self.shapes.push(Shape::rect_filled(epaint::Rect::from_two_pos(to(l.centre - l.half), to(l.centre + l.half)), 2.0, under));
            }
        }
        for it in &l.items {
            match it {
                Item::Fill { pts } => self.shapes.push(Shape::convex_polygon(pts.iter().map(|p| to(*p)).collect(), ink, Stroke::NONE)),
                Item::Text { at, height, text, anchor, turn } => {
                    let size = (height * k) as f32;
                    let g = self.fonts.with_pixels_per_point(1.0).layout_no_wrap(text.clone(), FontId::proportional(size), ink);
                    let left = match anchor {
                        Anchor::Start => 0.0,
                        Anchor::Middle => -g.size().x / 2.0,
                        Anchor::End => -g.size().x,
                    };
                    // (as the app has them: on their line, not on the lowest of their tails)
                    let corner = vec2(left, size * 0.24 - g.size().y);
                    let turn = epaint::emath::Rot2::from_angle(-*turn as f32);
                    self.shapes.push(epaint::TextShape::new(to(*at) + turn * corner, g, ink).with_angle(turn.angle()).into());
                }
                Item::Line { .. } | Item::Image { .. } => {}
            }
        }
    }

    /// Fills all of it into the picture, as a graphics card would.
    fn onto(self, img: &mut Image) {
        let atlas: &TextureAtlas = self.fonts.texture_atlas();
        let (letters, discs) = (self.fonts.image(), atlas.prepared_discs());
        let all = epaint::Rect::from_min_size(Pos2::ZERO, vec2(img.width as f32, img.height as f32));
        let shapes = self.shapes.into_iter().map(|shape| epaint::ClippedShape::new(all, shape)).collect();
        for p in epaint::Tessellator::new(1.0, Default::default(), letters.resolution(), discs).tessellate_shapes(shapes) {
            if let epaint::Primitive::Mesh(m) = p.primitive {
                m.indices.chunks_exact(3).for_each(|t| fill(img, [0, 1, 2].map(|i| &m.vertices[t[i] as usize]), &letters));
            }
        }
    }
}

/// One triangle: each pixel whose middle is in it, once where two of them share an edge.
fn fill(img: &mut Image, v: [&epaint::Vertex; 3], letters: &epaint::ColorImage) {
    let area = |a: Pos2, b: Pos2, c: Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let whole = area(v[0].pos, v[1].pos, v[2].pos);
    if whole == 0.0 || !whole.is_finite() {
        return;
    }
    let v = if whole < 0.0 { [v[0], v[2], v[1]] } else { v };
    let whole = whole.abs();
    let q = v.map(|v| v.pos);
    // of an edge itself only one side has the pixels
    let own = [(1, 2), (2, 0), (0, 1)].map(|(a, b)| { let d = q[b] - q[a]; d.y < 0.0 || (d.y == 0.0 && d.x > 0.0) });
    let range = |f: fn(&Pos2) -> f32, most: usize| {
        let (lo, hi) = q.iter().map(f).fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
        ((lo - 0.5).ceil().max(0.0) as usize)..(((hi - 0.5).floor() + 1.0).clamp(0.0, most as f32) as usize)
    };
    let columns = range(|p| p.x, img.width);
    for y in range(|p| p.y, img.height) {
        for x in columns.clone() {
            let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let w = [area(q[1], q[2], p), area(q[2], q[0], p), area(q[0], q[1], p)];
            if (0..3).any(|i| w[i] < 0.0 || (w[i] == 0.0 && !own[i])) {
                continue;
            }
            let w = w.map(|w| w / whole);
            let mix = |f: &dyn Fn(&epaint::Vertex) -> f32| (0..3).map(|i| f(v[i]) * w[i]).sum::<f32>();
            let cover = letter(letters, mix(&|v| v.uv.x), mix(&|v| v.uv.y));
            let over: [f32; 4] = std::array::from_fn(|c| mix(&|v| f32::from(v.color.to_array()[c])) * cover[c]);
            let to = &mut img.rgba[(y * img.width + x) * 4..][..4];
            for c in 0..4 {
                to[c] = (over[c] + f32::from(to[c]) * (1.0 - over[3] / 255.0) + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// The letters' picture between its pixels, 0 to 1.
fn letter(of: &epaint::ColorImage, u: f32, v: f32) -> [f32; 4] {
    let [w, h] = of.resolution();
    let (x, y) = ((u * w as f32 - 0.5).max(0.0), (v * h as f32 - 0.5).max(0.0));
    let (i, j) = (x as usize, y as usize);
    let (s, t) = (x - i as f32, y - j as f32);
    let at = |i: usize, j: usize| of.pixels()[j.min(h - 1) * w + i.min(w - 1)].to_array().map(f32::from);
    let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
    std::array::from_fn(|k| ((a[k] * (1.0 - s) + b[k] * s) * (1.0 - t) + (c[k] * (1.0 - s) + d[k] * s) * t) / 255.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two triangles of half a colour make a square of it: each pixel is filled once, also along
    /// the edge they share and whichever way round they are.
    #[test]
    fn a_square_is_filled_once() {
        let white = epaint::ColorImage::filled([1, 1], Color32::WHITE);
        let v = |x: f32, y: f32| epaint::Vertex { pos: pos2(x, y), uv: pos2(0.0, 0.0), color: Color32::from_rgba_premultiplied(100, 0, 0, 128) };
        let (a, b, c, d) = (v(2.0, 2.0), v(8.0, 2.0), v(8.0, 8.0), v(2.0, 8.0));
        for second in [[&a, &c, &d], [&a, &d, &c]] {
            let mut img = Image { width: 10, height: 10, rgba: [0, 200, 0, 255].repeat(100) };
            fill(&mut img, [&a, &b, &c], &white);
            fill(&mut img, second, &white);
            for y in 0..10 {
                for x in 0..10 {
                    let within = (2..8).contains(&x) && (2..8).contains(&y);
                    // by hand: 200 * (1 - 128 / 255) = 99.6
                    assert_eq!(img.pixel(x, y), if within { [100, 100, 0, 255] } else { [0, 200, 0, 255] }, "{x} {y}");
                }
            }
        }
    }

    /// Two over each other by 2 go 1 each, the short way; one that is held stays; many at one
    /// place all find room, and what is clear stays where it is.
    #[test]
    fn words_keep_apart() {
        let apart = |all: &[(DVec2, DVec2)], held| super::apart(all, held, &vec![[DVec2::NEG_INFINITY, DVec2::INFINITY]; all.len()], &vec![None; all.len()]);
        let b = |x: f64, y: f64| (DVec2::new(x, y), DVec2::new(10.0, 3.0));
        let near = |a: &[DVec2], b: &[[f64; 2]]| assert!(a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.distance((*b).into()) < 0.02), "{a:?} {b:?}");
        near(&apart(&[b(0.0, 0.0), b(5.0, 4.0), b(50.0, 0.0)], None), &[[0.0, -1.0], [0.0, 1.0], [0.0, 0.0]]);
        near(&apart(&[b(0.0, 0.0), b(5.0, 4.0)], Some(0)), &[[0.0, 0.0], [0.0, 2.0]]);
        near(&apart(&[b(0.0, 0.0), b(19.0, 1.0)], None), &[[-0.5, 0.0], [0.5, 0.0]]);
        assert!(apart(&[], None).is_empty());
        // at a wall one stays and the other goes the whole way; between two walls that are too
        // near both stay in, though they meet; and one that begins outside comes in
        let to = |all: &[(DVec2, DVec2)], lo: [f64; 2], hi: [f64; 2]| super::apart(all, None, &vec![[lo.into(), hi.into()]; all.len()], &vec![None; all.len()]);
        near(&to(&[b(0.0, 0.0), b(5.0, 4.0)], [-99.0, 0.0], [99.0, 99.0]), &[[0.0, 0.0], [0.0, 2.0]]);
        near(&to(&[b(0.0, 0.0), b(5.0, 4.0)], [-99.0, 0.0], [99.0, 5.0]), &[[0.0, 0.0], [0.0, 1.0]]);
        near(&to(&[b(-30.0, 7.0)], [-20.0, -5.0], [20.0, 5.0]), &[[10.0, -2.0]]);
        // one held in at 20 would lie on its place at 15, 1 large, half its height and 1 below the
        // middle of that: up is nearest, down where there is no room above, and nowhere if there is none
        let beside = |lo: f64, hi: f64| super::apart(&[b(40.0, 1.0)], None, &[[DVec2::new(-20.0, lo), DVec2::new(20.0, hi)]], &[Some((DVec2::new(15.0, 0.0), DVec2::ONE))]);
        near(&beside(-50.0, 50.0), &[[-20.0, 3.0]]);
        near(&beside(-50.0, 2.0), &[[-20.0, -5.0]]);
        near(&beside(0.0, 2.0), &[[-36.0, 0.0]]);
        near(&super::apart(&[b(40.0, 1.0)], None, &[[DVec2::new(12.0, 0.0), DVec2::new(20.0, 2.0)]], &[Some((DVec2::new(15.0, 0.0), DVec2::ONE))]), &[[-20.0, 0.0]]);
        for n in [2, 7, 40] {
            let all: Vec<_> = (0..n).map(|i| b(f64::from(i % 3), f64::from(i % 5) * 0.5)).collect();
            let by = apart(&all, None);
            for i in 0..all.len() {
                for j in i + 1..all.len() {
                    let d = (all[j].0 + by[j] - all[i].0 - by[i]).abs();
                    assert!(d.x > 19.99 || d.y > 5.99, "{n}: {i} {j} {d}");
                }
            }
        }
        // a little further on the view they are only a little elsewhere
        let at = |t: f64| apart(&[b(t, 0.0), b(5.0, 4.0), b(8.0, -3.0)], None);
        for k in 0..100 {
            let (p, q) = (at(f64::from(k) * 0.02), at(f64::from(k + 1) * 0.02));
            assert!(p.iter().zip(&q).all(|(p, q)| p.distance(*q) < 0.1), "{k}: {p:?} {q:?}");
        }
    }

    /// In a picture what points at something in it is whole in it, however far off it was put; in
    /// the view it is only not pushed out.
    #[test]
    fn words_stay_in_the_picture() {
        use construct_drawing::AnnotationKind;
        let what = |i: usize| Callout { id: i as u32 + 1, on: vec![], says: Says::Symbol(AnnotationKind::Note { text: format!("DEBURR {i}") }), offset: DVec3::ZERO };
        let all: Vec<_> = (0..4).map(what).collect();
        // two at one place on the upper edge, one far to the left, one that points out of it
        let set = [([100.0, 60.0], [0.0, -60.0]), ([100.0, 60.0], [0.0, -60.0]), ([50.0, 100.0], [-300.0, 0.0]), ([-40.0, 100.0], [-30.0, 0.0])];
        let set: Vec<_> = all.iter().zip(set).enumerate().map(|(i, (c, (at, off)))| (i, c, Placed { tips: vec![DVec3::new(at[0], at[1], 0.0)], out: DVec3::Z, value: None, span: None }, DVec3::new(off[0], off[1], 0.0))).collect();
        let size = DVec2::new(400.0, 200.0);
        let see = |keep| -> Vec<(DVec2, DVec2)> {
            let l = lay(&set, None, &Spec::default(), 2.0, [DVec2::ZERO, size], keep, &|p| Some(DVec2::new(p.x, p.y)));
            l.iter().flatten().map(|l| (l.tip + DVec2::new(l.centre.x, -l.centre.y) * 2.0, l.half * 2.0)).collect()
        };
        let inside = |(c, h): (DVec2, DVec2)| (c - h).cmpge(DVec2::splat(-0.01)).all() && (c + h).cmple(size + 0.01).all();
        let kept = see(true);
        assert_eq!(kept.iter().map(|b| inside(*b)).collect::<Vec<_>>(), [true, true, true, false], "{kept:?}");
        let clear = |a: (DVec2, DVec2), b: (DVec2, DVec2)| (a.0 - b.0).abs().cmpge(a.1 + b.1).any();
        assert!(clear(kept[0], kept[1]), "{kept:?}");
        let view = see(false);
        assert!(!inside(view[2]) && view[2].0.x < -200.0 && clear(view[0], view[1]));
        // (they begin 4.5 over the edge: neither goes further out)
        assert!(view[..2].iter().all(|b| b.0.y > -4.6), "{view:?}");
    }

    /// Words that are pushed past what they point at are where they were reckoned to be: they do
    /// not turn over to the other side of their leader, onto what they were to keep clear of.
    #[test]
    fn words_go_past_what_they_point_at() {
        use construct_drawing::{AnnotationKind, Characteristic};
        let frame = AnnotationKind::FeatureControl { characteristic: Characteristic::Position, tolerance: "0.75".into(), diameter: false, condition: None, datums: ["A", "B", "C"].map(String::from).to_vec() };
        let c = Callout { id: 1, on: vec![], says: Says::Symbol(frame), offset: DVec3::ZERO };
        // it points at a place near the right edge, and was put beside it to the right, or a little left
        for (x, off) in [(380.0, 15.0), (380.0, -5.0), (300.0, 60.0), (20.0, -15.0), (20.0, 5.0), (200.0, 20.0)] {
            let p = Placed { tips: vec![DVec3::new(x, 100.0, 0.0)], out: DVec3::Z, value: None, span: None };
            // (the last two stand where it would turn over to)
            let set: Vec<_> = [off, off, 110.0 - x, 290.0 - x].into_iter().enumerate().map(|(i, off)| (i, &c, p.clone(), DVec3::new(off, -40.0, 0.0))).collect();
            let l: Vec<_> = lay(&set, None, &Spec::default(), 2.0, [DVec2::ZERO, DVec2::new(400.0, 200.0)], true, &|p| Some(DVec2::new(p.x, p.y))).into_iter().flatten().map(|l| (l.tip + DVec2::new(l.centre.x, -l.centre.y) * 2.0, l.half * 2.0)).collect();
            for i in 0..4 {
                assert!((l[i].0 - l[i].1).cmpge(DVec2::splat(-0.01)).all() && (l[i].0 + l[i].1).cmple(DVec2::new(400.01, 200.01)).all(), "{x} {off}: {l:?}");
                assert!((0..i).all(|j| (l[i].0 - l[j].0).abs().cmpge(l[i].1 + l[j].1).any()), "{x} {off}: {l:?}");
            }
        }
    }

    /// As drawn, words held in at an edge leave free the tip of their own arrow.
    #[test]
    fn words_leave_their_arrow_free() {
        use construct_drawing::AnnotationKind;
        let c = Callout { id: 1, on: vec![], says: Says::Symbol(AnnotationKind::Note { text: "DEBURR ALL EDGES".into() }), offset: DVec3::ZERO };
        let size = DVec2::new(400.0, 200.0);
        for (tip, off) in [([390.0, 100.0], [30.0, 0.0]), ([10.0, 100.0], [-30.0, 3.0]), ([200.0, 5.0], [10.0, -20.0]), ([395.0, 195.0], [20.0, 20.0])] {
            let p = Placed { tips: vec![DVec3::new(tip[0], tip[1], 0.0)], out: DVec3::Z, value: None, span: None };
            let set = [(0, &c, p, DVec3::new(off[0], off[1], 0.0))];
            let l = lay(&set, None, &Spec::default(), 2.0, [DVec2::ZERO, size], true, &|p| Some(DVec2::new(p.x, p.y))).remove(0).unwrap();
            // the words themselves, from what is written
            let (mut lo, mut hi) = (DVec2::MAX, DVec2::MIN);
            for i in &l.items {
                if let Item::Text { at, height, text, .. } = i {
                    let w = text.chars().count() as f64 * height * 0.6;
                    for q in [*at, *at + DVec2::new(w, *height)] {
                        let q = l.tip + DVec2::new(q.x, -q.y) * 2.0;
                        (lo, hi) = (lo.min(q), hi.max(q));
                    }
                }
            }
            assert!(lo.cmpge(DVec2::ZERO).all() && hi.cmple(size).all(), "{tip:?}: {lo} {hi}");
            assert!(l.tip.cmplt(lo).any() || l.tip.cmpgt(hi).any(), "{tip:?}: {lo} {hi}");
        }
    }

    #[test]
    fn a_dark_picture_gets_light_ink() {
        let img = |c: u8| Image { width: 50, height: 50, rgba: [c, c, c, 255].repeat(2500) };
        assert!(Ink::of(&img(30)) == Ink::LIGHT && Ink::of(&img(200)) == Ink::DARK);
    }
}
