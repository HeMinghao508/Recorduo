use super::*;

#[test]
#[ignore = "Private desktop and isolated non-smoke startup profile"]
fn startup_and_home_refresh_keep_recovery_manual() {
    crate::shell::native_tests::private_desktop(|| {
        let bin = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_skia::set_home(bin.parent().unwrap()).unwrap();
        let (mut host, project) = crate::captions::test_files::generated_project();
        crate::shelf::return_home(&host).unwrap();
        let recovery = host.recovery();
        crate::store::save_copy(&crate::store::load(&project).unwrap(), &recovery).unwrap();
        let saved = fs::read(&recovery).unwrap();
        // Exercise the same launch path as the app, using only the generated profile.
        std::sync::Arc::get_mut(&mut host).unwrap().smoke = false;
        let mut ui = Ui::new(host).unwrap();
        ui.effects = false;
        ui.start_toolbar();
        pump(&mut ui, |u| u.lobby.shelf["recovery"] == true);
        assert!(ui.compact_home() && ui.popup().is_empty());
        ui.lobby.shelf = Value::Null;
        ui.toolbar_action("library");
        pump(&mut ui, |u| u.lobby.shelf["recovery"] == true);
        assert!(ui.library_visible() && ui.popup().is_empty());
        assert_eq!(fs::read(&recovery).unwrap(), saved);
        show(&mut ui, &Raster::new(912, 520));
        click(&mut ui, "recover");
        pump(&mut ui, |u| !u.busy);
        assert!(ui.editing() && ui.screen.doc["dirty"] == true, "{}", ui.status_error);
        ui.shutdown();
    });
}

#[test]
fn history_keyboard_and_context_follow_filtered_grid_and_list() {
    let keys = LocalKeys::clear();
    let mut ui = fixture();
    let raster = Raster::new(912, 520);
    ui.resize(912, 520, 1.);
    ui.start_toolbar();
    ui.lobby.expanded = true;
    ui.lobby.entries = (0..24).map(|i| {
        let name = format!("片段{:02}", 23-i);
        json!({"path":ui.host.home.join(format!("{i}.recorduo")),"name":name,
            "missing":true,"project":true,"pinned":i%2==1,"recyclable":false})
    }).collect();
    let original = ui.lobby.entries.clone();
    ui.run_action("history_order", json!(2));
    show(&mut ui, &raster);
    ui.pt.focus = "history_filter:0".into();
    ui.key(40);
    assert_eq!(ui.pt.focus,"history_filter:3");
    show(&mut ui, &raster);
    assert_eq!(ui.library_layout().0, (0..24).rev().step_by(2).collect::<Vec<usize>>());
    ui.key(39);
    assert_eq!(ui.lobby.selected, Some(23));
    ui.key(39);
    ui.key(40);
    assert_eq!(ui.lobby.selected, Some(15));
    ui.key(35);
    show(&mut ui, &raster);
    assert!(ui.lobby.offset > 0.);
    assert_eq!(ui.pt.focus, "recent:1");
    assert!(hit(&ui,"recent:1").checked);
    for key in [93,121] {
        if key==121 {keys.set(&[16])}
        ui.key(key);
        keys.set(&[]);
        assert_eq!(ui.pop.menu[0].1, "shelf:relink");
        assert!(ui.pop.menu.iter().all(|(_,_,v)| v==&original[1]));
        ui.key(27);
    }
    ui.key(46);
    assert_eq!(ui.pop.action,"shelf:remove");
    assert_eq!(ui.pt.focus,"cancel");
    ui.key(27);

    show(&mut ui, &raster);
    ui.pt.focus="history_grid".into();
    ui.key(39);
    show(&mut ui, &raster);
    assert_eq!(ui.library_layout().1,1);
    assert_eq!(ui.lobby.selected,Some(1));
    assert!(hit(&ui,"recent:1").checked && ui.lobby.offset>0.);
    ui.key(40);
    assert_eq!(ui.pt.focus,"recent:1");
    ui.key(36);
    ui.key(40);
    show(&mut ui,&raster);
    assert_eq!(ui.pt.focus,"recent:21");
    ui.key(37);
    assert_eq!(ui.pt.focus,"history_filter:3");
    let r=hit(&ui,"more:21").r;
    ui.down(r.x(),r.y(),false,true);
    assert_eq!(ui.pop.menu[0].2,original[21]);
    ui.key(27);
    keys.set(&[17]);
    ui.key(70);
    keys.set(&[]);
    assert!(ui.search_editing());
    ui.input("片段04".into());
    show(&mut ui,&raster);
    assert_eq!(ui.library_layout().0,vec![19]);
    ui.key(27);
    assert_eq!(ui.lobby.entries,original);
    show(&mut ui,&raster);
    let stale=hit(&ui,"more:21").clone();
    assert!(ui.current_library_hit(&stale));
    ui.lobby.entries.swap(21,23);
    assert!(!ui.current_library_hit(&stale));
    ui.down(stale.r.x(),stale.r.y(),false,true);
    assert!(ui.pop.menu.is_empty());
    ui.shutdown();
}

