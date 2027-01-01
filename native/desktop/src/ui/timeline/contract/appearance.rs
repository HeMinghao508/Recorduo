use super::*;
use mio_core::{model::Model, preferences::Scene};
use mio_scene::native::WALLPAPERS;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

fn draw(ui: &mut Ui, c: &Canvas, page: &str) {
    let dock = &mut ui.screen.right;
    dock.area = R(0., 0., 320., 570.);
    dock.amount = 1.;
    dock.opacity = 1.;
    dock.elapsed = 1.;
    dock.y = 0.;
    assert_eq!(dock.page, page);
    c.draw(ui, |ui, b| ui.panel(b, false));
}
fn settings(ui: &Ui) -> &Value {
    &ui.screen.right.values
}
fn snapshot(ui: &Ui) -> Arc<Model> {
    ui.host
        .editor
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .history
        .current()
        .clone()
}
fn pump(ui: &mut Ui, done: impl Fn(&Ui) -> bool) {
    let stop = Instant::now() + Duration::from_secs(8);
    while !done(ui) {
        // make() opens the document before the private wallpaper directory
        // exists. Drive pending reads and the bounded retry on every pass,
        // exactly as the normal draw loop does after delivering a result.
        ui.fill_media();
        let answer = ui
            .jobs
            .rx
            .recv_timeout(stop.saturating_duration_since(Instant::now()))
            .unwrap();
        ui.finish(answer);
    }
}
fn scene() -> (Ui, Canvas) {
    let (mut ui, c) = make();
    let dir = ui.host.home.join("Wallpapers");
    fs::create_dir_all(&dir).unwrap();
    for (key, _, _) in WALLPAPERS {
        let file = format!("{key}.jpg");
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/wallpapers")
            .join(&file);
        fs::copy(from, dir.join(file)).unwrap();
    }
    ui.show_panel("scene", false);
    pump(&mut ui, |u| {
        WALLPAPERS
            .iter()
            .all(|(key, _, _)| u.images.contains_key(*key))
    });
    draw(&mut ui, &c, "scene");
    (ui, c)
}
fn action(ui: &mut Ui, c: &Canvas, id: &str) {
    click(ui, id);
    finish(ui);
    draw(ui, c, "scene");
}
fn hit<'a>(ui: &'a Ui, id: &str) -> &'a Hit {
    ui.hits
        .iter()
        .find(|h| h.id == id)
        .unwrap_or_else(|| panic!("absent {id}"))
}
#[test]
fn clip_webcam_switches_layout_only_on_the_selected_clip() {
    let (mut ui,c)=make();
    let session={
        let mut lock=ui.host.editor.lock().unwrap();
        let e=lock.as_mut().unwrap();
        let mut doc=e.history.current().to_document();
        doc["Webcam"]=json!({"Duration":doc["SourceDuration"],"Path":doc["Source"],
            "Keys":[{"Time":0.,"Placement":{"X":1.,"Y":1.,"Size":0.36}}]});
        e.commit(Model::parse(doc).unwrap());
        e.session()
    };
    ui.install(session,false);
    ui.screen.timeline.selection=vec![(0,0)];
    ui.screen.clock=5.5;
    ui.selected_panel(0);
    draw(&mut ui,&c,"video");
    let columns = ["Fullscreen", "Overlay", "Screen"]
        .map(|mode| hit(&ui, &format!("option:video:ClipMode:{mode}")).r);
    for r in &columns[1..] {
        assert_eq!(r.1, columns[0].1);
        // Hit clipping subtracts the two edges after thirds are rounded to f32.
        assert!((r.2 - columns[0].2).abs() < 0.001);
    }
    assert_eq!(ui.hits.iter().filter(|h| h.id.starts_with("option:video:ClipMode:")).count(), 3);
    for mode in ["Fullscreen","Overlay","Screen","Inherit"] {
        let id=if mode=="Inherit" {"prop:video:ClipMode".into()}
            else {format!("option:video:ClipMode:{mode}")};
        click(&mut ui,&id);
        finish(&mut ui);
        draw(&mut ui,&c,"video");
        assert_eq!(settings(&ui)["clipMode"],mode);
        let doc=snapshot(&ui);
        assert!(doc.clip_webcam(1).is_none());
        assert_eq!(doc.clip_webcam(0).is_some(),mode!="Inherit");
        if mode=="Overlay" {
            click(&mut ui,"option:video:ClipCorner:0");
            finish(&mut ui);
            let p=snapshot(&ui).clip_webcam(0).unwrap().overlay();
            assert_eq!((p.x,p.y),(0.,0.));
            draw(&mut ui,&c,"video");
        }
    }
}

