//! Resin (masked SLA / DLP) printing: one greyscale image per layer, anti-aliased by the
//! exact share of each pixel the part covers along x and by supersampled rows along y,
//! packed as an SL1-style zip (config.ini plus numbered PNGs).

use super::*;
use std::io::Write as _;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResinSettings {
    /// Screen size in pixels (x, y).
    pub resolution: [u32; 2],
    /// Pixel size (mm).
    pub pixel: f64,
    pub layer_height: f64,
    /// Rows sampled per pixel row (1 = no anti-aliasing along y).
    pub supersample: u32,
    pub exposure: f64,
    pub bottom_exposure: f64,
    pub bottom_layers: u32,
    pub material: String,
    pub printer: String,
}

impl Default for ResinSettings {
    fn default() -> Self {
        // a 1440 × 2560 screen with 0.04725 mm pixels (68.04 × 120.96 mm)
        ResinSettings { resolution: [1440, 2560], pixel: 0.04725, layer_height: 0.05, supersample: 4, exposure: 6.0, bottom_exposure: 30.0, bottom_layers: 5, material: "generic resin".into(), printer: "SL1".into() }
    }
}

/// One layer's image: row 0 is the top (largest y).
pub struct LayerImage {
    pub z: f64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl LayerImage {
    /// Lit area (mm²), counting grey pixels by their level.
    pub fn area(&self, pixel: f64) -> f64 {
        self.pixels.iter().map(|p| *p as f64 / 255.0).sum::<f64>() * pixel * pixel
    }
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut e = png::Encoder::new(&mut out, self.width, self.height);
            e.set_color(png::ColorType::Grayscale);
            e.set_depth(png::BitDepth::Eight);
            e.set_compression(png::Compression::Fast);
            let mut w = e.write_header().map_err(|e| e.to_string())?;
            w.write_image_data(&self.pixels).map_err(|e| e.to_string())?;
        }
        Ok(out)
    }
}

pub struct ResinJob {
    pub layers: Vec<LayerImage>,
    pub settings: ResinSettings,
    /// Resin used (ml), from the lit pixels.
    pub volume_ml: f64,
    pub print_seconds: f64,
    /// What was taken for solid and may have been meant as a hollow.
    pub inside_text: Option<String>,
}

