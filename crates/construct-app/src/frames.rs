//! The live view on the graphics card without a window: what it shows, and how long it takes.

use super::logic::Run;
use super::*;
use crate::gpu;
use egui_wgpu::wgpu;

pub(super) const SIZE: [u32; 2] = [1400, 900];

/// What a future gives that is ready when asked, as wgpu's are on a desktop.
fn at_once<T>(f: impl Future<Output = T>) -> T {
    match std::pin::pin!(f).poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("wgpu wants to be waited for"),
    }
}

/// A graphics card as the window has it, or none.
pub(super) fn card() -> Option<egui_wgpu::RenderState> {
    card_with(wgpu::Limits::default(), wgpu::Backends::PRIMARY)
}

fn card_with(required_limits: wgpu::Limits, backends: wgpu::Backends) -> Option<egui_wgpu::RenderState> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    let adapter = at_once(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, ..Default::default() })).ok()?;
    let (device, queue) = at_once(adapter.request_device(&wgpu::DeviceDescriptor { required_limits, ..Default::default() })).ok()?;
    let target_format = wgpu::TextureFormat::Bgra8Unorm;
    let renderer = egui_wgpu::Renderer::new(&device, target_format, egui_wgpu::RendererOptions { msaa_samples: gpu::MSAA, depth_stencil_format: Some(gpu::DEPTH), ..Default::default() });
    let rs = egui_wgpu::RenderState { adapter, available_adapters: vec![], instance, device, queue, target_format, renderer: Arc::new(egui::mutex::RwLock::new(renderer)) };
    gpu::init(&rs);
    Some(rs)
}

pub(super) struct Screen {
    rs: egui_wgpu::RenderState,
    many: wgpu::TextureView,
    depth: wgpu::TextureView,
    one: wgpu::Texture,
}

impl Screen {
    pub fn new(rs: egui_wgpu::RenderState) -> Screen {
        let texture = |format, sample_count, usage| {
            rs.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: SIZE[0], height: SIZE[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let many = texture(rs.target_format, gpu::MSAA, wgpu::TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
        let depth = texture(gpu::DEPTH, gpu::MSAA, egui_wgpu::winit::DEPTH_USAGE).create_view(&Default::default());
        let one = texture(rs.target_format, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        Screen { rs, many, depth, one }
    }

    /// Draws what the app would, and waits for it.
    pub fn draw(&self, a: &App) {
        use egui_wgpu::CallbackTrait;
        let rs = &self.rs;
        let call = gpu::ViewportCallback {
            data: a.draw.clone(),
            vp: a.cam.view_proj(f64::from(SIZE[0]) / f64::from(SIZE[1])).as_mat4(),
            eye: a.cam.eye().as_vec3(),
            light: (a.cam.eye_dir() + DVec3::new(0.3, 0.2, 0.8)).normalize().as_vec3(),
            style: gpu::Style::from_u8(a.ui_cfg.visual_style),
            zebra: false,
            finishes: a.ui_cfg.finishes,
            analysis: 0,
            ana: [0.0; 4],
            extent: a.model_extent,
        };
        let mut enc = rs.device.create_command_encoder(&Default::default());
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: SIZE, pixels_per_point: 1.0 };
        call.prepare(&rs.device, &rs.queue, &screen, &mut enc, &mut rs.renderer.write().callback_resources);
        {
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.many,
                        depth_slice: None,
                        resolve_target: Some(&self.one.create_view(&Default::default())),
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &self.depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                    ..Default::default()
                })
                .forget_lifetime();
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE[0] as f32, SIZE[1] as f32));
            let info = egui::PaintCallbackInfo { viewport: rect, clip_rect: rect, pixels_per_point: 1.0, screen_size_px: SIZE };
            call.paint(info, &mut pass, &rs.renderer.read().callback_resources);
        }
        rs.queue.submit([enc.finish()]);
        rs.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }
}

impl Screen {
    /// Draws, and gives the picture as red, green and blue.
    pub fn see(&self, a: &App) -> Vec<[u8; 3]> {
        self.draw(a);
        self.read()
    }

