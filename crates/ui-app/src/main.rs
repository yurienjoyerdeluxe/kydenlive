mod app;
mod dispatch;
mod panels;
mod state;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!("kdenlive {}", core_model::KDENLIVE_VERSION);
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(format!("Kdenlive {} (Alpha v0.1.0)", core_model::KDENLIVE_VERSION))
            .with_inner_size([1420.0, 840.0])
            .with_min_inner_size([1020.0, 640.0]),
        ..Default::default()
    };
    eframe::run_native(
        "kdenlive-rs",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_visuals(eframe::egui::Visuals::dark());
            Ok(Box::new(app::KdenliveApp::new()))
        }),
    )
}

fn load_icon() -> eframe::egui::IconData {
    let bytes = include_bytes!("../assets/icon.png");
    let img = image::load_from_memory(bytes)
        .expect("Failed to load assets/icon.png")
        .to_rgba8();
    let (width, height) = img.dimensions();
    eframe::egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }
}