#[test]
fn retained_source_cover_content_and_queued_cancellation_on_fast_scroll() {
    use std::{os::windows::process::CommandExt, process::Command};
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    let root = ui.host.home.clone();
    let raster = Raster::new(912, 520);
    let ffmpeg = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap()).join("ffmpeg.exe");
    let source = root.join("two.mp4");
    let video = Command::new(ffmpeg)
        .creation_flags(0x08000000)
        .env_remove("FFREPORT")
        .args([
            "-n",
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=320x180:r=30:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=320x180:r=30:d=1",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0",
            "-threads",
            "1",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-an",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        video.status.success(),
        "{}",
        String::from_utf8_lossy(&video.stderr)
    );
    let doc = json!({"Version":1,"Source":"./two.mp4","Width":320,"Height":180,
        "Fps":30,"SourceDuration":2.,"Clips":[{"In":1.,"Out":1.8,"Speed":2.},{"In":0.,"Out":0.3,"Speed":1.}]});
    for n in 0..28 {
        let file = root.join(format!("第{n}段.recorduo"));
        fs::write(&file, doc.to_string()).unwrap();
        remember(&ui, &file, true);
    }
    refresh(&mut ui);
    assert_eq!(ui.lobby.entries.len(), 28);
    let first = strv(&ui.lobby.entries[0]["path"]).to_owned();
    // Explicitly exercise the cancel-before-dequeue race.
    assert!(ui.host.shelf.reserve(500));
    assert!(!ui.host.shelf.reserve(500));
    crate::shelf::stop_cover(&ui.host, 500);
    assert_eq!(
        crate::shelf::shelf_cover(&ui.host, PathBuf::from(&first), 500)
            .err()
            .as_deref(),
        Some("封面读取已取消")
    );
    let start = Instant::now();
    show(&mut ui, &raster);
    pump(&mut ui, |u| u.lobby.covers.contains_key(&first));
    assert_eq!(ui.lobby.covers[&first].dimensions(), (320,180));
    let age = start.elapsed();
    let p = show(&mut ui, &raster);
    let row = hit(&ui, "recent:0").r;
    let pixel = p.rgb(row.0 + 20., row.y());
    assert!((pixel & 255) > 200 && (pixel >> 16) < 35, "{pixel:x}");
    assert_eq!(
        ui.lobby.cover_plan.detail(&first),
        Some("00:00.70   ·   320 × 180")
    );
    let limit = ui.lobby.max;
    for n in [0, 20, 2, 17, 9, 3, 12, 1, 27] {
        ui.lobby.offset = limit * n as f32 / 27.;
        raster.draw(&mut ui, |u, b| u.home(b));
        let count = ui
            .hits
            .iter()
            .filter(|h| h.id.starts_with("recent:"))
            .count();
        assert!(
            ui.lobby.cover_plan.wanted_count() <= count + 2,
            "n {n} y {} wanted {} rows {count}",
            ui.lobby.offset,
            ui.lobby.cover_plan.wanted_count()
        );
        assert!(ui.lobby.covers.len() <= count + 2);
    }
    assert!(!ui.lobby.covers.contains_key(&first));
    let last = ui.lobby.entries[27]["path"].as_str().unwrap().to_owned();
    for _ in 0..10 {
        if ui.lobby.covers.contains_key(&last) {
            break;
        }
        let result = ui.jobs.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        ui.finish(result);
        raster.draw(&mut ui, |u, b| u.home(b));
    }
    assert!(ui.lobby.covers.contains_key(&last));
    assert!(!ui.lobby.covers.contains_key(&first));
    ui.queue_cover(vec![]);
    assert!(ui.lobby.covers.is_empty());
    eprintln!("U036 synthetic first visible source to cover ready {age:?}");
    ui.shutdown();
}