    /// The whole window as eframe draws it, and its picture.
    pub fn window(&self, r: &mut Run) -> Vec<[u8; 3]> {
        let (rs, screen) = (&self.rs, egui_wgpu::ScreenDescriptor { size_in_pixels: SIZE, pixels_per_point: 1.0 });
        let (jobs, mut textures) = r.painted();
        let mut enc = rs.device.create_command_encoder(&Default::default());
        let mut own = {
            let mut renderer = rs.renderer.write();
            for (id, all) in textures.set.drain() {
                all.iter().for_each(|d| renderer.update_texture(&rs.device, &rs.queue, id, d));
            }
            textures.clear();
            renderer.update_buffers(&rs.device, &rs.queue, &mut enc, &jobs, &screen)
        };
        {
            let one = self.one.create_view(&Default::default());
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &self.many, resolve_target: Some(&one), ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store }, depth_slice: None })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: &self.depth, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }), stencil_ops: None }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            rs.renderer.read().render(&mut pass, &jobs, &screen);
        }
        own.push(enc.finish());
        rs.queue.submit(own);
        self.read()
    }

    fn read(&self) -> Vec<[u8; 3]> {
        let [w, h] = SIZE;
        let row = (w * 4).next_multiple_of(256);
        let d = &self.rs.device;
        let buf = d.create_buffer(&wgpu::BufferDescriptor { label: None, size: u64::from(row * h), usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut enc = d.create_command_encoder(&Default::default());
        let to = wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: Some(h) } };
        enc.copy_texture_to_buffer(self.one.as_image_copy(), to, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 });
        self.rs.queue.submit([enc.finish()]);
        buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        d.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let data = buf.slice(..).get_mapped_range().unwrap();
        (0..h).flat_map(|y| data[(y * row) as usize..][..(w * 4) as usize].chunks(4).map(|p| [p[2], p[1], p[0]]).collect::<Vec<_>>()).collect()
    }
}

