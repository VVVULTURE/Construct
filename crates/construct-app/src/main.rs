//! Construct desktop application.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod camera;
mod clock;
mod gpu;
mod near;
mod home;
mod icons;
mod pick;
mod prefs;
mod recovery;
mod shade;
mod sketcher;
mod versions;
mod slicer;
mod worker;
mod report;
mod update;
mod workspace;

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
        hover: flag("--hover").and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some(egui::pos2(x.parse().ok()?, y.parse().ok()?))
        }),
        sketch_tool: flag("--sketch-tool"),
        radial: flag("--radial").and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some(egui::pos2(x.parse().ok()?, y.parse().ok()?))
        }),
        space: flag("--workspace"),
        style: flag("--style").and_then(|v| v.parse().ok()),
        zebra: args.iter().any(|a| a == "--zebra"),
        menu: flag("--menu"),
        analysis: flag("--analysis").map(|v| match v.as_bytes().first() { Some(b'c') => 2, Some(b'e') => 3, Some(b't') => 4, Some(b'r') => 5, _ => 1 }),
        window: flag("--window").and_then(|v| {
            let (x, y) = v.split_once(',')?;
            Some(egui::pos2(x.parse().ok()?, y.parse().ok()?))
        }),
        render: flag("--render"),
        // scripted input, for testing interaction: a JSON list of steps (see app::InputStep)
        input: match flag("--input") {
            Some(p) => match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("--input {p}: {e}");
                    std::process::exit(2);
                }
            },
            None => Vec::new(),
        },
        input_ready: false,
        requested: false,
        image: Default::default(),
    });
    // screenshot runs keep their own recent list, never the user's
    let shot_dir = (shot.is_some() && std::env::var_os("CONSTRUCT_CONFIG_DIR").is_none()).then(|| std::env::temp_dir().join(format!("construct-shot-{}", std::process::id())));
    if let Some(d) = &shot_dir {
        home::set_dir_override(d.clone());
    }
    let home_flag = args.iter().any(|a| a == "--home");
    let mut options = eframe::NativeOptions {
        viewport: {
            let vb = egui::ViewportBuilder::default()
                .with_title("Construct")
                .with_app_id("construct-app")
                .with_inner_size([1400.0, 900.0])
                .with_min_inner_size([900.0, 600.0]);
            // a scripted screenshot renders off to the side, out of the way, and leaves the keyboard
            // to whatever has it
            let vb = if args.iter().any(|a| a == "--screenshot") { vb.with_position([-3000.0, 0.0]).with_taskbar(false).with_active(false) } else { vb };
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
    // with the card's own clock, where it has one
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut options.wgpu_options.wgpu_setup {
        let own = c.device_descriptor.clone();
        c.device_descriptor = std::sync::Arc::new(move |card| {
            let mut d = own(card);
            d.required_features |= clock::features(card.features());
            d
        });
    }
    let r = eframe::run_native(
        "Construct",
        options,
        Box::new(move |cc| {
            let mut a = app::App::new(cc, open);
            if shot.is_some() {
                // scripted shots use the stock layout, never the user's saved one
                a.ui_cfg = Default::default();
                a.start_design();
            }
            if shot.is_none() {
                a.look_for_update(&cc.egui_ctx, false);
            }
            a.shot = shot;
            if home_flag {
                a.home = true;
            }
            Ok(Box::new(app::Kept(a)))
        }),
    );
    // a screenshot run's throwaway recent list and thumbnails (a folder this run named)
    if let Some(d) = shot_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    r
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
