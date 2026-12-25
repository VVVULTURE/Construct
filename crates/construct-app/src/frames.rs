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

/// Asked for by each test with a graphics card, as its first: one at a time, and each in a program of its own. It gives
/// nothing where the test was run that way already, and is to end then.
///
/// A driver was seen to stop for good where one thread asked for a device while another used its own. And NVIDIA's (621.47)
/// broke the program down with all tests in it, on a thread of its own, in half of the runs while others computed beside
/// it; with nothing but these tests in the program it did not in ten.
pub(super) fn alone() -> Option<std::sync::MutexGuard<'static, ()>> {
    const HERE: &str = "CONSTRUCT_TEST_ALONE";
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // the test's name is its thread's, but where only one thread is allowed: then nothing else goes on either
    let thread = std::thread::current();
    let name = thread.name().filter(|n| n.contains("::"));
    let (Some(name), None) = (name, std::env::var_os(HERE)) else { return Some(one) };
    let out = std::process::Command::new(std::env::current_exe().unwrap()).args([name, "--exact", "--include-ignored", "--nocapture"]).env(HERE, "1").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    print!("{said}{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{name} in a program of its own: {}", out.status);
    assert!(said.contains("1 passed"), "{name} was not found");
    None
}

/// A graphics card as the window has it, or none.
pub(super) fn card() -> Option<egui_wgpu::RenderState> {
    card_with(wgpu::Limits::default(), wgpu::Backends::PRIMARY)
}

fn card_with(required_limits: wgpu::Limits, backends: wgpu::Backends) -> Option<egui_wgpu::RenderState> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor { backends, ..wgpu::InstanceDescriptor::new_without_display_handle() });
    // CONSTRUCT_SOFTWARE: as on a machine without a graphics card
    let force_fallback_adapter = std::env::var_os("CONSTRUCT_SOFTWARE").is_some();
    let adapter = at_once(instance.request_adapter(&wgpu::RequestAdapterOptions { power_preference: wgpu::PowerPreference::HighPerformance, force_fallback_adapter, ..Default::default() })).ok()?;
    let (device, queue) = at_once(adapter.request_device(&wgpu::DeviceDescriptor { required_limits, required_features: crate::clock::features(adapter.features()), ..Default::default() })).ok()?;
    // (else a test only says that its picture could not be read)
    device.set_device_lost_callback(|why, what| if why != wgpu::DeviceLostReason::Destroyed { eprintln!("the graphics device was lost: {why:?} {what}") });
    let target_format = wgpu::TextureFormat::Bgra8Unorm;
    let renderer = egui_wgpu::Renderer::new(&device, target_format, egui_wgpu::RendererOptions { msaa_samples: gpu::MSAA, depth_stencil_format: Some(gpu::DEPTH), ..Default::default() });
    let rs = egui_wgpu::RenderState { adapter, available_adapters: vec![], instance, device, queue, target_format, renderer: Arc::new(egui::mutex::RwLock::new(renderer)) };
    gpu::init(&rs);
    Some(rs)
}

/// A card of each kind there is: the one the window has, and OpenGL as asked of it.
pub(super) fn cards() -> impl Iterator<Item = egui_wgpu::RenderState> {
    [card(), card_with(wgpu::Limits::downlevel_webgl2_defaults(), wgpu::Backends::GL)].into_iter().flatten()
}

/// Those of them that can have the light of the render in the view.
fn lighting() -> impl Iterator<Item = egui_wgpu::RenderState> {
    cards().filter(|rs| gpu::has_light(&rs.adapter))
}

pub(super) struct Screen {
    rs: egui_wgpu::RenderState,
    many: wgpu::TextureView,
    depth: wgpu::TextureView,
    one: wgpu::Texture,
    /// What is behind it all.
    back: [u8; 3],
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
        Screen { rs, many, depth, one, back: [0; 3] }
    }

    /// Draws what the app would, and waits for it.
    pub fn draw(&self, a: &App) {
        use egui_wgpu::CallbackTrait;
        let rs = &self.rs;
        let call = gpu::ViewportCallback {
            data: a.draw.clone(),
            top: a.top.clone(),
            stand: a.stand.clone(),
            vp: a.cam.view_proj(f64::from(SIZE[0]) / f64::from(SIZE[1])).as_mat4(),
            eye: a.cam.eye().as_vec3(),
            light: (a.cam.eye_dir() + DVec3::new(0.3, 0.2, 0.8)).normalize().as_vec3(),
            style: gpu::Style::from_u8(a.ui_cfg.visual_style),
            zebra: false,
            finishes: a.ui_cfg.finishes,
            analysis: 0,
            ana: [0.0; 4],
            extent: a.model_extent,
            flat: a.flat_view(),
            live: a.live_light().filter(|_| gpu::has_light(&self.rs.adapter)),
            shadows: a.shadows_now(),
            clock: a.clock.clone(),
        };
        let [red, green, blue] = self.back.map(|c| f64::from(c) / 255.0);
        let back = wgpu::Color { r: red, g: green, b: blue, a: 1.0 };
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
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(back), store: wgpu::StoreOp::Store },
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
    let Some(_alone) = alone() else { return };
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
    assert!(r.a.draw.pictured.len() == 0 && r.a.draw.pixels.is_empty());
    for (x, y) in [(5.6, 6.4), (2.5, 9.0), (7.5, 9.0)] {
        assert_eq!(again(x, y), bare(x, y));
    }
}

/// A black picture is black all over, and one colour all over where the face is selected: rounding
/// in its sampling leaves no specks.
#[test]
fn a_black_picture_has_no_specks() {
    let Some(_alone) = alone() else { return };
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
    let Some(_alone) = alone() else { return };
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
    let Some(_alone) = alone() else { return };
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
    assert!(r.a.draw.pictured.len() == 0 && r.a.draw.tris.len() > 0);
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
    let Some(_alone) = alone() else { return };
    // CONSTRUCT_PICTURE: with that picture all over it; CONSTRUCT_LIGHT: in the light of the render,
    // with its shadows if it is "shadows"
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
    r.a.ui_cfg.live_light = std::env::var_os("CONSTRUCT_LIGHT").is_some();
    r.a.ui_cfg.live_shadows = std::env::var("CONSTRUCT_LIGHT").is_ok_and(|v| v == "shadows");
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
    let draw = |r: &mut Run, moved: bool| -> Vec<f64> {
        (0..1200)
            .map(|_| {
                if moved {
                    r.a.stand = Arc::new(gpu::Stand { rev: r.a.stand.rev + 1, all: vec![] });
                }
                let t = Instant::now();
                screen.draw(&r.a);
                t.elapsed().as_secs_f64() * 1e3
            })
            .skip(200)
            .collect()
    };
    let ([a, b, c], [d, e, f]) = (median(make), median(draw(&mut r, false)));
    let [g, i, j] = median(draw(&mut r, true));
    println!("where bodies move in each: frame {g:.3} {i:.3} {j:.3}");
    println!("{} triangles; ms, 10th, 50th and 90th of a hundred: vertices {a:.2} {b:.2} {c:.2}; frame {d:.3} {e:.3} {f:.3}", (r.a.draw.tris.len() + r.a.draw.pictured.len()) / 3);
}

