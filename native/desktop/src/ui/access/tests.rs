use super::*;
use windows::core::{BSTR, Interface};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
fn item(id: &str, text: &str, kind: Kind, en: bool, r: R) -> Hit {
    Hit {
        id: id.to_string(),
        r,
        label: label(id, text, "", kind, en.into()),
        ..Default::default()
    }
}
fn name(f: &IRawElementProviderFragment) -> Result<String> {
    let v = unsafe {
        f.cast::<IRawElementProviderSimple>()?
            .GetPropertyValue(UIA_NamePropertyId)
    }?;
    Ok(BSTR::try_from(&v)?.to_string())
}
#[test]
fn uia_named_controls_preserve_focus_and_retire_stale_popup_nodes() -> Result<()> {
    unsafe {
        // A private, hidden HWND. No system input or other processes involved.
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE,
            windows_sys::w!("STATIC"),
            null_mut(),
            WS_POPUP,
            42,
            17,
            400,
            250,
            null_mut(),
            null_mut(),
            null_mut(),
            null_mut(),
        );
        assert!(!hwnd.is_null());
        struct Hidden(super::super::HWND);
        impl Drop for Hidden {
            fn drop(&mut self) {
                unsafe {
                    DestroyWindow(self.0);
                }
            }
        }
        let _window = Hidden(hwnd);
        let tree = Arc::new(Mutex::new(State {
            hwnd: hwnd as isize,
            ..Default::default()
        }));
        let mut items = [
            item("close", "×", Kind::Button, false, R(1., 3., 30., 25.)),
            item("", "不可用", Kind::Button, false, R(39., 3., 30., 25.)),
            item("toggle", "吸附|Snap", Kind::Switch, true, R(80., 3., 30., 25.)),
            item("scroll:menu", "", Kind::Button, true, R(120., 3., 20., 25.)),
        ];
        tree.lock().unwrap().update(&items, 1.25, Scope::Ready, "toggle");
        let root: IRawElementProviderFragment = Root(Node {
            tree: tree.clone(),
            token: 0,
        })
        .into();
        let nav: IRawElementProviderFragmentRoot = root.cast()?;
        let first = root.Navigate(NavigateDirection_FirstChild)?;
        assert_eq!(name(&first)?, "关闭");
        let next = first.Navigate(NavigateDirection_NextSibling)?;
        assert_eq!(name(&next)?, "Snap");
        assert_eq!(name(&nav.GetFocus()?)?, "Snap");
        assert_eq!(name(&next.Navigate(NavigateDirection_PreviousSibling)?)?, "关闭");
        let rect = next.BoundingRectangle()?;
        assert_eq!((rect.width, rect.height), (37.5, 31.25));
        assert_eq!(
            name(&nav.ElementProviderFromPoint(rect.left + 5., rect.top + 5.)?)?,
            "Snap"
        );
        let simple: IRawElementProviderSimple = next.cast()?;
        assert_eq!(
            i32::try_from(&simple.GetPropertyValue(UIA_ControlTypePropertyId)?)?,
            UIA_CheckBoxControlTypeId.0
        );
        assert!(bool::try_from(
            &simple.GetPropertyValue(UIA_HasKeyboardFocusPropertyId)?
        )?);
        SafeArrayDestroy(next.GetRuntimeId()?)?;
        next.SetFocus()?;
        let mut msg = MSG::default();
        assert_ne!(PeekMessageW(&mut msg, hwnd, FOCUS, FOCUS, PM_REMOVE), 0);
        assert_eq!(msg.wParam, tree.lock().unwrap().focus as usize);
        items.swap(0, 2);
        tree.lock().unwrap().update(&items, 2., Scope::Locked, "close");
        assert_eq!(next.BoundingRectangle()?.width, 60.);
        assert!(next.SetFocus().is_err());
        assert_eq!(name(&nav.GetFocus()?)?, "关闭");
        items[1].id = "preset_body".into();
        tree.lock().unwrap().update(&items, 1., Scope::Ready, "close");
        assert_eq!(name(&next).unwrap_err().code(), missing().code());
        tree.lock().unwrap().update(&items[..1], 1., Scope::Ready, "toggle");
        assert!(name(&next).is_err());
        assert_eq!(name(&nav.GetFocus()?)?, "Snap");
        *tree.lock().unwrap() = State::default();
        assert!(name(&first).is_err());
    }
    Ok(())
}