fn remember(ui: &Ui, file: &Path, pin: bool) {
    ui.host
        .update_prefs(|p| {
            let path = file.to_str().unwrap();
            p.remember(path);
            if pin {
                p.pin(path, true)
            }
            Ok(())
        })
        .unwrap();
}
#[test]
fn twelve_recent_pins_search_overscan_and_empty_prompt() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    let raster = Raster::new(912, 520);
    let root = ui.host.home.clone();
    show(&mut ui, &raster);
    assert!(!ui.hits.iter().any(|h| h.id == "demo" || h.id.starts_with("recent:")));
    assert_eq!(ui.lobby.max, 0.);
    // A user project may have exactly the same title as the former sample.
    let pinned = root.join("示例工程.recorduo");
    remember(&ui, &pinned, true);
    for i in 0..20 {
        remember(&ui, &root.join(format!("项目{i:02}.recorduo")), false)
    }
    let newest = root.join("项目19.RECORDUO");
    remember(&ui, &newest, false);
    fs::write(
        ui.host.profile().join("Recovery.recorduo"),
        b"recovery placeholder",
    )
    .unwrap();
    refresh(&mut ui);
    assert_eq!(ui.lobby.entries.len(), 13);
    assert_eq!(ui.lobby.entries[0]["pinned"], true);
    assert_eq!(ui.lobby.entries[1]["path"], json!(newest));
    assert_eq!(ui.lobby.entries.last().unwrap()["name"], "项目08");
    let p = show(&mut ui, &raster);
    let recent = hit(&ui, "recent:0");
    assert_eq!(recent.tip, pinned.to_str().unwrap());
    assert!(recent.r.1 > hit(&ui, "recover").r.bottom());
    assert!(ui.lobby.max > 0.);
    let thumb = R(recent.r.0 + 5., recent.r.y() - 17., 77., 34.);
    assert!(p.count(thumb, |c| c >> 16 > 136) > 18);
    let row = hit(&ui, "recent:0").r;
    let other = hit(&ui, "recent:1").r;
    ui.lobby.offset = ui.lobby.max;
    show(&mut ui, &raster);
    assert!(!ui.hits.iter().any(|h| h.id == "demo"));
    assert!(!ui.hits.iter().any(|h| h.id == "recent:0"));
    assert_eq!(hit(&ui, "recent:12").r.2, row.2);
    let shelf = HomeLayout::new(ui.w, ui.h).shelf;
    near(hit(&ui, "recent:12").r.bottom(), shelf.bottom() - 124.);
    near(
        hit(&ui, "recent:12").r.1 - hit(&ui, "recent:11").r.1,
        other.1 - row.1,
    );
    click(&mut ui, "recent:12");
    assert_eq!(ui.lobby.selected, Some(12));
    click(&mut ui, "search");
    assert_eq!(ui.input_limit(), 100);
    assert!(ui.search_editing());
    ui.input("   项目19  ".into());
    show(&mut ui, &raster);
    assert_eq!(ui.lobby.search, "项目19");
    assert_eq!(ui.lobby.offset, 0.);
    assert_eq!(ui.lobby.selected, None);
    assert_eq!(
        ui.hits
            .iter()
            .filter(|h| h.id.starts_with("recent:"))
            .count(),
        1
    );
    assert_eq!(hit(&ui, "recent:1").tip, newest.to_str().unwrap());
    ui.input("ReCorDuo".into());
    show(&mut ui, &raster);
    assert!(
        !ui.hits
            .iter()
            .any(|h| h.id.starts_with("recent:") || h.id == "demo")
    );
    ui.key(46);
    assert_eq!(ui.pop.action, "search_text");
    assert_eq!(ui.host.prefs().unwrap().entries().len(), 13);
    ui.key(27);
    assert!(ui.lobby.search.is_empty() && !ui.search_editing());
    assert_eq!(ui.pt.focus, "search");
    ui.shutdown();
}
#[test]
fn enter_requires_row_focus_context_parity_rename_retry_and_double_click() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    let raster = Raster::new(912, 520);
    let root = ui.host.home.clone();
    let file = root.join("工程.recorduo");
    let conflict = root.join("同名.recorduo");
    fs::write(&conflict, b"unrelated").unwrap();
    remember(&ui, &file, true);
    refresh(&mut ui);
    show(&mut ui, &raster);
    click(&mut ui, "recent:0");
    assert_eq!(ui.pt.focus, "recent:0");
    assert_eq!(ui.lobby.selected, Some(0));
    assert!(!ui.editing() && !ui.busy);
    ui.pt.focus.clear();
    ui.key(13);
    assert!(!ui.busy);
    ui.pt.focus = "search".into();
    ui.key(9);
    assert_eq!(ui.pt.focus, "recent:0");
    assert_eq!(ui.lobby.selected, Some(0));
    for modifiers in [[16], [17], [18]] {
        _local_keys.set(&modifiers);
        ui.key(13);
        ui.key(46);
        assert_eq!(ui.pt.focus, "recent:0");
        assert!(ui.pop.dialog.is_empty() && !ui.busy)
    }
    _local_keys.set(&[]);
    let r = hit(&ui, "recent:0").r;
    ui.down(r.x(), r.y(), false, true);
    ui.up(r.x(), r.y());
    let options = ui.pop.menu.clone();
    ui.key(27);
    click(&mut ui, "more:0");
    assert_eq!(ui.pop.menu, options);
    ui.pop.selected = options
        .iter()
        .position(|(_, op, _)| op == "shelf:rename")
        .unwrap();
    ui.key(13);
    assert_eq!(ui.pop.action, "rename");
    assert_eq!(ui.pop.input, "工程");
    assert_eq!(ui.input_limit(), 200);
    ui.input("同名".into());
    ui.run_action("ok", Value::Null);
    pump(&mut ui, |u| !u.busy);
    assert_eq!(ui.pop.action, "rename");
    assert_eq!(ui.pop.input, "同名");
    assert!(file.exists());
    assert_eq!(fs::read(&conflict).unwrap(), b"unrelated");
    ui.status_error.clear();
    ui.input("新工程".into());
    ui.run_action("ok", Value::Null);
    let next = root.join("新工程.recorduo");
    pump(&mut ui, |u| {
        !u.busy && u.lobby.entries[0]["path"] == json!(next)
    });
    assert!(next.exists() && !file.exists());
    assert_eq!(ui.host.prefs().unwrap().pinned, [next.to_str().unwrap()]);
    assert_eq!(
        fs::read(root.join("素材.take.01.mp4")).unwrap(),
        b"source placeholder, metadata only"
    );
    show(&mut ui, &raster);
    click(&mut ui, "recent:0");
    ui.key(13);
    assert!(ui.busy);
    pump(&mut ui, |u| !u.busy);
    assert!(ui.editing());
    let host = ui.host.clone();
    ui.shutdown();
    crate::shelf::return_home(&host).unwrap();
    let mut ui = Ui::new(host).unwrap();
    pump(&mut ui, |u| !u.lobby.entries.is_empty());
    show(&mut ui, &raster);
    let r = hit(&ui, "recent:0").r;
    ui.down(r.x(), r.y(), true, false);
    ui.up(r.x(), r.y());
    pump(&mut ui, |u| !u.busy);
    assert!(ui.editing());
    ui.shutdown();
}