#[test]
fn clip_file_name_and_unshortened_path_tooltip_and_source_endpoints() {
    let (mut ui, c) = make();
    ui.screen.timeline.selection = vec![(0, 1)];
    ui.show_panel("video", false);
    draw(&mut ui, &c, "video");
    let source = PathBuf::from(strv(&settings(&ui)["source"]));
    assert_eq!(source.file_name().unwrap(), "素材.take.01.mp4");
    assert!(
        hit(&ui, "source_info:name")
            .tip
            .ends_with("素材.take.01.mp4")
    );
    assert_eq!(
        hit(&ui, "source_info:interval").tip,
        "00:08.00  —  00:16.00"
    );
    let speech = point(&ui, "panel:speech");
    assert!(speech.1 > point(&ui, "source_info:interval").1);
    assert!(speech.1 < point(&ui, "rate:0:0").1);
    assert!(point(&ui, "split").1 > point(&ui, "rate:1:3").1);
    let title = point(&ui, "source_info:name");
    let old = c.pixels();
    let nested = format!("{}片段🎬.mp4", "本地测试素材\\".repeat(95));
    ui.screen.right.values["source"] = json!(nested);
    ui.screen.doc["clips"][1]["inPoint"] = json!(3661.025);
    ui.screen.doc["clips"][1]["outPoint"] = json!(360012.90);
    draw(&mut ui, &c, "video");
    assert_eq!(hit(&ui, "source_info:name").tip, nested);
    assert_eq!(
        hit(&ui, "source_info:interval").tip,
        "01:01:01.03  —  100:00:12.90"
    );
    let rendered = c.pixels();
    assert!(old.count(title, |rgb| rgb >> 16 > 160) > 30);
    assert!(rendered.count(title, |rgb| rgb >> 16 > 160) > 10);
    assert_ne!(
        old.count(title, |rgb| rgb >> 16 > 160),
        rendered.count(title, |rgb| rgb >> 16 > 160)
    );
    ui.shutdown();
}
#[test]
fn eight_ratios_twelve_gradients_solid_samples_and_scene_reset() {
    let (mut ui, c) = scene();
    assert_eq!(settings(&ui)["Wallpaper"], "Midnight");
    ui.run_action("aspect", Value::Null);
    let ratios = [
        0.,
        16. / 9.,
        16. / 10.,
        4. / 3.,
        1.,
        9. / 16.,
        4. / 5.,
        21. / 9.,
    ];
    assert_eq!(ui.pop.menu.len(), ratios.len());
    for (idx, ratio) in ratios.into_iter().enumerate() {
        if idx > 0 {
            ui.run_action("aspect", Value::Null)
        }
        let (_, cmd, v) = &ui.pop.menu[idx];
        assert_eq!(cmd, "ratio:aspect");
        near(num(v), ratio);
        ui.pop.selected = idx;
        ui.key(13);
        finish(&mut ui);
        draw(&mut ui, &c, "scene");
        near(num(&settings(&ui)["Aspect"]), ratio);
    }
    action(&mut ui, &c, "option:scene:Background:gradient");
    let pairs = [
        (0x6047df, 0xfd9887),
        (0x1b3266, 0x5abfff),
        (0x112d2a, 0x91d7b4),
        (0x224599, 0xf593d1),
        (0xf27166, 0xffcf75),
        (0x432172, 0x908cff),
        (0x181818, 0x606065),
        (0xc2cee2, 0xf4e7e1),
        (0x226e77, 0xb8e1ec),
        (0x782341, 0xfa9587),
        (0xf8c4cd, 0xaeacff),
        (0x483e37, 0xb59975),
    ];
    let first = point(&ui, "option:scene:Gradient:0");
    for (i, (a, b)) in pairs.into_iter().enumerate() {
        let id = format!("option:scene:Gradient:{i}");
        let r = point(&ui, &id);
        assert_eq!(r.1, first.1 + 43. * (i / 4) as f32);
        assert_eq!(r.0, first.0 + first.2 * (i % 4) as f32);
        let p = r.pad(3.);
        assert_eq!(p.3, 37.);
        action(&mut ui, &c, &id);
        assert!(hit(&ui, &id).checked);
        assert_eq!(
            ui.hits
                .iter()
                .filter(|h| h.id.starts_with("option:scene:Gradient:") && h.checked)
                .count(),
            1
        );
        assert_eq!(settings(&ui)["Color"], format!("#{a:06X}"));
        assert_eq!(settings(&ui)["Color2"], format!("#{b:06X}"));
        let pixels = c.pixels();
        let color = pixels.rgb(p.x(), p.y());
        for shift in [0, 8, 16] {
            let channel = |c: i32| ((c >> shift) & 255) as f32;
            let u = (p.x().floor() + 0.5 - p.0) / p.2;
            let (sin, cos) = 50f32.to_radians().sin_cos();
            let expected = channel(a) + (channel(b) - channel(a)) * (u * cos + 0.5 * sin);
            assert!(
                (channel(color as i32) - expected).abs() < 3.5,
                "gradient {i} {color:06x}"
            );
        }
        let accent = Theme::new(ui.light()).selected;
        assert!(pixels.count(R(p.x() - 14., p.1, 28., 1.), |rgb| rgb == accent) > 18);
    }
    ui.change("scene", "Color2", json!("#123456"));
    finish(&mut ui);
    assert_eq!(settings(&ui)["Color2"], "#123456");
    assert_eq!(settings(&ui)["Color"], "#483E37");
    action(&mut ui, &c, "option:scene:Background:solid");
    for color in [
        0xffffff, 0x19191b, 0xff655f, 0xffce53, 0x4fd6a5, 0x649dff, 0xad82fa, 0xff93c2,
    ] {
        let id = format!("option:scene:Color:#{color:06X}");
        action(&mut ui, &c, &id);
        let dot = hit(&ui, &id);
        assert!(dot.checked);
        assert_eq!(settings(&ui)["Color"], format!("#{color:06X}"));
        assert_eq!(c.pixels().rgb(dot.r.x(), dot.r.y()), color);
    }
    action(&mut ui, &c, "option:scene:Background:blur");
    assert_eq!(settings(&ui)["Background"], "blur");
    action(&mut ui, &c, "prop:scene:Reset");
    near(num(&settings(&ui)["Aspect"]), 21. / 9.);
    assert_eq!(settings(&ui)["Wallpaper"], "Midnight");
    assert_eq!(settings(&ui)["Background"], "wallpaper");
    assert!(hit(&ui, "wallpaper:Midnight").checked);
    ui.shutdown();
}

