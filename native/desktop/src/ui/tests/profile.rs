//! No device discovery or shell integration. Use the test profile even in
//! the second process. Smoke mode suppresses normal automatic preference writes.
use super::*;
use crate::{Host, launch::{Launch,Session}, store};
use std::{fs,os::windows::process::CommandExt,path::{Path,PathBuf},process::Command,sync::Arc};

fn directory()->PathBuf{
    PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("profile-cases")
}
fn start(root:&Path)->Ui{
    let host=Arc::new(Host{smoke:true,home:root.to_owned(),data:Some(root.join("UserData")),..Default::default()});
    Ui::new(host).unwrap()
}
fn verify_overrides(ui:&mut Ui){
    assert_eq!(ui.prefs["keys"],json!({"play":"F6","add_zoom":"","tool:arrow":"Ctrl+F7"}));
    assert_eq!(ui.shortcut("play"),"F6");
    assert_eq!(ui.shortcut("next"),"Right");
    assert_eq!(ui.shortcut("add_zoom"),"");
    assert_eq!(ui.shortcut_tip("播放|Play","play"),"Play   F6");
    assert_eq!(ui.shortcut_tip("镜头|Camera","add_zoom"),"Camera");
    ui.run_action("add",Value::Null);
    let item=|key:&str|ui.pop.menu.iter().find(|q|q.1==key).unwrap().0.clone();
    assert_eq!(item("add_zoom"),"Camera");
    assert!(item("tool:arrow").ends_with("\tCtrl+F7"));
    ui.cancel();
}
#[test]
fn portable_windows_share_shortcuts_but_have_distinct_slots(){
    const CHILD:&str="MIO_TEST_READ_STORED_BINDINGS";
    let root=directory();
    let load=||Launch::resolve(&root,&["--portable".into()],None).unwrap();
    if std::env::var_os(CHILD).is_some(){
        let l=load();
        assert!(Session::enter(&l.id).unwrap().is_none());
        let (slot, _window)=Session::window(&l.id,false).unwrap().unwrap();
        assert_eq!(slot,1);
        assert!(Session::window(&l.id,true).unwrap().is_none());
        let mut ui=start(&root);
        ui.prefs=store::ui_settings(&l.profile);
        verify_overrides(&mut ui);
        ui.shutdown();
        return
    }
    let l=load();
    l.prepare().unwrap();
    assert!(l.videos.is_none()&&!l.smoke);
    let (slot,locked)=Session::window(&l.id,false).unwrap().unwrap();
    assert_eq!(slot,0);
    let previous=l.id.replacen("com.recorduo.", "com.miostudio.", 1);
    assert_ne!(previous,l.id);
    assert!(Session::enter(&previous).unwrap().is_none());
    let other=Launch::resolve(&root.join("other"),&["--portable".into()],None).unwrap();
    let _separate=Session::enter(&other.id).unwrap().unwrap();
    assert_ne!(l.id,other.id);
    let mut ui=start(&root);
    ui.prefs=json!({"language":"en","theme":"light","scale":1.35});
    ui.run_action("keys_dialog",Value::Null);
    ui.pop.form=json!({"play":"F6","add_zoom":"","tool:arrow":"Ctrl+F7","next":"Right","unknown":"F12"});
    ui.run_action("ok",Value::Null);
    verify_overrides(&mut ui);
    ui.run_action("keys_dialog",Value::Null);
    ui.run_action("key_reset",Value::Null);
    ui.cancel();
    verify_overrides(&mut ui);
    store::remember_ui(&l.profile,&ui.prefs).unwrap();
    let out=Command::new(std::env::current_exe().unwrap())
        .args(["--exact","ui::tests::profile::portable_windows_share_shortcuts_but_have_distinct_slots","--test-threads=1"])
        .env(CHILD,"1").creation_flags(0x08000000).output().unwrap();
    let log=String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success()&&log.contains("1 passed"),"{log} {}",String::from_utf8_lossy(&out.stderr));
    let (slot,_second)=Session::window(&l.id,false).unwrap().unwrap();
    assert_eq!(slot,1);
    assert_eq!(Session::window(&l.id,false).unwrap().unwrap().0,2);
    ui.run_action("keys_dialog",Value::Null);
    ui.run_action("key_reset",Value::Null);
    ui.run_action("ok",Value::Null);
    assert_eq!(ui.prefs,json!({"language":"en","theme":"light","scale":1.35,"keys":{}}));
    assert_eq!(ui.shortcut("add_zoom"),"Z");
    ui.shutdown();
    drop(locked);
    assert!(Session::enter(&l.id).unwrap().is_some());
}
#[test]
fn installed_flag_switch_and_blocked_profile_are_isolated(){
    let home=directory().with_file_name("modes");
    fs::create_dir(&home).unwrap();
    let roaming=home.join("roaming");
    let installed=Launch::resolve(&home,&[],Some(roaming.clone().into())).unwrap();
    assert_eq!(installed.profile,roaming.join("Recorduo-Desktop"));
    let previous=roaming.join("MioStudio-Desktop");
    fs::create_dir_all(&previous).unwrap();
    let resolve=||Launch::resolve(&home,&[],Some(roaming.clone().into())).unwrap();
    assert_eq!(resolve().profile,previous);
    assert!(!installed.profile.exists());
    fs::create_dir(&installed.profile).unwrap();
    assert_eq!(resolve().profile,installed.profile);
    assert!(previous.is_dir());
    assert!(installed.videos.is_none());
    let video=home.join("input.MP4");
    fs::write(&video,b"test path only").unwrap();
    let switch=Launch::resolve(&home,&["--PORTABLE".into(),video.clone().into()],None).unwrap();
    assert_eq!(switch.incoming,Some(video));
    assert!(switch.videos.is_none());
    fs::write(home.join("portable.flag"),[]).unwrap();
    let package=Launch::resolve(&home,&[],None).unwrap();
    assert_eq!(package.id,switch.id);
    assert_eq!(package.videos,Some(home.join("UserData/Videos")));
    fs::write(&package.profile,b"preserve").unwrap();
    assert!(package.prepare().is_err());
    assert_eq!(fs::read(&package.profile).unwrap(),b"preserve");
    let smoke=Launch::resolve(&home,&["--smoke".into()],None).unwrap();
    assert!(smoke.smoke&&smoke.videos.is_none());
    assert_ne!(smoke.id,package.id);
    smoke.prepare().unwrap();
    assert_eq!(fs::read_dir(smoke.profile).unwrap().count(),0);
}
