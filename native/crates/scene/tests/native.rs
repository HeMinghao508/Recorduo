use mio_core::{camera::PointerTrack, model::Model, preferences::Scene as Style};
use mio_gpu::FrameSize;
use mio_scene::{
    NativeRenderer,
    native::{fitted_pixels, wallpaper_key},
};
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::Arc};

fn grid(w: usize, h: usize, pitch: usize) -> Vec<u8> {
    let mut bytes = vec![153; pitch * h];
    for (y, row) in bytes.chunks_mut(pitch).enumerate() {
        for (x, p) in row[..4 * w].chunks_exact_mut(4).enumerate() {
            let v = if x % 53 == 0 || y % 39 == 0 {
                [249, 240, 237, 255]
            } else {
                [
                    (x + 2 * y) as u8,
                    (y * 3 + x / 3) as u8,
                    (((x / 23 ^ y / 17) & 1) * 127 + x % 125) as u8,
                    255,
                ]
            };
            p.copy_from_slice(&v);
        }
    }
    bytes
}
fn data() -> PathBuf {
    PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").expect("Load tools/Env.ps1")).join("scene")
}
fn projects() -> Vec<Value> {
    serde_json::from_slice(&fs::read(data().join("frames.json")).expect("Run crates/scene/oracle"))
        .unwrap()
}
fn wallpapers() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../assets/wallpapers")
        .canonicalize()
        .unwrap()
}

#[test]
fn midnight_is_the_only_packaged_wallpaper() {
    use mio_scene::native::WALLPAPERS;
    use sha2::{Digest, Sha256};

    assert_eq!(WALLPAPERS.len(), 1);
    assert_eq!(WALLPAPERS[0].0, "Midnight");
    assert_eq!(Style::default().wallpaper.as_deref(), Some("Midnight"));
    for key in [None, Some("Midnight"), Some("BlueSilk"), Some("DeepSea"), Some("../foreign")] {
        assert_eq!(wallpaper_key(key), "Midnight");
    }
    let bytes = fs::read(wallpapers().join("Midnight.jpg")).unwrap();
    let expected = format!("{:x}  assets/wallpapers/Midnight.jpg", Sha256::digest(&bytes));
    let manifest = include_str!("../../../../packaging/resources.sha256");
    let entries: Vec<_> = manifest.lines().filter(|line| line.contains("  assets/wallpapers/")).collect();
    assert_eq!(entries, [expected.as_str()]);
}

#[test]
fn public_wallpaper_thumbnail_matches_the_renderer() {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let path = wallpapers().join("Midnight.jpg");
    let (w, h, pixels) = mio_scene::native::thumbnail(&path).unwrap();
    assert!(w >= 144 && h >= 88 && pixels.len() == (w * h * 4) as usize);
    let direct = mio_skia::decode_bgra(&fs::read(path).unwrap(), [144, 88]).unwrap();
    assert!((w, h, pixels) == direct);
}

