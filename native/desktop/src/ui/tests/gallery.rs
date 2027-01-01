//! Generate a small, local review set from the actual native widgets.
//! No desktop, network, personal projects or device enumeration. The empty
//! preview shows exactly the transparent aperture of the chrome layer.
use super::{raster::*,*};
use std::{fs,path::PathBuf};

#[test]
#[ignore="Writes UI review frames to a new subdirectory of the isolated oracle"]
fn native_gallery_of_home_editor_and_compact_controls(){
    let mut ui=isolated("visual");
    ui.effects=false;
    let path=PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("gallery");
    fs::create_dir(&path).unwrap();
    eprintln!("Gallery {}",path.display());
    let output=|ui:&mut Ui,name:&str,w:u32,h:u32,light:bool,en:bool|{
        ui.prefs["language"]=json!(if en{"en"}else{"zh"});
        ui.prefs["theme"]=json!(if light{"light"}else{"dark"});
        ui.resize(w,h,1.);
        let r=Raster::new(w,h);
        // Drain the isolated project's own thumbnails and inspector work.
        let deadline=Instant::now()+Duration::from_secs(10);
        loop{
            r.draw(ui,|u,b|{u.draw(b.k,true);});
            let waiting=name=="Canvas"&&mio_scene::native::WALLPAPERS.iter().any(|(key,_,_)|!ui.images.contains_key(*key))
                ||name=="Editor"&&ui.screen.timeline.atlas.is_empty();
            let timeout=if waiting{deadline.saturating_duration_since(Instant::now())}else{Duration::from_millis(80)};
            if let Ok(a)=ui.jobs.rx.recv_timeout(timeout){
                ui.finish(a);
                while let Ok(a)=ui.jobs.rx.try_recv(){ui.finish(a)}
            }else{
                assert!(!waiting,"Missing media for {name}, {}",ui.status_error);
                break
            }
        }
        let pixels=r.ink_frame(1.,|ink|{ui.draw(ink,true);});
        let raw=unsafe{std::slice::from_raw_parts(pixels.data.as_ptr().cast::<u8>(),pixels.data.len()*4)};
        crate::verify::observe::save(&path.join(format!("{name}.png")),raw,w as _,h as _,w as usize*4).unwrap();
        assert!(ui.hits.iter().any(|h|h.id=="open"||h.id=="ok"||h.id=="cancel"||h.id=="preset_save"||h.id=="menu:0"));
    };
    ui.lobby.sources=vec![json!({"name":"Display 1  ·  2560 × 1600","source":{"kind":"display"}})];
    output(&mut ui,"Home",912,520,false,false);
    output(&mut ui,"HomeLight",840,480,true,true);
    ui.run_action("settings",Value::Null);
    output(&mut ui,"HomeSettings",840,480,true,true);
    ui.cancel();
    ui.run_action("feedback",Value::Null);
    output(&mut ui,"Feedback",840,480,true,true);
    ui.cancel();
    let doc=crate::open_demo(&ui.host).unwrap();
    ui.install(doc,true);
    for (page,name)in [("cursor","Editor"),("scene","Canvas"),("motion","Settings"),("inset","Webcam"),("mix","Audio"),("input","KeyDisplay"),("mark","Marks"),("caption","Captions")]{
        ui.show_panel(page,false);
        output(&mut ui,name,1470,936,false,false);
    }
    ui.show_panel("scene",false);
    output(&mut ui,"CanvasLight",1280,800,true,false);
    ui.show_panel("caption",false);
    output(&mut ui,"Small",860,574,true,true);
    ui.show_panel("caption",true);
    ui.show_panel("motion",false);
    ui.run_action("export",Value::Null);
    output(&mut ui,"Export",1280,720,false,false);
    output(&mut ui,"ExportLight",1280,720,true,false);
    ui.cancel();
    ui.run_action("keys_dialog",Value::Null);
    output(&mut ui,"Keys",1280,720,true,true);
    ui.cancel();
    ui.shutdown();
}