/// What the program has of the computer's memory, in MB, as the system says it.
fn memory() -> f64 {
    let pid = std::process::id();
    if cfg!(windows) {
        let out = std::process::Command::new("tasklist").args(["/fi", &format!("PID eq {pid}"), "/fo", "csv", "/nh"]).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let kb: String = text.rsplit("\",\"").next().unwrap_or("").chars().filter(char::is_ascii_digit).collect();
        kb.parse::<f64>().unwrap_or(f64::NAN) / 1024.0
    } else {
        let text = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        text.lines().find(|l| l.starts_with("VmRSS")).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok()).unwrap_or(f64::NAN) / 1024.0
    }
}

/// A design of so many triangles in one mesh, or with a b after it of so many cylinders; with a c
/// those in components of 20.
pub(super) fn large(size: &str) -> Run {
    let mut r = Run::new();
    if let Some(n) = size.strip_suffix(['b', 'c']) {
        let n: usize = n.parse().unwrap();
        for i in 0..n {
            let kind = PrimitiveKind::Cylinder { radius: "1".into(), height: format!("{}", 1 + i % 5) };
            let origin = [format!("{}", (i % 50) * 3), format!("{}", (i / 50) * 3), "0".into()];
            let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin, op: BodyOp::NewBody, targets: vec![] };
            r.a.hist.apply(&mut r.a.doc, &Command::AddFeature { name: None, kind, index: None }).unwrap();
        }
        if size.ends_with('c') {
            let bodies: Vec<BodyId> = r.a.doc.features.iter().map(|f| BodyId(f.id, 0)).collect();
            let components = bodies.chunks(20).enumerate().map(|(i, b)| construct_model::Component { name: format!("Part{i}"), bodies: b.to_vec(), ..Default::default() }).collect();
            r.a.apply(Command::SetComponents { components }).unwrap();
        }
        r.a.want += 1;
    } else {
        let n = (size.parse::<f64>().unwrap() / 2.0).sqrt().round() as usize;
        r.a.apply(Command::Attach { name: "wavy.stl".into(), bytes: wavy(n) });
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ImportMesh { attachment: "wavy.stl".into() }, index: None });
    }
    r
}

/// Prints what a large design costs: CONSTRUCT_LARGE is a number of triangles in one body, or
/// of bodies as in `2000b`, or `2000c` with twenty in each component; with CONSTRUCT_CLEAR they
/// are of glass. Run it alone, once for each, so that the memory is that of one.
#[test]
#[ignore = "a measurement: CONSTRUCT_LARGE=1000000 cargo test -p construct-app large_design -- --ignored --nocapture"]
fn how_a_large_design_does() {
    let Some(_alone) = alone() else { return };
    let Some(rs) = card() else { return eprintln!("no graphics card") };
    let size = std::env::var("CONSTRUCT_LARGE").unwrap_or("1000000".into());
    let at = Instant::now();
    let mut r = large(&size);
    if std::env::var_os("CONSTRUCT_CLEAR").is_some() {
        let ids: Vec<BodyId> = r.a.doc.features.iter().map(|f| BodyId(f.id, 0)).collect();
        r.a.doc.body_finishes.extend(ids.into_iter().map(|b| (b, construct_model::look::Surface { metal: 0.0, roughness: 0.02, clear: 0.9 })));
    }
    let bodies = r.shown();
    let made = at.elapsed().as_secs_f64();
    let s = r.a.scene.as_ref().unwrap();
    let triangles: usize = s.bodies.iter().map(|b| b.mesh.triangle_count()).sum();
    let before = memory();
    let screen = Screen::new(rs);
    r.a.cam.target = DVec3::new(if bodies > 1 { 75.0 } else { 50.0 }, 50.0, 0.0);
    r.a.cam.distance = 160.0;
    (r.frame(vec![]), r.frame(vec![]));
    let time = |f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        t.elapsed().as_secs_f64() * 1e3
    };
    let first = time(&mut || screen.draw(&r.a));
    let still = median((0..30).map(|_| time(&mut || r.frame(vec![]))).collect())[1];
    // the pointer over the model without leaving a face, if there is but one, and off it and on
    let to = |r: &mut Run, p: [f32; 2]| r.frame(vec![egui::Event::PointerMoved(egui::pos2(p[0], p[1]))]);
    to(&mut r, [650.0, 480.0]);
    assert!(r.a.hover.is_some());
    let over = median((0..20).map(|i| time(&mut || to(&mut r, [650.0 + i as f32 / 4.0, 480.0]))).collect())[1];
    let (mut change, mut send) = (vec![], vec![]);
    for i in 0..12 {
        change.push(time(&mut || to(&mut r, if i % 2 == 0 { [240.0, 150.0] } else { [650.0, 480.0] })));
        assert_eq!(r.a.hover.is_some(), i % 2 == 1);
        send.push(time(&mut || screen.draw(&r.a)));
    }
    let (change, send) = (median(change)[1], median(send)[1]);
    let draw = median((0..60).map(|_| time(&mut || screen.draw(&r.a))).collect())[1];
    let with = memory();
    let anew = median((0..5).map(|_| time(&mut || {
        r.a.draw_key = 0;
        r.a.rebuild_draw();
    })).collect())[1];
    println!("{triangles} triangles in {bodies} bodies, made in {made:.1} s; ms: still {still:.2}, pointer over it {over:.2}, onto and off it {change:.1} and {send:.1} to the card, all anew {anew:.0}, frame on the card {draw:.2}, the first {first:.0}; MB: {before:.0}, with the view {with:.0}");
}

/// As it was before there were boxes: every triangle, and every edge.
fn slow_face(s: &Scene, o: DVec3, d: DVec3) -> Option<(usize, usize, f64)> {
    let mut best: Option<(usize, usize, f64)> = None;
    for (bi, b) in s.bodies.iter().enumerate().filter(|b| b.1.visible) {
        for (ti, t) in b.mesh.indices.chunks_exact(3).enumerate() {
            let p = |i: usize| DVec3::from_array(b.mesh.positions[t[i] as usize].map(f64::from));
            if let Some(t) = pick::ray_tri(o, d, p(0), p(1), p(2)).filter(|t| best.is_none_or(|b| *t < b.2)) {
                best = Some((bi, b.mesh.tri_face[ti] as usize, t));
            }
        }
    }
    best
}

