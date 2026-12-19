//! A picture for the title block: an 8-bit RGB PNG, small enough to travel in the design.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The most pixels a logo keeps, about 300 dpi in its cell.
const MOST: (u32, u32) = (600, 300);
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Saved as base64. One that does not decode comes back empty and is not drawn.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Logo {
    png: Arc<[u8]>,
    size: (u32, u32),
}

impl std::fmt::Debug for Logo {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Logo({}×{}, {} bytes)", self.size.0, self.size.1, self.png.len())
    }
}

impl From<Logo> for String {
    fn from(l: Logo) -> String {
        l.base64()
    }
}

impl From<String> for Logo {
    fn from(s: String) -> Logo {
        let read = || {
            let png = unbase64(&s)?;
            let (w, h, _) = decode(&png).ok()?;
            // as `from_png` writes them, which the PDF counts on
            (w <= MOST.0 && h <= MOST.1 && png.get(24..29)? == [8, 2, 0, 0, 0]).then(|| Logo { png: png.into(), size: (w, h) })
        };
        read().unwrap_or(Logo { png: Arc::new([]), size: (0, 0) })
    }
}

/// Width, height and RGB pixels, over white where it is see-through.
fn decode(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let bad = |e: png::DecodingError| format!("not a PNG that can be read: {e}");
    let mut d = png::Decoder::new(std::io::Cursor::new(png));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().map_err(bad)?;
    let (w, h) = (r.info().width, r.info().height);
    if w > 10_000 || h > 10_000 {
        return Err(format!("{w} × {h} pixels is too large for a logo"));
    }
    let mut buf = vec![0; r.output_buffer_size().ok_or("the picture is too large")?];
    let info = r.next_frame(&mut buf).map_err(bad)?;
    buf.truncate(info.buffer_size());
    let over = |v: u8, a: u8| ((u32::from(v) * u32::from(a) + 255 * (255 - u32::from(a)) + 127) / 255) as u8;
    let rgb = match info.color_type {
        png::ColorType::Rgb => buf,
        png::ColorType::Rgba => buf.chunks_exact(4).flat_map(|p| [over(p[0], p[3]), over(p[1], p[3]), over(p[2], p[3])]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|v| [*v; 3]).collect(),
        png::ColorType::GrayscaleAlpha => buf.chunks_exact(2).flat_map(|p| [over(p[0], p[1]); 3]).collect(),
        png::ColorType::Indexed => return Err("a PNG palette could not be read".into()),
    };
    Ok((w, h, rgb))
}

impl Logo {
    /// Reads any PNG, made smaller when it has more pixels than a title block shows.
    pub fn from_png(bytes: &[u8]) -> Result<Logo, String> {
        let (w, h, rgb) = decode(bytes)?;
        let k = (f64::from(MOST.0) / f64::from(w)).min(f64::from(MOST.1) / f64::from(h)).min(1.0);
        let size = |n: u32, most: u32| ((f64::from(n) * k).round() as u32).clamp(1, most);
        let (nw, nh) = (size(w, MOST.0), size(h, MOST.1));
        let small = if (nw, nh) == (w, h) {
            rgb
        } else {
            // each new pixel is the mean of those it covers
            let span = |i: u32, n: u32, of: u32| {
                let a = (u64::from(i) * u64::from(of) / u64::from(n)) as usize;
                let b = (u64::from(i + 1) * u64::from(of)).div_ceil(u64::from(n)) as usize;
                a..b.max(a + 1)
            };
            let mut out = Vec::with_capacity((nw * nh * 3) as usize);
            for y in 0..nh {
                for x in 0..nw {
                    let (mut sum, mut n) = ([0u64; 3], 0);
                    for sy in span(y, nh, h) {
                        for sx in span(x, nw, w) {
                            let i = (sy * w as usize + sx) * 3;
                            (0..3).for_each(|c| sum[c] += u64::from(rgb[i + c]));
                            n += 1;
                        }
                    }
                    out.extend(sum.map(|s| ((s + n / 2) / n) as u8));
                }
            }
            out
        };
        let mut png = Vec::new();
        let mut e = png::Encoder::new(&mut png, nw, nh);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().and_then(|mut w| w.write_image_data(&small)).map_err(|e| e.to_string())?;
        Ok(Logo { png: png.into(), size: (nw, nh) })
    }

