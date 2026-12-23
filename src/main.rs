#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use eframe::egui;

fn main() -> eframe::Result {
    let open = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let icon = infraloom::icons::rasterize(include_str!("../assets/logo.svg"), 128)
        .map(|rgba| egui::IconData { rgba, width: 128, height: 128 })
        .unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1440.0, 900.0]).with_maximized(true).with_min_inner_size([900.0, 560.0]).with_icon(icon).with_app_id("infraloom").with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("InfraLoom", options, Box::new(|cc| Ok(Box::new(infraloom::app::App::new(cc, open)))))
}
