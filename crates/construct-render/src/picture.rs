//! Pictures laid on surfaces: read from PNG or JPEG, and where on a surface each point of one is.

use glam::{Vec2, Vec3, Vec4};
use std::sync::Arc;

/// The largest file a picture is read from, and the most pixels it may have.
pub const MOST_BYTES: usize = 32 * 1024 * 1024;
pub const MOST_PIXELS: usize = 50_000_000;
/// The longer side a picture is made smaller to.
const KEPT: usize = 2048;

/// sRGB pixels with straight alpha, from the top left.
#[derive(Clone, PartialEq)]
pub struct Picture {
    size: [usize; 2],
    rgba: Vec<[u8; 4]>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Picture({}×{})", self.size[0], self.size[1])
    }
}

fn fits(w: usize, h: usize) -> Result<(), String> {
    match w.checked_mul(h) {
        Some(1..=MOST_PIXELS) => Ok(()),
        _ => Err(format!("a picture of {w} × {h} pixels; {} million are the most", MOST_PIXELS / 1_000_000)),
    }
}

fn read_png(bytes: &[u8]) -> Result<(usize, usize, Vec<[u8; 4]>), String> {
    let bad = |e: png::DecodingError| format!("not a PNG that can be read: {e}");
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().map_err(bad)?;
    let (w, h) = (r.info().width as usize, r.info().height as usize);
    fits(w, h)?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("the picture is too large")?];
    let info = r.next_frame(&mut buf).map_err(bad)?;
    buf.truncate(info.buffer_size());
    let px = match info.color_type {
        png::ColorType::Rgb => buf.chunks_exact(3).map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Rgba => buf.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect(),
        png::ColorType::Grayscale => buf.iter().map(|v| [*v, *v, *v, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return Err("a PNG palette could not be read".into()),
    };
    Ok((w, h, px))
}

fn read_jpeg(bytes: &[u8]) -> Result<(usize, usize, Vec<[u8; 4]>), String> {
    use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
    let bad = |e| format!("not a JPEG that can be read: {e}");
    let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB));
    d.decode_headers().map_err(bad)?;
    let i = d.info().ok_or("the JPEG says no size")?;
    let (w, h) = (usize::from(i.width), usize::from(i.height));
    fits(w, h)?;
    let px: Vec<[u8; 4]> = d.decode().map_err(bad)?.chunks_exact(3).map(|p| [p[0], p[1], p[2], 255]).collect();
    if px.len() != w * h {
        return Err("the JPEG has fewer pixels than it says".into());
    }
    Ok((w, h, px))
}

fn linear([r, g, b, a]: [u8; 4]) -> Vec4 {
    let a = f32::from(a) / 255.0;
    // with the colour weighed by how solid it is, so nothing unseen bleeds in at an edge
    (Vec3::new(r.into(), g.into(), b.into()) / 255.0).powf(2.2).extend(1.0) * a
}

impl Picture {
    /// A PNG or a JPEG, told apart by how it begins, made smaller when it is large.
    pub fn read(bytes: &[u8]) -> Result<Picture, String> {
        if bytes.len() > MOST_BYTES {
            return Err(format!("a picture of {} MB; {} are the most", bytes.len() >> 20, MOST_BYTES >> 20));
        }
        let (w, h, px) = if bytes.starts_with(b"\x89PNG") {
            read_png(bytes)?
        } else if bytes.starts_with(&[0xff, 0xd8]) {
            read_jpeg(bytes)?
        } else {
            return Err("a picture has to be a PNG or a JPEG".into());
        };
        Ok(Picture { size: [w, h], rgba: px }.at_most(KEPT))
    }

    /// Made smaller to so many pixels on its longer side, each new one the mean of those it covers.
    pub fn at_most(self, side: usize) -> Picture {
        let [w, h] = self.size;
        if w.max(h) <= side {
            return self;
        }
        let less = |n: usize| ((n * side + w.max(h) / 2) / w.max(h)).max(1);
        self.sized(less(w), less(h))
    }

    /// Half as wide and high, or one pixel.
    pub(crate) fn halved(&self) -> Picture {
        self.sized((self.size[0] / 2).max(1), (self.size[1] / 2).max(1))
    }