#[test]
fn system_automation_client_finds_child_on_private_hwnd() -> Result<()> {
    use std::time::{Duration, Instant};
    use windows::Win32::System::Com::*;
    unsafe extern "system" fn proc(hwnd: super::super::HWND, msg: u32, w: usize, l: isize) -> isize {
        match msg {
            WM_GETOBJECT if l as i32 == ROOT_ID => provide(hwnd, w, l),
            FOCUS => {
                let hit = item("play", "▶", Kind::Button, false, R(12., 8., 52., 28.));
                SESSION.with_borrow(|s| {
                    if let Some(s) = s
                        && let Ok(mut tree) = s.node.tree.lock()
                    {
                        tree.update(&[hit], 1., Scope::Ready, "play");
                    }
                });
                0
            }
            WM_DESTROY => {
                detach();
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
    }
    unsafe {
        let instance = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(null_mut());
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: windows_sys::w!("Recorduo.Test.Access"),
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&class), 0);
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE,
            class.lpszClassName,
            windows_sys::w!("Recorduo"),
            WS_POPUP,
            20,
            20,
            260,
            120,
            null_mut(),
            null_mut(),
            instance,
            null_mut(),
        );
        assert!(!hwnd.is_null());
        let handle = hwnd as isize;
        let client = std::thread::spawn(move || -> Result<String> {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            struct Com;
            impl Drop for Com {
                fn drop(&mut self) {
                    unsafe { CoUninitialize() }
                }
            }
            let _scope = Com;
            let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let view = api.RawViewWalker()?;
            let root = api.ElementFromHandle(HWND(handle as _))?;
            let start = Instant::now();
            loop {
                match view.GetFirstChildElement(&root) {
                    Ok(child) => return Ok(child.CurrentName()?.to_string()),
                    Err(e) if start.elapsed() > Duration::from_secs(3) => return Err(e),
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        });
        let mut msg = MSG::default();
        let start = Instant::now();
        while !client.is_finished() && start.elapsed() < Duration::from_secs(8) {
            while PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let connected = listening();
        DestroyWindow(hwnd);
        UnregisterClassW(class.lpszClassName, instance);
        assert!(!listening());
        assert!(client.is_finished() && connected, "Automation connection failed");
        assert_eq!(client.join().unwrap()?, "播放");
        Ok(())
    }
}

#[test]
fn uia_live_board_translates_names_and_validates_toggle_invoke_and_choice() -> Result<()> {
    use super::super::tests::raster::{Raster,isolated};
    use serde_json::json;
    let mut ui=isolated("uia");
    ui.effects=false;
    let screen=Raster::new(960,600);
    let h=unsafe{CreateWindowExW(WS_EX_NOACTIVATE,windows_sys::w!("STATIC"),null_mut(),WS_POPUP,
        20,20,960,600,null_mut(),null_mut(),null_mut(),std::ptr::null())};
    assert!(!h.is_null());
    struct Guard(super::super::HWND);
    impl Drop for Guard{
        fn drop(&mut self){detach();unsafe{DestroyWindow(self.0);}}
    }
    let _guard=Guard(h);
    let tree=Arc::new(Mutex::new(State{hwnd:h as isize,..Default::default()}));
    let node=Node{tree:tree.clone(),token:0};
    SESSION.replace(Some(Session{node:node.clone(),root:Root(node.clone()).into()}));
    let render=|ui:&mut Ui,en:bool|{
        screen.frame(1.,false,en,|b|{
            ui.home(b);
            b.btn(R(8.,540.,80.,28.),"","不可用|Unavailable",1);
            b.btn(R(100.,540.,60.,28.),"option:test:0","选项|Choice",2);
            b.slider(R(410.,540.,140.,32.),"slide:monitor",ui.screen.volume as f64,0.,1.,0.01);
            b.toggle(R(200.,540.,180.,28.),"export:captions","烧录字幕|Burn captions",ui.pop.form["captions"]==true);
            ui.hits=std::mem::take(&mut b.hits);
        });
        tree.lock().unwrap().update(&ui.hits,1.,Scope::current(ui),&ui.pt.focus);
        ui.dirty=false;
    };
    let find=|id:&str|{
        let token=tree.lock().unwrap().items.iter().find(|it|it.id==id).unwrap_or_else(||panic!("missing {id}")).token;
        node.fragment(Some(token)).unwrap()
    };
    let deliver=|ui:&mut Ui,mode:isize,active:bool|{
        let mut msg=MSG::default();
        assert_ne!(unsafe{PeekMessageW(&mut msg,h,FOCUS,FOCUS,PM_REMOVE)},0);
        assert_eq!(msg.lParam,mode);
        focus(ui,msg.wParam,active,mode)
    };
    ui.pop.form=json!({"captions":false});
    unsafe{
        for en in [false,true]{
            render(&mut ui,en);
            assert_eq!(name(&find("feedback"))?,if en{"About and feedback"}else{"关于与反馈"});
            assert_eq!(name(&find("settings"))?,if en{"Settings"}else{"设置"});
            assert_eq!(name(&find("keys"))?,if en{"Show all keys"}else{"显示所有按键"});
            assert_eq!(name(&find("option:test:0"))?,if en{"Choice"}else{"选项"});
            assert!(!tree.lock().unwrap().items.iter().any(|i|i.id.is_empty()));
            let choice:ISelectionItemProvider=find("option:test:0").cast::<IRawElementProviderSimple>()?
                .GetPatternProvider(UIA_SelectionItemPatternId)?.cast()?;
            assert!(choice.IsSelected()?.as_bool());
            assert!(choice.RemoveFromSelection().is_err());
            choice.Select()?;
            deliver(&mut ui,patterns::SELECT,true);
            assert!(!ui.busy);
        }
        let slider:IRangeValueProvider=find("slide:monitor").cast::<IRawElementProviderSimple>()?
            .GetPatternProvider(UIA_RangeValuePatternId)?.cast()?;
        assert_eq!((slider.Minimum()?,slider.Maximum()?,slider.SmallChange()?,slider.LargeChange()?),(0.,1.,0.01,0.10));
        assert!(slider.SetValue(f64::NAN).is_err()&&slider.SetValue(1.1).is_err());
        slider.SetValue(0.714)?;
        let mut msg=MSG::default();
        assert_ne!(PeekMessageW(&mut msg,h,SET_RANGE,SET_RANGE,PM_REMOVE),0);
        set_range(&mut ui,msg.wParam,true,msg.lParam);
        render(&mut ui,true);
        assert!((slider.Value()?-0.71).abs()<1e-6);
        ui.busy=true;render(&mut ui,true);
        assert!(slider.IsReadOnly()?.as_bool()&&slider.SetValue(0.5).is_err());
        ui.busy=false;render(&mut ui,true);
        let caption=find("export:captions").cast::<IRawElementProviderSimple>()?;
        let toggle:IToggleProvider=caption.GetPatternProvider(UIA_TogglePatternId)?.cast()?;
        assert_eq!(toggle.ToggleState()?,ToggleState_Off);
        toggle.Toggle()?;
        deliver(&mut ui,patterns::TOGGLE,false);
        assert_eq!(ui.pop.form["captions"],false);
        toggle.Toggle()?;
        deliver(&mut ui,patterns::TOGGLE,true);
        render(&mut ui,true);
        assert_eq!(toggle.ToggleState()?,ToggleState_On);
        let control=find("settings");
        let button:IInvokeProvider=control.cast::<IRawElementProviderSimple>()?.GetPatternProvider(UIA_InvokePatternId)?.cast()?;
        control.SetFocus()?;
        deliver(&mut ui,0,true);
        assert!(ui.pop.dialog.is_empty());
        assert_eq!(ui.pt.focus,"settings");
        render(&mut ui,true);
        button.Invoke()?;
        deliver(&mut ui,patterns::INVOKE,true);
        assert_eq!(ui.popup(),"appearance");
        let appearance=|ui:&mut Ui|{
            screen.draw(ui,|u,b|{u.home(b);u.overlays(b)});
            tree.lock().unwrap().update(&ui.hits,1.,Scope::current(ui),&ui.pt.focus);
            ui.dirty=false;
        };
        appearance(&mut ui);
        assert!(button.Invoke().is_err()&&toggle.Toggle().is_err()&&slider.SetValue(0.5).is_err());
        assert!(ui.hits.iter().any(|h|h.id=="keys_dialog"));
        let version=find("appearance_version");
        assert!(name(&version)?.contains(env!("CARGO_PKG_VERSION")));
        assert!(name(&version)?.contains("Windows")&&version.SetFocus().is_err());
        let language=|id:&str|->Result<ISelectionItemProvider>{
            find(id).cast::<IRawElementProviderSimple>()?.GetPatternProvider(UIA_SelectionItemPatternId)?.cast()
        };
        let drawer:IInvokeProvider=find("language_drawer").cast::<IRawElementProviderSimple>()?
            .GetPatternProvider(UIA_InvokePatternId)?.cast()?;
        assert!(!ui.hits.iter().any(|h|h.id.starts_with("appearance:language:")));
        drawer.Invoke()?;
        deliver(&mut ui,patterns::INVOKE,true);
        appearance(&mut ui);
        assert!(drawer.Invoke().is_err());
        assert!(!ui.hits.iter().any(|h|h.id=="keys_dialog"||h.id.starts_with("appearance:theme:")));
        assert_eq!(ui.hits.iter().filter(|h|h.checked).count(),1);
        assert!(language("appearance:language:zh")?.IsSelected()?.as_bool());
        let english=language("appearance:language:en")?;
        assert!(!english.IsSelected()?.as_bool());
        english.Select()?;
        deliver(&mut ui,patterns::SELECT,true);
        appearance(&mut ui);
        assert!(ui.language()=="en"&&ui.popup()=="appearance");
        assert_eq!(ui.pt.focus,"language_drawer");
        assert!(english.Select().is_err());
        ui.cancel();render(&mut ui,false);
        ui.run_action("feedback",json!(null));
        let status=|ui:&mut Ui,error:bool|->Result<_>{
            let text=if error{"复制失败，请重试"}else{"已复制"};
            ui.pop.form=json!({"status":text,"error":error});
            screen.frame(1.,false,false,|b|{
                ui.overlays(b);
                ui.hits=std::mem::take(&mut b.hits);
            });
            publish(ui);
            let node=find("feedback_status");
            assert_eq!(name(&node)?,text);
            assert!(node.SetFocus().is_err());
            let simple=node.cast::<IRawElementProviderSimple>()?;
            assert_eq!(i32::try_from(&simple.GetPropertyValue(UIA_LiveSettingPropertyId)?)?,1);
            assert_eq!(i32::try_from(&simple.GetPropertyValue(UIA_ControlTypePropertyId)?)?,UIA_TextControlTypeId.0);
            assert!(!bool::try_from(&simple.GetPropertyValue(UIA_IsKeyboardFocusablePropertyId)?)?);
            assert!(simple.GetPatternProvider(UIA_InvokePatternId).is_err());
            Ok(node)
        };
        let failed=status(&mut ui,true)?;
        let current=status(&mut ui,false)?;
        assert!(name(&failed).is_err());
        assert_eq!(name(&current)?,"已复制");
    }
    ui.shutdown();
    Ok(())
}

#[test]
fn uia_names_and_patterns_cover_native_home_editor_inspectors_and_dialogs(){
    use super::super::tests::raster::{Raster,isolated};
    use std::collections::BTreeSet;
    use serde_json::json;
    let mut ui=isolated("uia-pages");
    ui.effects=false;
    ui.w=1260.;ui.h=940.;
    let s=Raster::new(1260,940);
    let node=Node{tree:Arc::new(Mutex::new(State::default())),token:0};
    SESSION.replace(Some(Session{node:node.clone(),root:Root(node.clone()).into()}));
    let mut missing=BTreeSet::new();
    let mut seen=BTreeSet::new();
    let mut check=|ui:&mut Ui,page:&str|{
        for h in &ui.hits{
            if !focusable(h){continue}
            if let Some(l)=&h.label{
                assert!(!l.name.trim().is_empty(),"empty label {} {page}",h.id);
                assert!(!l.name.contains('|'),"{} {}",h.id,l.name);
                seen.insert((ui.en(),h.id.clone()));
            }else{
                missing.insert(h.id.clone());
            }
        }
    };
    for en in [true,false]{
        ui.prefs["language"]=json!(if en{"en"}else{"zh"});
        ui.prefs["theme"]=json!(if en{"light"}else{"dark"});
        ui.lobby.entries=vec![json!({"title":"项目 1","path":"fixture.recorduo","missing":true})];
        s.draw(&mut ui,|u,b|{u.home(b);u.window_buttons(b)});
        check(&mut ui,"home");
        for action in ["settings","keys_dialog","feedback"]{
            ui.run_action(action,json!(null));
            s.draw(&mut ui,|u,b|{u.home(b);u.overlays(b)});
            check(&mut ui,action);
            if action=="settings"{
                ui.run_action("language_drawer",json!(null));
                s.draw(&mut ui,|u,b|{u.home(b);u.overlays(b)});
                check(&mut ui,"language_drawer");
                ui.run_action("drawer_back",json!(null));
            }
            ui.cancel();
        }
        let doc=crate::open_demo(&ui.host).unwrap();
        ui.install(doc,true);
        for page in ["scene","input","cursor","inset","mix","motion","mark","caption","speech","video","zoom","presets"]{
            ui.show_panel(page,false);
            s.draw(&mut ui,|u,b|{u.editor(b,false);u.window_buttons(b);});
            check(&mut ui,page);
            if page=="cursor"{
                ui.run_action("panel:library",json!(null));
                s.draw(&mut ui,|u,b|{u.editor(b,false);u.overlays(b)});
                assert_eq!(ui.popup(),"cursor_library");
                check(&mut ui,"cursor_library");
                ui.cancel();
            }
        }
        ui.retire_presets(true);
        for action in ["export","keys_dialog"]{
            ui.run_action(action,json!(null));
            s.draw(&mut ui,|u,b|u.overlays(b));
            check(&mut ui,action);
            ui.cancel();
        }
        ui.screen=Default::default();
        crate::shelf::return_home(&ui.host).unwrap();
    }
    SESSION.take();
    ui.shutdown();
    eprintln!("UIA actions seen={} missing={missing:?}",seen.len());
    assert!(missing.is_empty(),"unnamed hits {missing:?}");
    for en in [true,false]{
        assert!(!seen.contains(&(en, "demo".to_owned())));
        for id in ["min","max","close","settings","language_drawer","drawer_back","appearance:language:zh","appearance:language:en","open","feedback","keys","panel:presets","export","play","slide:zoom_time","panel:caption","panel:motion","recent:0","stage","scrub"]{
            assert!(seen.contains(&(en,id.to_owned())),"missing sample {id} {en}")
        }
    }
}

#[test]
fn uia_speech_cancel_is_generation_scoped_and_export_status_is_readable() -> Result<()> {
    use super::super::tests::raster::{Raster,isolated};
    use serde_json::json;
    let mut ui=isolated("uia-media");
    ui.w=960.;ui.h=600.;ui.effects=false;
    let screen=Raster::new(960,600);
    let hwnd=unsafe{CreateWindowExW(WS_EX_NOACTIVATE,windows_sys::w!("STATIC"),null_mut(),WS_POPUP,
        20,20,960,600,null_mut(),null_mut(),null_mut(),std::ptr::null())};
    assert!(!hwnd.is_null());
    struct Guard(super::super::HWND);
    impl Drop for Guard{
        fn drop(&mut self){detach();unsafe{DestroyWindow(self.0);}}
    }
    let _guard=Guard(hwnd);
    let tree=Arc::new(Mutex::new(State{hwnd:hwnd as isize,..Default::default()}));
    let node=Node{tree:tree.clone(),token:0};
    SESSION.replace(Some(Session{node:node.clone(),root:Root(node.clone()).into()}));
    let render=|ui:&mut Ui|{
        screen.draw(ui,|ui,b|{
            if ui.pop.dialog.is_empty(){
                // Keep all controls in the snapshot to test the permission gate
                // independently of the panel hiding unrelated buttons.
                b.btn(R(0.,0.,100.,28.),"cancel_speech","Cancel",1);
                b.btn(R(0.,40.,100.,28.),"speech_model","Speech model",1);
                b.btn(R(0.,80.,100.,28.),"settings","Settings",1);
                b.slider(R(0.,120.,128.,32.),"slide:monitor",0.5,0.,1.,0.01);
            }else{ui.overlays(b)}
        });
        ui.dirty=false;
        publish(ui);
    };
    let find=|id:&str|->Result<IRawElementProviderFragment>{
        let token=tree.lock().unwrap().items.iter().find(|it|it.id==id).map(|it|it.token);
        node.fragment(token)
    };
    let simple=|id:&str|find(id)?.cast::<IRawElementProviderSimple>();
    let invoke=|id:&str|unsafe{simple(id)?.GetPatternProvider(UIA_InvokePatternId)?.cast::<IInvokeProvider>()};
    let deliver=|ui:&mut Ui|{
        let mut msg=MSG::default();
        assert_ne!(unsafe{PeekMessageW(&mut msg,hwnd,FOCUS,FOCUS,PM_REMOVE)},0);
        assert_eq!(msg.lParam,patterns::INVOKE);
        focus(ui,msg.wParam,true,msg.lParam);
    };
    let start=|ui:&mut Ui,generation:u64,op:&str|{
        ui.busy=!matches!(op,"download"|"verify");
        ui.screen.generation=generation;
        ui.screen.progress=json!({"generation":generation,"op":op,"progress":430});
        render(ui);
    };
    unsafe{
        start(&mut ui,1,"download");
        let old=invoke("cancel_speech")?;
        old.Invoke()?;
        start(&mut ui,2,"download");
        deliver(&mut ui);
        assert_ne!(ui.screen.progress["cancelling"],true);
        assert!(old.Invoke().is_err());
        for (index,op) in ["download","recognize","review","cut","duck","verify"].iter().enumerate(){
            let generation=3+index as u64;
            start(&mut ui,generation,op);
            ui.host.speech.queue(generation);
            assert!(bool::try_from(&simple("cancel_speech")?.GetPropertyValue(UIA_IsEnabledPropertyId)?)?);
            let background=matches!(*op,"download"|"verify");
            assert_eq!(bool::try_from(&simple("settings")?.GetPropertyValue(UIA_IsEnabledPropertyId)?)?,background);
            let slider:IRangeValueProvider=simple("slide:monitor")?.GetPatternProvider(UIA_RangeValuePatternId)?.cast()?;
            assert_eq!(slider.IsReadOnly()?.as_bool(),!background);
            if !background{
                assert!(find("settings")?.SetFocus().is_err()&&invoke("settings")?.Invoke().is_err());
                assert!(slider.SetValue(0.7).is_err());
            }
            assert!(invoke("speech_model")?.Invoke().is_err());
            invoke("cancel_speech")?.Invoke()?;
            deliver(&mut ui);
            assert_eq!(ui.screen.progress["cancelling"],true);
            render(&mut ui);
            assert!(invoke("cancel_speech")?.Invoke().is_err());
            assert_eq!(crate::speech::speech_run(&ui.host,op.to_string(),generation,0,0.).unwrap_err(),"语音任务已取消");
        }
        ui.busy=false;
        ui.screen.progress=json!(null);
        ui.prefs["language"]=json!("en");
        ui.screen.doc=json!({"aspect":16.0/9.0,"duration":16.48});
        ui.dialog("export",json!({"shortEdge":1080,"format":"mp4","fps":30,"quality":"standard","hardware":true}));
        render(&mut ui);
        assert!(name(&find("export_summary")?)?.contains("1080"));
        assert!(simple("export_summary")?.GetPatternProvider(UIA_InvokePatternId).is_err());
        ui.dialog("progress",json!({}));
        ui.screen.exporting=json!({"state":"running","progress":0.375});
        render(&mut ui);
        let status=find("export_status")?;
        assert_eq!(name(&status)?,"Exporting 38%");
        assert_eq!(i32::try_from(&simple("export_status")?.GetPropertyValue(UIA_LiveSettingPropertyId)?)?,1);
        assert!(status.SetFocus().is_err()&&invoke("export_status").is_err());
        ui.pop.form["cancelling"]=json!(true);
        render(&mut ui);
        assert!(name(&status).is_err()&&find("ok").is_err());
        assert_eq!(name(&find("export_status")?)?,"Cancelling…");
        for (state,field,title,detail) in [("error","error","Export failed","codec | inaccessible"),("done","path","Export complete","测试 视频.mp4")] {
            ui.screen.exporting=json!({"state":state});
            ui.screen.exporting[field]=json!(detail);
            render(&mut ui);
            assert_eq!(name(&find("export_status")?)?,title);
            assert_eq!(name(&find("export_detail")?)?,detail);
            assert!(find("export_detail")?.SetFocus().is_err());
        }
    }
    ui.shutdown();
    Ok(())
}