fn slow_edge(s: &Scene, cam: &crate::camera::Camera, px: DVec2, size: DVec2) -> Option<(usize, usize)> {
    let (o, d) = cam.ray(px, size);
    let front = slow_face(s, o, d).map_or(f64::INFINITY, |f| f.2);
    let mut best: Option<(f64, (usize, usize))> = None;
    for (bi, b) in s.bodies.iter().enumerate().filter(|b| b.1.visible) {
        for (ei, (_, pts)) in b.mesh.edges.iter().enumerate() {
            for w in pts.windows(2) {
                if let Some((dist, along)) = pick::edge_near(cam, size, px, o, d, w[0], w[1])
                    && dist <= 6.0 && best.is_none_or(|b| dist < b.0) && along <= front + 1e-3 * front.max(1.0) + 1e-3
                {
                    best = Some((dist, (bi, ei)));
                }
            }
        }
    }
    best.map(|b| b.1)
}

/// With boxes the same is found as by looking at all: from in front, flat along the faces,
/// from inside, and in parallel projection.
#[test]
fn boxes_leave_nothing_out() {
    let mut r = Run::new();
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: "20".into(), y: "20".into(), z: "20".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["0", "0", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None });
    r.a.apply(Command::Attach { name: "wavy.stl".into(), bytes: wavy(40) });
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ImportMesh { attachment: "wavy.stl".into() }, index: None });
    let kind = PrimitiveKind::Cylinder { radius: "9".into(), height: "30".into() };
    let origin = ["60", "20", "-10"].map(String::from);
    r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin, op: BodyOp::NewBody, targets: vec![] }, index: None });
    assert_eq!(r.shown(), 3);
    let s = r.a.scene.clone().unwrap();
    let size = DVec2::new(900.0, 700.0);
    let (mut faces, mut edges, mut missed) = (0, 0, 0);
    for (target, distance, azimuth, elevation, orthographic) in [([50.0, 50.0, 0.0], 160.0, 0.6, 0.5, false), ([50.0, 50.0, 0.0], 160.0, 0.0, 0.0, true), ([60.0, 20.0, 0.0], 2.0, 1.0, 0.2, false), ([0.0, 0.0, 0.0], 60.0, 0.0, 1.57, true), ([50.0, 50.0, 0.0], 100.0, -2.0, -0.4, false)] {
        let mut cam = r.a.cam.clone();
        (cam.target, cam.distance, cam.yaw, cam.pitch, cam.ortho) = (DVec3::from_array(target), distance, azimuth, elevation, orthographic);
        for i in 0..45 {
            for j in 0..35 {
                let px = DVec2::new(i as f64 * 20.0 + 0.5, j as f64 * 20.0 + 0.5);
                let (o, d) = cam.ray(px, size);
                let fast = pick::pick_face(&s, o, d).map(|h| if let Hit::Face { body, face, t, .. } = h { (body, face, t) } else { unreachable!() });
                assert_eq!(fast, slow_face(&s, o, d), "{px}");
                let edge = pick::pick_edge(&s, &cam, px, size, 6.0).map(|h| if let Hit::Edge { body, edge, .. } = h { (body, edge) } else { unreachable!() });
                assert_eq!(edge, slow_edge(&s, &cam, px, size), "{px}");
                faces += usize::from(fast.is_some());
                edges += usize::from(edge.is_some());
                missed += usize::from(fast.is_none());
            }
        }
    }
    assert!(faces > 1000 && edges > 50 && missed > 500, "{faces} {edges} {missed}");
}

/// What is selected or pointed at looks as if the part had that colour: one body, one face of
/// it, a mesh with so many scattered triangles that they are asked for one by one, and on both
/// kinds of graphics.
#[test]
fn what_is_marked_has_that_colour_and_nothing_else_changes() {
    let Some(_alone) = alone() else { return };
    // OpenGL does not give the last of 255 steps the same each time, for the same drawing too
    let apart = |a: &[[u8; 3]], b: &[[u8; 3]]| a.iter().zip(b).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 1)).count();
    let mut cards = 0;
    for rs in [card(), card_with(wgpu::Limits::downlevel_webgl2_defaults(), wgpu::Backends::GL)].into_iter().flatten() {
        cards += 1;
        // the plate face down
        let mut under = wavy(400);
        for t in under[84..].chunks_exact_mut(50) {
            let (a, b) = t[24..48].split_at_mut(12);
            a.swap_with_slice(b);
        }
        let mut r = Run::new();
        r.a.show_grid = false;
        let kind = PrimitiveKind::Cylinder { radius: "20".into(), height: "30".into() };
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["-30", "20", "0"].map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None });
        r.a.apply(Command::Attach { name: "wavy.stl".into(), bytes: under });
        r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::ImportMesh { attachment: "wavy.stl".into() }, index: None });
        assert_eq!(r.shown(), 2);
        r.frame(vec![]);
        let screen = Screen::new(rs);
        r.a.ui_cfg.visual_style = gpu::Style::Shaded.index();
        r.a.cam.target = DVec3::new(20.0, 40.0, 0.0);
        r.a.cam.distance = 200.0;
        let bodies: Vec<BodyId> = r.a.scene.as_ref().unwrap().bodies.iter().map(|b| b.id).collect();
        r.a.hover = None;
        r.a.rebuild_draw();
        let plain = screen.see(&r.a);
        for (i, b) in bodies.iter().enumerate() {
            let rev = r.a.draw.rev;
            r.a.sel = vec![Sel::Body(*b)];
            r.a.rebuild_draw();
            assert_eq!(r.a.draw.rev, rev, "the geometry is left alone");
            let runs: usize = r.a.top.marked.iter().map(|m| m.runs.len()).sum();
            assert!(runs < 10, "{runs}");
            let marked = screen.see(&r.a);
            r.a.sel.clear();
            r.a.doc.body_appearance.insert(*b, SEL);
            r.a.draw_key = 0;
            r.a.rebuild_draw();
            let painted = screen.see(&r.a);
            r.a.doc.body_appearance.clear();
            r.a.draw_key = 0;
            r.a.rebuild_draw();
            // where a marked triangle and another are equally far away, on an outline they share,
            // the one drawn first stays, and that may be the other one now
            let others = apart(&marked, &painted);
            eprintln!("part {i}: {runs} runs, {others} pixels are others");
            assert!(others <= 40, "part {i}: {others}");
            assert!(apart(&marked, &plain) > 10_000);
            assert_eq!(apart(&screen.see(&r.a), &plain), 0);
        }
    }
    eprintln!("{cards} graphics tried");
}

