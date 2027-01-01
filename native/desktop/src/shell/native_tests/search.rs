use super::*;
use windows_sys::Win32::UI::Controls::{EM_CANUNDO, EM_EMPTYUNDOBUFFER, EM_POSFROMCHAR};

#[test]
#[ignore = "Dedicated child process, non-interactive private window station and desktop only"]
fn private_station_contact_copy_and_search_paste_limit_undo() {
    crate::feedback::private_clipboard::private_station(|station| {
        isolated_window(|owner, ui| unsafe {
            let mut entry = Entry {
                handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0,
            };
            let prefix = "搜".repeat(95);
            for (id, _, expected) in crate::feedback::CONTACTS {
                for truncate in [false, true] {
                    let initial = if truncate { format!("{prefix}旧词") } else { "旧词".to_owned() };
                    ui.test_entry("search_text", &initial, R(40., 30., 300., 21.), false);
                    entry.sync(ui);
                    let edit = entry.handle;
                    assert!(!edit.is_null());
                    assert_eq!(SendMessageW(edit, EM_GETLIMITTEXT, 0, 0), 100);
                    SendMessageW(edit, EM_SETSEL, if truncate { 95 } else { 0 }, -1);
                    SendMessageW(edit, EM_EMPTYUNDOBUFFER, 0, 0);
                    station.copy_and_paste(owner, edit, id, expected);
                    entry.save(ui);
                    let pasted = if truncate { format!("{prefix}{}", &expected[..5]) } else { expected.to_owned() };
                    assert_eq!(ui.field().unwrap().0, pasted);
                    assert_eq!(ui.input_kind(), "search_text");
                    assert_eq!(GetWindowTextLengthW(edit), pasted.encode_utf16().count() as i32);
                    assert_ne!(SendMessageW(edit, EM_CANUNDO, 0, 0), 0);
                    assert_ne!(SendMessageW(edit, WM_UNDO, 0, 0), 0);
                    entry.save(ui);
                    assert_eq!(ui.field().unwrap().0, initial);
                    ui.test_end_entry();
                    entry.sync(ui);
                    assert_eq!(IsWindow(edit), 0);
                }
            }
        })
    })
}

#[test]
#[ignore = "Private EDIT and generated composition messages only"]
fn private_empty_preedit_keeps_search_caption_and_annotation_keys() {
    use windows_sys::Win32::UI::Input::Ime::{IMN_CLOSECANDIDATE, IMN_OPENCANDIDATE};
    private_desktop(|| isolated_window(|_, ui| unsafe {
        let mut entry = Entry {
            handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0,
        };
        for kind in ["search_text", "set_caption", "edit_mark"] {
            ui.test_entry(kind, "原稿", R(40., 30., 300., 84.), false);
            entry.sync(ui);
            let h = entry.handle;
            assert!(!h.is_null());
            SendMessageW(h, WM_IME_STARTCOMPOSITION, 0, 0);
            assert!(entry.composing());
            for key in [9, 13, 27] {
                assert!(!entry.intercept_key(ui, key));
            }
            SendMessageW(h, EM_SETSEL, 0, -1);
            SendMessageW(h, EM_REPLACESEL, 1, wide("已选").as_ptr() as isize);
            entry.save(ui);
            assert_eq!(ui.field().unwrap().0, "原稿");
            queued_input();
            SendMessageW(h, WM_IME_ENDCOMPOSITION, 0, 0);
            assert!(!entry.composing());
            assert!(queued_input().iter().any(|&(m,w,l)| {
                m == WM_COMMAND && w >> 16 == 0x0300 && l == h as isize
            }));
            entry.save(ui);
            assert_eq!(ui.field().unwrap().0, "已选");
            // Exercise independent candidate lists without invoking a real IME.
            edit::ime_event(h, WM_IME_NOTIFY, IMN_OPENCANDIDATE as usize, 3);
            edit::ime_event(h, WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize, 1);
            assert!(entry.composing());
            assert!(!entry.intercept_key(ui, 27));
            edit::ime_event(h, WM_IME_NOTIFY, IMN_CLOSECANDIDATE as usize, 2);
            assert!(!entry.composing());
            ui.test_end_entry();
            entry.sync(ui);
            assert_eq!(IsWindow(h), 0);
        }
    }));
}

