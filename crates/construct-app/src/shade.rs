//! Shadows of the model on itself in the light of the render: maps of depths, seen from the sun,
//! the lamps and all over the sky, drawn anew only when the bodies or the light have changed.
//! construct-render's live.wgsl reads them.

use crate::gpu::{Buf, PicVtx, Stood, Stretch, Vtx};
use construct_render::live::{MAPS, NEAR, SIDES, SKIES, Shades};
use egui_wgpu::wgpu;

const DEEP: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// How far apart the views are in their buffer: what every device allows.
const STEP: u64 = 256;

const SHADER: &str = "
@group(0) @binding(0) var<uniform> view: mat4x4<f32>;
@vertex fn vs(@location(0) p: vec3<f32>, @location(6) x: vec4<f32>, @location(7) y: vec4<f32>, @location(8) z: vec4<f32>) -> @builtin(position) vec4<f32> {
    let q = vec4<f32>(p, 1.0);
    return view * vec4<f32>(dot(x, q), dot(y, q), dot(z, q), 1.0);
}
";

/// The maps, and what they are drawn with.
struct Maps {
    views: wgpu::Buffer,
    bind: wgpu::BindGroup,
    /// For plain faces and for those with pictures.
    pipes: [wgpu::RenderPipeline; 2],
}

pub struct Shadows {
    /// What the shader reads: how the maps lie, the two of them, and what compares with them.
    pub shades: wgpu::Buffer,
    pub maps: [wgpu::TextureView; 2],
    pub nearer: wgpu::Sampler,
    /// Only where they were wanted once; till then the maps are of one point.
    drawn: Option<Maps>,
    /// What they are of: the geometry, how it stands, and the light.
    of: Option<(u64, u64, Box<Shades>)>,
}

fn square(device: &wgpu::Device, side: u32) -> wgpu::TextureView {
    let size = wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 };
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    device.create_texture(&wgpu::TextureDescriptor { label: Some("shadows"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: DEEP, usage, view_formats: &[] }).create_view(&Default::default())
}

/// What the shader needs beside the light, from `binding` on.
pub fn entries(binding: u32) -> [wgpu::BindGroupLayoutEntry; 4] {
    let depth = wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
    let shades = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
    let mut at = binding;
    [shades, depth, depth, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison)].map(|ty| {
        at += 1;
        wgpu::BindGroupLayoutEntry { binding: at - 1, visibility: if at - 1 == binding { wgpu::ShaderStages::VERTEX_FRAGMENT } else { wgpu::ShaderStages::FRAGMENT }, ty, count: None }
    })
}