/// Clear parts let through what is behind them, as much as the traced pictures have it, on both
/// kinds of graphics; the order they are made in does not
/// show.
#[test]
fn clear_materials_are_seen_through() {
    let Some(_alone) = alone() else { return };
    use construct_model::look::Surface;
    let mut cards = 0;
    for rs in [card(), card_with(wgpu::Limits::downlevel_webgl2_defaults(), wgpu::Backends::GL)].into_iter().flatten() {
        cards += 1;
        let screen = Screen::new(rs);
        // (all matt: the light mirrored in smooth ones is white all over, looked at from above)
        // two parts side by side, x 0 to 10 and 10 to 20, under two plates, x 0 to 20
        let seen = |order: [usize; 4], clear: [Option<([f32; 3], f32)>; 2], change: &dyn Fn(&mut App, BodyId)| {
            let mut r = Run::new();
            r.a.show_grid = false;
            r.a.ui_cfg.visual_style = gpu::Style::Shaded.index();
            let boxes = [([10, 10, 2], [0, 0, 0]), ([10, 10, 2], [10, 0, 0]), ([20, 10, 1], [0, 0, 4]), ([20, 10, 1], [0, 0, 7])];
            let mut ids = [BodyId(FeatureId(0), 0); 4];
            for i in order {
                let ([x, y, z], at) = boxes[i];
                let kind = PrimitiveKind::Box { x: x.to_string(), y: y.to_string(), z: z.to_string() };
                let kind = FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: at.map(|v: i32| v.to_string()), op: BodyOp::NewBody, targets: vec![] };
                ids[i] = BodyId(r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
            }
            r.a.doc.body_appearance.insert(ids[0], [0.6, 0.1, 0.5]);
            r.a.doc.body_appearance.insert(ids[1], [0.2, 0.5, 0.1]);
            r.a.doc.body_finishes.extend(ids[..2].iter().map(|b| (*b, Surface { metal: 0.0, roughness: 1.0, clear: 0.0 })));
            for (id, c) in ids[2..].iter().zip(clear) {
                match c {
                    Some((colour, clear)) => {
                        r.a.doc.body_appearance.insert(*id, colour);
                        r.a.doc.body_finishes.insert(*id, Surface { metal: 0.0, roughness: 1.0, clear });
                    }
                    None => r.a.doc.hidden_bodies.extend([*id]),
                }
            }
            change(&mut r.a, ids[2]);
            r.a.want += 1;
            r.shown();
            r.a.cam = Camera { target: DVec3::new(10.0, 5.0, 8.0), yaw: -std::f64::consts::FRAC_PI_2, pitch: std::f64::consts::FRAC_PI_2 - 1e-4, ortho: true, ..Default::default() };
            r.a.cam.distance = 7.5 / (r.a.cam.fov_y / 2.0).tan();
            r.a.rebuild_draw();
            screen.see(&r.a)
        };
        let nothing = |_: &mut App, _: BodyId| {};
        // the middle of the left part and of the right
        let two = |p: &[[u8; 3]]| [400, 1000].map(|x| p[450 * SIZE[0] as usize + x].map(f32::from));
        let bare = two(&seen([0, 1, 2, 3], [None, None], &nothing));
        let white = [1.0; 3];
        // what a plate adds is the same over both parts, so the difference between them is what
        // it lets through: 0.96 of its clearness at each of its two sides; a colour, half of it
        for (plates, lets) in [([Some((white, 0.95)), None], [0.8317f32; 3]), ([Some((white, 0.95)), Some((white, 0.95))], [0.6918; 3]), ([Some(([0.0, 1.0, 0.0], 0.95)), None], [0.2079, 0.8317, 0.2079])] {
            let p = two(&seen([0, 1, 2, 3], plates, &nothing));
            for c in 0..3 {
                let wanted = (bare[0][c] - bare[1][c]) * lets[c].powf(1.0 / 2.2);
                assert!((p[0][c] - p[1][c] - wanted).abs() < 2.5, "{plates:?} {c}: {} {} for {wanted}", p[0][c], p[1][c]);
            }
        }
        let apart = |a: &[[u8; 3]], b: &[[u8; 3]]| a.iter().zip(b).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 2)).count();
        let plates = [Some(([0.9, 0.5, 0.2], 0.7)), Some(([0.2, 0.5, 0.9], 0.8))];
        let one = seen([0, 1, 2, 3], plates, &nothing);
        assert_eq!(apart(&one, &seen([3, 0, 2, 1], plates, &nothing)), 0);
        // selected: another colour, and still seen through
        let single = [plates[1], None];
        let marked = seen([0, 1, 2, 3], single, &|a, b| a.sel = vec![Sel::Body(b)]);
        let p = two(&marked);
        assert!(apart(&seen([0, 1, 2, 3], single, &nothing), &marked) > 100_000 && p[1][1] - p[0][1] > 15.0 && p[0][2] - p[1][2] > 15.0, "{p:?}");
        // not where materials are not shown
        let off = |a: &mut App, _: BodyId| a.ui_cfg.finishes = false;
        let solid = plates.map(|p| p.map(|p| (p.0, 0.0)));
        assert_eq!(apart(&seen([0, 1, 2, 3], plates, &off), &seen([0, 1, 2, 3], solid, &off)), 0);
    }
    eprintln!("{cards} graphics tried");
}

/// The axes are seen all along, not a line of the grid in their place, wherever one looks.
#[test]
fn the_axes_are_not_lost_in_the_grid() {
    let Some(_alone) = alone() else { return };
    let Some(rs) = card() else { return eprintln!("no graphics card: not tested") };
    let screen = Screen::new(rs);
    let mut r = Run::new();
    r.a.show_grid = true;
    for target in [[0.0, 0.0], [30.0, -10.0], [1000.0, 0.0]] {
        r.a.cam.target = DVec3::new(target[0], target[1], 0.0);
        r.a.cam.distance = 100.0;
        r.a.rebuild_draw();
        let p = screen.see(&r.a);
        // places along the x axis: the red line is there within a pixel
        for x in [-15.0, -5.0, 5.0, 15.0] {
            let q = r.a.cam.project(DVec3::new(target[0] + x + 0.5, 0.0, 0.0), DVec2::new(f64::from(SIZE[0]), f64::from(SIZE[1]))).unwrap();
            let red = (-2..=2).any(|dy| { let c = p[(q.y as i64 + dy) as usize * SIZE[0] as usize + q.x as usize]; c[0] > c[1].saturating_add(30) });
            assert!(red, "{target:?} {x}");
        }
    }
}