/// Pictures in the view: each colour of a decal where it was worked out, the picture all over the
/// body beside it, both still there when the face is selected, and nothing of them once they are
/// taken away.
#[test]
fn the_view_shows_pictures_where_they_are() {
    use construct_model::decal::{BodyPicture, Decal};
    let Some(rs) = card().filter(|rs| construct_render::gpu::can_trace(&rs.adapter)) else { return eprintln!("no graphics card: not tested") };
    let png = |w: u32, h: u32, px: &[[u8; 4]]| {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(px.as_flattened()).unwrap();
        out
    };
    let mut r = Run::new();
    let id = r.a.apply(Command::AddFeature { name: None, kind: super::logic::sized("10"), index: None }).unwrap().feature.unwrap();
    let b = BodyId(id, 0);
    let screen = Screen::new(rs);
    let look = |r: &mut Run| {
        r.shown();
        r.a.rebuild_draw();
        // straight down on the box, 60 pixels to a mm, its middle in the middle
        r.a.cam = Camera { target: DVec3::new(5.0, 5.0, 10.0), yaw: -std::f64::consts::FRAC_PI_2, pitch: std::f64::consts::FRAC_PI_2 - 1e-4, ortho: true, ..Default::default() };
        r.a.cam.distance = 7.5 / (r.a.cam.fov_y / 2.0).tan();
        let p = screen.see(&r.a);
        move |x: f64, y: f64| p[(450.0 - (y - 5.0) * 60.0) as usize * SIZE[0] as usize + (700.0 + (x - 5.0) * 60.0) as usize]
    };
    let bare = look(&mut r);
    r.a.apply(Command::Attach { name: "decal-four.png".into(), bytes: png(2, 2, &[[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0; 4]]) });
    let four = Decal { name: "Four".into(), picture: "decal-four.png".into(), body: b, face: format!("{id}:+z"), width: 4.0, at: [2.0, 0.0], angle: 0.0, opacity: 1.0 };
    r.a.apply(Command::SetDecals { decals: vec![four] }).unwrap();
    // from x 5 to 9 and y 3 to 7: red and green above, blue and nothing below
    let strong = |p: [u8; 3], c: usize| assert!((0..3).all(|i| i == c || p[c] > p[i].saturating_add(60)), "{p:?} for {c}");
    let decal = look(&mut r);
    (strong(decal(5.6, 6.4), 0), strong(decal(8.4, 6.4), 1), strong(decal(5.6, 3.6), 2));
    for (x, y) in [(8.6, 3.4), (2.0, 5.0), (7.0, 8.0), (9.5, 5.0)] {
        assert!((0..3).all(|i| decal(x, y)[i].abs_diff(bare(x, y)[i]) <= 2), "{x},{y}: {:?} {:?}", decal(x, y), bare(x, y));
    }
    // all over it, red and green stripes 5 mm wide from the origin on: under the decal
    r.a.apply(Command::Attach { name: "picture-two.png".into(), bytes: png(2, 1, &[[255, 0, 0, 255], [0, 255, 0, 255]]) });
    r.a.apply(Command::SetBodyPicture { body: b, picture: Some(BodyPicture { picture: "picture-two.png".into(), width: 10.0, angle: 0.0 }) }).unwrap();
    let both = look(&mut r);
    (strong(both(2.5, 9.0), 0), strong(both(7.5, 9.0), 1), strong(both(8.4, 3.6), 1), strong(both(5.6, 3.6), 2));
    // selected: another colour, and still told apart
    let face = r.a.scene.as_ref().unwrap().body(b).unwrap().face_names.iter().find(|n| n.ends_with(":+z")).unwrap().clone();
    r.a.sel = vec![Sel::Face { body: b, name: face, hint: Hint { point: DVec3::ZERO, dir: DVec3::Z, of: 0 } }];
    let chosen = look(&mut r);
    assert!((0..3).any(|i| chosen(7.5, 9.0)[i].abs_diff(both(7.5, 9.0)[i]) > 20));
    (strong(chosen(2.5, 9.0), 0), assert!(chosen(7.5, 9.0)[1] > chosen(2.5, 9.0)[1] + 40));
    r.a.sel.clear();
    r.a.apply(Command::SetBodyPicture { body: b, picture: None }).unwrap();
    r.a.apply(Command::SetDecals { decals: vec![] }).unwrap();
    let again = look(&mut r);
    assert!(r.a.draw.pictured.is_empty() && r.a.draw.pixels.is_empty());
    for (x, y) in [(5.6, 6.4), (2.5, 9.0), (7.5, 9.0)] {
        assert_eq!(again(x, y), bare(x, y));
    }
}

/// A black picture is black all over, and one colour all over where the face is selected: rounding
/// in its sampling leaves no specks.
#[test]
fn a_black_picture_has_no_specks() {
    use construct_model::decal::BodyPicture;
    let Some(rs) = card().filter(|rs| construct_render::gpu::can_trace(&rs.adapter)) else { return eprintln!("no graphics card: not tested") };
    let mut png = vec![];
    let mut e = png::Encoder::new(&mut png, 7, 5);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data([0, 0, 0, 255].repeat(35).as_slice()).unwrap();
    let mut r = Run::new();
    let id = r.a.apply(Command::AddFeature { name: None, kind: super::logic::sized("10"), index: None }).unwrap().feature.unwrap();
    let b = BodyId(id, 0);
    r.a.apply(Command::Attach { name: "picture-black.png".into(), bytes: png });
    r.a.apply(Command::SetBodyPicture { body: b, picture: Some(BodyPicture { picture: "picture-black.png".into(), width: 3.0, angle: 20.0 }) }).unwrap();
    r.shown();
    let face = r.a.scene.as_ref().unwrap().body(b).unwrap().face_names.iter().find(|n| n.ends_with(":+z")).unwrap().clone();
    r.a.sel = vec![Sel::Face { body: b, name: face, hint: Hint { point: DVec3::ZERO, dir: DVec3::Z, of: 0 } }];
    r.a.rebuild_draw();
    r.a.cam = Camera { target: DVec3::new(5.0, 5.0, 10.0), yaw: -std::f64::consts::FRAC_PI_2, pitch: std::f64::consts::FRAC_PI_2 - 1e-4, ortho: true, ..Default::default() };
    r.a.cam.distance = 7.5 / (r.a.cam.fov_y / 2.0).tan();
    let p = Screen::new(rs).see(&r.a);
    // 8 of the 10 mm, 60 pixels to each
    let at: Vec<usize> = (210..690).flat_map(|y| (460..940).map(move |x| y * SIZE[0] as usize + x)).collect();
    let specks = at.iter().filter(|i| (0..3).any(|k| p[**i][k].abs_diff(p[**i + 1][k]) > 4)).count();
    assert!(specks == 0 && p[at[0]].iter().max() > Some(&20), "{specks} of {} are not as the one beside them, as {:?}", at.len(), p[at[0]]);
}

