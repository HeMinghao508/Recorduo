//! Drive just this generated process's common dialog on its private desktop.
//! Leave the input desktop, personal recordings and shell history alone.
use super::*;
use std::{path::Path,fs};
use windows::{
    Win32::{Foundation::{ERROR_CANCELLED, HWND as Window},
        UI::Shell::{FOS_DONTADDTORECENT,FOS_STRICTFILETYPES,IFileDialog,IShellItem,
            SHCreateItemFromParsingName,SIGDN_FILESYSPATH}},
    core::{HSTRING,Result},
};
#[derive(Default)]
struct Check{
    owner:isize, expected:String, file:Option<String>, folder:PathBuf,
    saving:bool,submitted:bool, expired:bool, disabled:bool, count:u32,
    dialog:Option<IFileDialog>,
}
thread_local!{
    static NEXT:RefCell<Option<Check>>=const{RefCell::new(None)};
}
pub(crate) fn picker_armed()->bool{
    NEXT.with_borrow(|v|v.is_some())&&std::env::var_os("MIO_PRIVATE_DESKTOP_CHECK").is_some()
}
pub(crate) struct Guard(usize);
impl Drop for Guard{
    fn drop(&mut self){
        unsafe{KillTimer(null_mut(),self.0);}
        NEXT.with_borrow_mut(|v|if let Some(v)=v{v.dialog=None});
    }
}

unsafe extern "system" fn tick(_:HWND,_:u32,timer:usize,_:u32){
    let Some((owner,expected,dialog,accept,ticks,sent))=NEXT.with_borrow_mut(|data|{
        let d=data.as_mut()?;
        d.count+=1;
        Some((d.owner,d.expected.clone(),d.dialog.clone()?,d.file.is_some(),d.count,d.submitted))
    })else{return};
    unsafe{
        if ticks>140{
            KillTimer(null_mut(),timer);
            NEXT.with_borrow_mut(|d|if let Some(d)=d{d.expired=true});
            let _=dialog.Close(ERROR_CANCELLED.to_hresult());
            return
        }
        if sent||ticks<3{return}
        let hwnd=GetActiveWindow();
        if hwnd.is_null()||GetWindow(hwnd,GW_OWNER)as isize!=owner{return}
        let mut pid=0;
        GetWindowThreadProcessId(hwnd,&mut pid);
        if pid!=std::process::id(){return}
        let mut title=[0;256];
        let n=GetWindowTextW(hwnd,title.as_mut_ptr(),256);
        if String::from_utf16_lossy(&title[..n as usize])!=expected{return}
        let folder=dialog.GetFolder().and_then(|s|s.GetDisplayName(SIGDN_FILESYSPATH)).map(crate::picker::path_from_shell);
        if !NEXT.with_borrow(|d|d.as_ref().is_some_and(|d|folder.as_ref().is_ok_and(|p|*p==d.folder))){return}
        let disabled=IsWindowEnabled(owner as _)==0;
        let ok=PostMessageW(hwnd,WM_COMMAND,if accept{IDOK}else{IDCANCEL}as _,0)!=0;
        NEXT.with_borrow_mut(|d|if let Some(d)=d{d.disabled=disabled;d.submitted=ok});
    }
}

pub(crate) fn arm_prompt(dialog:&IFileDialog,owner:Window,title:&str,name:Option<&str>,folder:Option<&Path>)->Result<Guard>{
    NEXT.with_borrow_mut(|data|unsafe{
        let d=data.as_mut().unwrap();
        assert_eq!(d.owner,owner.0 as isize);
        assert_eq!(d.saving,name.is_some());
        d.expected=title.into();
        let options=dialog.GetOptions()?;
        assert!(options.contains(FOS_DONTADDTORECENT));
        if let Some(name)=name{
            assert!(options.contains(FOS_STRICTFILETYPES));
            assert_eq!(crate::picker::path_from_shell(dialog.GetFileName()?),Path::new(name));
        }
        if let Some(folder)=folder{assert_eq!(folder,d.folder);}
        let item:IShellItem=SHCreateItemFromParsingName(&HSTRING::from(d.folder.as_os_str()),None)?;
        dialog.SetFolder(&item)?;
        if let Some(file)=&d.file{
            assert!(Path::new(file).file_name().is_some_and(|s|s==file.as_str()));
            dialog.SetFileName(&HSTRING::from(file.as_str()))?;
        }
        d.dialog=Some(dialog.clone());
        let timer=SetTimer(null_mut(),0,50,Some(tick));
        assert_ne!(timer,0);
        Ok(Guard(timer))
    })
}