    fn sized(&self, nw: usize, nh: usize) -> Picture {
        let [w, h] = self.size;
        let span = |i: usize, n: usize, of: usize| i * of / n..((i + 1) * of).div_ceil(n);
        let mut rgba = Vec::with_capacity(nw * nh);
        for y in 0..nh {
            for x in 0..nw {
                let (mut sum, mut n) = ([0u64; 4], 0);
                for sy in span(y, nh, h) {
                    for p in &self.rgba[sy * w..][span(x, nw, w)] {
                        let a = u64::from(p[3]);
                        (0..3).for_each(|c| sum[c] += u64::from(p[c]) * a);
                        sum[3] += a;
                        n += 1;
                    }
                }
                let a = sum[3].max(1);
                rgba.push([0, 1, 2, 3].map(|c| if c < 3 { ((sum[c] + a / 2) / a) as u8 } else { ((sum[3] + n / 2) / n) as u8 }));
            }
        }
        Picture { size: [nw, nh], rgba }
    }

    /// Pixels across and down.
    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    pub(crate) fn pixels(&self) -> &[[u8; 4]] {
        &self.rgba
    }

    /// The linear colour, times how solid it is, `at` from the top left (0) to the bottom
    /// right (1), between the four nearest pixels.
    fn sample(&self, at: Vec2, again: bool) -> Vec4 {
        let q = at * Vec2::new(self.size[0] as f32, self.size[1] as f32) - 0.5;
        let (i, f) = (q.floor(), q - q.floor());
        let px = |dx: f32, dy: f32| {
            // over an edge: the picture again, or its last pixel
            let on = |v: f32, n: usize| if again { (v as i64).rem_euclid(n as i64) as usize } else { (v.max(0.0) as usize).min(n - 1) };
            linear(self.rgba[on(i.y + dy, self.size[1]) * self.size[0] + on(i.x + dx, self.size[0])])
        };
        px(0.0, 0.0).lerp(px(1.0, 0.0), f.x).lerp(px(0.0, 1.0).lerp(px(1.0, 1.0), f.x), f.y)
    }
}

/// A surface unrolled: flat, or round an axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// Where the unrolled surface has its 0, or the axis level with it.
    pub origin: Vec3,
    /// To the right and up as seen from outside, at 0.
    pub across: Vec3,
    pub up: Vec3,
    /// From the origin to the surface at 0, for a round one.
    pub out: Vec3,
    /// 0 for a flat one.
    pub radius: f32,
}

/// A picture on a surface.
#[derive(Debug, Clone)]
pub struct Layer {
    pub picture: Arc<Picture>,
    pub place: Place,
    /// Its middle, across and up from the place's 0.
    pub at: Vec2,
    /// Radians it is turned to the left, seen from outside.
    pub angle: f32,
    /// Width and height.
    pub size: Vec2,
    pub opacity: f32,
}

impl Layer {
    /// Where in the picture a point of the surface is, if it is on it.
    fn within(&self, p: Vec3) -> Option<Vec2> {
        let (d, g) = (p - self.place.origin, &self.place);
        let mut q = Vec2::new(d.dot(g.across), d.dot(g.up)) - self.at;
        if g.radius > 0.0 {
            let turn = std::f32::consts::TAU * g.radius;
            q.x = d.dot(g.across).atan2(d.dot(g.out)) * g.radius - self.at.x;
            q.x -= (q.x / turn).round() * turn;
        }
        let (s, c) = self.angle.sin_cos();
        let v = Vec2::new(q.x * c + q.y * s, q.x * s - q.y * c) / self.size + 0.5;
        (v.min_element() >= 0.0 && v.max_element() <= 1.0).then_some(v)
    }

    /// The linear colour at a point, times how solid it is there.
    pub(crate) fn colour(&self, p: Vec3) -> Vec4 {
        self.within(p).map_or(Vec4::ZERO, |v| self.picture.sample(v, false) * self.opacity)
    }

    /// As the shader has it; the last holds where its pixels are, and its size.
    pub(crate) fn packed(&self, [first, smaller]: [u32; 2]) -> [[u32; 4]; 6] {
        let g = &self.place;
        let (s, c) = self.angle.sin_cos();
        let f = |v: Vec3, w: f32| v.extend(w).to_array().map(f32::to_bits);
        let [w, h] = self.picture.size.map(|n| n as u32);
        [f(g.origin, g.radius), f(g.across, self.at.x), f(g.up, self.at.y), f(g.out, self.opacity), [c / self.size.x, s / self.size.x, s / self.size.y, c / self.size.y].map(f32::to_bits), [first, w, h, smaller]]
    }
}

/// A picture again and again all over a body, from the six sides of the world's box, mixed
/// where a surface turns from one to another. One has its lower left corner at the origin.
#[derive(Debug, Clone)]
pub struct Cover {
    pub picture: Arc<Picture>,
    /// Width and height of one.
    pub size: Vec2,
    /// Radians it is turned to the left, seen from outside.
    pub angle: f32,
}

