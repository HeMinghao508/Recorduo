//! Exercise the actual hit geometry and UI handlers without opening a user project.
use super::*;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
    core::Interface,
};

const CTRL: usize = 8;
const SHIFT: usize = 4;
const DURATION: f64 = 3600.;
const WIDTH: u32 = 8 + 14 + 1080 + 13 + 8;

fn isolated(label: &str) -> Ui {
    let env = |key: &str| std::path::PathBuf::from(std::env::var_os(key).unwrap());
    let dir = env("MIO_FFMPEG_DIR");
    let home = dir.parent().unwrap().to_owned();
    let profile = env("MIO_ORACLE_DIR").join(format!("timeline-{label}-{}", std::process::id()));
    mio_skia::set_home(&home).unwrap();
    let mut ui = Ui::new(std::sync::Arc::new(crate::Host {
        home,
        smoke: true,
        data: Some(profile),
        ..Default::default()
    }))
    .unwrap();
    ui.w = WIDTH as f32;
    ui.effects = false;
    ui.screen.doc =
        json!({"revision":1, "fps":30000./1001., "duration":DURATION, "clips":[], "layers":[]});
    ui
}

fn warp() -> Ink {
    unsafe {
        let mut device = None;
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_WARP,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .unwrap();
        let mut texture = None;
        device
            .unwrap()
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: WIDTH,
                    Height: 288,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as _,
                    ..Default::default()
                },
                None,
                Some(&mut texture),
            )
            .unwrap();
        crate::ui::icons::ink(texture.unwrap().cast().unwrap()).unwrap()
    }
}

fn paint(ui: &mut Ui, ink: &Ink) {
    let mut motion = HashMap::new();
    let mut board = Board {
        pointer: [0., 0.],
        k: ink,
        t: Theme::new(false),
        lang: Default::default(),
        dt: 1.,
        focus: "",
        hot: "",
        pressed: "",
        hits: vec![],
        motion: &mut motion,
        more: false,
        clip: None,
        opacity: 1.,
    };
    unsafe { ink.rt.BeginDraw() };
    ui.timeline(&mut board, R(0., 0., WIDTH as f32, 288.));
    unsafe { ink.rt.EndDraw(None, None) }.unwrap();

    ui.hits = board.hits;
    assert_eq!(ui.screen.timeline.tracks.2, 1080.);
}
fn control(ui: &Ui, id: &str) -> Hit {
    ui.hits.iter().find(|h| h.id == id).unwrap().clone()
}
fn click(ui: &mut Ui, id: &str) {
    let r = control(ui, id).r;
    ui.down(r.x(), r.y(), false, false);
    assert_eq!(ui.drag(), id);
    ui.up(r.x(), r.y());
}
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-7,
        "{actual} expected {expected}"
    );
}

#[test]
fn logarithmic_slider_drags_all_steps_and_preserves_fractional_frame_grid() {
    let mut ui = isolated("slider");
    let ink = warp();
    // With a one-hour project the 1000/1001 correction changes even
    // ceil(MaxZoom). Rounding these rates to 24,30,60 would fail.
    for (fps, full) in [
        (24000. / 1001., 2878f64),
        (30000. / 1001., 3597.),
        (60000. / 1001., 7193.),
    ] {
        ui.screen.doc["fps"] = json!(fps);
        ui.screen.clock = DURATION / 2.;
        ui.screen.timeline.zoom = 1.;
        paint(&mut ui, &ink);
        let rail = ui.screen.timeline.rail;
        let slider = control(&ui, "slide:zoom_time");
        near(num(&slider.meta[2]), 0.01);
        near(num(&slider.meta[3]), 0.);
        let r = slider.r;
        let start = r.0 + 19.;
        let end = r.right() - 19.;
        ui.down(start, r.y(), false, false);
        assert_eq!(ui.drag(), "slide:zoom_time");
        for i in 0..=100 {
            let ratio = i as f64 / 100.;
            let x = start + (end - start) * ratio as f32;
            ui.hover(x, r.y());
            near(ui.screen.timeline.zoom, full.powf(ratio));
            near(ui.track_time(rail.x()), DURATION / 2.);
            if i % 25 == 0 {
                paint(&mut ui, &ink);
                near(num(&control(&ui, "slide:zoom_time").meta[3]), ratio);
            }
        }
        ui.up(end, r.y());
        near(ui.screen.timeline.zoom, full);
        let ppf = ui.screen.timeline.pps / fps;
        assert!((36.0..36.02).contains(&ppf));
        let first = (ui.time() * fps).round() as i64;
        for k in -12..=12 {
            let expected = (first + k) as f64 / fps;
            let x = rail.x() + ((expected - ui.time()) * ui.screen.timeline.pps) as f32;
            assert!(rail.contains(x, rail.y()));
            near(ui.range_time(x), expected);
        }
        click(&mut ui, "fit");
        near(ui.screen.timeline.zoom, 1.);
        near(ui.screen.timeline.scroll, 0.);
    }
    ui.shutdown();
}

