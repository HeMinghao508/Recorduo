//! Integration tests with real model and persistence code. No preview device,
 //! shell automation or user profile required.
use super::{raster::*,*};
use std::{fs,path::PathBuf,os::windows::fs::OpenOptionsExt};

fn settle(ui:&mut Ui){
    let until=Instant::now()+Duration::from_secs(12);
    while ui.busy{
        let ans=ui.jobs.rx.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap();
        ui.finish(ans);
    }
}
fn original()->PathBuf{
    PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.recorduo")
}
fn command(ui:&mut Ui,id:&str){
    ui.run_action(id,Value::Null);
    settle(ui);
    assert!(ui.status_error.is_empty(),"{}",ui.status_error)
}

#[test]
fn close_waits_for_multiline_choice_before_checking_document_changes(){
    let mut ui=isolated("close-draft");
    let doc=ui.host.install(original()).unwrap();
    ui.install(doc,true);
    let draft="字幕草稿\r\n第二行";
    let revision=ui.rev();
    assert_eq!(ui.screen.doc["dirty"],false);
    command(&mut ui,"add_caption");
    ui.input(draft.into());
    ui.close_request();
    assert_eq!((ui.popup(),ui.input_kind(),ui.pop.input.as_str()),("input","set_caption",draft));
    assert!(ui.pop.toast.contains("确认文字")&&!ui.exit&&!ui.busy);
    assert_eq!(ui.rev(),revision);
    command(&mut ui,"ok");
    assert_eq!(ui.rev(),revision+1);
    assert_eq!(ui.screen.doc["dirty"],true);
    assert!(array(&ui.screen.doc["layers"]).iter().any(|l|l["kind"]=="caption"&&l["label"]==draft));

    ui.prefs["language"]=json!("en");
    for (kind,initial,edited) in [
        ("mark_text","Your text","Your text"),
        ("edit_mark","old","new\ntext"),
        ("set_caption",draft,"new cue"),
    ]{
        ui.test_entry(kind,initial,R(40.,20.,220.,100.),false);
        ui.input(edited.into());
        ui.close_request();
        assert_eq!((ui.popup(),ui.input_kind(),ui.pop.input.as_str()),("input",kind,edited));
        assert!(ui.pop.toast.contains("apply the text")&&!ui.exit&&!ui.busy);
        command(&mut ui,"cancel");
        assert_eq!(ui.rev(),revision+1);
    }
    ui.close_request();
    assert_eq!(ui.popup(),"unsaved");
    command(&mut ui,"cancel");
    command(&mut ui,"undo");
    assert_eq!(ui.screen.doc["dirty"],false);
    ui.close_request();
    assert!(ui.exit);
    ui.shutdown();
}

#[test]
fn autosave_debounces_caps_continuous_edits_and_backs_off_after_failure(){
    let start = Instant::now();
    let mut screen = Studio::default();
    let at = |seconds| start + Duration::from_secs(seconds);
    screen.schedule_autosave(start);
    screen.schedule_autosave(at(1));
    let pending = screen.autosave.unwrap();
    assert!(!pending.due(at(2), false));
    assert!(pending.due(at(3), false));
    for second in 2..=20 {
        screen.schedule_autosave(at(second));
        assert_eq!(screen.autosave.unwrap().due(at(second), false), second == 20);
    }
    let retry = Autosave::new(at(20));
    assert!(!retry.due(at(22), true));
    assert!(retry.due(at(40), true));
}

