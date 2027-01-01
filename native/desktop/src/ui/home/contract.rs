//! Isolated profiles, generated source metadata and WARP. No user devices.
use super::*;
use crate::ui::tests::raster::{LocalKeys, Pixels, Raster};
use std::{
    fs,
    path::{Path, PathBuf},
};
mod files;
mod recorder;

fn fixture() -> Ui {
    let bin = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(bin.parent().unwrap()).unwrap();
    let (host, _) = crate::captions::test_files::generated_project();
    crate::shelf::return_home(&host).unwrap();
    let mut ui = Ui::new(host).unwrap();
    ui.effects = false;
    pump(&mut ui, |u| u.lobby.shelf["entries"].is_array());
    assert!(!ui.editing() && !ui.busy && ui.host.smoke);
    ui
}
fn pump(ui: &mut Ui, done: impl Fn(&Ui) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(ui) {
        let next = ui
            .jobs
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        ui.finish(next)
    }
}
fn show(ui: &mut Ui, r: &Raster) -> Pixels {
    r.frame(ui.dpi, ui.light(), ui.en(), |b| {
        ui.draw(b.k, false);
    })
}
fn hit<'a>(ui: &'a Ui, id: &str) -> &'a Hit {
    ui.hits
        .iter()
        .find(|h| h.id == id)
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn click(ui: &mut Ui, id: &str) {
    let r = hit(ui, id).r;
    ui.down(r.x(), r.y(), false, false);
    ui.up(r.x(), r.y());
}
fn refresh(ui: &mut Ui) {
    ui.home_list();
    let expected = crate::shelf::shelf_list(&ui.host).unwrap();
    pump(ui, |u| u.lobby.shelf == expected);
}
fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.01, "{a} vs {b}")
}