/// Slices the part (centred on the screen, standing on z = its lowest point).
pub fn slice(mesh: &TriMesh, s: &ResinSettings) -> Result<ResinJob, String> {
    if !(s.pixel > 0.0 && s.layer_height > 0.0 && s.resolution[0] > 0 && s.resolution[1] > 0) {
        return Err("the pixel size, layer height and resolution must be positive".into());
    }
    let mesh = &construct_mesh::facing(mesh);
    let ss = s.supersample.clamp(1, 16) as usize;
    let mut pos: Vec<DVec3> = mesh.positions.iter().map(|p| DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect();
    if pos.is_empty() {
        return Err("nothing to print".into());
    }
    let bounds = |pos: &[DVec3]| pos.iter().fold((DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)), |(l, h), p| (l.min(*p), h.max(*p)));
    let (mut lo, mut hi) = bounds(&pos);
    let (w, h) = (s.resolution[0] as usize, s.resolution[1] as usize);
    let (sw, sh) = (w as f64 * s.pixel, h as f64 * s.pixel);
    let fits = |lo: DVec3, hi: DVec3| hi.x - lo.x <= sw && hi.y - lo.y <= sh;
    if !fits(lo, hi) {
        // a quarter turn about z, if that is what it takes
        let turned: Vec<DVec3> = pos.iter().map(|p| DVec3::new(-p.y, p.x, p.z)).collect();
        let (l2, h2) = bounds(&turned);
        if !fits(l2, h2) {
            return Err(format!("the part ({:.2} × {:.2} mm) does not fit the screen ({sw:.2} × {sh:.2} mm) either way round", hi.x - lo.x, hi.y - lo.y));
        }
        pos = turned;
        (lo, hi) = (l2, h2);
    }
    // centre the part: screen x from −sw/2, y from −sh/2
    let shift = DVec3::new(-(lo.x + hi.x) / 2.0, -(lo.y + hi.y) / 2.0, -lo.z);
    let pos: Vec<DVec3> = pos.iter().map(|p| *p + shift).collect();
    let height = hi.z - lo.z;
    let n = (height / s.layer_height).round().max(1.0) as usize;
    if n * w * h > 40_000_000_000 {
        return Err("too many layers at this resolution".into());
    }
    let mut layers = Vec::with_capacity(n);
    let mut volume = 0.0;
    for k in 0..n {
        let z = (k as f64 + 0.5) * s.layer_height;
        let segs = section(&pos, &mesh.indices, z);
        let mut acc = vec![0f32; w * h];
        let mut xs: Vec<(f64, i32)> = Vec::new();
        for row in 0..h * ss {
            // sub-row centre; image row 0 at the top
            let y = sh / 2.0 - (row as f64 + 0.5) * s.pixel / ss as f64;
            xs.clear();
            for (a, b) in &segs {
                if (a.y <= y) != (b.y <= y) {
                    xs.push((a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y), if a.y < b.y { 1 } else { -1 }));
                }
            }
            if xs.len() < 2 {
                continue;
            }
            let line = &mut acc[(row / ss) * w..(row / ss + 1) * w];
            material(&mut xs, |from, to| {
                // pixel coordinates of the span
                let (u0, u1) = ((from + sw / 2.0) / s.pixel, (to + sw / 2.0) / s.pixel);
                let (u0, u1) = (u0.max(0.0), u1.min(w as f64));
                if u1 <= u0 {
                    return;
                }
                let (i0, i1) = (u0.floor() as usize, (u1.ceil() as usize).min(w));
                for (i, px) in line.iter_mut().enumerate().take(i1).skip(i0) {
                    let cover = (u1.min(i as f64 + 1.0) - u0.max(i as f64)).max(0.0);
                    *px += (cover / ss as f64) as f32;
                }
            });
        }
        let pixels: Vec<u8> = acc.iter().map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8).collect();
        let img = LayerImage { z: (k + 1) as f64 * s.layer_height, width: w as u32, height: h as u32, pixels };
        volume += img.area(s.pixel) * s.layer_height;
        layers.push(img);
    }
    let bottom = (s.bottom_layers as usize).min(n);
    // exposure plus about 5 s of peel and settle per layer
    let print_seconds = bottom as f64 * s.bottom_exposure + (n - bottom) as f64 * s.exposure + n as f64 * 5.0;
    Ok(ResinJob { layers, settings: s.clone(), volume_ml: volume / 1000.0, print_seconds, inside_text: super::inside_text(mesh) })
}