/// In the light of the render a ball looks in the view as it does in the traced picture, whatever
/// it is made of, from in front and in parallel; a ball, as it has every slant there is and
/// neither shades nor mirrors itself.
#[test]
fn the_view_can_have_the_light_of_the_render() {
    let Some(_alone) = alone() else { return };
    use construct_model::look::Surface;
    let block = 10usize;
    let (w, h) = (SIZE[0] as usize / block, SIZE[1] as usize / block);
    let mut all: Vec<Screen> = lighting().map(Screen::new).collect();
    if all.is_empty() {
        return eprintln!("no graphics card: not tested");
    }
    // as dark as the view is on the whole
    let back = [48; 3];
    all.iter_mut().for_each(|s| s.back = back);
    let mut r = Run::new();
    r.a.show_grid = false;
    r.a.ui_cfg.visual_style = gpu::Style::Shaded.index();
    let kind = FeatureKind::Primitive { kind: PrimitiveKind::Sphere { radius: "10".into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: ["3", "-4", "5"].map(String::from), op: BodyOp::NewBody, targets: vec![] };
    let id = BodyId(r.a.apply(Command::AddFeature { name: None, kind, index: None }).unwrap().feature.unwrap(), 0);
    r.a.doc.body_appearance.insert(id, [0.8, 0.5, 0.2]);
    let lamp = construct_model::rendering::Light { azimuth: 20.0, elevation: 10.0, distance: 1.2, radius: 0.1, strength: 1.5, color: [120, 160, 255] };
    // metal, roughness, texture, environment, a lamp, parallel
    for (metal, roughness, clear, texture, env, lit, ortho) in [
        (0.0, 1.0, 0.0, "", "Studio", false, false),
        (0.0, 0.3, 0.0, "", "Overcast", false, true),
        (0.0, 0.05, 0.0, "", "Sharp highlights", true, false),
        (1.0, 0.05, 0.0, "", "Studio", false, false),
        (1.0, 0.3, 0.0, "", "Studio", true, true),
        (1.0, 0.7, 0.0, "", "Overcast", false, false),
        (0.0, 0.5, 0.0, "Wood", "Studio", false, false),
        (0.0, 0.05, 0.9, "", "Studio", false, false),
        (0.0, 0.05, 0.5, "", "Studio", false, true),
        (0.0, 0.4, 0.7, "", "Overcast", true, false),
    ] {
        r.a.doc.body_finishes.insert(id, Surface { metal, roughness, clear });
        r.a.doc.body_textures.remove(&id);
        if !texture.is_empty() {
            let name = construct_render::Pattern::ALL.into_iter().map(|p| p.name()).find(|n| n.eq_ignore_ascii_case(texture)).unwrap();
            r.a.doc.body_textures.insert(id, name.into());
        }
        let e = construct_render::Environment::named(env).unwrap();
        let t = &mut r.a.raytrace;
        t.env = construct_render::ENVIRONMENTS.iter().position(|x| x.name == env).unwrap();
        (t.sun_az, t.sun_el, t.sun_strength, t.exposure, t.ground) = (e.sun_azimuth, e.sun_elevation, e.sun_strength, 1.2, false);
        t.lights = if lit { vec![lamp.clone()] } else { vec![] };
        (t.solid_bg, t.bg) = (true, Color32::from_rgb(back[0], back[1], back[2]));
        r.a.want += 1;
        r.shown();
        r.a.cam = Camera { target: DVec3::new(3.0, -4.0, 5.0), yaw: -1.1, pitch: 0.35, distance: 45.0, ortho, ..Default::default() };
        r.a.draw_key = 0;
        r.a.rebuild_draw();
        let scene = r.a.scene.clone().unwrap();
        let settings = construct_render::Settings { samples: 600, ..r.a.raytrace.settings(w, h) };
        let traced = construct_render::render(&construct_io::render_meshes(&scene, &r.a.doc), &r.a.render_camera(), &settings, None);
        for (card, screen) in all.iter().enumerate() {
            let seen = |r: &mut Run, on: bool| {
                r.a.ui_cfg.live_light = on;
                // (vertices go to one card, once)
                r.a.draw_key = 0;
                r.a.rebuild_draw();
                screen.see(&r.a)
            };
            let compare = |p: &[[u8; 3]]| {
                let (mut n, mut sum, mut far) = (0, 0.0f32, 0);
                for y in 0..h {
                    for x in 0..w {
                        // blocks wholly on the ball
                        let own = |i: usize| p[(y * block + i / block) * SIZE[0] as usize + x * block + i % block];
                        if (0..block * block).any(|i| own(i) == back) {
                            continue;
                        }
                        for c in 0..3 {
                            let mean = (0..block * block).map(|i| f32::from(own(i)[c])).sum::<f32>() / (block * block) as f32;
                            let off = (mean - f32::from(traced.pixel(x, y)[c])).abs();
                            (n, sum, far) = (n + 1, sum + off, far + usize::from(off > 12.0));
                        }
                    }
                }
                assert!(n > 3000, "{n}");
                (sum / n as f32, far as f32 / n as f32 * 100.0)
            };
            let (was, now) = (compare(&seen(&mut r, false)), compare(&seen(&mut r, true)));
            eprintln!("card {card} metal {metal} rough {roughness} clear {clear} {texture} {env} lamp {lit}: off by {:.2} of 255, {:.1} % by more than 12; in its own light {:.1}, {:.1} %", now.0, now.1, was.0, was.1);
            // (at the rim of what is half rough the pictures cut the blur off, and here it is only thinner)
            if clear == 0.0 { assert!(now.0 < 1.5 && now.1 < 2.5 && was.0 > 15.0); } else {
                // (what is seen through is only made up of what is shown, not of light)
                assert!(now.0 < 12.0 && now.0 * 2.0 < was.0);
            }
        }
    }
    // what is selected is seen to be, in this light too
    r.a.ui_cfg.live_light = true;
    let mut look = |sel: Vec<Sel>| {
        r.a.sel = sel;
        r.a.draw_key = 0;
        r.a.rebuild_draw();
        all[0].see(&r.a)
    };
    let (plain, marked) = (look(vec![]), look(vec![Sel::Body(id)]));
    assert!(plain.iter().zip(&marked).filter(|(a, b)| (0..3).any(|c| a[c].abs_diff(b[c]) > 15)).count() > 20_000);
}

/// A plate with a post and a block on it, joined: they throw shadows on it and on each other,
/// and corners see less of the sky.
fn shading_part(r: &mut Run) -> BodyId {
    let add = |r: &mut Run, kind, origin: [&str; 3], op| r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin.map(String::from), op, targets: vec![] }, index: None }).unwrap().feature.unwrap();
    let id = add(r, PrimitiveKind::Box { x: "60".into(), y: "40".into(), z: "5".into() }, ["0", "0", "0"], BodyOp::NewBody);
    add(r, PrimitiveKind::Cylinder { radius: "6".into(), height: "20".into() }, ["16", "24", "0"], BodyOp::Join);
    add(r, PrimitiveKind::Box { x: "12".into(), y: "16".into(), z: "14".into() }, ["38", "8", "0"], BodyOp::Join);
    BodyId(id, 0)
}

