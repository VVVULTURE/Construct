# Changed copy of egui-wgpu 0.38.0

From https://crates.io/crates/egui-wgpu, MIT OR Apache-2.0 (LICENSE-MIT, LICENSE-APACHE, both from
https://github.com/emilk/egui at 0.38.0). Construct uses this copy through `[patch.crates-io]` in its
workspace's Cargo.toml.

One change, on 2026-12-24, in `src/winit.rs`: the window's depth texture is made to be drawn to only
(`DEPTH_USAGE`), not to be bound as well. Nothing binds it. With both, wgpu-hal 30.0.2 makes a texture
in place of a renderbuffer on OpenGL (`src/gles/device.rs`, `create_texture`) and takes its target
without looking at the sample count (`src/gles/mod.rs`, `get_info_from_desc`), so that a multisampled
one is refused, no framebuffer with it is complete, and the whole window stays black. Construct's test
of it is `the_whole_window_is_drawn_on_opengl` in construct-app.

When egui or wgpu has this put right, the copy can go; `egui` on its main branch had not on that day.