/// The job as an SL1-style zip: config.ini and `<job>NNNNN.png` per layer.
pub fn write_zip(job: &ResinJob, name: &str) -> Result<Vec<u8>, String> {
    let s = &job.settings;
    let jobname: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    let jobname = if jobname.is_empty() { "construct".to_string() } else { jobname };
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let bottom = (s.bottom_layers as usize).min(job.layers.len());
        let ini = format!(
            "action = print\njobDir = {jobname}\nexpTime = {}\nexpTimeFirst = {}\nnumFade = {bottom}\nlayerHeight = {}\nnumFast = {}\nnumSlow = 0\nmaterialName = {}\nprinterModel = {}\nprintTime = {:.0}\nusedMaterial = {:.3}\nprinterProfile = Construct\nmaterialProfile = {}\nprintProfile = Construct\nprusaSlicerVersion = Construct {}\n",
            s.exposure,
            s.bottom_exposure,
            s.layer_height,
            job.layers.len(),
            s.material,
            s.printer,
            job.print_seconds,
            job.volume_ml,
            s.material,
            env!("CARGO_PKG_VERSION")
        );
        z.start_file("config.ini", opt).map_err(|e| e.to_string())?;
        z.write_all(ini.as_bytes()).map_err(|e| e.to_string())?;
        for (i, l) in job.layers.iter().enumerate() {
            z.start_file(format!("{jobname}{i:05}.png"), stored).map_err(|e| e.to_string())?;
            z.write_all(&l.png()?).map_err(|e| e.to_string())?;
        }
        z.finish().map_err(|e| e.to_string())?;
    }
    Ok(buf.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuboid(x: f32, y: f32, z: f32) -> TriMesh {
        let p = |a: f32, b: f32, c: f32| [a * x, b * y, c * z];
        TriMesh {
            positions: vec![p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.), p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)],
            indices: vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7],
        }
    }

    fn cylinder(r: f64, hgt: f64, seg: usize) -> TriMesh {
        let mut positions = vec![[0.0, 0.0, 0.0], [0.0, 0.0, hgt as f32]];
        for k in 0..seg {
            let a = std::f64::consts::TAU * k as f64 / seg as f64;
            positions.push([(r * a.cos()) as f32, (r * a.sin()) as f32, 0.0]);
            positions.push([(r * a.cos()) as f32, (r * a.sin()) as f32, hgt as f32]);
        }
        let mut indices = Vec::new();
        for k in 0..seg {
            let (b0, t0, b1, t1) = (2 + 2 * k as u32, 3 + 2 * k as u32, 2 + 2 * ((k + 1) % seg) as u32, 3 + 2 * ((k + 1) % seg) as u32);
            indices.extend([0, b1, b0, 1, t0, t1, b0, b1, t1, b0, t1, t0]);
        }
        TriMesh { positions, indices }
    }

    #[test]
    fn layer_images_cover_the_section_exactly() {
        // a 10.01 × 7.33 mm block: its edges fall part-way across pixels
        let s = ResinSettings { resolution: [300, 200], pixel: 0.05, layer_height: 0.05, ..Default::default() };
        let job = slice(&cuboid(10.01, 7.33, 1.0), &s).unwrap();
        assert_eq!(job.layers.len(), 20);
        // x is exact; y is sampled at `supersample` rows per pixel, so the top and bottom
        // edges can be off by up to a sub-row each: width × pixel / supersample in all
        for l in &job.layers {
            let a = l.area(s.pixel);
            assert!((a - 10.01 * 7.33).abs() <= 10.01 * 0.05 / 4.0, "layer at {}: {a}", l.z);
        }
        assert!((job.volume_ml * 1000.0 - 10.01 * 7.33).abs() < 0.13, "{}", job.volume_ml);
        let fine = slice(&cuboid(10.01, 7.33, 0.1), &ResinSettings { supersample: 16, ..s.clone() }).unwrap();
        let a = fine.layers[0].area(s.pixel);
        assert!((a - 10.01 * 7.33).abs() <= 10.01 * 0.05 / 16.0 + 0.005, "{a}");
        // grey only on the edges: the inside is full, the outside dark
        let l = &job.layers[10];
        assert_eq!(l.pixels[(100 * 300 + 150) as usize], 255);
        assert_eq!(l.pixels[0], 0);
        // a cylinder's section: π r² (less its 256-gon's shortfall)
        let r = 4.0;
        let job = slice(&cylinder(r, 0.5, 256), &ResinSettings { resolution: [200, 200], pixel: 0.05, ..s.clone() }).unwrap();
        let poly = 0.5 * 256.0 * r * r * (std::f64::consts::TAU / 256.0).sin();
        for l in &job.layers {
            assert!((l.area(0.05) - poly).abs() < 0.05, "{} vs {poly}", l.area(0.05));
        }
        // too big for the screen is refused; one that fits turned is turned
        assert!(slice(&cuboid(20.0, 12.0, 1.0), &s).is_err());
        let turned = slice(&cuboid(9.0, 14.0, 0.1), &s).unwrap();
        assert!((turned.layers[0].area(s.pixel) - 126.0).abs() < 0.13);
    }

    #[test]
    fn the_zip_holds_config_and_readable_pngs() {
        let s = ResinSettings { resolution: [120, 80], pixel: 0.1, layer_height: 0.1, bottom_layers: 2, ..Default::default() };
        let job = slice(&cuboid(5.0, 3.0, 0.5), &s).unwrap();
        let bytes = write_zip(&job, "block test").unwrap();
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut names: Vec<String> = (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect();
        names.sort();
        assert_eq!(names, vec!["block_test00000.png", "block_test00001.png", "block_test00002.png", "block_test00003.png", "block_test00004.png", "config.ini"]);
        let mut ini = String::new();
        std::io::Read::read_to_string(&mut z.by_name("config.ini").unwrap(), &mut ini).unwrap();
        assert!(ini.contains("numFast = 5") && ini.contains("numFade = 2") && ini.contains("layerHeight = 0.1"), "{ini}");
        // the PNG decodes to the same pixels
        let mut data = Vec::new();
        std::io::Read::read_to_end(&mut z.by_name("block_test00002.png").unwrap(), &mut data).unwrap();
        let dec = png::Decoder::new(std::io::Cursor::new(data));
        let mut rd = dec.read_info().unwrap();
        let mut px = vec![0; rd.output_buffer_size().unwrap()];
        let info = rd.next_frame(&mut px).unwrap();
        assert_eq!((info.width, info.height), (120, 80));
        assert_eq!(&px[..info.buffer_size()], &job.layers[2].pixels[..]);
    }
}