#[test]
fn actual_recovery_failure_after_two_seconds_retries_and_undo_retires_copy(){
    let mut ui=isolated("recovery-test");
    fs::create_dir_all(ui.host.profile()).unwrap();
    let capture=ui.host.recovery();
    let log=ui.host.profile().join("errors.log");
    let doc=ui.host.install(original()).unwrap();
    // An overdue retry belongs to the previous session only.
    ui.screen.autosave=Some(Autosave::new(Instant::now()-Autosave::LIMIT));
    ui.screen.autosave_failed=true;
    ui.install(doc,true);
    assert_eq!(ui.screen.right.page,"inset");
    assert!(ui.screen.autosave.is_none()&&!ui.screen.autosave_failed&&ui.screen.timeline.selection.is_empty());
    ui.screen.clock=1.;
    command(&mut ui,"split");
    let revision=ui.rev();
    assert_eq!(ui.screen.doc["dirty"],true);
    assert!(ui.screen.autosave.is_some());
    ui.tick();
    assert!(ui.screen.autosave.is_some()&&!capture.exists());
    // Temporary empty directory at the recovery filename rejects the actual
    // transaction, including when the test process runs elevated.
    fs::create_dir(&capture).unwrap();
    let due=|ui:&mut Ui,failed:bool|{
        let delay=if ui.screen.autosave_failed{Autosave::LIMIT}else{Duration::from_secs(2)};
        ui.screen.autosave=Some(Autosave::new(Instant::now()-delay));
        ui.tick();
        assert!(ui.screen.autosave.is_none());
        let until=Instant::now()+Duration::from_secs(6);
        while ui.screen.autosave_failed!=failed{
            let answer=ui.jobs.rx.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap();
            ui.finish(answer);
        }
        assert_eq!(ui.rev(),revision);
    };
    due(&mut ui,true);
    assert!(ui.screen.autosave.is_some()&&log.metadata().unwrap().len()>0);
    let canvas=Raster::new(920,50);
    let warning=canvas.frame(1.,false,false,|b|ui.window_buttons(b));
    assert!(warning.count(R(180.,0.,552.,40.),|p|((p>>16)&255)>128&&(p&255)<140)>30);
    fs::remove_dir(&capture).unwrap();
    due(&mut ui,false);
    assert_eq!(crate::store::load(&capture).unwrap().timeline.clips().len(),5);
    // A UI refresh with the same dirty revision must not write it a second time.
    ui.install(ui.screen.doc.clone(),false);
    assert!(ui.screen.autosave.is_none());
    command(&mut ui,"undo");
    assert_eq!(ui.screen.doc["dirty"],false);
    assert!(!capture.exists()&&ui.screen.autosave.is_none());
    command(&mut ui,"redo");
    assert_eq!(ui.screen.doc["dirty"],true);
    ui.close_request();
    assert_eq!(ui.popup(),"unsaved");
    ui.key(27);
    assert!(ui.popup().is_empty()&&!ui.exit);
    ui.busy=true;ui.close_request();assert!(!ui.exit);
    ui.busy=false;
    crate::documents::auto_save(&ui.host,ui.rev()).unwrap();
    ui.close_request();command(&mut ui,"discard");
    assert!(ui.exit&&!capture.exists());
    ui.shutdown();
}

#[test]
fn import_initial_state_bad_media_invalid_document_and_failed_save_leave_session_intact(){
    let mut ui=isolated("switching");
    fs::create_dir_all(ui.host.profile()).unwrap();
    let dir=ui.host.profile().with_extension("samples");
    fs::create_dir_all(&dir).unwrap();
    let source=dir.join("普通导入.MP4");
    fs::hard_link(original().with_extension("mp4"),&source).unwrap();
    ui.file(source.to_string_lossy().into_owned());settle(&mut ui);
    assert!(ui.status_error.is_empty(),"{}",ui.status_error);
    assert!(ui.editing()&&ui.time()==0.&&ui.screen.timeline.selection.is_empty());
    assert_eq!(ui.screen.right.page,"scene");
    assert!(ui.screen.doc["dirty"]==true&&ui.screen.doc["writable"]==false);
    let current=ui.rev();
    let corrupt=dir.join("bad.recorduo");fs::write(&corrupt,b"{").unwrap();
    ui.file(corrupt.to_string_lossy().into_owned());
    assert_eq!(ui.popup(),"unsaved");
    ui.key(27);assert_eq!(ui.rev(),current);
    ui.file(corrupt.to_string_lossy().into_owned());
    ui.run_action("discard",Value::Null);settle(&mut ui);
    assert!(!ui.status_error.is_empty());
    assert_eq!(ui.rev(),current);
    assert_eq!(ui.document_file(),"普通导入.MP4");
    assert_eq!(ui.popup(),"document_error");
    assert_eq!(ui.pop.form["value"],ui.status_error);
    assert!(fs::read_to_string(ui.host.profile().join("errors.log")).unwrap().contains("[open_given]"));
    ui.key(27);
    assert_eq!(ui.screen.doc["dirty"],true);
    ui.status_error.clear();
    let dest=dir.join("back.recorduo");
    crate::store::save(ui.host.editor.lock().unwrap().as_ref().unwrap().history.current(),&dest,false).unwrap();
    let prev=fs::read(&dest).unwrap();
    let before=ui.host.install(dest.clone()).unwrap();
    ui.install(before,true);
    assert_eq!(ui.screen.project_name,"back");
    assert_eq!(ui.screen.doc["dirty"],false);
    ui.screen.clock=1.;
    command(&mut ui,"split");
    let locked=fs::OpenOptions::new().read(true).share_mode(1).open(&dest).unwrap();
    ui.run_action("save",Value::Null);
    settle(&mut ui);
    assert_eq!(fs::read(&dest).unwrap(),prev);
    assert!(ui.screen.doc["dirty"]==true&&!ui.status_error.is_empty());
    assert_eq!(ui.popup(),"document_error");
    ui.run_action("ok",Value::Null);
    assert!(ui.popup().is_empty());
    drop(locked);ui.status_error.clear();
    command(&mut ui,"save");
    assert_ne!(fs::read(&dest).unwrap(),prev);
    assert_eq!(ui.screen.doc["dirty"],false);
    assert_eq!(ui.host.prefs().unwrap().recent[0],dest.to_string_lossy());
    ui.shutdown();
}