impl Shadows {
    pub fn new(device: &wgpu::Device) -> Shadows {
        let shades = device.create_buffer(&wgpu::BufferDescriptor { label: Some("shades"), size: size_of::<Shades>() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let nearer = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadows"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        // (a new buffer is all nothing, and so there are no shades)
        Shadows { shades, maps: [square(device, 1), square(device, 1)], nearer, drawn: None, of: None }
    }

    pub fn bound(&self, binding: u32) -> [wgpu::BindGroupEntry<'_>; 4] {
        [
            wgpu::BindGroupEntry { binding, resource: self.shades.as_entire_binding() },
            wgpu::BindGroupEntry { binding: binding + 1, resource: wgpu::BindingResource::TextureView(&self.maps[0]) },
            wgpu::BindGroupEntry { binding: binding + 2, resource: wgpu::BindingResource::TextureView(&self.maps[1]) },
            wgpu::BindGroupEntry { binding: binding + 3, resource: wgpu::BindingResource::Sampler(&self.nearer) },
        ]
    }

    /// Makes room for the maps the first time; whether what reads them has to be bound anew.
    pub fn ready(&mut self, device: &wgpu::Device) -> bool {
        if self.drawn.is_some() {
            return false;
        }
        self.maps = [square(device, MAPS), square(device, MAPS)];
        let views = device.create_buffer(&wgpu::BufferDescriptor { label: Some("views"), size: STEP * (SKIES + NEAR) as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
        let size = std::num::NonZeroU64::new(64);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view"),
            entries: &[wgpu::BindGroupLayoutEntry { binding: 0, visibility: wgpu::ShaderStages::VERTEX, ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: size }, count: None }],
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("view"), layout: &layout, entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &views, offset: 0, size }) }] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: None, bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shadows"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let place = wgpu::vertex_attr_array![0 => Float32x3];
        let stood = wgpu::vertex_attr_array![6 => Float32x4, 7 => Float32x4, 8 => Float32x4];
        let pipes = [size_of::<Vtx>(), size_of::<PicVtx>()].map(|stride| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadows"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    buffers: &[
                        Some(wgpu::VertexBufferLayout { array_stride: stride as u64, step_mode: wgpu::VertexStepMode::Vertex, attributes: &place }),
                        Some(wgpu::VertexBufferLayout { array_stride: size_of::<Stood>() as u64, step_mode: wgpu::VertexStepMode::Instance, attributes: &stood }),
                    ],
                    compilation_options: Default::default(),
                },
                fragment: None,
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState { format: DEEP, depth_write_enabled: Some(true), depth_compare: Some(wgpu::CompareFunction::Less), stencil: Default::default(), bias: Default::default() }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
        self.drawn = Some(Maps { views, bind, pipes });
        true
    }

    /// The maps of what casts shadows, plain faces and those with pictures, where they are not of
    /// just that already.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, queue: &wgpu::Queue, enc: &mut wgpu::CommandEncoder, rev: (u64, u64), shades: Box<Shades>, casts: [Option<(&Buf, Vec<Stretch>)>; 2], places: &wgpu::Buffer, timer: Option<&crate::clock::Timer>) {
        let Some(m) = &self.drawn else { return };
        if self.of.as_ref().is_some_and(|(a, b, s)| (*a, *b) == rev && *s == shades) {
            return;
        }
        queue.write_buffer(&self.shades, 0, bytemuck::bytes_of(&*shades));
        for (i, v) in shades.views.iter().enumerate() {
            queue.write_buffer(&m.views, STEP * i as u64, bytemuck::bytes_of(v));
        }
        let mut first = 0;
        let times = timer.and_then(crate::clock::Timer::maps);
        for ((map, side), (most, used)) in self.maps.iter().zip(SIDES).zip([SKIES, NEAR].into_iter().zip(shades.used())) {
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("shadows"),
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment { view: map, depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }), stencil_ops: None }),
                    // from the begin of the first to the end of the second
                    timestamp_writes: times.map(|query_set| wgpu::RenderPassTimestampWrites { query_set, beginning_of_pass_write_index: (first == 0).then_some(2), end_of_pass_write_index: (first > 0).then_some(3) }),
                    ..Default::default()
                })
                .forget_lifetime();
            pass.set_vertex_buffer(1, places.slice(..));
            let wide = MAPS / side;
            for i in 0..used as u32 {
                pass.set_viewport((i % side * wide) as f32, (i / side * wide) as f32, wide as f32, wide as f32, 0.0, 1.0);
                pass.set_bind_group(0, &m.bind, &[(STEP * (first + u64::from(i))) as u32]);
                for (pipe, (buf, runs)) in m.pipes.iter().zip(&casts).filter_map(|(p, c)| Some((p, c.as_ref()?))) {
                    pass.set_pipeline(pipe);
                    buf.draw_runs(&mut pass, runs);
                }
            }
            first += most as u64;
        }
        self.of = Some((rev.0, rev.1, shades));
    }

    /// Whether there are shadows now.
    pub fn any(&self) -> bool {
        self.of.is_some()
    }

    /// No shadows from here on.
    pub fn off(&mut self, queue: &wgpu::Queue) {
        if self.of.take().is_some() {
            queue.write_buffer(&self.shades, 0, bytemuck::bytes_of(&Shades::OFF));
        }
    }
}