#[test]
fn missing_relink_requires_same_type_and_preserves_pins_until_success() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    let raster = Raster::new(912, 520);
    let root = ui.host.home.clone();
    let old = root.join("旧工程.recorduo");
    let next = root.join("工程.recorduo");
    let media = root.join("素材.take.01.mp4");
    remember(&ui, &old, true);
    refresh(&mut ui);
    for file in [None, Some(&media), Some(&next)] {
        show(&mut ui, &raster);
        click(&mut ui, "recent:0");
        crate::inspector::picker::expect(&root, file.map(PathBuf::as_path));
        ui.key(13);
        assert!(ui.busy);
        pump(&mut ui, |u| !u.busy);
        let expected = if file == Some(&next) { &next } else { &old };
        assert_eq!(
            ui.host.prefs().unwrap().pinned,
            [expected.to_str().unwrap()]
        );
        if file == Some(&media) {
            assert!(!ui.status_error.is_empty());
            ui.status_error.clear();
        }
    }
    pump(&mut ui, |u| u.lobby.entries[0]["path"] == json!(next));
    assert_eq!(ui.lobby.entries[0]["missing"], false);
    ui.shutdown();
}
#[test]
fn long_recycle_path_is_pageable_cancel_default_and_del_does_not_repeat() {
    let _local_keys = LocalKeys::clear();
    let mut ui = fixture();
    let raster = Raster::new(912, 520);
    let path = format!(
        "{}\\{}工程.recorduo",
        ui.host.home.display(),
        "本地测试目录\\".repeat(100)
    );
    fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
    fs::write(&path, b"generated long project").unwrap();
    ui.lobby.entries = vec![
        json!({"path":path,"name":"工程","title":"工程","project":true,"missing":false,"recyclable":true}),
    ];
    show(&mut ui, &raster);
    click(&mut ui, "recent:0");
    assert!(!ui.command_repeats(46));
    ui.key(46);
    assert_eq!(ui.pop.form["value"]["path"], path);
    assert_eq!(ui.pop.form["value"]["confirmation"]["path"], path);
    assert_eq!(ui.pop.action, "recycle");
    assert_eq!(ui.pt.focus, "cancel");
    show(&mut ui, &raster);
    let mut n = 0;
    while ui.hits.iter().any(|h| h.id == "path_next") {
        click(&mut ui, "path_next");
        show(&mut ui, &raster);
        n += 1;
        assert_eq!(ui.pop.page, n);
        assert!(n < 100)
    }
    assert!(n >= 2);
    for i in (0..n).rev() {
        click(&mut ui, "path_back");
        show(&mut ui, &raster);
        assert_eq!(ui.pop.page, i)
    }
    ui.key(13);
    assert!(ui.pop.dialog.is_empty());
    assert!(!ui.busy);
    assert_eq!(ui.lobby.entries.len(), 1);
    ui.shutdown();
}