/// The whole window, buttons and view, drawn as eframe does it: on OpenGL it is as on the card's
/// own backend. The depth texture is used as egui makes the window's.
#[test]
fn the_whole_window_is_drawn_on_opengl() {
    let limits = wgpu::Limits { max_texture_dimension_2d: 8192, ..wgpu::Limits::downlevel_webgl2_defaults() };
    let seen = [wgpu::Backends::PRIMARY, wgpu::Backends::GL].map(|backends| {
        let rs = card_with(limits.clone(), backends).filter(|rs| construct_render::gpu::can_trace(&rs.adapter))?;
        let mut r = Run::new();
        r.textures = Some(Default::default());
        r.a.apply(Command::AddFeature { name: None, kind: super::logic::sized("10"), index: None });
        r.a.wgpu = Some(rs.clone());
        r.shown();
        (0..5).for_each(|_| r.frame(vec![]));
        // nothing on it can trace: that is not tried
        assert!(r.a.card().is_none());
        // the time it took to work out the design is written at the bottom
        Some(Screen::new(rs).window(&mut r)[..(860 * SIZE[0]) as usize].to_vec())
    });
    let [Some(own), Some(gl)] = seen else { return eprintln!("not both on this computer: not tested") };
    let other = own.iter().zip(&gl).filter(|(a, b)| (0..3).any(|k| a[k].abs_diff(b[k]) > 8)).count();
    assert!(own.iter().collect::<std::collections::HashSet<_>>().len() > 1000);
    assert!(other < own.len() / 200, "{other} of {} pixels are others", own.len());
}

/// A device as egui-wgpu asks the OpenGL backend for one, without storage buffers: the view
/// starts, and a body with a picture is drawn, plain.
#[test]
fn a_device_without_storage_buffers_shows_bodies_plain() {
    let limits = wgpu::Limits { max_texture_dimension_2d: 8192, ..wgpu::Limits::downlevel_webgl2_defaults() };
    assert_eq!(limits.max_storage_buffers_per_shader_stage, 0);
    // such a device of the card's own backend, and OpenGL itself where there is one
    for backends in [wgpu::Backends::PRIMARY, wgpu::Backends::GL] {
        match card_with(limits.clone(), backends).filter(|rs| construct_render::gpu::can_trace(&rs.adapter)) {
            Some(rs) => bodies_plain(rs),
            None => eprintln!("{backends:?}: no graphics card: not tested"),
        }
    }
}