#[test]
#[ignore = "Private EDIT. Generated IME state transitions without changing any input settings."]
fn private_multiline_original_and_overlapping_ime_candidates_survive_both_close_orders() {
    use windows_sys::Win32::UI::Input::Ime::{IMN_CLOSECANDIDATE, IMN_OPENCANDIDATE};
    private_desktop(|| isolated_window(|_, ui| unsafe {
        let mut entry = Entry {
            handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0,
        };
        for (kind, end_first) in [("set_caption", true), ("edit_mark", false)] {
            let source = "中文🎬\n\n尾行\r";
            ui.test_entry(kind, source, R(40., 30., 300., 100.), false);
            entry.sync(ui);
            let h = entry.handle;
            assert!(!h.is_null());
            let native = "中文🎬\r\n\r\n尾行\r\n";
            assert_eq!(GetWindowTextLengthW(h), native.encode_utf16().count() as i32);
            entry.save(ui);
            assert_eq!(ui.field().unwrap().0, source);

            let notify = |code: u32, mask| edit::ime_event(h, WM_IME_NOTIFY, code as usize, mask);
            let start = || {
                edit::ime_event(h, WM_IME_STARTCOMPOSITION, 0, 0);
                notify(IMN_OPENCANDIDATE, 3);
            };
            let end = || edit::ime_event(h, WM_IME_ENDCOMPOSITION, 0, 0);
            start();
            SendMessageW(h, EM_SETSEL, 0, -1);
            SendMessageW(h, EM_REPLACESEL, 1, wide("已确认\r\n新行").as_ptr() as isize);
            queued_input();
            if end_first { end() }
            notify(IMN_CLOSECANDIDATE, 1);
            if !end_first { notify(IMN_CLOSECANDIDATE, 2) }
            assert!(entry.composing());
            for key in [9, 13, 27] {
                assert!(!entry.intercept_key(ui, key));
            }
            entry.save(ui);
            assert_eq!(ui.field().unwrap().0, source);
            assert!(queued_input().is_empty());
            if end_first { notify(IMN_CLOSECANDIDATE, 2) } else { end() }
            assert!(!entry.composing());
            assert_eq!(queued_input(), [(WM_COMMAND, 0x0300usize << 16, h as isize)]);
            entry.save(ui);
            assert_eq!(ui.field().unwrap().0, "已确认\r\n新行");

            // An interrupted IME may never emit the final list-close message.
            // Inject only the internal lifecycle notification, never switch layouts.
            for msg in [WM_IME_SETCONTEXT, WM_IME_COMPOSITION, WM_INPUTLANGCHANGE, WM_KILLFOCUS, WM_NCDESTROY] {
                start();
                end();
                assert!(entry.composing());
                edit::ime_event(h, msg, 0, 0);
                assert!(!entry.composing());
                queued_input();
            }
            start();
            end();
            SetFocus(ui.hwnd());
            assert_eq!(GetFocus(), ui.hwnd());
            assert!(!edit::in_progress(h) && !entry.composing());
            ui.test_end_entry();
            entry.sync(ui);
        }
    }));
}

#[test]
#[ignore = "Private desktop only. Generated close requests and composition messages."]
fn private_close_preserves_multiline_edit_selection_undo_and_preedit() {
    private_desktop(|| isolated_window(|owner, ui| unsafe {
        let mut entry = Entry {
            handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0,
        };
        for kind in ["set_caption", "edit_mark", "mark_text"] {
            ui.test_entry(kind, "原文", R(40., 30., 300., 100.), false);
            entry.sync(ui);
            let h = entry.handle;
            assert!(!h.is_null());
            SendMessageW(h, EM_SETSEL, 0, -1);
            SendMessageW(h, EM_REPLACESEL, 1, wide("待选\r\n文字").as_ptr() as isize);
            SendMessageW(h, EM_SETSEL, 4, 6);
            edit::ime_event(h, WM_IME_STARTCOMPOSITION, 0, 0);
            for composing in [true, false] {
                if !composing {
                    edit::ime_event(h, WM_IME_ENDCOMPOSITION, 0, 0);
                }
                queued_input();
                SendMessageW(owner, WM_CLOSE, 0, 0);
                assert_eq!(queued_input(), [(WM_CLOSE, 0, 0)]);
                ui.close_request();
                entry.sync(ui);
                assert!(!ui.exit && ui.multiline());
                assert_eq!(entry.handle, h);
                assert_eq!(GetFocus(), h);
                assert_eq!(entry.composing(), composing);
                assert_eq!(SendMessageW(h, EM_GETSEL, 0, 0), 4 | (6 << 16));
                entry.save(ui);
                assert_eq!(ui.field().unwrap().0, if composing { "原文" } else { "待选\r\n文字" });
            }
            assert_ne!(SendMessageW(h, WM_UNDO, 0, 0), 0);
            entry.save(ui);
            assert_eq!(ui.field().unwrap().0, "原文");
            ui.test_end_entry();
            entry.sync(ui);
            assert_eq!(IsWindow(h), 0);
        }
    }));
}

#[test]
#[ignore = "Generated window messages on a private desktop. No system input."]
fn private_shortcut_pump_stops_before_queued_modifier_release() {
    private_desktop(|| isolated_window(|owner, ui| unsafe {
        let entry = Entry {
            handle: null_mut(), font: null_mut(), rect: R::default(), dpi: 1., id: 0,
        };
        queued_input();
        for (message, key, release, modifier) in [
            (WM_KEYDOWN, 79, WM_KEYUP, 17),
            (WM_KEYDOWN, 83, WM_KEYUP, 16),
            (WM_SYSKEYDOWN, 75, WM_SYSKEYUP, 18),
        ] {
            assert_ne!(PostMessageW(owner, message, key, 1), 0);
            assert_ne!(PostMessageW(owner, release, modifier, 0), 0);
            edit::pump(ui, &entry);
            assert!(queued_input().iter().any(|&(m,w,_)| m == message && w == key));
            let mut pending = MSG::default();
            assert_ne!(PeekMessageW(&mut pending, owner, release, release, PM_REMOVE), 0);
            assert_eq!(pending.wParam, modifier);
        }
    }));
}