fn sample(root: &Path, ext: &str, blue: bool) -> PathBuf {
    use std::{os::windows::process::CommandExt, process::Command};
    let file = root.join(format!("背景.{ext}"));
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let center = if blue { "blue" } else { "red" };
    let image =
        format!("color=c=white:s=512x96:d=0.04,drawbox=x=172:y=0:w=168:h=96:c={center}:t=fill");
    let out = Command::new(dir.join("ffmpeg.exe"))
        .creation_flags(0x08000000)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-f",
            "lavfi",
            "-i",
            &image,
            "-an",
            "-threads",
            "1",
            "-frames:v",
            "1",
        ])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    file
}
fn oversized_bmp(root: &Path) -> PathBuf {
    // Valid uncompressed monochrome bitmap, 40 005 000 pixels, about 5 MB.
    let path = root.join("dimensions.bmp");
    let mut bytes = vec![0u8; 62 + 1004 * 5000];
    bytes[..2].copy_from_slice(b"BM");
    for (offset, value) in [
        (2, bytes.len() as u32),
        (10, 62),
        (14, 40),
        (18, 8001),
        (22, 5000),
        (26, 0x10001),
        (34, 1004 * 5000),
        (46, 2),
        (58, 0xffffff),
    ] {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes())
    }
    fs::write(&path, bytes).unwrap();
    path
}
fn import(ui: &mut Ui, c: &Canvas, file: Option<&Path>, ok: bool) {
    crate::inspector::picker::expect(&ui.host.home, file);
    click(ui, "prop:scene:Import");
    pump(ui, |u| !u.busy);
    assert_eq!(ui.status_error.is_empty(), ok, "{}", ui.status_error);
    if !ok {
        ui.status_error.clear()
    }
    draw(ui, c, "scene");
}
#[test]
fn wallpaper_grid_adapts_and_keeps_one_stable_import_tile() {
    let (mut ui, c) = scene();
    for width in [268., 320., 362., 424.] {
        ui.screen.right.area.2 = width;
        c.draw(&mut ui, |ui, b| ui.panel(b, false));
        let tiles: Vec<_> = ui.hits.iter().filter(|h|
            h.id.starts_with("wallpaper:") || h.id == "prop:scene:Import"
        ).map(|h| h.r).collect();
        assert_eq!(tiles.len(), 2);
        let link = point(&ui, "wallpaper_site");
        assert!(link.0 >= tiles[1].right() + 5.99 && link.right() <= width - 14.99);
        assert_eq!(tiles.last(), Some(&point(&ui, "prop:scene:Import")));
        assert!(!ui.hits.iter().any(|h| h.id == "crop"));
        assert!(tiles.last().unwrap().bottom() < point(&ui, "slide:scene:Padding").1);
        for (i, tile) in tiles.iter().enumerate() {
            assert!((30.0..=38.01).contains(&tile.2));
            assert!((tile.2 - tile.3).abs() < 0.001);
            assert!(tile.right() <= width - 14.99);
            if i > 0 {
                assert!(tile.0 >= tiles[i - 1].right() + 5.99);
                assert_eq!(tile.1, tiles[i - 1].1);
            }
        }
        for id in ["wallpaper:Midnight", "prop:scene:Import"] {
            let rect = point(&ui, id);
            ui.pt.hover = id.into();
            c.draw(&mut ui, |ui, b| ui.panel(b, false));
            assert_eq!(point(&ui, id), rect);
        }
        ui.pt.hover.clear();
    }
    if let Some(dir) = std::env::var_os("MIO_HUD_PROOF") {
        let (w, h) = (640, 1460);
        let proof = Canvas::new(w, h);
        ui.dpi = 2.;
        ui.screen.right.area = R(0., 0., 320., 730.);
        proof.draw(&mut ui, |ui, b| ui.panel(b, false));
        let bytes: Vec<_> = proof.pixels().data.into_iter().flat_map(u32::to_le_bytes).collect();
        crate::verify::observe::save(&PathBuf::from(dir).join("canvas-wallpapers.png"),
            &bytes, w as usize, h as usize, w as usize * 4).unwrap();
    }
    ui.shutdown();
}

