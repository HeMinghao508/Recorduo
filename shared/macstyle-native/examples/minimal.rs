//! Small standalone app. The host creates the window and dispatches input.
use macstyle_ui_native::{
    Board, R,
    window::{self, App},
};

#[derive(Default)]
struct Settings {
    enabled: bool,
    level: f64,
}

impl App for Settings {
    fn title(&self) -> &str {
        "MacStyle · Settings"
    }
    fn size(&self) -> (u32, u32) {
        (380, 260)
    }
    fn draw(&mut self, b: &mut Board<'_>, w: f32, _h: f32, _seconds: f32) {
        let row = |y| R(28., y, w - 56., 32.);
        b.toggle(row(24.), "enabled", "实时预览", self.enabled);
        b.label(row(74.), &format!("强度  {:.0}%", self.level));
        b.slider(row(108.), "level", self.level, 0., 100., 1.);
        b.btn(R(w - 114., 170., 86., 30.), "reset", "重置", 2);
    }
    fn click(&mut self, id: &str) {
        match id {
            "enabled" => self.enabled = !self.enabled,
            "reset" => *self = Self::default(),
            _ => {}
        }
    }
    fn value(&mut self, id: &str, n: f64) {
        if id == "level" {
            self.level = n;
        }
    }
}
fn main() -> window::Result<()> {
    // Packaged apps can put SceneCompat/ beside their EXE and omit this line.
    macstyle_ui_native::skia::set_home(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Program"),
    )?;
    let settings = Settings {
        enabled: true,
        level: 60.,
    };
    if let Some(png) = std::env::args_os().nth(1) {
        window::snapshot(settings, 1.5, png)
    } else {
        window::open(settings)
    }
}