/// With its shadows the view is closer to the traced picture than without, in each light, for
/// what is matt, shines, or is metal. CONSTRUCT_PICTURES: a folder to put them side by side in;
/// CONSTRUCT_DESIGN: another design, of one body.
#[test]
fn a_part_shades_itself_in_the_light_of_the_render() {
    let Some(_alone) = alone() else { return };
    use construct_model::look::Surface;
    let block = 4usize;
    let (w, h) = (SIZE[0] as usize / block, SIZE[1] as usize / block);
    let mut all: Vec<Screen> = lighting().map(Screen::new).collect();
    if all.is_empty() {
        return eprintln!("no graphics card: not tested");
    }
    let back = [48; 3];
    all.iter_mut().for_each(|s| s.back = back);
    let mut r = Run::new();
    r.a.show_grid = false;
    r.a.ui_cfg.visual_style = gpu::Style::Shaded.index();
    r.a.ui_cfg.live_light = true;
    let (id, middle, far) = if let Some(p) = std::env::var_os("CONSTRUCT_DESIGN") {
        r.a.doc = construct_io::from_bytes(&std::fs::read(p).unwrap()).unwrap();
        r.a.want += 1;
        r.shown();
        r.a.rebuild_draw();
        let (lo, hi) = r.a.model_box;
        (r.a.scene.as_ref().unwrap().bodies[0].id, ((lo + hi) / 2.0).as_dvec3(), f64::from((hi - lo).length()) * 1.5)
    } else {
        (shading_part(&mut r), DVec3::new(30.0, 20.0, 6.0), 110.0)
    };
    r.a.doc.body_appearance.insert(id, [0.62, 0.66, 0.72]);
    let lamp = construct_model::rendering::Light { azimuth: 200.0, elevation: 35.0, distance: 1.4, radius: 0.1, strength: 1.5, color: [255, 190, 120] };
    for (n, (metal, roughness, env, lit, ortho, strength)) in [
        (0.0, 1.0, "Studio", false, false, 1.0),
        (0.0, 1.0, "Overcast", false, true, 1.0),
        (0.0, 1.0, "Sharp highlights", false, false, 1.0),
        (0.0, 1.0, "Studio", false, false, 0.0),
        (0.0, 0.4, "Studio", true, false, 1.0),
        (1.0, 0.4, "Studio", false, false, 1.0),
    ].into_iter().enumerate() {
        r.a.doc.body_finishes.insert(id, Surface { metal, roughness, clear: 0.0 });
        let e = construct_render::Environment::named(env).unwrap();
        let t = &mut r.a.raytrace;
        t.env = construct_render::ENVIRONMENTS.iter().position(|x| x.name == env).unwrap();
        (t.sun_az, t.sun_el, t.sun_strength, t.exposure, t.ground) = (e.sun_azimuth, e.sun_elevation, e.sun_strength * strength, 1.2, false);
        t.lights = if lit { vec![lamp.clone()] } else { vec![] };
        (t.solid_bg, t.bg) = (true, Color32::from_rgb(back[0], back[1], back[2]));
        r.a.want += 1;
        r.shown();
        r.a.cam = Camera { target: middle, yaw: -1.1, pitch: 0.6, distance: far, ortho, ..Default::default() };
        r.a.draw_key = 0;
        r.a.rebuild_draw();
        let scene = r.a.scene.clone().unwrap();
        let settings = construct_render::Settings { samples: 400, ..r.a.raytrace.settings(w, h) };
        let traced = construct_render::render(&construct_io::render_meshes(&scene, &r.a.doc), &r.a.render_camera(), &settings, None);
        for (card, screen) in all.iter().enumerate() {
            let mut seen = |on: bool| {
                r.a.ui_cfg.live_shadows = on;
                r.a.draw_key = 0;
                r.a.rebuild_draw();
                screen.see(&r.a)
            };
            let small = |p: &[[u8; 3]]| -> Vec<Option<[f32; 3]>> {
                (0..w * h)
                    .map(|i| {
                        let own = |k: usize| p[(i / w * block + k / block) * SIZE[0] as usize + i % w * block + k % block];
                        (0..block * block).all(|k| own(k) != back).then(|| [0, 1, 2].map(|c| (0..block * block).map(|k| f32::from(own(k)[c])).sum::<f32>() / (block * block) as f32))
                    })
                    .collect()
            };
            let (plain, shaded) = (small(&seen(false)), small(&seen(true)));
            let off = |p: &[Option<[f32; 3]>]| {
                let d: Vec<f32> = p.iter().enumerate().filter_map(|(i, c)| c.map(|c| (0..3).map(|k| (c[k] - f32::from(traced.pixel(i % w, i / w)[k])).abs()).sum::<f32>() / 3.0)).collect();
                assert!(d.len() > 5000, "{}", d.len());
                (d.iter().sum::<f32>() / d.len() as f32, d.iter().filter(|d| **d > 12.0).count() as f32 * 100.0 / d.len() as f32)
            };
            let (was, now) = (off(&plain), off(&shaded));
            eprintln!("card {card} metal {metal} rough {roughness} {env} sun {strength} lamp {lit}: off by {:.2} of 255, {:.1} % by more than 12; without shadows {:.2}, {:.1} %", now.0, now.1, was.0, was.1);
            if let Some(dir) = std::env::var_os("CONSTRUCT_PICTURES") {
                let mut img = construct_render::Image { width: 3 * w, height: h, rgba: vec![255; 12 * w * h] };
                for i in 0..w * h {
                    let t = traced.pixel(i % w, i / w);
                    for (k, c) in [plain[i].unwrap_or([48.0; 3]), shaded[i].unwrap_or([48.0; 3]), [0, 1, 2].map(|c| f32::from(t[c]))].into_iter().enumerate() {
                        let at = 4 * (i / w * 3 * w + k * w + i % w);
                        (0..3).for_each(|q| img.rgba[at + q] = c[q] as u8);
                    }
                }
                std::fs::write(std::path::Path::new(&dir).join(format!("shade-{n}-{card}.png")), img.png().unwrap()).unwrap();
            }
            assert!(now.0 < 0.75 * was.0 && now.0 < 7.0);
        }
    }
}

/// Writes the view as large as it is, for the eye: CONSTRUCT_DESIGN, into CONSTRUCT_PICTURES.
#[test]
#[ignore = "pictures to look at"]
fn pictures_of_the_shaded_view() {
    let Some(_alone) = alone() else { return };
    let Some(rs) = card() else { return eprintln!("no graphics card") };
    let mut r = Run::new();
    if let Some(p) = std::env::var_os("CONSTRUCT_DESIGN") {
        r.a.doc = construct_io::from_bytes(&std::fs::read(p).unwrap()).unwrap();
        r.a.want += 1;
    } else {
        shading_part(&mut r);
    }
    r.shown();
    r.a.show_grid = false;
    r.a.ui_cfg.visual_style = gpu::Style::Shaded.index();
    r.a.ui_cfg.live_light = true;
    let mut screen = Screen::new(rs);
    screen.back = [60, 64, 72];
    r.a.rebuild_draw();
    let (lo, hi) = r.a.model_box;
    r.a.cam = Camera { target: ((lo + hi) / 2.0).as_dvec3(), yaw: -1.1, pitch: 0.6, distance: f64::from((hi - lo).length()) * 1.5, ..Default::default() };
    let dir = std::path::PathBuf::from(std::env::var_os("CONSTRUCT_PICTURES").unwrap());
    for (name, on) in [("plain", false), ("shaded", true)] {
        r.a.ui_cfg.live_shadows = on;
        r.a.draw_key = 0;
        r.a.rebuild_draw();
        let rgba = screen.see(&r.a).iter().flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        let img = construct_render::Image { width: SIZE[0] as usize, height: SIZE[1] as usize, rgba };
        std::fs::write(dir.join(format!("view-{name}.png")), img.png().unwrap()).unwrap();
    }
}