impl Cover {
    /// How much of each side there is on a surface facing `n`.
    fn shares(n: Vec3) -> Vec3 {
        let w = n.abs().powf(8.0);
        w / w.element_sum()
    }

    /// The linear colour at a point of a surface facing `n`, times how solid it is.
    pub(crate) fn colour(&self, p: Vec3, n: Vec3) -> Vec4 {
        let (s, c) = self.angle.sin_cos();
        let one = |x: f32, y: f32| self.picture.sample(Vec2::new(x * c + y * s, x * s - y * c) / self.size, true);
        let w = Cover::shares(n);
        let side = |n: f32| if n < 0.0 { -1.0 } else { 1.0 };
        one(p.y * side(n.x), p.z) * w.x + one(-p.x * side(n.y), p.z) * w.y + one(p.x * side(n.z), p.y) * w.z
    }

    /// As the shader has it: a layer whose radius is below 0.
    pub(crate) fn packed(&self, [first, smaller]: [u32; 2]) -> [[u32; 4]; 6] {
        let (s, c) = self.angle.sin_cos();
        let [w, h] = self.picture.size.map(|n| n as u32);
        [[0, 0, 0, (-1.0f32).to_bits()], [0; 4], [0; 4], [0; 4], [c / self.size.x, s / self.size.x, s / self.size.y, c / self.size.y].map(f32::to_bits), [first, w, h, smaller]]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn picture(w: usize, h: usize, px: impl Fn(usize, usize) -> [u8; 4]) -> Picture {
        Picture { size: [w, h], rgba: (0..w * h).map(|i| px(i % w, i / w)).collect() }
    }

    fn png(w: u32, h: u32, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(data).unwrap();
        out
    }

    /// An 8 × 8 grey JPEG of one block, by hand: the block's level is 0, which is 128.
    const JPEG: &[u8] = &{
        let mut b = [1u8; 2 + 69 + 13 + 22 + 22 + 10 + 1 + 2];
        let head: [u8; 7] = [0xff, 0xd8, 0xff, 0xdb, 0, 67, 0];
        let mut i = 0;
        while i < 7 {
            b[i] = head[i];
            i += 1;
        }
        // 64 ones follow; then the size, a code of one bit for "nothing" in each table, and the scan
        let rest: [u8; 70] = [
            0xff, 0xc0, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0, 0xff, 0xc4, 0, 20, 0x00, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xc4, 0, 20, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xda, 0, 8, 1, 1, 0, 0,
            63, 0, 0x3f, 0xff, 0xd9,
        ];
        let mut i = 0;
        while i < 70 {
            b[71 + i] = rest[i];
            i += 1;
        }
        b
    };

    #[test]
    fn pictures_are_read_and_limited() {
        let p = Picture::read(&png(2, 1, &[255, 0, 0, 255, 0, 0, 255, 0])).unwrap();
        assert_eq!((p.size(), p.pixels()), ([2, 1], &[[255, 0, 0, 255], [0, 0, 255, 0]][..]));
        let j = Picture::read(JPEG).unwrap();
        assert_eq!(j.size(), [8, 8]);
        assert!(j.pixels().iter().all(|p| *p == [128, 128, 128, 255]), "{:?}", j.pixels()[0]);
        // twice as wide as is kept: halved, an unseen half not colouring the seen one
        let wide: Vec<u8> = (0..4096 * 2).flat_map(|i| if i % 2 == 0 { [200, 0, 0, 255] } else { [0, 255, 0, 0] }).collect();
        let w = Picture::read(&png(4096, 2, &wide)).unwrap();
        assert_eq!(w.size(), [2048, 1]);
        assert!(w.pixels().iter().all(|p| *p == [200, 0, 0, 128]), "{:?}", w.pixels()[0]);
        // refused by the size it says, before anything is unpacked
        let mut huge = png(1, 1, &[0; 4]);
        huge[16..24].copy_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0]);
        for bad in [huge, vec![], b"GIF89a".to_vec(), JPEG[..60].to_vec(), vec![0; MOST_BYTES + 1]] {
            assert!(Picture::read(&bad).is_err());
        }
    }

    #[test]
    fn a_cover_repeats_from_every_side() {
        // red green over blue white, 10 wide and high
        let four = Arc::new(picture(2, 2, |x, y| [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255; 4]][x + 2 * y]));
        let c = Cover { picture: four, size: Vec2::splat(10.0), angle: 0.0 };
        let [red, green, blue, white] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0; 3]].map(|v| Vec3::from(v).extend(1.0));
        let near = |c: &Cover, p: [f32; 3], n: Vec3, want: Vec4| {
            let got = c.colour(p.into(), n);
            assert!((got - want).length() < 1e-4, "{p:?} facing {n}: {got} for {want}");
        };
        // from the front right is +x, from behind -x, from the right +y; up is +z
        for (p, want) in [([2.5, 0.0, 2.5], blue), ([7.5, 0.0, 2.5], white), ([2.5, 0.0, 7.5], red), ([7.5, 0.0, 7.5], green), ([-2.5, 0.0, -2.5], green), ([102.5, 0.0, 1007.5], red)] {
            near(&c, p, -Vec3::Y, want);
        }
        near(&c, [2.5, 0.0, 2.5], Vec3::Y, white);
        near(&c, [0.0, 7.5, 7.5], Vec3::X, green);
        near(&c, [0.0, 7.5, 7.5], -Vec3::X, red);
        near(&c, [7.5, 2.5, 0.0], Vec3::Z, white);
        near(&c, [7.5, 2.5, 0.0], -Vec3::Z, blue);
        // over the edge from one to the next: half of each
        near(&c, [10.0, 0.0, 2.5], -Vec3::Y, (blue + white) / 2.0);
        // half way round a corner: half from each side
        near(&c, [2.5, 7.5, 2.5], Vec3::new(1.0, -1.0, 0.0).normalize(), (white + blue) / 2.0);
        // a quarter to the left: what was on the right is above
        near(&Cover { angle: std::f32::consts::FRAC_PI_2, ..c }, [-2.5, 0.0, 7.5], -Vec3::Y, white);
    }

    #[test]
    fn points_of_a_surface_find_their_place_in_the_picture() {
        let four = Arc::new(picture(2, 2, |x, y| [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255; 4]][x + 2 * y]));
        let flat = Place { origin: Vec3::new(10.0, 0.0, 5.0), across: Vec3::X, up: Vec3::Z, out: -Vec3::Y, radius: 0.0 };
        let l = Layer { picture: four, place: flat, at: Vec2::new(1.0, 2.0), angle: 0.0, size: Vec2::new(4.0, 2.0), opacity: 1.0 };
        // its middle is at x 11, z 7; the corners 2 to the sides and 1 up and down
        let near = |l: &Layer, p: Vec3, v: Option<[f32; 2]>| match (l.within(p), v) {
            (None, None) => {}
            (Some(a), Some(b)) => assert!((a - Vec2::from(b)).length() < 1e-5, "{p}: {a} for {b:?}"),
            (a, b) => panic!("{p}: {a:?} for {b:?}"),
        };
        near(&l, Vec3::new(9.0, 0.0, 8.0), Some([0.0, 0.0]));
        near(&l, Vec3::new(12.0, 0.0, 6.5), Some([0.75, 0.75]));
        near(&l, Vec3::new(13.1, 0.0, 7.0), None);
        near(&l, Vec3::new(11.0, 0.0, 8.1), None);
        // the middles of its pixels: red at the top left, white at the bottom right
        assert!((l.colour(Vec3::new(10.0, 0.0, 7.5)) - Vec4::new(1.0, 0.0, 0.0, 1.0)).length() < 1e-5);
        assert!((l.colour(Vec3::new(12.0, 0.0, 6.5)) - Vec4::ONE).length() < 1e-5);
        // a quarter to the left: its top now points to the left
        let t = Layer { angle: std::f32::consts::FRAC_PI_2, ..l.clone() };
        near(&t, Vec3::new(10.0, 0.0, 7.0), Some([0.5, 0.0]));
        near(&t, Vec3::new(11.0, 0.0, 9.0), Some([1.0, 0.5]));
        // round a shaft of radius 10: a quarter turn is 15.708 along it, and a picture behind
        // it goes on over the place where the angle jumps
        let round = Place { origin: Vec3::ZERO, across: Vec3::X, up: Vec3::Z, out: -Vec3::Y, radius: 10.0 };
        let r = Layer { place: round, at: Vec2::ZERO, size: Vec2::new(40.0, 2.0), ..l };
        near(&r, Vec3::new(10.0, 0.0, 0.0), Some([0.5 + 15.707_963 / 40.0, 0.5]));
        near(&r, Vec3::new(0.0, 10.0, 0.0), None);
        let b = Layer { at: Vec2::new(31.415_926, 0.0), ..r };
        near(&b, Vec3::new(0.1, 10.0, 0.0), Some([0.4975, 0.5]));
        near(&b, Vec3::new(-0.1, 10.0, 0.0), Some([0.5025, 0.5]));
    }
}
