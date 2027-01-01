use super::*;
use mio_core::model::Model;
use std::{path::PathBuf, sync::Arc};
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

// No shell, shelf, capture, device audio, preview threads or user profile.
fn panel(host: Shared, doc: Value) -> (Ui, Receiver<Request>) {
    let (send, recv) = sync_channel(2);
    let jobs = Queue {
        scene: ScenePlan::default(),
        work: Some(send),
        media: None,
        model: None,
        rx: sync_channel(1).1,
        workers: Vec::new(),
    };
    let now = Instant::now();
    let mut screen = Studio {
        doc,
        ..Default::default()
    };
    screen.timeline.selection = vec![(0, 1)];
    screen.right = Dock {
        page: "video".into(),
        amount: 1.,
        opacity: 1.,
        area: R(0., 0., 320., 900.),
        ..Default::default()
    };
    let mut ui = Ui {
        host,
        w: 912.,
        h: 980.,
        dpi: 1.,
        dirty: true,
        pin_dirty: false,
        exit: false,
        hits: vec![],
        busy: false,
        frame_count: 0,
        pin_count: 0,
        prefs: json!({}),
        prefs_saved: json!({}),
        screen,
        lobby: Lobby::default(),
        pop: Popup::default(),
        pt: Pointer::default(),
        motion: HashMap::new(),
        jobs,
        images: HashMap::new(),
        effects: false,
        last: now,
        start: now,
        poll: now,
        animation: false,
        force_reset: false,
        resets: 0,
        injected_create: false,
        status_error: String::new(),
    };
    ui.load_panel();
    (ui, recv)
}

fn speed_controls(ui: &mut Ui) -> Vec<Hit> {
    let ink = unsafe {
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
                    Width: 320,
                    Height: 900,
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
    };
    let mut motion = HashMap::new();
    let mut board = Board {
        pointer: [0.,0.],
        k: &ink,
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
    ui.panel(&mut board, false);
    unsafe { ink.rt.EndDraw(None, None) }.unwrap();
    assert!(board.hits.iter().any(|h| h.id == "split"));
    assert!(board.hits.iter().any(|h| h.id == "panel:speech"));
    assert!(board.hits.iter().any(|h| h.id == "slide:video:MicVolume"));
    assert!(board.hits.iter().any(|h| h.id == "slide:video:Volume"));
    board
        .hits
        .into_iter()
        .filter(|h| h.id.starts_with("rate:"))
        .collect()
}

#[test]
fn native_rate_grid_preserves_source_head_boundaries_and_music() {
    let env = |key: &str| PathBuf::from(std::env::var_os(key).unwrap());
    let ffmpeg = env("MIO_FFMPEG_DIR");
    mio_scene::configure_native_assets(ffmpeg.parent().unwrap()).unwrap();
    let host = Arc::new(crate::Host {
        runtime_dir: Some(ffmpeg),
        smoke: true,
        ..Default::default()
    });
    let mut editor = crate::Editor::open(
        &env("MIO_TOUR_DIR").join("示例工程.recorduo"),
        &host.codecs().unwrap(),
    )
    .unwrap();
    let project=Model::parse(json!({"Source":"synthetic.mp4","Width":640,"Height":360,"SourceDuration":10.,"Fps":60.,
        "Clips":[{"In":0.,"Out":2.},{"In":3.,"Out":7.,"Speed":1.6},{"In":8.,"Out":10.}],
        "HasAudio":true,"SystemAudio":true,"Microphone":{"Path":"mic.wav"},
        "Zooms":[{"Start":2.5,"End":3.75,"Scale":1.7}],
        "Captions":[{"Start":2.5,"End":3.75,"Text":"Test"}],
        "Annotations":[{"Start":2.5,"End":3.75,"Kind":"rect"}],
        "Audio":[{"Path":"independent.wav","Start":2.5,"In":0.1,"Out":0.7,"Speed":1.,"Volume":0.5}]
    })).unwrap();
    let music = project.music.clone();
    editor.commit(project);
    let doc = editor.session();
    *host.editor.lock().unwrap() = Some(editor);
    let (mut ui, requests) = panel(host.clone(), doc);
    let controls = speed_controls(&mut ui);
    // Opening the shorter grid must not quantize an existing custom speed.
    assert_eq!(ui.screen.doc["clips"][1]["speed"], 1.6);
    let rates = [1., 1.25, 1.5, 2., 3., 5., 10., 20.];
    assert_eq!(controls.len(), rates.len());
    for (n, (button, rate)) in controls.iter().zip(rates).enumerate() {
        assert_eq!(button.id, format!("rate:{}:{}", n / 4, n % 4));
        assert_eq!(button.meta, rate);
        assert!(button.r.2 > 0. && button.r.3 > 0.);
        if n % 4 != 0 {
            assert!(controls[n - 1].r.right() <= button.r.0)
        }
        if n >= 4 {
            assert!(controls[n - 4].r.bottom() <= button.r.1)
        }
        let previous = ui.screen.doc.clone();
        let old_end = num(&previous["clips"][1]["end"]);
        let old_span = old_end - 2.;
        let span = 4. / rate;
        ui.screen.clock = 2. + old_span * 0.375;
        ui.run_action(&button.id, button.meta.clone());
        let request = requests.try_recv().unwrap();
        assert_eq!(request.op, "edit");
        assert_eq!(request.args["index"], 1);
        let doc = commands::invoke(&host, &request.op, request.args.clone()).unwrap();
        let model = host
            .editor
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .history
            .current()
            .clone();
        assert!(Arc::ptr_eq(&model.music, &music));
        assert_eq!(model.timeline.clips()[1].speed, rate);
        for track in &model.visual {
            assert!((track[0].start - (2. + span * 0.2)).abs() < 1e-8);
            assert!((track[0].end - (2. + span * 0.7)).abs() < 1e-8);
        }
        let recorded = mio_audio::source_segments(&model.timeline);
        assert_eq!(recorded.len(), 3);
        assert_eq!(
            (
                recorded[1].clip.input,
                recorded[1].clip.out,
                recorded[1].clip.speed
            ),
            (3., 7., rate)
        );
        for (before, expected, source) in [
            (0.5, 0.5, 0.5),
            (2., 2., 3.),
            (2. + old_span * 0.375, 2. + span * 0.375, 4.5),
            (2. + old_span * 0.95, 2. + span * 0.95, 6.8),
            (old_end, 2. + span, 8.),
            (old_end + 0.5, 2.5 + span, 8.5),
        ] {
            ui.screen.doc = previous.clone();
            // Only suppress starting a live preview for the already installed
            // model. Keep the old clip bounds for the real finish callback.
            ui.screen.doc["revision"] = doc["revision"].clone();
            ui.screen.clock = before;
            ui.finish(Answer {
                job: Request {
                    op: request.op.clone(),
                    args: request.args.clone(),
                    block: true,
                },
                result: Ok(doc.clone()),
                bytes: vec![],
            });
            assert!(
                (ui.time() - expected).abs() < 1e-8,
                "{rate}x {before} -> {} expected {expected}",
                ui.time()
            );
            assert!((model.timeline.locate(ui.time()).1 - source).abs() < 1e-8);
            assert_eq!(ui.item(), (0, 1));
        }
    }
}