#[test]
fn wallpaper_and_five_cover_formats_replace_cancel_invalid_undo_and_project_switch() {
    let (mut ui, c) = scene();
    let import_tile = point(&ui, "prop:scene:Import");
    for (key, _, _) in WALLPAPERS {
        let id = format!("wallpaper:{key}");
        action(&mut ui, &c, &id);
        let h = hit(&ui, &id);
        assert!(h.checked);
        let accent = Theme::new(ui.light()).selected;
        assert!(c.pixels().count(h.r.pad(-2.), |rgb| rgb == accent) > 35);
    }
    let home = ui.host.home.clone();
    let mut last_tag = Value::Null;
    for (i, ext) in ["png", "jpg", "jpeg", "webp", "bmp"]
        .into_iter()
        .enumerate()
    {
        let blue = i % 2 == 1;
        let file = sample(&home, ext, blue);
        let old = ui.rev();
        import(&mut ui, &c, Some(&file), true);
        assert_eq!(ui.rev(), old + 1);
        assert_eq!(settings(&ui)["Background"], "image");
        assert!(settings(&ui).get("ImagePath").is_none());
        let scene = Scene::from_model(&snapshot(&ui)).unwrap();
        assert_eq!(scene.image_path.as_deref(), file.to_str());
        assert_ne!(last_tag, settings(&ui)["tileId"]);
        last_tag = settings(&ui)["tileId"].clone();
        assert_eq!(
            ui.hits
                .iter()
                .filter(|h| h.id.starts_with("wallpaper:") && h.checked)
                .count(),
            0
        );
        ui.fill_media();
        pump(&mut ui, |u| u.images.contains_key("asset/scene"));
        draw(&mut ui, &c, "scene");
        let tile = point(&ui, "prop:scene:Import");
        assert_eq!(tile, import_tile);
        let pixels = c.pixels();
        let colored = |rgb: u32| {
            if blue {
                rgb & 255 > 210 && rgb >> 16 < 40
            } else {
                rgb >> 16 > 210 && rgb & 255 < 40
            }
        };
        assert!(pixels.count(tile.pad(2.), colored) > 530, "{ext}");
        assert!(!colored(pixels.rgb(tile.right() + 2., tile.y())));
        action(&mut ui, &c, "option:scene:Background:wallpaper");
        assert_eq!(settings(&ui)["Background"], "image");
        assert_eq!(ui.rev(), old + 1);
    }
    let previous = snapshot(&ui);
    import(&mut ui, &c, None, true);
    assert!(Arc::ptr_eq(&previous, &snapshot(&ui)));
    let corrupt = home.join("truncated.png");
    fs::write(&corrupt, b"not a complete image").unwrap();
    let huge = home.join("huge.bmp");
    fs::File::create(&huge)
        .unwrap()
        .set_len(64 * 1024 * 1024 + 1)
        .unwrap();
    for file in [huge, corrupt, oversized_bmp(&home)] {
        import(&mut ui, &c, Some(&file), false);
        assert!(Arc::ptr_eq(&previous, &snapshot(&ui)));
        assert_eq!(settings(&ui)["tileId"], last_tag);
    }
    action(&mut ui, &c, "option:scene:Background:gradient");
    assert!(
        Scene::from_model(&snapshot(&ui))
            .unwrap()
            .image_path
            .is_none()
    );
    assert!(!ui.images.contains_key("asset/scene"));
    ui.run_action("undo", Value::Null);
    finish(&mut ui);
    assert_eq!(settings(&ui)["tileId"], last_tag);
    ui.fill_media();
    let next = ui.host.install(home.join("工程.recorduo")).unwrap();
    ui.install(next, true);
    assert!(settings(&ui)["tileId"].is_null());
    while let Ok(answer) = ui.jobs.rx.recv_timeout(Duration::from_millis(120)) {
        ui.finish(answer)
    }
    assert!(!ui.images.contains_key("asset/scene"));
    ui.shutdown();
}

