//! The path tracer on the GPU: a wgpu compute shader that adds samples to an accumulation
//! buffer, progressively, and writes the tone-mapped image to a texture.
//!
//! The same scene (triangles in the CPU's bounding-volume hierarchy, smooth corner normals,
//! finishes) and the same lighting model (sun with soft shadows through clear bodies, sky,
//! ground shadow catcher with optional reflections, solid backdrop, exposure, ACES tone map)
//! as the CPU renderer, traced as a full multi-bounce path per sample.
//!
//! [`GpuTracer`] runs on a device it is given (the app shares its window's device and shows
//! [`GpuTracer::texture`] directly); [`headless_device`] makes one for the command line.

use crate::{Camera, Cover, Image, Layer, Picture, Scene, Settings};
use glam::Vec3;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wgpu::util::DeviceExt;

/// The procedural textures in WGSL, for any shader that draws Construct's materials.
pub const PATTERNS_WGSL: &str = include_str!("patterns.wgsl");
/// Pictures on surfaces in WGSL, which reads what [`Packed`] and [`pixels`] hold.
pub const PICTURES_WGSL: &str = include_str!("pictures.wgsl");
const SHADER: &str = include_str!("trace.wgsl");
const WG: u32 = 8;

/// Whether tracing on this adapter is any use: one that is only software takes far longer than
/// the CPU tracer does, and the one Windows has loses its device or crashes on the way (seen in
/// construct-render's tests, several at once). CONSTRUCT_SOFTWARE_GPU=1 asks for it all the same.
/// CONSTRUCT_NO_GPU=1 says no to every one, to try what computers without a card get.
pub fn can_trace(adapter: &wgpu::Adapter) -> bool {
    !no_gpu() && (adapter.get_info().device_type != wgpu::DeviceType::Cpu || software_asked())
}

fn no_gpu() -> bool {
    std::env::var_os("CONSTRUCT_NO_GPU").is_some()
}

fn software_asked() -> bool {
    std::env::var_os("CONSTRUCT_SOFTWARE_GPU").is_some()
}

/// So long a piece of a picture is to take: the desktop is drawn between two of them, and Windows
/// resets a card that is at one for a few seconds.
const PIECE: Duration = Duration::from_millis(80);
/// The pixels of the first piece, times the samples of each, before it is known how fast the
/// card is.
const FIRST: u64 = 1 << 16;

/// So long a graphics card may take to answer. No more than one piece is ever waited for.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// Waits for all that was given to the card, and no longer than `most`.
fn wait_for(device: &wgpu::Device, most: Duration) -> Result<(), String> {
    match device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(most) }) {
        Ok(_) => Ok(()),
        Err(wgpu::PollError::Timeout) => Err(no_answer(most)),
        Err(e) => Err(e.to_string()),
    }
}

/// What is said of a card that does not answer.
pub fn no_answer(after: Duration) -> String {
    format!("the graphics card has not answered for {} seconds", after.as_secs())
}

/// Runs calls to the graphics card and gives what went wrong as an error, whether wgpu reports
/// it or panics, as it does when a lost device is waited for.
fn guarded<T>(device: &wgpu::Device, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let scopes = [wgpu::ErrorFilter::OutOfMemory, wgpu::ErrorFilter::Validation, wgpu::ErrorFilter::Internal].map(|k| device.push_error_scope(k));
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let mut told: Vec<String> = scopes.into_iter().rev().filter_map(|s| pollster::block_on(s.pop())).map(|e| e.to_string()).collect();
    match done {
        Err(p) => {
            told.push(p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "it stopped without a word".into()));
        }
        Ok(Err(e)) => told.push(e),
        Ok(Ok(v)) if told.is_empty() => return Ok(v),
        Ok(Ok(_)) => {}
    }
    // the first line says it; what follows is where in wgpu it was
    let first = told.swap_remove(0);
    Err(first.lines().map(str::trim).filter(|l| !l.is_empty()).take(4).collect::<Vec<_>>().join(" "))
}