#[test]
#[ignore="Only the generated EDIT on an isolated Win32 desktop is used. No clipboard."]
fn private_search_ime_selection_replacement_caret_and_delete(){
    private_desktop(||isolated_window(|owner,ui|unsafe{
        let mut edit=Entry{handle:null_mut(),font:null_mut(),rect:R::default(),dpi:1.,id:0};
        let hit=|ui:&Ui,id:&str|ui.hits.iter().find(|h|h.id==id).unwrap_or_else(||panic!("missing {id}")).r;
        let render=|ui:&mut Ui,s:&crate::ui::Raster|{
            s.frame(ui.dpi,ui.light(),ui.en(),|b|{ui.draw(b.k,false);});
        };
        let deadline=Instant::now()+std::time::Duration::from_secs(5);
        while Instant::now()<deadline{
            ui.tick();
            if !ui.busy{break}
            thread::sleep(std::time::Duration::from_millis(10));
        }
        for dpi in [1.,1.25,1.5,2.]{
            let (w,h)=((960.*dpi)as u32,(600.*dpi)as u32);
            SetWindowPos(owner,null_mut(),0,0,w as i32,h as i32,SWP_NOMOVE|SWP_NOZORDER);
            ui.resize(w,h,dpi);
            let surface=crate::ui::Raster::new(w,h);
            render(ui,&surface);
            let open=hit(ui,"search");
            ui.down(open.x(),open.y(),false,false);ui.up(open.x(),open.y());
            render(ui,&surface);
            edit.sync(ui);
            let child=edit.handle;
            assert_eq!(GetFocus(),child);
            assert_eq!(GetParent(child),owner);
            assert_eq!(SendMessageW(child,EM_GETLIMITTEXT,0,0),100);
            let r=hit(ui,"search_field");
            let (_,field)=ui.field().unwrap();
            assert!(r.contains(field.0,field.1)&&field.right()<=r.right()&&field.bottom()<=r.bottom());
            let mut corner=POINT::default();
            MapWindowPoints(child,owner,&mut corner,1);
            assert_eq!([corner.x,corner.y],[(field.0*dpi).round()as i32,(field.1*dpi).round()as i32]);
            let input=|text:&str|{SendMessageW(child,EM_REPLACESEL,1,wide(text).as_ptr()as isize);};
            let sel=|a,b|{SendMessageW(child,EM_SETSEL,a,b);};
            let caret=||{
                let mut start=0u32;
                let mut end=0u32;
                SendMessageW(child,EM_GETSEL,(&raw mut start)as usize,(&raw mut end)as isize);
                (start,end)
            };
            let pump=|ui:&mut Ui|{
                let mut msg=MSG::default();
                while PeekMessageW(&mut msg,child,0,0,PM_REMOVE)!=0{TranslateMessage(&msg);DispatchMessageW(&msg);}
                let mut updated=false;
                for (m,w,l) in queued_input(){
                    if m==WM_COMMAND&&l==child as isize&&w>>16==0x0300&&!edit.composing(){edit.save(ui);updated=true}
                }
                assert!(updated);
            };
            sel(0,-1);input("  中文🎬  ");pump(ui);
            sel(2,6);
            assert_eq!(caret(),(2,6));
            for ch in "演示".encode_utf16(){SendMessageW(child,WM_IME_CHAR,ch as usize,1);}
            pump(ui);
            assert_eq!(caret(),(4,4));
            assert_eq!(ui.field().unwrap().0,"  演示  ");
            assert!(ui.proof()["searched"]==true);
            let pos=|n|SendMessageW(child,EM_POSFROMCHAR,n,0)as i16;
            assert!(pos(2)<pos(3)&&pos(3)<pos(4));
            render(ui,&surface);
            assert_eq!(caret(),(4,4));
            sel(2,4);input("New😀");pump(ui);
            assert_eq!(ui.field().unwrap().0,"  New😀  ");
            assert_eq!(caret(),(7,7));
            sel(2,7);
            SendMessageW(child,WM_KEYDOWN,46,1);
            SendMessageW(child,WM_KEYUP,46,1<<31);
            pump(ui);
            assert_eq!(ui.field().unwrap().0,"    ");
            assert_eq!(ui.input_kind(),"search_text");
            sel(0,-1);input(&"🎬".repeat(66));pump(ui);
            let value=ui.field().unwrap().0;
            assert_eq!(value,"🎬".repeat(50));
            ui.key(27);edit.sync(ui);
            assert_eq!(IsWindow(child),0);
            assert_eq!(GetFocus(),owner);
            assert_eq!(ui.test_focus(),"search");
            assert!(ui.field().is_none());
        }
    }));
}
