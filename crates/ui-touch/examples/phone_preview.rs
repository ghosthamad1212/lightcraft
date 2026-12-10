//! The touch UI in a phone-sized desktop window, for development: drop photo files on it to import
//! them, drag to swipe, Ctrl + scroll to zoom. `cargo run -p lightcraft-ui-touch --example phone_preview -- [--demo] [LIBRARY_DIR]`.
//! Phones run it through their own shell (`docs/mobile-architecture.md`).

use lightcraft_engine::Session;
use lightcraft_ui_touch::{NoPicker, TouchApp};

struct Preview(TouchApp);

impl eframe::App for Preview {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (dropped, now) = ui.input(|i| {
            (i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect::<Vec<_>>(), i.time)
        });
        self.0.import_paths(&dropped, now);
        self.0.ui(ui);
    }

    fn on_exit(&mut self) {
        self.0.on_pause();
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let session = if args.iter().any(|a| a == "--demo") {
        Session::with_demo()
    } else {
        let mut s = Session::new().with_fs().with_system_clock();
        let dir = args.iter().find(|a| !a.starts_with("--")).map(std::path::PathBuf::from).or_else(lightcraft_engine::library::default_dir);
        if let Some(dir) = dir
            && let Err(e) = s.open_library(&dir, false)
        {
            eprintln!("phone_preview: {}: {e}", dir.display());
        }
        s
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([390.0, 844.0]).with_title("LightCraft touch preview"),
        ..Default::default()
    };
    eframe::run_native(
        "lightcraft-touch-preview",
        options,
        Box::new(|cc| Ok(Box::new(Preview(TouchApp::new(session, &cc.egui_ctx, Box::new(NoPicker)))))),
    )
}