/// A device and queue of its own, for rendering without a window. One is enough for a program:
/// a graphics driver was seen to stop for good where one thread asked for a device while
/// another used its own (NVIDIA 621.40, Vulkan).
pub fn headless_device() -> Result<(wgpu::Device, wgpu::Queue, String), String> {
    // (the driver is asked by another thread, which is left alone if it never comes back)
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("graphics card".into()).spawn(move || tx.send(new_device())).map_err(|e| e.to_string())?;
    rx.recv_timeout(PATIENCE).map_err(|e| match e {
        std::sync::mpsc::RecvTimeoutError::Timeout => no_answer(PATIENCE),
        std::sync::mpsc::RecvTimeoutError::Disconnected => "the graphics driver failed".into(),
    })?
}

fn new_device() -> Result<(wgpu::Device, wgpu::Queue, String), String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        // the system's software device, as on computers without a graphics card, to test with
        force_fallback_adapter: software_asked(),
        compatible_surface: None,
        ..Default::default()
    }))
    .map_err(|e| format!("no GPU adapter: {e}"))?;
    let name = adapter.get_info().name;
    if no_gpu() {
        return Err("CONSTRUCT_NO_GPU is set".into());
    }
    if !can_trace(&adapter) {
        return Err(format!("no graphics card, only software ({name})"));
    }
    // as much memory at a time as there is: a large picture needs more than the least
    let (most, mut limits) = (adapter.limits(), wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits()));
    limits.max_storage_buffer_binding_size = most.max_storage_buffer_binding_size;
    limits.max_buffer_size = most.max_buffer_size;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("construct-render"),
        required_limits: limits,
        ..Default::default()
    }))
    .map_err(|e| format!("GPU device: {e}"))?;
    Ok((device, queue, name))
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    eye: [f32; 4],
    fwd: [f32; 4],   // w: half height of the view (tan(fov/2), or ortho half height)
    right: [f32; 4], // w: aspect
    up: [f32; 4],    // w: 1 orthographic
    sun: [f32; 4],   // w: strength
    sky_top: [f32; 4], // w: sun angular radius
    sky_hor: [f32; 4], // w: 1 when there is a ground
    ground: [f32; 4],  // w: ground height
    bg: [f32; 4],      // w: 1 when there is a solid backdrop
    misc: [f32; 4],    // x: extent, y: ground reflection, z: exposure, w: node count
    lens: [f32; 4],    // x: lens radius, y: focus distance, z: lights, w: how far off a surface a ray begins
    dims: [u32; 4],    // width, height, samples so far, samples this dispatch
    rows: [u32; 4],    // the first row of this piece
    lamps: [[f32; 4]; 2 * crate::LIGHTS], // place (w: radius) and strength × distance², lens.z of them
}

/// A progressive GPU render of one scene at one size.
pub struct GpuTracer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::ComputePipeline,
    bind: wgpu::BindGroup,
    params: wgpu::Buffer,
    acc: wgpu::Buffer,
    out: wgpu::Texture,
    base: Params,
    width: u32,
    height: u32,
    samples: u32,
    /// The row the next piece begins at, and the samples its picture gets.
    row: u32,
    spp: u32,
    /// Pixels times samples in a piece, and how long the last took that was not waited for.
    pub(crate) much: u64,
    last: Arc<std::sync::Mutex<Option<Duration>>>,
    /// The middle of the model, which the lights go by, its size, and how far off a surface a ray begins.
    centre: Vec3,
    all: (Vec3, f32),
    eps: f32,
}

/// What is on a surface: a picture all over it, and those laid on.
pub type On<'a> = (Option<&'a Cover>, &'a [Layer]);

/// The most pictures laid on one surface.
const MOST_LAYERS: usize = 254;

/// The pictures of some surfaces, each once.
pub fn pictures(all: &[On]) -> Vec<Arc<Picture>> {
    let mut out: Vec<Arc<Picture>> = vec![];
    for p in all.iter().flat_map(|(c, l)| c.iter().map(|c| &c.picture).chain(l.iter().take(MOST_LAYERS).map(|l| &l.picture))) {
        if !out.iter().any(|o| Arc::ptr_eq(o, p)) {
            out.push(p.clone());
        }
    }
    out
}