#[test]
fn old_scene_comparison() {
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let originals = base.parent().unwrap().join("Wallpapers");
    let mut worker = None;
    let mut last = (0, 0);
    let mut pixels = 0;
    let mut absolute = 0u64;
    let mut squared = 0u64;
    let mut exposures = 0;
    let mut exact = 0;
    let mut cases = 0;
    let mut worst = 0u8;
    let mut different = 0usize;
    let mut large = 0usize;
    let pointer = PointerTrack::default();
    for case in projects() {
        let n = |key: &str| case[key].as_u64().unwrap() as usize;
        let (w, h) = (n("w"), n("h"));
        let (sw, sh) = (n("srcW"), n("srcH"));
        let name = case["name"].as_str().unwrap();
        // The original oracle frames depend on the exact historical JPEGs.
        // Use them as local images only in this comparison.
        let mut doc = case["model"].clone();
        if doc["Scene"]["Background"] == "wallpaper" {
            let key = doc["Scene"]["Wallpaper"].as_str().unwrap();
            assert!(key.bytes().all(|c| c.is_ascii_alphanumeric()));
            let file = originals.join(format!("{key}.jpg"));
            assert!(file.is_file(), "Missing historical fixture for {name}");
            doc["Scene"]["Background"] = json!("image");
            doc["Scene"]["ImagePath"] = json!(file);
        }
        let model = Arc::new(Model::parse(doc).unwrap());
        let frame = fitted_pixels(
            &model,
            FrameSize::new(w, h).unwrap(),
            &Style::from_model(&model).unwrap(),
        );
        for (i, v) in [frame.left, frame.top, frame.right, frame.bottom]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                v,
                case["frame"][i].as_f64().unwrap() as f32,
                "{name} frame {i}"
            );
        }
        if last != (w, h) {
            drop(worker.take());
            worker = Some(NativeRenderer::new(model, &pointer, w as u32, h as u32).unwrap());
            last = (w, h);
        } else {
            worker
                .as_mut()
                .unwrap()
                .replace_project(model, &pointer)
                .unwrap();
        }
        let r = worker.as_mut().unwrap();
        let src_pitch = sw * 4 + 13;
        let source = grid(sw, sh, src_pitch);
        let time = case["time"].as_f64().unwrap();
        let before = r.gpu().transfers();
        r.compose(time, &source, sw as u32, sh as u32, src_pitch)
            .unwrap();
        assert_eq!(r.gpu().transfers().readbacks, before.readbacks);
        assert_eq!(r.gpu().transfers().frame_uploads, before.frame_uploads + 1);
        assert!(r.gpu().current_texture().is_some());
        let rounds = r.gpu().transfers().dispatches - before.dispatches;
        if rounds > 0 {
            exposures += 1;
        }
        let pitch = w * 4 + 5;
        let mut out = vec![44; pitch * h];
        r.read_bgra(&mut out, pitch).unwrap();
        let mut actual = Vec::with_capacity(w * h * 4);
        for row in out.chunks_exact(pitch) {
            actual.extend_from_slice(&row[..w * 4]);
            assert!(row[w * 4..].iter().all(|&v| v == 44));
        }
        let reference = fs::read(data().join(format!("{name}.bgra"))).unwrap();
        assert_eq!(reference.len(), actual.len());
        let (mut sum, mut sq, mut mx, mut over, mut diff) = (0u64, 0u64, 0u8, 0usize, 0usize);
        for (i, (a, b)) in actual.iter().zip(&reference).enumerate() {
            if i % 4 == 3 {
                assert_eq!(*a, 255);
                continue;
            }
            let d = a.abs_diff(*b);
            sum += d as u64;
            sq += d as u64 * d as u64;
            mx = mx.max(d);
            over += usize::from(d > 8);
            diff += usize::from(d != 0);
        }
        // Separate the backdrop from the fast test grid. The straight
        // portion of the contour including the border is checked as a
        // separate band so a video-sampling error cannot hide an art issue.
        if !name.starts_with("motion-") && name != "uhd-motion" {
            let mut zones = [0u8; 3];
            for (i, (a, b)) in actual
                .chunks_exact(4)
                .zip(reference.chunks_exact(4))
                .enumerate()
            {
                let (x, y) = ((i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                let d = (x - frame.left)
                    .min(y - frame.top)
                    .min(frame.right - x)
                    .min(frame.bottom - y);
                let z = if d < -1. {
                    0
                } else if d <= 1. {
                    1
                } else {
                    2
                };
                for k in 0..3 {
                    zones[z] = zones[z].max(a[k].abs_diff(b[k]));
                }
            }
            println!("zones {name}: {zones:?}");
            if name.starts_with("sun-") {
                assert!(mx <= 1);
            } else if name.starts_with("wall-") {
                assert!(mx <= 5);
            } else {
                assert!(zones[0] <= 3 && zones[1] <= 2, "art: {name}");
                if matches!(name, "blur" | "import" | "legacy") {
                    assert!(mx <= 2);
                }
            }
        }
        // Every row, including both sides of all possible 2–8 band
        // boundaries, has already been compared above. Tighten the UHD guard.
        if name == "uhd" {
            assert!(mx <= 2);
        } else if name == "round" {
            assert!(mx <= 1);
        }
        let samples = (w * h * 3) as f64;
        println!(
            "{name:20} {w:4}×{h:4} {rounds:2} passes MAE {:.5} RMS {:.5} max {mx:3} >8 {over:7} mismatches {diff}",
            sum as f64 / samples,
            (sq as f64 / samples).sqrt()
        );
        if matches!(name, "identity" | "resized") {
            assert!(actual == reference);
        }
        // Error guards track regressions; the measured deltas remain in the
        // report and nonzero differences do not count as exact pixel parity.
        assert!(
            sum as f64 / samples < 0.6 && sq as f64 / samples < 2.5 && mx < 100,
            "raster delta: {name}"
        );
        if name == "uhd-motion" {
            assert_eq!(rounds, 13);
            assert!(mx <= 2);
        }
        if name == "motion-7" {
            assert!(mx <= 1 && rounds > 0);
        }
        if diff == 0 {
            exact += 1;
        }
        pixels += w * h;
        absolute += sum;
        squared += sq;
        different += diff;
        large += over;
        worst = worst.max(mx);
        cases += 1;
        if std::env::var_os("MIO_SCENE_DIAGNOSTICS").is_some() {
            fs::write(data().join(format!("{name}.actual")), actual).unwrap();
        }
    }
    let channels = (pixels * 3) as f64;
    println!(
        "{cases} frames, {exposures} exposed, {exact} byte-exact, {pixels} px, MAE {:.6} RMS {:.6} max {worst}, different {different}, >8 {large}",
        absolute as f64 / channels,
        (squared as f64 / channels).sqrt()
    );
    assert!(
        cases >= 43
            && large == 0
            && worst <= 5
            && exposures >= 6
            && absolute as f64 / channels < 0.013
            && squared as f64 / channels < 0.014
    );
}

