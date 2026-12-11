//! Screenshots of the touch UI at a phone's size, drawn by the CPU renderer (no window, no GPU):
//! `cargo run -p lightcraft-ui-touch --example phone_snapshots -- OUT_DIR`. Writes the library grid,
//! the viewer, the viewer zoomed in, and the Light sliders, as PNG files.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use lightcraft_engine::Session;
use lightcraft_ui_egui::headless::HeadlessView;
use lightcraft_ui_touch::{NoPicker, TouchApp};

const SIZE: egui::Vec2 = egui::vec2(390.0, 844.0);
const PPP: f32 = 2.0;

struct Shot {
    view: HeadlessView,
    app: TouchApp,
    time: f64,
}

impl Shot {
    fn frame(&mut self, events: Vec<egui::Event>) {
        self.time += 1.0 / 60.0;
        let raw = HeadlessView::raw_input(SIZE, PPP, self.time, events);
        let app = &mut self.app;
        self.view.run(raw, |ui| app.ui(ui));
    }

    fn settle(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(120) {
            self.frame(vec![]);
            if !self.app.busy() {
                self.frame(vec![]);
                if !self.app.busy() {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn save(&self, path: PathBuf) -> Result<(), String> {
        let img = self.view.paint(&Default::default());
        let rgba: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
        let encode =
            lightcraft_codecs::encode::EncodeImage::new(img.size[0] as u32, img.size[1] as u32, 4, lightcraft_codecs::encode::Samples::U8(&rgba));
        let bytes = lightcraft_codecs::encode::encode_png(&encode, &Default::default()).map_err(|e| e.to_string())?;
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("wrote {}", path.display());
        Ok(())
    }
}

fn main() -> Result<(), String> {
    let out = PathBuf::from(std::env::args().nth(1).ok_or("usage: phone_snapshots OUT_DIR")?);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let view = HeadlessView::new();
    let app = TouchApp::new(Session::with_demo(), &view.ctx, Box::new(NoPicker));
    let mut shot = Shot { view, app, time: 0.0 };
    shot.settle();
    shot.save(out.join("library.png"))?;
    shot.app.open(2);
    shot.settle();
    shot.save(out.join("viewer.png"))?;
    let at = (SIZE / 2.0).to_pos2();
    let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    shot.frame(vec![egui::Event::PointerMoved(at), press(true)]);
    shot.frame(vec![press(false)]);
    shot.frame(vec![press(true)]);
    shot.frame(vec![press(false), egui::Event::PointerGone]);
    shot.settle();
    shot.save(out.join("viewer-zoomed.png"))?;
    // the editor: Light open, after a little exposure and contrast
    shot.app.open(3);
    shot.app.toggle_tool(lightcraft_ui_touch::Tool::Light);
    let _ = shot.app.session.execute("develop.set", &serde_json::json!({"values": {"light.exposure": 0.6, "light.contrast": 25}}));
    shot.settle();
    shot.save(out.join("editor-light.png"))?;
    Ok(())
}