fn bodies_plain(rs: egui_wgpu::RenderState) {
    use construct_model::decal::BodyPicture;
    eprintln!("on {:?}", rs.adapter.get_info().backend);
    let mut r = Run::new();
    let id = r.a.apply(Command::AddFeature { name: None, kind: super::logic::sized("10"), index: None }).unwrap().feature.unwrap();
    r.a.wgpu = Some(rs.clone());
    let screen = Screen::new(rs);
    r.shown();
    r.a.rebuild_draw();
    r.a.cam.target = DVec3::splat(5.0);
    r.a.cam.distance = 40.0;
    let bare = screen.see(&r.a);
    // the box is there: its middle is not as the corner of the picture is
    assert_ne!(bare[(450 * SIZE[0] + 700) as usize], bare[0]);
    let mut png = vec![];
    let mut e = png::Encoder::new(&mut png, 1, 1);
    e.set_color(png::ColorType::Rgba);
    e.write_header().unwrap().write_image_data(&[255, 0, 0, 255]).unwrap();
    r.a.apply(Command::Attach { name: "picture-red.png".into(), bytes: png });
    r.a.apply(Command::SetBodyPicture { body: BodyId(id, 0), picture: Some(BodyPicture { picture: "picture-red.png".into(), width: 10.0, angle: 0.0 }) }).unwrap();
    r.shown();
    r.a.rebuild_draw();
    assert!(r.a.draw.pictured.is_empty() && !r.a.draw.tris.is_empty());
    assert!(screen.see(&r.a) == bare);
}

/// A wavy plate of `n` × `n` squares, two triangles each, as a binary STL.
pub(super) fn wavy(n: usize) -> Vec<u8> {
    let at = |i: usize, j: usize| {
        let (x, y) = (i as f32 / n as f32 * 100.0, j as f32 / n as f32 * 100.0);
        [x, y, (x * 0.3).sin() * (y * 0.2).cos() * 6.0]
    };
    let mut out = vec![0; 80];
    out.extend(((n * n * 2) as u32).to_le_bytes());
    for i in 0..n {
        for j in 0..n {
            for t in [[at(i, j), at(i + 1, j), at(i + 1, j + 1)], [at(i, j), at(i + 1, j + 1), at(i, j + 1)]] {
                out.extend([0; 12]);
                t.iter().flatten().for_each(|v| out.extend(v.to_le_bytes()));
                out.extend([0; 2]);
            }
        }
    }
    out
}

fn median(mut v: Vec<f64>) -> [f64; 3] {
    v.sort_by(f64::total_cmp);
    [v[v.len() / 10], v[v.len() / 2], v[v.len() * 9 / 10]]
}

/// Prints how long the view takes with about 200,000 triangles: making the vertices, as when
/// something is pointed at, and drawing a frame, up to its end on the graphics card.
#[test]
#[ignore = "a measurement: cargo test -p construct-app how_long -- --ignored --nocapture"]
fn how_long_a_frame_takes() {
    // CONSTRUCT_PICTURE: with that picture all over it
    let Some(rs) = card() else { return eprintln!("no graphics card") };
    eprintln!("{}", rs.adapter.get_info().name);
    let mut r = Run::new();
    r.a.apply(Command::Attach { name: "wavy.stl".into(), bytes: wavy(316) });
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ImportMesh { attachment: "wavy.stl".into() }, index: None });
    if let Some(p) = std::env::var_os("CONSTRUCT_PICTURE") {
        let body = BodyId(r.a.doc.features[0].id, 0);
        r.a.apply(Command::Attach { name: "picture-a".into(), bytes: std::fs::read(p).unwrap() });
        r.a.apply(Command::SetBodyPicture { body, picture: Some(construct_model::decal::BodyPicture { picture: "picture-a".into(), width: 20.0, angle: 0.0 }) });
    }
    r.shown();
    r.frame(vec![]);
    let screen = Screen::new(rs);
    r.a.cam.target = DVec3::new(50.0, 50.0, 0.0);
    r.a.cam.distance = 110.0;
    let make: Vec<f64> = (0..60)
        .map(|_| {
            r.a.draw_key = 0;
            let t = Instant::now();
            r.a.rebuild_draw();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    let draw: Vec<f64> = (0..1200)
        .map(|_| {
            let t = Instant::now();
            screen.draw(&r.a);
            t.elapsed().as_secs_f64() * 1e3
        })
        .skip(200)
        .collect();
    let ([a, b, c], [d, e, f]) = (median(make), median(draw));
    println!("{} triangles; ms, 10th, 50th and 90th of a hundred: vertices {a:.2} {b:.2} {c:.2}; frame {d:.3} {e:.3} {f:.3}", (r.a.draw.tris.len() + r.a.draw.pictured.len()) / 3);
}