/// The pixels of pictures, four to a row, each picture followed by up to `smaller` sizes of it,
/// every one half the one before; and for each its first row, and how many sizes follow.
pub fn pixels(pictures: &[Arc<Picture>], smaller: u32) -> (Vec<[u32; 2]>, Vec<[u32; 4]>) {
    let (mut first, mut rows) = (vec![], vec![]);
    for p in pictures {
        let at = rows.len() as u32;
        let mut put = |p: &Picture| rows.extend(p.pixels().chunks(4).map(|c| [0, 1, 2, 3].map(|i| c.get(i).map_or(0, |p| u32::from_le_bytes(*p)))));
        put(p);
        let mut n = 0;
        let mut last: Option<Picture> = None;
        while n < smaller {
            let from = last.as_ref().unwrap_or(p);
            if from.size() == [1, 1] {
                break;
            }
            let half = from.halved();
            put(&half);
            last = Some(half);
            n += 1;
        }
        first.push([at, n]);
    }
    (first, rows)
}

/// Pictures on surfaces as the shader reads them.
pub struct Packed {
    /// For each surface where its rows begin, times 256, and how many pictures it has.
    pub on: Vec<u32>,
    pub rows: Vec<[u32; 4]>,
}

/// Packs what is on some surfaces, whose `pictures` have their pixels at `first`. Their rows go
/// at `row` on; `base` tells where the pixels begin from how many rows there are to that.
pub fn pack(all: &[On], pictures: &[Arc<Picture>], first: &[[u32; 2]], row: u32, base: impl Fn(u32) -> u32) -> Packed {
    let laid = |(c, l): &On| c.is_some() as u32 + l.len().min(MOST_LAYERS) as u32;
    let base = base(row + 6 * all.iter().map(laid).sum::<u32>());
    let place = |p: &Arc<Picture>| {
        let [at, n] = pictures.iter().position(|o| Arc::ptr_eq(o, p)).map_or([0, 0], |i| first[i]);
        [base + at, n]
    };
    let mut out = Packed { on: vec![], rows: vec![] };
    for on in all {
        out.on.push((row + out.rows.len() as u32) << 8 | laid(on));
        // a cover first, as the lowest layer
        out.rows.extend(on.0.iter().flat_map(|c| c.packed(place(&c.picture))));
        out.rows.extend(on.1.iter().take(MOST_LAYERS).flat_map(|l| l.packed(place(&l.picture))));
    }
    out
}

fn v4(v: Vec3, w: f32) -> [f32; 4] {
    [v.x, v.y, v.z, w]
}