/// A shadow goes with the body that casts it, is gone with it, and what is clear casts none.
#[test]
fn shadows_go_with_their_bodies() {
    let Some(_alone) = alone() else { return };
    use construct_model::look::Surface;
    for rs in lighting() {
        let mut r = Run::new();
        let add = |r: &mut Run, x: &str, y: &str, z: &str, origin: [&str; 3]| BodyId(r.a.apply(Command::AddFeature { name: None, kind: FeatureKind::Primitive { kind: PrimitiveKind::Box { x: x.into(), y: y.into(), z: z.into() }, plane: PlaneRef::Origin(OriginPlane::XY), origin: origin.map(String::from), op: BodyOp::NewBody, targets: vec![] }, index: None }).unwrap().feature.unwrap(), 0);
        add(&mut r, "100", "100", "2", ["0", "0", "0"]);
        // 10 above the plate, under a sun straight above: its shadow is right below it
        let block = add(&mut r, "10", "10", "10", ["20", "45", "12"]);
        r.shown();
        r.a.show_grid = false;
        r.a.ui_cfg.visual_style = gpu::Style::Shaded.index();
        r.a.ui_cfg.live_light = true;
        let t = &mut r.a.raytrace;
        (t.sun_az, t.sun_el, t.sun_strength, t.exposure) = (0.0, 90.0, 3.0, 0.5);
        r.a.cam = Camera { target: DVec3::new(50.0, 50.0, 2.0), yaw: -std::f64::consts::FRAC_PI_2, pitch: 0.35, distance: 200.0, ortho: true, ..Default::default() };
        let screen = Screen::new(rs);
        // how bright the plate is at a place under where the block is or will be
        let at = |r: &mut Run, screen: &Screen| {
            r.a.draw_key = 0;
            r.a.rebuild_draw();
            let p = screen.see(&r.a);
            [25.0, 75.0].map(|x| {
                let q = r.a.cam.project(DVec3::new(x, 50.0, 2.0), DVec2::new(f64::from(SIZE[0]), f64::from(SIZE[1]))).unwrap();
                i32::from(p[q.y as usize * SIZE[0] as usize + q.x as usize][1])
            })
        };
        let [under, beside] = at(&mut r, &screen);
        assert!(beside - under > 40, "{under} {beside}");
        // moved by 50 as in a video, without being drawn anew
        let place = |x: f64| gpu::Stood::new(&glam::DAffine3::from_translation(DVec3::new(x, 0.0, 0.0)), None);
        r.a.stand = Arc::new(gpu::Stand { rev: 1, all: vec![(gpu::Stood::STILL, true), (place(50.0), true)] });
        let [was, now] = at(&mut r, &screen);
        assert!((was - beside).abs() < 6 && (now - under).abs() < 6, "{was} {now}");
        r.a.stand = Arc::new(gpu::Stand { rev: 2, all: vec![(gpu::Stood::STILL, true), (place(50.0), false)] });
        let none = at(&mut r, &screen);
        assert!(none.iter().all(|n| (n - beside).abs() < 6), "{none:?}");
        // and switched off, or clear
        r.a.stand = Arc::new(gpu::Stand { rev: 3, all: vec![] });
        assert!((at(&mut r, &screen)[0] - under).abs() < 3);
        r.a.ui_cfg.live_shadows = false;
        assert!((at(&mut r, &screen)[0] - beside).abs() < 6);
        r.a.ui_cfg.live_shadows = true;
        r.a.doc.body_finishes.insert(block, Surface { metal: 0.0, roughness: 0.1, clear: 0.9 });
        r.a.want += 1;
        r.shown();
        assert!((at(&mut r, &screen)[0] - beside).abs() < 6);
    }
}