pub(crate) fn choose<T>(owner:HWND,folder:&Path,saving:bool,file:Option<&str>,run:impl FnOnce()->T)->T{
    let next=Check{owner:owner as _,file:file.map(str::to_owned),folder:folder.to_owned(),saving,..Default::default()};
    assert!(NEXT.replace(Some(next)).is_none());
    let result=run();
    let actual=NEXT.take().unwrap();
    eprintln!("native picker {} submitted={} disabled={} timeout={}",actual.expected,actual.submitted,actual.disabled,actual.expired);
    assert!(actual.submitted&&actual.disabled&&!actual.expired);
    assert_ne!(unsafe{IsWindowEnabled(owner)},0);
    result
}

#[test]
#[ignore="Private desktop and generated local paths. No personal files or real user input."]
fn private_owned_open_and_save_extensions_cancellation_and_parent_modality(){
    private_desktop(||isolated_window(|owner,ui|{
        let h=&ui.host;
        let directory=h.profile().join("FilePrompt");
        fs::create_dir_all(&directory).unwrap();
        let candidate="生成素材.mp4";
        fs::write(directory.join(candidate),b"filter fixture").unwrap();
        let dir=directory.as_path();
        let open=||h.choose("打开 | Open",&[("Video",crate::documents::FORMATS)],None,Some(dir)).unwrap();
        assert!(choose(owner,dir,false,None,open).is_none());
        assert_eq!(choose(owner,dir,false,Some(candidate),open),Some(dir.join(candidate)));
        for ext in ["recorduo","srt","vtt","mp4","gif"]{
            let suggested=format!("合成.{ext}");
            let save=||h.choose("另存为 | Save as",&[(ext,&[ext])],Some(&suggested),Some(dir)).unwrap();
            let path=choose(owner,dir,true,Some("输出文件"),save).unwrap();
            assert_eq!(path,dir.join(format!("输出文件.{ext}")));
            assert!(!path.exists());
        }
        assert!(choose(owner,dir,true,None,||
            h.choose("保存工程 | Save project",&[("Recorduo",&["recorduo"])],Some("未保存.recorduo"),Some(dir))
                .unwrap()).is_none());
    }))
}