#[test]
fn exif_tagged_wallpaper_preserves_encoded_axes_and_png_alpha_survives_tile_upload() {
    use mio_scene::native::thumbnail;
    use std::{os::windows::process::CommandExt, process::Command};
    let (mut ui, c) = scene();
    let dir = ui.host.home.clone();
    let file = sample(&dir, "jpeg", true);
    let original = fs::read(&file).unwrap();
    assert_eq!(&original[..2], b"\xff\xd8");
    let reference = thumbnail(&file).unwrap();
    assert_eq!((reference.0, reference.1), (512, 96));
    // BackgroundImageCache.OpenFile(..., out _) intentionally keeps encoded
    // axes. Only the original WebcamSource explicitly applies EncodedOrigin.
    for marker in 1u8..=8 {
        let path = dir.join(format!("metadata-{marker}.jpg"));
        let header = b"\xff\xe1\0\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0";
        let bytes = [
            &original[..2],
            header.as_slice(),
            &[marker, 0, 0, 0, 0, 0, 0, 0],
            &original[2..],
        ]
        .concat();
        fs::write(&path, bytes).unwrap();
        assert!(
            thumbnail(&path).unwrap() == reference,
            "encoded axes changed for EXIF {marker}"
        );
        if marker == 6 {
            import(&mut ui, &c, Some(&path), true);
            ui.fill_media();
            pump(&mut ui, |u| u.images.contains_key("asset/scene"));
            draw(&mut ui, &c, "scene");
            let tile = point(&ui, "prop:scene:Import");
            assert!(
                c.pixels()
                    .count(tile.pad(2.), |rgb| rgb & 255 > 210 && rgb >> 16 < 40)
                    > 530
            );
        }
    }
    let png = dir.join("alpha.png");
    let bin = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let result = Command::new(bin.join("ffmpeg.exe"))
        .creation_flags(0x08000000)
        .env_remove("FFREPORT")
        .args([
            "-n",
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red@0.5:s=96x64:d=0.04,format=rgba",
            "-threads",
            "1",
            "-frames:v",
            "1",
        ])
        .arg(&png)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let (w, h, data) = thumbnail(&png).unwrap();
    assert_eq!((w, h), (96, 64));
    assert!(
        data.chunks_exact(4)
            .all(|p| p[0] == 0 && p[1] == 0 && p[2] == p[3] && p[3].abs_diff(128) <= 1)
    );
    import(&mut ui, &c, Some(&png), true);
    ui.fill_media();
    pump(&mut ui, |u| u.images.contains_key("asset/scene"));
    let uploaded = c.ink_frame(1., |ink| {
        ui.images["asset/scene"].show(ink, R(0., 0., 144., 88.))
    });
    for (x, y) in [(0., 0.), (72., 44.), (143., 87.)] {
        uploaded.near(x, y, 0xff0000, 128)
    }
    ui.shutdown();
}