    pub fn is_empty(&self) -> bool {
        self.png.is_empty()
    }

    /// Pixels across and down.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn png(&self) -> &[u8] {
        &self.png
    }

    pub fn rgb(&self) -> Vec<u8> {
        decode(&self.png).map(|d| d.2).unwrap_or_default()
    }

    /// The compressed rows of the PNG, which a PDF can hold as they are.
    pub(crate) fn rows(&self) -> Vec<u8> {
        let (mut out, mut at) = (Vec::new(), 8);
        while let Some(head) = self.png.get(at..at + 8) {
            let n = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            if &head[4..] == b"IDAT" {
                out.extend_from_slice(self.png.get(at + 8..at + 8 + n).unwrap_or_default());
            }
            at += n + 12;
        }
        out
    }

    pub fn base64(&self) -> String {
        let mut o = String::with_capacity(self.png.len().div_ceil(3) * 4);
        for c in self.png.chunks(3) {
            let v = c.iter().fold(0u32, |v, b| v << 8 | u32::from(*b)) << (8 * (3 - c.len()));
            for i in 0..4 {
                o.push(if i <= c.len() { DIGITS[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
            }
        }
        o
    }
}

fn unbase64(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut v, mut bits) = (0u32, 0);
    for b in s.bytes() {
        v = (v << 6 | DIGITS.iter().position(|d| *d == b)? as u32) & 0xffff;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((v >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn picture(w: u32, h: u32, color: png::ColorType, px: impl Fn(u32, u32) -> Vec<u8>) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(color);
        e.set_depth(png::BitDepth::Eight);
        let data: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| px(x, y)).collect();
        e.write_header().unwrap().write_image_data(&data).unwrap();
        out
    }

    #[test]
    fn logos_are_read_made_smaller_and_saved() {
        // see-through turns white, half see-through half white
        let l = Logo::from_png(&picture(3, 1, png::ColorType::Rgba, |x, _| [vec![255, 0, 0, 255], vec![0, 0, 0, 0], vec![0, 0, 0, 128]][x as usize].clone())).unwrap();
        assert_eq!((l.size(), l.rgb()), ((3, 1), vec![255, 0, 0, 255, 255, 255, 127, 127, 127]));
        let g = Logo::from_png(&picture(2, 2, png::ColorType::Grayscale, |x, y| vec![(x + 2 * y) as u8 * 80])).unwrap();
        assert_eq!(g.rgb(), [0, 80, 160, 240].iter().flat_map(|v| [*v; 3]).collect::<Vec<u8>>());
        // twice as large as is kept, in two colours: halved, and the edge stays where it was
        let big = Logo::from_png(&picture(1200, 400, png::ColorType::Rgb, |x, _| if x < 600 { vec![200, 10, 0] } else { vec![0, 0, 90] })).unwrap();
        assert_eq!(big.size(), (600, 200));
        let rgb = big.rgb();
        assert!(rgb.chunks(3).enumerate().all(|(i, p)| p == if i % 600 < 300 { [200, 10, 0] } else { [0, 0, 90] }));
        for l in [l, g, big] {
            let s = serde_json::to_string(&l).unwrap();
            assert_eq!(serde_json::from_str::<Logo>(&s).unwrap(), l);
        }
        assert!(Logo::from_png(b"not a picture").is_err());
        // a damaged one is not drawn, and does not stop the design opening
        for s in ["\"\"", "\"AAAA\"", "\"?!\""] {
            assert!(serde_json::from_str::<Logo>(s).unwrap().is_empty());
        }
        assert_eq!(unbase64("TWFu").unwrap(), b"Man");
        assert_eq!(unbase64("TWE=").unwrap(), b"Ma");
    }
}