#[test]
fn reject_incomplete_layers_and_reuse_only_compatible_art() {
    assert_eq!(wallpaper_key(Some("Unknown")), "Midnight");
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let mut raw = projects()[0]["model"].clone();
    raw["Captions"] = json!([{"Start":0.1,"End":0.2,"Text":"test"}]);
    raw["Annotations"] = json!([{"Start":1,"End":2,"Kind":"rect"}]);
    let model = |doc: Value| Arc::new(Model::parse(doc).unwrap());
    let pointer = PointerTrack::default();
    let mut renderer = NativeRenderer::new(model(raw.clone()), &pointer, 640, 360).unwrap();
    let bytes = grid(640, 360, 2560);
    let draw = |r: &mut NativeRenderer, time| r.compose(time, &bytes, 640, 360, 2560);
    draw(&mut renderer, 0.1).unwrap();
    let mut active = vec![0; bytes.len()];
    renderer.read_bgra(&mut active, 2560).unwrap();
    assert!(active != bytes, "expected caption at its left boundary");
    draw(&mut renderer, 1.).unwrap();
    renderer.read_bgra(&mut active, 2560).unwrap();
    assert!(active == bytes, "animated mark is transparent at start");
    draw(&mut renderer, 1.35).unwrap();
    renderer.read_bgra(&mut active, 2560).unwrap();
    assert!(active != bytes, "expected a visible mark");
    draw(&mut renderer, 0.2).unwrap();
    renderer.read_bgra(&mut active, 2560).unwrap();
    assert!(active == bytes, "caption leaked past right-open boundary");
    draw(&mut renderer, 2.).unwrap();
    raw["Scene"]["Border"] = json!(true);
    renderer
        .replace_project(model(raw.clone()), &pointer)
        .unwrap();
    draw(&mut renderer, 2.).unwrap();
    assert_eq!(renderer.stats().artwork_builds, 1);
    raw["Scene"]["Color"] = json!("#AA3388");
    renderer
        .replace_project(model(raw.clone()), &pointer)
        .unwrap();
    draw(&mut renderer, 2.).unwrap();
    assert_eq!(renderer.stats().artwork_builds, 2);
    renderer.set_wallpaper_dir(&wallpapers());
    let reset = |r: &mut NativeRenderer, doc: &Value| {
        r.replace_project(model(doc.clone()), &pointer).unwrap();
        draw(r, 2.).unwrap();
        r.stats()
    };
    raw["Scene"]["Background"] = json!("wallpaper");
    raw["Scene"]["Wallpaper"] = json!("Midnight");
    raw["Scene"]["Padding"] = json!(0.09);
    raw["Scene"]["Radius"] = json!(12);
    assert_eq!(reset(&mut renderer, &raw).image_uploads, 1);
    raw["Scene"]["Padding"] = json!(0.16);
    let framed = reset(&mut renderer, &raw);
    assert_eq!(framed.image_uploads, 1);
    raw["Scene"]["Border"] = json!(false);
    let styled = reset(&mut renderer, &raw);
    assert_eq!(styled.artwork_builds, framed.artwork_builds);
    raw["Scene"]["Wallpaper"] = json!("RoseMist");
    assert_eq!(reset(&mut renderer, &raw).image_uploads, 1);
    raw["Scene"]["Wallpaper"] = json!("Midnight");
    assert_eq!(reset(&mut renderer, &raw).image_uploads, 1);
    raw["Scene"]["Background"] = json!("image");
    raw["Scene"]["ImagePath"] = json!(data().join("canvas-alpha.png"));
    assert_eq!(reset(&mut renderer, &raw).image_uploads, 2);
    raw["Scene"]["ImagePath"] = json!(data().join("canvas.json"));
    assert_eq!(reset(&mut renderer, &raw).image_uploads, 2);
    renderer.read_bgra(&mut active, 2560).unwrap();
    assert_eq!(&active[..4], &[136, 51, 170, 255]);
    raw["Scene"]["ImagePath"] = json!(data().join("missing-synthetic-background.png"));
    assert_eq!(reset(&mut renderer, &raw).image_uploads, 2);
    renderer.read_bgra(&mut active, 2560).unwrap();
    assert_eq!(&active[..4], &[136, 51, 170, 255]);
    raw["Scene"]["ImagePath"] = json!(data().join("canvas-alpha.png"));
    assert_eq!(reset(&mut renderer, &raw).image_uploads, 3);
    let visible: PointerTrack =
        serde_json::from_value(json!({"Samples":[{"Time":0,"X":0.25,"Y":0.5}]})).unwrap();
    assert!(renderer.replace_project(model(raw), &visible).is_err());
}

