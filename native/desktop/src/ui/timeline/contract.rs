//! The tests own their project, profile, HWND-less input and D3D11 WARP target.
use super::*;
use crate::ui::tests::raster::{Pixels, Raster as Canvas};

mod appearance;
mod appearance_reframe;
mod commands;
mod editing;
mod input;
mod mark_gap;
mod layers;
mod long;
mod messages;
mod order;
mod visual;

const W: u32 = 1280;
const H: u32 = 580;
const AREA: R = R(0., 0., 1107., 432.); // 14 gutter + 1080 tracks + 13 scrollbar.
impl Canvas {
    fn render(&self, ui: &mut Ui, area: R) {
        // Tests specify the timeline's inner horizontal extent. Include
        // the 8 DIP outer inset on each side of that extent.
        let panel=R(area.0-8.,area.1,area.2+16.,area.3);
        self.draw(ui, |ui, b| {
            // Standalone timeline draws share the editor's window background.
            b.k.rect(panel, b.t.base, 1., 0.);
            ui.timeline(b, panel);
        })
    }
}

fn make() -> (Ui, Canvas) {
    let codecs = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(codecs.parent().unwrap()).unwrap();
    let (host, _) = crate::captions::test_files::generated_project();
    let session = {
        let mut e = host.editor.lock().unwrap();
        let e = e.as_mut().unwrap();
        let mut d = e.history.current().to_document();
        d["Clips"] = json!([{"In":4.,"Out":8.,"Speed":1.},{"In":8.,"Out":16.,"Speed":2.},{"In":24.,"Out":28.,"Speed":1.}]);
        d["Zooms"] = json!([{"Start":0.5,"End":3.0,"Scale":1.8,"Follow":true},
                        {"Start":2.0,"End":4.,"Scale":2.25,"Follow":false},
                        {"Start":7.,"End":9.,"Scale":2.4,"Follow":true}]);
        d["Captions"] = json!([{"Start":1.25,"End":3.25,"Text":"字幕 Caption"},
                            {"Start":6.,"End":8.5,"Text":"Second"}]);
        d["Annotations"] = json!([{"Kind":"rect","Start":1.25,"End":2.25},
            {"Kind":"text","Start":1.75,"End":2.75,"Text":"Test"}]);
        e.commit(mio_core::model::Model::parse(d).unwrap());
        e.session()
    };
    let mut ui = Ui::new(host).unwrap();
    ui.w = AREA.2;
    ui.h = 720.;
    ui.effects = false;
    ui.install(session, true);
    assert_eq!(ui.duration(), 12.);
    let canvas = Canvas::new(W, H);
    canvas.render(&mut ui, AREA);
    assert_eq!(ui.screen.timeline.tracks.2, 1080.);
    (ui, canvas)
}
fn point(ui: &Ui, key: &str) -> R {
    ui.hits
        .iter()
        .find(|h| h.id == key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .r
}
fn click(ui: &mut Ui, id: &str) {
    let r = point(ui, id);
    ui.down(r.x(), r.y(), false, false);
    ui.up(r.x(), r.y());
}
fn finish(ui: &mut Ui) {
    let stop = Instant::now() + Duration::from_secs(4);
    while ui.busy {
        let answer = ui
            .jobs
            .rx
            .recv_timeout(stop.saturating_duration_since(Instant::now()))
            .unwrap();
        ui.finish(answer);
    }
    assert!(ui.status_error.is_empty(), "{}", ui.status_error);
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-5, "{a} vs {b}")
}
fn px(t: f64) -> f32 {
    14. + 90. * t as f32
}