#[test]
#[ignore="Generated input, bundled Tour, only dialogs belonging to this private desktop"]
fn private_real_tour_save_recovery_audio_and_subtitle_file_dialog_transactions(){
    use crate::{documents::*,captions,inspector::mix::import_music};
    use std::os::windows::process::CommandExt;
    private_desktop(||isolated_window(|owner,ui|{
        let h=&ui.host;
        let documents=PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap());
        let path=documents.join("素材");
        fs::create_dir(&path).unwrap();
        fs::create_dir_all(h.profile()).unwrap();
        let dir=path.as_path();
        let original=h.home.join("Tour/示例工程.recorduo");
        let source=dir.join("样本.mp4");
        fs::hard_link(original.with_extension("mp4"),&source).unwrap();
        let untouched=fs::read(&original).unwrap();
        let ffmpeg=h.home.join("ffmpeg/ffmpeg.exe");
        let status=std::process::Command::new(ffmpeg)
            .current_dir(h.home.join("ffmpeg")).env_remove("FFREPORT").creation_flags(0x08000000)
            .args(["-v","error","-n","-nostdin","-f","lavfi","-i","sine=frequency=600:sample_rate=48000:duration=1",
                "-map","0:a","-c:a","aac"]).arg(dir.join("audio.mp4"))
            .args(["-map","0:a","-c:a","pcm_s16le"]).arg(dir.join("audio.wav")).status().unwrap();
        assert!(status.success());
        let tour=crate::open_demo(h).unwrap();
        let rev=tour["revision"].as_u64().unwrap();
        assert_eq!(tour["dirty"],false);
        assert_eq!(tour["writable"],false);
        assert_eq!(tour["initial"],"inset");
        assert!(choose(owner,dir,false,None,||crate::open_file(h,None)).unwrap().is_none());
        let audio_only=choose(owner,dir,false,Some("audio.mp4"),||crate::open_file(h,None));
        assert!(audio_only.is_err());
        assert!(open_given(h,PathBuf::from(r"\\unreachable.invalid\share\rejected.mp4"),None).is_err());
        assert_eq!(h.editor.lock().unwrap().as_ref().unwrap().revision,rev);
        let copy=choose(owner,&documents,true,Some("副本"),||save_document(h,false,rev)).unwrap().unwrap();
        assert_eq!(copy["fileName"],"副本.recorduo");
        assert_eq!(fs::read(&original).unwrap(),untouched);
        let imported=choose(owner,dir,false,Some("样本.mp4"),||crate::open_file(h,None)).unwrap().unwrap();
        let rev=imported["revision"].as_u64().unwrap();
        assert_eq!(imported["initial"],"scene");
        assert_eq!(imported["dirty"],true);
        auto_save(h,rev).unwrap();
        let saved_recovery=fs::read(h.recovery()).unwrap();
        let recovery=h.install(h.recovery()).unwrap();
        let rev=recovery["revision"].as_u64().unwrap();
        assert_eq!(recovery["writable"],false);
        assert_eq!(recovery["dirty"],true);
        assert_eq!(recovery["initial"],"scene");
        assert!(choose(owner,dir,true,None,||save_document(h,false,rev)).unwrap().is_none());
        assert_eq!(fs::read(h.recovery()).unwrap(),saved_recovery);
        assert!(h.editor.lock().unwrap().as_ref().unwrap().dirty());
        let music=choose(owner,dir,false,Some("audio.wav"),||import_music(h,rev,0.25)).unwrap().unwrap();
        assert_eq!(h.editor.lock().unwrap().as_ref().unwrap().history.current().music.len(),1);
        assert!(music["revision"].as_u64().unwrap()>rev);
        fs::write(dir.join("cue.srt"),"1\r\n00:00:00,250 --> 00:00:01,500\r\n字幕测试\r\n").unwrap();
        let caption=choose(owner,dir,false,Some("cue.srt"),||captions::import_subtitles(h)).unwrap().unwrap();
        let rev=caption["revision"].as_u64().unwrap();
        for (ext,vtt) in [("srt",false),("vtt",true)]{
            assert!(choose(owner,dir,true,Some("字幕"),||captions::export_subtitles(h,vtt)).unwrap());
            let text=fs::read_to_string(dir.join(format!("字幕.{ext}"))).unwrap();
            assert!(text.contains("字幕测试"));
            assert_eq!(text.starts_with("WEBVTT"),vtt);
        }
        let saved=choose(owner,dir,true,Some("恢复另存"),||save_document(h,false,rev)).unwrap().unwrap();
        assert_eq!(saved["fileName"],"恢复另存.recorduo");
        assert!(!h.recovery().exists());
        let reopened=h.install(dir.join("恢复另存.recorduo")).unwrap();
        assert_eq!(reopened["dirty"],false);
        let e=h.editor.lock().unwrap();
        let model=e.as_ref().unwrap().history.current();
        assert_eq!((model.music.len(),model.visual[1].len()),(1,1));
    }))
}

#[test]
#[ignore="Only generated asset paths and owned prompts on an isolated desktop"]
fn private_file_dialog_cursor_stage_and_camera_asset_commands(){
    use crate::inspector::{scene::inspect_look,library::cursor_tool};
    use mio_pointer::{CursorAsset,PointerTrack,PointerSample};
    use serde_json::Value;
    private_desktop(||isolated_window(|owner,ui|{
        let h=&ui.host;
        let dir=h.profile();
        fs::create_dir_all(&dir).unwrap();
        let mut png=vec![];
        let mut encoder=png::Encoder::new(&mut png,32,24);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&[180,64,120,255].repeat(32*24)).unwrap();
        fs::write(dir.join("图像.png"),&png).unwrap();
        fs::hard_link(h.home.join("Tour/示例工程.mp4"),dir.join("片段.mp4")).unwrap();
        let doc=crate::open_demo(h).unwrap();
        let mut revision=doc["revision"].as_u64().unwrap();
        let mut track=PointerTrack::default();
        track.samples.push(PointerSample{shape:"custom".into(),asset:0,..Default::default()});
        track.assets.push(CursorAsset{width:32,height:24,hot_x:4,hot_y:6,png});
        h.editor.lock().unwrap().as_mut().unwrap().automatic.full=Arc::new(track);
        let icon=choose(owner,&dir,false,Some("图像.png"),||cursor_tool(h,revision,0,true)).unwrap().unwrap();
        assert_eq!((icon.width,icon.height,icon.hot_x,icon.hot_y),(32,24,4,6));
        for (page,op,asset)in [("scene","Import","图像.png"),("inset","Image","图像.png"),("inset","Video","片段.mp4")]{
            let r=choose(owner,&dir,false,Some(asset),||
                inspect_look(h,revision,page.into(),0,op.into(),Value::Null,0.)).unwrap();
            let next=r["revision"].as_u64().unwrap();
            assert!(next>revision,"{page} {op}");
            revision=next;
        }
        assert_eq!(h.editor.lock().unwrap().as_ref().unwrap().revision,revision);
    }))
}