#[test]
fn reference_output_dimensions_and_crop() {
    let fits: Vec<Value> =
        serde_json::from_slice(&fs::read(data().join("fit.json")).unwrap()).unwrap();
    for v in &fits {
        let model = Model::parse(v["model"].clone()).unwrap();
        let style = Style::from_model(&model).unwrap();
        let ratio = if style.aspect > 0. {
            style.aspect
        } else {
            model.width as f64 / model.height as f64
        };
        let (w, h) = mio_core::clock::output_size(ratio, v["edge"].as_u64().unwrap() as u32);
        assert_eq!(v["w"], w);
        assert_eq!(v["h"], h);
        let size = FrameSize::new(w as usize, h as usize).unwrap();
        let f = fitted_pixels(&model, size, &style);
        let pose = mio_scene::Scene::compile(Arc::new(model), &PointerTrack::default())
            .unwrap()
            .at(1., size)
            .unwrap()
            .pose;
        let c = pose.crop;
        for (key, values) in [
            ("frame", [f.left, f.top, f.right, f.bottom]),
            ("crop", [c.left, c.top, c.right, c.bottom]),
        ] {
            for (i, value) in values.into_iter().enumerate() {
                assert_eq!(value, v[key][i].as_f64().unwrap() as f32);
            }
        }
        assert_eq!(
            [
                pose.frame.left,
                pose.frame.top,
                pose.frame.right,
                pose.frame.bottom
            ],
            [
                f.left / w as f32,
                f.top / h as f32,
                f.right / w as f32,
                f.bottom / h as f32
            ]
        );
    }
    println!("{} fitted frames, original pose and crop", fits.len());
    assert!(fits.len() >= 400);
}

#[test]
fn scene_style_source_defaults_and_overrides() {
    use mio_core::preferences::Preferences;
    let rows = projects();
    let model = |key: &str| rows.iter().find(|row| row["name"] == key).unwrap()["model"].clone();
    let legacy = Model::parse(model("legacy")).unwrap();
    let original = Style { wallpaper: Some("DeepSea".into()), ..Style::default() };
    assert_eq!(original, Style::from_model(&legacy).unwrap());
    let mut p = Preferences::new_user();
    let expected = p.styles.starter().unwrap();
    for record in [false, true] {
        let project = p.apply_new(&legacy, record).unwrap();
        let scene = Style::from_model(&project).unwrap();
        assert_eq!(
            scene,
            serde_json::from_value::<Style>(expected["Scene"].clone()).unwrap()
        );
        for field in ["Blur", "Motion", "Tuning", "SafeArea", "Connect"] {
            assert_eq!(project.metadata["Camera"][field], expected["Camera"][field]);
        }
        assert!(!scene.border && scene.padding == 0.);
        assert_eq!(project.metadata["Camera"]["Tuning"]["Tracking"], 0.5);
    }
    let mut custom = expected.clone();
    custom["Name"] = json!("Renamed");
    custom["Scene"]["Padding"] = json!(0.12);
    custom["Scene"]["Border"] = json!(true);
    custom["Camera"]["SafeArea"] = json!(0.23);
    p.styles.set("Starter".into(), custom).unwrap();
    let edited = p.apply_new(&legacy, true).unwrap();
    let look = Style::from_model(&edited).unwrap();
    assert!(look.border && look.padding == 0.12);
    assert_eq!(edited.metadata["Camera"]["SafeArea"], 0.23);
    assert_eq!(
        Style::from_model(&p.apply_new(&legacy, false).unwrap()).unwrap(),
        look
    );
    assert_eq!(original, Style::from_model(&legacy).unwrap());
}

