//! Construct desktop application.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod camera;
mod gpu;
mod pick;
mod sketcher;
mod worker;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |n: &str| {
        args.iter()
            .position(|a| a == n)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let open = args
        .first()
        .filter(|a| !a.starts_with("--"))
        .map(std::path::PathBuf::from);
    let shot = flag("--screenshot").map(|p| app::Shot {
        path: p.into(),
        frames: 40,
        edit: flag("--edit").and_then(|v| v.parse().ok()),
        tool: flag("--tool"),
        make: args.iter().any(|a| a == "--make"),
        select_body: args.iter().any(|a| a == "--select-body"),
        requested: false,
        image: Default::default(),
    });
    let options = eframe::NativeOptions {
        viewport: {
            let vb = egui::ViewportBuilder::default()
                .with_title("Construct")
                .with_app_id("construct-app")
                .with_inner_size([1400.0, 900.0])
                .with_min_inner_size([900.0, 600.0]);
            match window_icon() {
                Some(i) => vb.with_icon(i),
                None => vb,
            }
        },
        renderer: eframe::Renderer::Wgpu,
        depth_buffer: 24,
        multisampling: gpu::MSAA as u16,
        ..Default::default()
    };
    eframe::run_native(
        "Construct",
        options,
        Box::new(move |cc| {
            let mut a = app::App::new(cc, open);
            a.shot = shot;
            Ok(Box::new(a))
        }),
    )
}

fn window_icon() -> Option<egui::IconData> {
    let bytes: &[u8] = include_bytes!("../../../packaging/icons/construct-64.png");
    let dec = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    (info.color_type == png::ColorType::Rgba).then(|| egui::IconData { rgba: buf, width: info.width, height: info.height })
}