#[test]
fn changing_settings_preserves_play_recovery_and_review_but_rewinds_audition(){
    let mut ui=isolated("prefs-state");
    let doc=ui.host.install(original()).unwrap();
    ui.install(doc,true);
    let start=Autosave::new(Instant::now());
    ui.screen.autosave=Some(start);
    ui.screen.review=json!({"test":1});
    ui.screen.clock=4.;ui.screen.playing=true;
    let revision=ui.rev();
    for (name,value) in [("theme",json!("system")),("language",json!("en")),("scale",json!(135))]{
        ui.run_action(&format!("pref:{name}"),value);
        assert!(ui.playing());
        assert_eq!(ui.screen.clock,4.);
        assert_eq!(ui.screen.review["test"],1);
        assert_eq!(ui.screen.autosave,Some(start));
    }
    assert!(ui.en()&&ui.light()==crate::shell::light());
    assert_eq!(ui.scale(),1.35);
    ui.screen.audition_origin=Some(1.);
    ui.run_action("pref:theme",json!("dark"));
    assert_eq!(ui.rev(),revision);
    assert!(!ui.playing()&&ui.screen.audition_origin.is_none());
    assert_eq!(ui.time(),1.);
    ui.busy=true;
    ui.run_action("settings",json!(null));
    assert!(ui.popup().is_empty());
    ui.busy=false;ui.shutdown();
}

#[test]
fn project_with_pointer_and_without_camera_opens_cursor_and_resets_all_editor_state(){
    let mut ui=isolated("legacy");
    let dir=ui.host.profile().with_extension("older");
    fs::create_dir_all(&dir).unwrap();
    let mut doc=crate::store::load(&original()).unwrap().to_document();
    doc.as_object_mut().unwrap().remove("Webcam");
    let old=mio_core::model::Model::parse(doc).unwrap();
    let older=dir.join("legacy.recorduo");
    crate::store::save(&old,&older,false).unwrap();
    let previous=ui.host.install(original()).unwrap();
    ui.install(previous,true);
    ui.screen.timeline.selection=vec![(1,0)];
    ui.screen.timeline.range=[Some(0.25),Some(1.)];
    ui.screen.timeline.zoom=7.;
    ui.screen.clock=2.;
    let next=ui.host.install(older).unwrap();
    assert_eq!(next["initial"],"cursor");
    ui.install(next,true);
    assert_eq!(ui.time(),0.);
    assert_eq!(ui.screen.right.page,"cursor");
    assert!(ui.screen.timeline.selection.is_empty());
    assert_eq!(ui.screen.timeline.range,[None,None]);
    assert_eq!(ui.screen.timeline.zoom,1.);
    assert_eq!(ui.screen.doc["dirty"],false);
    ui.shutdown();
}

#[test]
fn document_errors_and_shortcut_tips_are_bilingual_modal_and_keep_diagnostic_details(){
    let mut ui=isolated("error-dialog");
    let s=Raster::new(912,520);
    ui.effects=false;
    ui.resize(912,520,1.);
    for en in [false,true]{
        ui.prefs["language"]=json!(if en{"en"}else{"zh"});
        ui.document_error("仅支持本地素材");
        assert_eq!(ui.pop.form["title"],if en{"Could not finish"}else{"操作未完成"});
        assert_eq!(ui.pop.form["value"],if en{"Only local media files are supported."}else{"仅支持本地素材"});
        assert_eq!(ui.pt.focus,"ok");
        s.draw(&mut ui,|u,b|u.overlays(b));
        let pixels=s.pixels();
        assert!(ui.hits.iter().any(|h|h.id=="ok"));
        assert!(!ui.hits.iter().any(|h|h.id=="cancel"));
        assert!(pixels.count(R(256.,164.,390.,30.),|p|p&255>80)>25);
        ui.key(13);
        assert!(ui.popup().is_empty());
        let value="decoder | stream 2\n可重试\n".repeat(8);
        ui.document_error(&value);
        assert_eq!(ui.pop.form["value"],value);
        s.draw(&mut ui,|u,b|u.overlays(b));
        ui.run_action("path_next",Value::Null);
        assert_eq!(ui.pop.page,1);
        ui.key(27);
        assert!(ui.popup().is_empty());
        s.draw(&mut ui,|u,b|u.toolbar(b,false));
        let open=ui.hits.iter().find(|h|h.id=="open").unwrap();
        assert!(open.tip.contains(if en{"Open"}else{"打开"}));
    }
    ui.shutdown();
}