#[test]
fn historical_wallpapers_and_native_masks() {
    use mio_scene::native::thumbnail;
    use mio_skia::{Canvas, Contour, decode_bgra};
    use sha2::{Digest, Sha256};
    let base = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    mio_skia::set_home(base.parent().unwrap()).unwrap();
    let doc: Value =
        serde_json::from_slice(&fs::read(data().join("canvas.json")).unwrap()).unwrap();
    let sha = |data: &[u8]| format!("{:X}", Sha256::digest(data));
    let images = doc["images"].as_array().unwrap();
    let originals = base.parent().unwrap().join("Wallpapers");
    assert_eq!(images.len(), 10);
    let mut decoded = 0;
    for img in images {
        let id = img["Key"].as_str().unwrap();
        assert!(id.bytes().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(wallpaper_key(Some(id)), "Midnight");
        let path = originals.join(format!("{id}.jpg"));
        let bytes = fs::read(&path).unwrap();
        assert_eq!(img["file"], sha(&bytes));
        if originals.join("Thumbs").is_dir() {
            let preview = fs::read(originals.join("Thumbs").join(format!("{id}.jpg"))).unwrap();
            assert_eq!(img["thumb"], sha(&preview));
        }
        let (w, h, b) = thumbnail(&path).unwrap();
        assert!(w >= 144 && h >= 88 && b.len() == (w * h * 4) as usize);
        for size in img["sizes"].as_array().unwrap() {
            let target = ["w", "h"].map(|k| size[k].as_u64().unwrap() as u32);
            let (w, h, data) = decode_bgra(&bytes, target).unwrap();
            assert_eq!(size["Width"], w);
            assert_eq!(size["Height"], h);
            assert_eq!(size["hash"], sha(&data));
            decoded += 1;
        }
    }
    let (w, h, img) = decode_bgra(
        &fs::read(data().join("canvas-alpha.png")).unwrap(),
        [144, 88],
    )
    .unwrap();
    assert_eq!((w, h), (89, 217));
    assert_eq!(doc["alphaHash"], sha(&img));
    assert!(img.chunks_exact(4).any(|p| p[3] > 0 && p[3] < 255));
    assert!(decode_bgra(b"corrupt", [144, 88]).is_err());
    assert!(thumbnail(std::path::Path::new("relative.png")).is_err());
    let mut raster = vec![0u8; 347 * 235 * 4];
    let masks = doc["masks"].as_array().unwrap();
    for row in masks {
        raster.fill(0);
        let value = row["value"].as_f64().unwrap() as f32;
        let stroke = row["stroke"].as_f64().unwrap() as f32;
        let path = if row["camera"] == true {
            Contour::webcam(217.44, value)
        } else {
            Contour::contour([3.14159, 5.8, 334.96, 227.36], value * 210., 0., false)
        }
        .unwrap();
        {
            let mut canvas = Canvas::new(&mut raster, 347, 235).unwrap();
            canvas.paint([255; 4], stroke * 2., 0.).unwrap();
            if stroke > 0. {
                canvas.clip_path(&path);
            }
            canvas.path(&path);
        }
        assert_eq!(
            row["hash"],
            sha(&raster),
            "camera={} {value} {stroke}",
            row["camera"]
        );
    }
    let borders = doc["borders"].as_array().unwrap();
    for row in borders {
        let enabled:Style=serde_json::from_value(json!({"Border":true,"BorderColor":row["color"],"BorderWidth":row["width"],"BorderOpacity":row["alpha"]})).unwrap();
        let target = &row["border"];
        assert_eq!(
            enabled.border_width,
            target["Width"].as_f64().unwrap() as f32
        );
        assert_eq!(
            enabled.border_opacity,
            target["Opacity"].as_f64().unwrap() as f32
        );
        assert_eq!(enabled.border_color, target["Color"]);
        let mut disabled = serde_json::to_value(&enabled).unwrap();
        disabled["Border"] = false.into();
        let disabled: Style = serde_json::from_value(disabled).unwrap();
        assert_eq!(
            enabled,
            Style {
                border: true,
                ..disabled
            }
        );
    }
    println!(
        "{} source/preview pairs, {decoded} exact BGRA decodes, {} exact masks, {} border configurations",
        images.len(),
        masks.len(),
        borders.len()
    );
}