#[test]
fn wheel_batch_clamps_before_paint_and_buttons_anchor_to_visible_head_or_center() {
    let mut ui = isolated("batch");
    let ink = warp();
    ui.screen.clock = DURATION / 4.;
    paint(&mut ui, &ink);
    let rail = ui.screen.timeline.rail;
    let (left, right, center, y) = (rail.0, rail.right(), rail.x(), rail.y());
    let head = left + rail.2 / 4.;
    click(&mut ui, "in");
    near(ui.screen.timeline.zoom, 1.5);
    near(ui.track_time(head), ui.time());
    click(&mut ui, "out");
    near(ui.screen.timeline.zoom, 1.);
    near(ui.screen.timeline.scroll, 0.);
    // Event-specific modifier flags, including fractional wheel deltas.
    for x in [left, left + 0.25, center + 123.5, right - 0.25, right] {
        let at = ui.track_time(x);
        for delta in [1., 0.25, -0.25, -1.] {
            let before = ui.screen.timeline.zoom;
            ui.wheel(delta, x, y, CTRL);
            near(ui.screen.timeline.zoom, before * 1.33f64.powf(delta as f64));
            near(ui.track_time(x), at);
        }
        near(ui.screen.timeline.scroll, 0.);
    }
    // A pointer in the gutter beyond the project must use the endpoint
    // as anchor, not the unclamped virtual time at the pointer.
    ui.wheel(3., left - 7., y, CTRL);
    near(ui.screen.timeline.scroll, 0.);
    ui.wheel(-100., center, y, SHIFT);
    let last = DURATION - DURATION / ui.screen.timeline.zoom;
    near(ui.screen.timeline.scroll, last);
    assert!(ui.time() < last);
    let focus = ui.track_time(center);
    click(&mut ui, "in");
    near(ui.track_time(center), focus);
    ui.wheel(-100., center, y, SHIFT);

    // No paint between these events. Zooming out over the left edge must
    // clamp the right edge before an immediate second zoom sees the time.
    ui.wheel(-1., left, y, CTRL);
    let visible = DURATION / ui.screen.timeline.zoom;
    near(ui.screen.timeline.scroll, DURATION - visible);
    near(ui.track_time(center), DURATION - visible / 2.);
    ui.wheel(1., center, y, CTRL);
    near(ui.track_time(center), DURATION - visible / 2.);
    let offset = ui.screen.timeline.scroll;
    paint(&mut ui, &ink);
    near(ui.screen.timeline.scroll, offset);
    ui.wheel(-100., center, y, SHIFT);
    ui.wheel(1., right + 8., y, CTRL);
    near(
        ui.screen.timeline.scroll,
        DURATION - DURATION / ui.screen.timeline.zoom,
    );
    ui.down(center, y, true, false);
    ui.up(center, y);
    near(ui.screen.timeline.zoom, 1.);
    near(ui.screen.timeline.scroll, 0.);
    near(ui.track_time(right), DURATION);
    near(ui.time(), DURATION / 4.);
    ui.shutdown();
}

#[test]
fn wheel_round_trip_restores_exact_fit_and_removes_the_bar_before_paint() {
    let mut ui = isolated("wheel-round-trip");
    let ink = warp();
    paint(&mut ui, &ink);
    let fit = ui.screen.timeline.tracks;
    let rail = ui.screen.timeline.rail;
    for _ in 0..12 { ui.wheel(1., rail.x(), rail.y(), CTRL); }
    paint(&mut ui, &ink);
    let bar = control(&ui, "t_scroll").r;
    for _ in 0..12 { ui.wheel(-1., rail.x(), rail.y(), CTRL); }
    let t = &ui.screen.timeline;
    assert_eq!((t.zoom, t.scroll, t.tracks), (1., 0., fit));
    assert_eq!(ui.hit(bar.x(), bar.y()).unwrap().id, "scrub_area");
    paint(&mut ui, &ink);
    assert!(ui.hits.iter().all(|h| h.id != "t_scroll"));
    ui.wheel(1. / 120., rail.x(), rail.y(), CTRL);
    assert!(ui.screen.timeline.zoom > 1.);
    ui.shutdown();
}

#[test]
fn viewport_follow_uses_twelve_percent_only_when_head_leaves_the_visible_span() {
    let mut ui = isolated("follow");
    let ink = warp();
    ui.screen.timeline.zoom = 12.;
    ui.screen.timeline.scroll = 600.;
    ui.screen.clock = 750.;
    paint(&mut ui, &ink);
    let span = DURATION / ui.screen.timeline.zoom;
    for (time, expected) in [
        (600., 600.), (600. + span, 600.),
        (901., 901. - span * 0.12), (120., 120. - span * 0.12), (1., 0.)
    ] {
        ui.screen.clock = time;
        ui.follow_clock();
        near(ui.screen.timeline.scroll, expected);
        paint(&mut ui, &ink);
        near(ui.screen.timeline.scroll, expected);
    }
    ui.shutdown();
}