/// The shadow on the ground dims a white background as the ground of the traced picture is dimmer
/// than without the part; none from below, without a ground, or away from the part.
/// CONSTRUCT_PICTURES: a folder to put them side by side in; CONSTRUCT_DESIGN: another design.
#[test]
fn the_ground_has_the_shadow_of_the_traced_picture() {
    let Some(_alone) = alone() else { return };
    let block = 4usize;
    let (w, h) = (SIZE[0] as usize / block, SIZE[1] as usize / block);
    let mut all: Vec<Screen> = lighting().map(Screen::new).collect();
    all.iter_mut().for_each(|s| s.back = [255; 3]);
    let mut r = Run::new();
    r.a.show_grid = false;
    r.a.ui_cfg.visual_style = gpu::Style::Shaded.index();
    r.a.ui_cfg.live_light = true;
    if let Some(p) = std::env::var_os("CONSTRUCT_DESIGN") {
        r.a.doc = construct_io::from_bytes(&std::fs::read(p).unwrap()).unwrap();
        r.a.want += 1;
    } else {
        shading_part(&mut r);
    }
    r.shown();
    r.a.rebuild_draw();
    let (lo, hi) = r.a.model_box;
    let size = f64::from((hi - lo).length());
    let lamp = construct_model::rendering::Light { azimuth: 200.0, elevation: 35.0, distance: 1.4, radius: 0.1, strength: 1.5, color: [255, 190, 120] };
    for (n, (env, strength, low, lit, ortho)) in [("Studio", 1.0, None, false, false), ("Overcast", 1.0, None, false, true), ("Sharp highlights", 1.0, None, false, false), ("Studio", 0.0, None, false, false), ("Studio", 0.5, None, true, false), ("Studio", 1.0, Some(15.0), false, false)].into_iter().enumerate() {
        let e = construct_render::Environment::named(env).unwrap();
        let t = &mut r.a.raytrace;
        t.env = construct_render::ENVIRONMENTS.iter().position(|x| x.name == env).unwrap();
        (t.sun_az, t.sun_el, t.sun_strength, t.exposure, t.ground) = (e.sun_azimuth, low.unwrap_or(e.sun_elevation), e.sun_strength * strength, 1.0, true);
        t.lights = if lit { vec![lamp.clone()] } else { vec![] };
        r.a.cam = Camera { target: ((lo + hi) / 2.0).as_dvec3(), yaw: -1.1, pitch: 0.6, distance: size * 1.9, ortho, ..Default::default() };
        let settings = construct_render::Settings { samples: 600, ..r.a.raytrace.settings(w, h) };
        let meshes = construct_io::render_meshes(&r.a.scene.clone().unwrap(), &r.a.doc);
        let picture = |m: &[construct_render::Mesh]| construct_render::render_scene(&construct_render::Scene::within(m, Some((lo, hi))), &r.a.render_camera(), &settings, None);
        let (with, without) = (picture(&meshes), picture(&[]));
        for (card, screen) in all.iter().enumerate() {
            // where the part is, by a picture without shadows
            let mut seen = |on: bool| {
                r.a.ui_cfg.live_shadows = on;
                r.a.draw_key = 0;
                r.a.rebuild_draw();
                screen.see(&r.a)
            };
            let (bare, shaded) = (seen(false), seen(true));
            let mut img = construct_render::Image { width: 2 * w, height: h, rgba: vec![255; 8 * w * h] };
            let (mut sum, mut most, mut flat, mut count) = (0.0, 0.0f32, 0.0, 0);
            let (mut own_sum, mut own_count) = (0.0, 0);
            for i in 0..w * h {
                let own = |k: usize| (i / w * block + k / block) * SIZE[0] as usize + i % w * block + k % block;
                let mean = |p: &[[u8; 3]], c: usize| (0..block * block).map(|k| f32::from(p[own(k)][c])).sum::<f32>() / (block * block) as f32;
                let (a, b) = (with.pixel(i % w, i / w), without.pixel(i % w, i / w));
                let ground = (0..block * block).all(|k| bare[own(k)] == [255; 3]);
                let part = (0..block * block).all(|k| bare[own(k)] != [255; 3]);
                for c in 0..3 {
                    // (above the horizon there is no ground, and nothing differs)
                    let is = (f32::from(a[c]) / f32::from(b[c]).max(1.0)).min(1.0) * 255.0;
                    let got = mean(&shaded, c);
                    img.rgba[4 * (i / w * 2 * w + i % w) + c] = got as u8;
                    img.rgba[4 * (i / w * 2 * w + w + i % w) + c] = if ground { is as u8 } else { a[c] };
                    if part {
                        (own_sum, own_count) = (own_sum + (got - f32::from(a[c])).abs(), own_count + 1);
                    }
                    if ground {
                        (sum, flat, count) = (sum + (got - is).abs(), flat + (255.0 - is), count + 1);
                        most = most.max((got - is).abs());
                    }
                }
            }
            let (off, was) = (sum / count as f32, flat / count as f32);
            eprintln!("card {card} {env} sun {strength} at {low:?} lamp {lit}: off by {off:.2} of 255, at most {most:.0}; without {was:.2}; the part itself {:.2}", own_sum / own_count as f32);
            if let Some(dir) = std::env::var_os("CONSTRUCT_PICTURES") {
                std::fs::write(std::path::Path::new(&dir).join(format!("ground-{n}-{card}.png")), img.png().unwrap()).unwrap();
            }
            assert!(off < 0.55 * was && off < 1.6 && own_sum / (own_count as f32) < 7.0);
            // what is white with them on, where the part is not, from below and without a ground
            let mut all_white = |pitch: f64, ground: bool| {
                let was = (r.a.cam.pitch, r.a.raytrace.ground);
                (r.a.cam.pitch, r.a.raytrace.ground) = (pitch, ground);
                let see = |r: &mut Run, on: bool| {
                    r.a.ui_cfg.live_shadows = on;
                    r.a.draw_key = 0;
                    r.a.rebuild_draw();
                    screen.see(&r.a)
                };
                let (bare, shaded) = (see(&mut r, false), see(&mut r, true));
                (r.a.cam.pitch, r.a.raytrace.ground) = was;
                bare.iter().zip(&shaded).filter(|(b, _)| **b == [255; 3]).all(|(_, s)| *s == [255; 3])
            };
            assert!(all_white(-0.6, true) && all_white(0.6, false) && !all_white(0.6, true));
        }
    }
}

/// The card's own clock gives a time for frames with shadows and without, on each card that has
/// one, and less than those frames took altogether; a quick card keeps its shadows. With
/// CONSTRUCT_SOFTWARE=1 the first card is one that is worked out by the processor.
#[test]
fn the_card_times_the_view_itself() {
    let Some(_alone) = alone() else { return };
    for rs in cards() {
        let name = format!("{} ({:?})", rs.adapter.get_info().name, rs.adapter.get_info().backend);
        if crate::clock::features(rs.device.features()).is_empty() {
            eprintln!("{name}: no clock");
            continue;
        }
        let mut r = Run::new();
        shading_part(&mut r);
        r.shown();
        r.a.ui_cfg.live_light = true;
        r.a.rebuild_draw();
        r.a.cam = Camera { target: DVec3::new(30.0, 20.0, 6.0), yaw: -1.1, pitch: 0.6, distance: 110.0, ..Default::default() };
        let screen = Screen::new(rs);
        let shades = gpu::has_light(&screen.rs.adapter);
        for on in [true, false].into_iter().filter(|on| shades || !on) {
            r.a.ui_cfg.live_shadows = on;
            let from = Instant::now();
            for _ in 0..24 {
                r.a.clock.want.store(true, std::sync::atomic::Ordering::Relaxed);
                screen.draw(&r.a);
            }
            let whole = from.elapsed().as_secs_f32();
            let took = std::mem::take(&mut *r.a.clock.took.lock().unwrap());
            let mut ms: Vec<f32> = took.iter().filter(|t| t.1 == on).map(|t| t.0 * 1e3).collect();
            // (the software device of Windows Server 2022 has a clock that never says anything)
            if !shades && took.is_empty() {
                continue;
            }
            assert!(ms.len() >= 5 && ms.len() + 1 >= took.len(), "{name}: {took:?}");
            assert!(ms.iter().all(|t| *t > 0.0) && ms.iter().sum::<f32>() < whole * 1e3, "{name}: {ms:?} in {whole} s");
            ms.sort_by(f32::total_cmp);
            eprintln!("{name}: shadows {on}: {:.2} ms on the card, {:.2} a frame in all", ms[ms.len() / 2], whole * 1e3 / 24.0);
        }
        // and what comes of it
        r.a.ui_cfg.live_shadows = true;
        let ctx = egui::Context::default();
        let from = Instant::now();
        while from.elapsed().as_secs_f32() < if shades { 4.0 } else { 0.0 } && r.a.ui_cfg.live_shadows {
            r.a.mind_shadows(&ctx);
            screen.draw(&r.a);
        }
        eprintln!("{name}: after {:.1} s shadows {}: {:?}", from.elapsed().as_secs_f32(), r.a.ui_cfg.live_shadows, r.a.log.iter().rev().find(|l| l.0.contains("switched off")));
        if screen.rs.adapter.get_info().device_type == wgpu::DeviceType::DiscreteGpu {
            assert!(r.a.ui_cfg.live_shadows);
        }
    }
}
