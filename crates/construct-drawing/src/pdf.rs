//! A minimal PDF 1.4 writer for drawings: one page, vector lines, Helvetica text.

use crate::{Anchor, Item, Page, Pen};
use std::fmt::Write;

const PT: f64 = 72.0 / 25.4;

/// Escapes a string for a PDF literal; characters outside Latin-1 become '?'.
fn lit(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '(' | ')' | '\\' => {
                o.push('\\');
                o.push(c);
            }
            c if (c as u32) < 32 => o.push(' '),
            c if (c as u32) < 127 => o.push(c),
            c if (c as u32) < 256 => {
                let _ = write!(o, "\\{:03o}", c as u32);
            }
            _ => o.push('?'),
        }
    }
    o
}

/// Helvetica advance widths are not embedded; approximate a string's width for anchoring.
fn approx_width(s: &str, size: f64) -> f64 {
    s.chars().count() as f64 * size * 0.55
}

pub fn to_pdf(page: &Page) -> Vec<u8> {
    let (w, h) = (page.size.x * PT, page.size.y * PT);
    let mut pictures: Vec<&crate::Logo> = Vec::new();
    let mut c = String::new();
    c += "1 J 1 j 0 0 0 RG 0 0 0 rg\n";
    for it in &page.items {
        match it {
            Item::Line { pts, pen } if pts.len() >= 2 => {
                let dash = if *pen == Pen::Hidden { "[5.67 2.83] 0 d" } else { "[] 0 d" };
                let _ = writeln!(c, "{:.3} w {dash}", pen.width(page.standard) * PT);
                let _ = write!(c, "{:.3} {:.3} m", pts[0].x * PT, pts[0].y * PT);
                for p in &pts[1..] {
                    let _ = write!(c, " {:.3} {:.3} l", p.x * PT, p.y * PT);
                }
                c += " S\n";
            }
            Item::Fill { pts } if pts.len() >= 3 => {
                let _ = write!(c, "{:.3} {:.3} m", pts[0].x * PT, pts[0].y * PT);
                for p in &pts[1..] {
                    let _ = write!(c, " {:.3} {:.3} l", p.x * PT, p.y * PT);
                }
                c += " h f\n";
            }
            Item::Image { lo, hi, logo } => {
                let s = (*hi - *lo) * PT;
                let _ = writeln!(c, "q {:.3} 0 0 {:.3} {:.3} {:.3} cm /P{} Do Q", s.x, s.y, lo.x * PT, lo.y * PT, pictures.len());
                pictures.push(logo);
            }
            Item::Text { at, height, text, anchor, turn } => {
                let size = height * PT; // as the layout reckons widths, and as the SVG has it
                let dx = match anchor {
                    Anchor::Start => 0.0,
                    Anchor::Middle => -approx_width(text, size) / 2.0,
                    Anchor::End => -approx_width(text, size),
                };
                let (sin, cos) = turn.sin_cos();
                let (x, y) = (at.x * PT + dx * cos, at.y * PT + dx * sin);
                if *turn == 0.0 {
                    let _ = writeln!(c, "BT /F1 {size:.2} Tf {x:.3} {y:.3} Td ({}) Tj ET", lit(text));
                } else {
                    let _ = writeln!(c, "BT /F1 {size:.2} Tf {cos:.5} {sin:.5} {:.5} {cos:.5} {x:.3} {y:.3} Tm ({}) Tj ET", -sin, lit(text));
                }
            }
            _ => {}
        }
    }
    let held = if pictures.is_empty() { String::new() } else { format!(" /XObject << {}>>", (0..pictures.len()).map(|i| format!("/P{i} {} 0 R ", i + 7)).collect::<String>()) };
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w:.3} {h:.3}] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >>{held} >> >>"),
        format!("<< /Length {} >>\nstream\n{c}endstream", c.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
        "<< /Producer (Construct) /Creator (Construct) >>".to_string(),
    ];
    let mut objs: Vec<Vec<u8>> = objs.into_iter().map(String::into_bytes).collect();
    for p in pictures {
        let ((w, h), rows) = (p.size(), p.rows());
        let head = format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {w} >> /Length {} >>\nstream\n", rows.len());
        objs.push([head.as_bytes(), &rows, b"\nendstream"].concat());
    }
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1);
    for o in &offsets {
        let _ = write!(x, "{o:010} 00000 n \n");
    }
    let _ = write!(x, "trailer\n<< /Size {} /Root 1 0 R /Info 6 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1);
    out.extend_from_slice(x.as_bytes());
    out
}

/// Structural check: every xref offset points at its object, startxref points at the xref.
pub fn check(pdf: &[u8]) -> Result<(), String> {
    // byte-for-byte: non-ASCII bytes become '?' so string offsets equal file offsets
    let text: String = pdf.iter().map(|&b| if b < 128 { b as char } else { '?' }).collect();
    if !text.starts_with("%PDF-1.4") || !text.trim_end().ends_with("%%EOF") {
        return Err("missing header or trailer".into());
    }
    let sx = text.rfind("startxref\n").ok_or("no startxref")?;
    let xref: usize = text[sx + 10..].lines().next().ok_or("no xref offset")?.trim().parse().map_err(|_| "bad startxref")?;
    if !text[xref..].starts_with("xref") {
        return Err("startxref does not point at the xref table".into());
    }
    for (i, line) in text[xref..].lines().skip(3).take_while(|l| l.ends_with(" n ") || l.ends_with(" n")).enumerate() {
        let off: usize = line[..10].parse().map_err(|_| "bad offset")?;
        let want = format!("{} 0 obj", i + 1);
        if !text[off..].starts_with(&want) {
            return Err(format!("object {} offset is wrong", i + 1));
        }
    }
    // the content stream's /Length matches
    let s = text.find("stream\n").ok_or("no stream")? + 7;
    let e = text.find("endstream").ok_or("no endstream")?;
    let len_at = text.find("/Length ").ok_or("no length")? + 8;
    let len: usize = text[len_at..].split_whitespace().next().unwrap().parse().map_err(|_| "bad length")?;
    if e - s != len {
        return Err(format!("stream length {} != {}", e - s, len));
    }
    Ok(())
}