impl GpuTracer {
    /// Uploads `scene` and makes buffers for a `width` x `height` image.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, width: u32, height: u32) -> Result<GpuTracer, String> {
        guarded(device, || GpuTracer::make(device, queue, scene, width, height))
    }

    fn make(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, width: u32, height: u32) -> Result<GpuTracer, String> {
        let (width, height) = (width.max(1), height.max(1));
        let lim = device.limits();
        if width > lim.max_texture_dimension_2d || height > lim.max_texture_dimension_2d {
            return Err(format!("{width}×{height} is larger than this GPU's {} pixel limit", lim.max_texture_dimension_2d));
        }
        // the samples' sums, and the picture on its way back
        let (sums, back) = (width as u64 * height as u64 * 16, (width as u64 * 4).next_multiple_of(256) * height as u64);
        if sums > lim.max_storage_buffer_binding_size as u64 || sums.max(back) > lim.max_buffer_size {
            return Err(format!("{width}×{height} takes more memory at a time than this GPU gives ({} MB of {} MB)", sums >> 20, (lim.max_storage_buffer_binding_size as u64).min(lim.max_buffer_size) >> 20));
        }
        // triangles: a(+mesh), e1, e2, na, nb, nc; nodes: min(+first), max(+count); materials
        let mut tris: Vec<[f32; 4]> = Vec::with_capacity(scene.tris.len() * 6 + 6);
        for t in &scene.tris {
            tris.push(v4(t.a, f32::from_bits(t.mesh)));
            tris.extend([v4(t.e1, 0.0), v4(t.e2, 0.0), v4(t.na, 0.0), v4(t.nb, 0.0), v4(t.nc, 0.0)]);
        }
        let mut nodes: Vec<[f32; 4]> = Vec::with_capacity(scene.nodes.len() * 2 + 2);
        for n in &scene.nodes {
            nodes.push(v4(n.min, f32::from_bits(n.first)));
            nodes.push(v4(n.max, f32::from_bits(n.count)));
        }
        // two rows a material and three for where it was made, then the pictures' layers, then their pixels
        let covers: Vec<_> = scene.covers.iter().map(Option::as_ref).zip(scene.layers.iter().map(Vec::as_slice)).collect();
        let used = pictures(&covers);
        let (first, pixels) = pixels(&used, 0);
        let rows = 5 * scene.colors.len();
        let packed = pack(&covers, &used, &first, rows as u32, |rows| rows);
        let mut mats: Vec<[u32; 4]> = Vec::with_capacity(rows + packed.rows.len() + pixels.len());
        for (((c, f), on), home) in scene.colors.iter().zip(&scene.finishes).zip(&packed.on).zip(&scene.homes) {
            mats.push(v4(*c, f.metal).map(f32::to_bits));
            mats.push([f.roughness.to_bits(), f.transmission.to_bits(), f.pattern.id(), *on]);
            let (m, t) = (home.matrix3.transpose(), home.translation);
            mats.extend([(m.x_axis, t.x), (m.y_axis, t.y), (m.z_axis, t.z)].map(|(r, t)| v4(r.into(), t).map(f32::to_bits)));
        }
        mats.extend(packed.rows);
        mats.extend(pixels);
        // a binding may not be empty
        for v in [&mut tris, &mut nodes] {
            if v.is_empty() {
                v.push([0.0; 4]);
            }
        }
        if mats.is_empty() {
            mats.push([0; 4]);
        }
        let biggest = (tris.len().max(nodes.len()) * 16) as u64;
        if biggest > lim.max_storage_buffer_binding_size as u64 {
            return Err(format!("the model has too many triangles for this GPU ({} MB of {} MB)", biggest >> 20, lim.max_storage_buffer_binding_size >> 20));
        }
        let pixels = (mats.len() * 16) as u64;
        if pixels > lim.max_storage_buffer_binding_size as u64 {
            return Err(format!("the pictures on the model are too large for this GPU ({} MB of {} MB)", pixels >> 20, lim.max_storage_buffer_binding_size >> 20));
        }
        let storage = |label: &str, data: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(label), contents: data, usage: wgpu::BufferUsages::STORAGE })
        };
        let (tb, nb, mb) = (storage("tris", bytemuck::cast_slice(&tris)), storage("nodes", bytemuck::cast_slice(&nodes)), storage("mats", bytemuck::cast_slice(&mats)));
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("params"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let acc = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("accumulation"),
            size: width as u64 * height as u64 * 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tex = |label: &str, format: wgpu::TextureFormat, usage: wgpu::TextureUsages| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        // sRGB-encoded bytes in a plain unorm texture: what egui samples (it works in gamma space)
        let out = tex("render", wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("trace"), source: wgpu::ShaderSource::Wgsl(format!("{SHADER}\n{PATTERNS_WGSL}\n{PICTURES_WGSL}").into()) });
        let ro = |b: u32| wgpu::BindGroupLayoutEntry {
            binding: b,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trace"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                ro(1),
                ro(2),
                ro(3),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: false }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture { access: wgpu::StorageTextureAccess::WriteOnly, format: wgpu::TextureFormat::Rgba8Unorm, view_dimension: wgpu::TextureViewDimension::D2 },
                    count: None,
                },
            ],
        });
        let out_view = out.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trace"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: tb.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: nb.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: mb.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: acc.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&out_view) },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("trace"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let mut base: Params = bytemuck::Zeroable::zeroed();
        base.misc = [scene.extent, 0.0, 1.0, scene.nodes.len() as f32];
        base.ground[3] = scene.ground_z;
        base.dims = [width, height, 0, 1];
        Ok(GpuTracer { device: device.clone(), queue: queue.clone(), pipeline, bind, params, acc, out, base, width, height, samples: 0, row: 0, spp: 1, much: FIRST, last: Default::default(), centre: scene.centre, all: scene.all, eps: scene.eps })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Samples per pixel so far.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// The image (Rgba8Unorm holding sRGB-encoded values, as egui expects), updated by every
    /// [`step`](Self::step).
    pub fn texture(&self) -> &wgpu::Texture {
        &self.out
    }

    /// Starts again from no samples, seen by `cam` and lit by `s` (its size and sample count
    /// are not used: the size is fixed at creation and samples come from [`step`](Self::step)).
    pub fn restart(&mut self, cam: &Camera, s: &Settings) -> Result<(), String> {
        let fwd = (cam.target - cam.eye).normalize();
        let right = fwd.cross(cam.up).normalize_or(Vec3::X);
        let up = right.cross(fwd);
        let half_h = cam.ortho_half_height.unwrap_or((cam.fov_y / 2.0).tan());
        let p = &mut self.base;
        p.eye = v4(cam.start(fwd, self.all.0, self.all.1), 0.0);
        p.fwd = v4(fwd, half_h);
        p.right = v4(right, self.width as f32 / self.height as f32);
        p.up = v4(up, if cam.ortho_half_height.is_some() { 1.0 } else { 0.0 });
        p.sun = v4(s.sun.normalize_or(Vec3::Z), s.sun_strength);
        p.sky_top = v4(s.sky_top, s.sun_radius);
        p.sky_hor = v4(s.sky_horizon, if s.ground { 1.0 } else { 0.0 });
        p.ground = v4(s.ground_color, p.ground[3]);
        p.bg = match s.background {
            Some(b) => v4(b, 1.0),
            None => [0.0; 4],
        };
        p.misc[1] = s.ground_reflection.clamp(0.0, 1.0);
        p.misc[2] = s.exposure;
        let focus = s.focus_distance.unwrap_or((cam.target - cam.eye).length()).max(1e-6);
        p.lamps = [[0.0; 4]; 2 * crate::LIGHTS];
        let mut n = 0;
        for l in crate::lamps(s, self.centre, p.misc[0]) {
            (p.lamps[2 * n], p.lamps[2 * n + 1]) = (v4(l.at, l.radius), v4(l.power, 0.0));
            n += 1;
        }
        p.lens = [s.depth_of_field.max(0.0) * focus, focus, n as f32, self.eps];
        (self.samples, self.row) = (0, 0);
        guarded(&self.device, || {
            let mut enc = self.device.create_command_encoder(&Default::default());
            enc.clear_buffer(&self.acc, 0, None);
            self.queue.submit([enc.finish()]);
            Ok(())
        })
    }

    /// Adds `spp` samples per pixel, piece by piece; the last of them is only queued.
    pub fn step(&mut self, spp: u32) -> Result<(), String> {
        loop {
            let began = Instant::now();
            if self.piece(spp)? {
                return Ok(());
            }
            self.wait()?;
            self.took(began.elapsed());
        }
    }

    /// Queues the next piece of a picture with `spp` more samples per pixel, then `done` once
    /// the GPU has finished it (call [`poll`](Self::poll) now and then for it to run), so pieces
    /// never pile up. [`samples`](Self::samples) are more when all of the picture has them.
    pub fn step_then(&mut self, spp: u32, done: impl FnOnce() + Send + 'static) -> Result<(), String> {
        let last = std::mem::take(&mut *self.last.lock().unwrap_or_else(|e| e.into_inner()));
        if let Some(t) = last {
            self.took(t);
        }
        let (began, last) = (Instant::now(), self.last.clone());
        self.piece(spp)?;
        guarded(&self.device, || {
            self.queue.on_submitted_work_done(move || {
                *last.lock().unwrap_or_else(|e| e.into_inner()) = Some(began.elapsed());
                done();
            });
            Ok(())
        })
    }

    /// Queues so many rows as should take about [`PIECE`]; whether they were the last.
    pub(crate) fn piece(&mut self, spp: u32) -> Result<bool, String> {
        // (all of one picture get the same)
        let (spp, from) = if self.row == 0 { (spp.max(1), 0) } else { (self.spp, self.row) };
        let rows = (self.much / (u64::from(self.width) * u64::from(spp)) / u64::from(WG) * u64::from(WG)).clamp(u64::from(WG), u64::from(self.height).next_multiple_of(u64::from(WG))) as u32;
        let to = (from + rows).min(self.height);
        let mut p = self.base;
        p.dims = [self.width, self.height, self.samples, spp];
        p.rows = [from, 0, 0, 0];
        guarded(&self.device, || {
            self.queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("trace") });
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("trace"), timestamp_writes: None });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind, &[]);
                pass.dispatch_workgroups(self.width.div_ceil(WG), (to - from).div_ceil(WG), 1);
            }
            self.queue.submit([enc.finish()]);
            Ok(())
        })?;
        let all = to == self.height;
        (self.row, self.spp) = (if all { 0 } else { to }, spp);
        if all {
            self.samples += spp;
        }
        Ok(all)
    }

    /// The next piece is larger or smaller by how long one took, but no more than twice as large.
    pub(crate) fn took(&mut self, t: Duration) {
        let by = (PIECE.as_secs_f64() / t.as_secs_f64().max(1e-4)).clamp(0.05, 2.0);
        self.much = ((self.much as f64 * by) as u64).clamp(1 << 12, 1 << 26);
    }

    /// Lets finished work report back without waiting.
    pub fn poll(&self) -> Result<(), String> {
        guarded(&self.device, || self.device.poll(wgpu::PollType::Poll).map(drop).map_err(|e| e.to_string()))
    }

    /// Waits for the queued samples to finish; an error if they do not in [`PATIENCE`].
    pub fn wait(&self) -> Result<(), String> {
        self.wait_at_most(PATIENCE)
    }

    pub(crate) fn wait_at_most(&self, most: Duration) -> Result<(), String> {
        guarded(&self.device, || wait_for(&self.device, most))
    }

    /// The image as it stands (waits for the GPU).
    pub fn read(&self) -> Result<Image, String> {
        guarded(&self.device, || self.copy())
    }

    fn copy(&self) -> Result<Image, String> {
        let (w, h) = (self.width as usize, self.height as usize);
        let row = (w * 4).next_multiple_of(256);
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            self.out.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row as u32), rows_per_image: Some(h as u32) } },
            wgpu::Extent3d { width: self.width, height: self.height, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        wait_for(&self.device, PATIENCE)?;
        rx.recv_timeout(PATIENCE).map_err(|e| e.to_string())?.map_err(|e| format!("GPU readback: {e}"))?;
        let data = slice.get_mapped_range().map_err(|e| format!("GPU readback: {e:?}"))?;
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            rgba.extend_from_slice(&data[y * row..y * row + w * 4]);
        }
        drop(data);
        buf.unmap();
        Ok(Image { width: w, height: h, rgba })
    }
}

/// Renders `s.samples` samples per pixel on the GPU and reads the image back.
pub fn render_gpu(device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene, cam: &Camera, s: &Settings) -> Result<Image, String> {
    let mut t = GpuTracer::new(device, queue, scene, s.width as u32, s.height as u32)?;
    t.restart(cam, s)?;
    let total = s.samples.max(1) as u32;
    // (a small picture is one piece)
    let per = (4_000_000 / (s.width * s.height).max(1)).clamp(1, 16) as u32;
    while t.samples() < total {
        t.step(per.min(total - t.samples()))?;
        t.wait()?;
    }
    t.read()
}
