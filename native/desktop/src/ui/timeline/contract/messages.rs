//! Win32 sends only to the generated class on a private desktop. Simulate
//! changes of the caller's queue state between dispatch and draining.
use super::*;
use crate::{
    shell::native_tests::{isolated_window, private_desktop, queued_input},
    ui::tests::raster::LocalKeys,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

fn drain(ui: &mut Ui)->Vec<u32>{
                let mut delivered = Vec::new();
                for (msg, w, l) in queued_input() {
                    let (x, y) = (l as i16 as f32, (l >> 16) as i16 as f32);
                    match msg {
                        WM_SYSKEYDOWN => {
                            assert_eq!(w, 18);
                            ui.key(w as u32);
                        }
                        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
                            ui.mouse_modifiers(w);
                            if msg == WM_LBUTTONDOWN {
                                ui.down(x, y, false, false)
                            } else if msg == WM_LBUTTONUP {
                                ui.up(x, y)
                            } else {
                                ui.hover(x, y)
                            }
                        }
                        WM_CAPTURECHANGED | WM_CANCELMODE => ui.abort(),
                        _ => continue,
                    }
                    delivered.push(msg);
                }
                delivered
            }

#[test]
#[ignore = "Private desktop, generated HWND, queue-local key state only"]
fn private_win32_alt_press_release_and_capture_loss_do_not_reorder_timeline_edits() {
    private_desktop(|| {
        isolated_window(|hwnd, _| {
            let (mut ui, c) = make();
            let keys = LocalKeys::clear();
            let point_message = |msg, x: f32, y: f32| {
                let bits = usize::from(matches!(msg, WM_LBUTTONDOWN | WM_MOUSEMOVE));
                let pos = ((y.round() as isize) << 16) | (x.round() as isize & 65535);
                unsafe {
                    SendMessageW(hwnd, msg, bits, pos);
                }
            };
            let alt = |down| {
                let (m, l) = if down {
                    keys.set(&[18]);
                    (WM_SYSKEYDOWN, 0x20380001)
                } else {
                    keys.set(&[]);
                    (WM_SYSKEYUP, 0xc0380001isize)
                };
                unsafe {
                    SendMessageW(hwnd, m, 18, l);
                }
            };
            let _ = queued_input();
            let rev = ui.rev();
            let y = point(&ui, "row:1:1").y();
            for head in [0., 6.] {
                ui.screen.clock = head;
                alt(true);
                point_message(WM_LBUTTONDOWN, px(6.), y);
                point_message(WM_LBUTTONUP, px(6.), y);
                alt(false);
                let delivered = drain(&mut ui);
                assert_eq!(delivered, [WM_SYSKEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP]);
                finish(&mut ui);
                assert_eq!(ui.rev(), rev);
                near(ui.time(), head);
            }
            let zoom = point(&ui, "clip:1:2");
            ui.screen.clock = 6.;
            ui.screen.timeline.selection = vec![(3, 0)];
            ui.screen.timeline.range = [Some(1.), Some(3.)];
            for down in [true, false] {
                if down {
                    alt(true)
                }
                point_message(WM_LBUTTONDOWN, px(7.5), zoom.y());
                point_message(WM_MOUSEMOVE, px(7.5) - 44., zoom.y());
                point_message(WM_MOUSEMOVE, px(7.5) - 83., zoom.y());
                alt(!down);
                let delivered = drain(&mut ui);
                assert_eq!(delivered.iter().filter(|&&m| m == WM_MOUSEMOVE).count(), 1);
                assert_eq!(
                    ui.pt.gesture.as_ref().unwrap().guide,
                    if down { None } else { Some(8.) }
                );
                near(ui.pt.drag, if down { -55. / 60. } else { -1. });
                assert_eq!(ui.screen.timeline.range, [None, None]);
                if !down {
                    alt(false)
                }
                let cancel = if down {
                    WM_CAPTURECHANGED
                } else {
                    WM_CANCELMODE
                };
                unsafe {
                    SendMessageW(hwnd, cancel, 0, 0);
                }
                assert_eq!(drain(&mut ui), [cancel]);
                assert_eq!(ui.screen.timeline.selection, [(3, 0)]);
                assert_eq!(ui.screen.timeline.range, [Some(1.), Some(3.)]);
                assert!(ui.drag().is_empty());
                near(ui.time(), 6.);
                assert_eq!(ui.rev(), rev);
            }
            // A modifier change between the last move and button-up is visible
            // to the release handler, even when the queue drains after key-up.
            ui.screen.timeline.range = [None, None];
            c.render(&mut ui, AREA);
            point_message(WM_LBUTTONDOWN, px(7.5), zoom.y());
            point_message(WM_MOUSEMOVE, px(7.5) - 83., zoom.y());
            alt(true);
            point_message(WM_LBUTTONUP, px(7.5) - 83., zoom.y());
            alt(false);
            assert_eq!(
                drain(&mut ui),
                [WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_SYSKEYDOWN, WM_LBUTTONUP]
            );
            finish(&mut ui);
            assert_eq!(ui.rev(), rev + 1);
            near(num(&ui.span(1, 2).unwrap()["start"]), 7. - 55. / 60.);
            assert_eq!(ui.screen.timeline.selection, [(1, 2)]);
            ui.shutdown();
        })
    });
}

#[test]
fn accessible_clip_activation_and_enter_select_only_requested_item() {
    let (mut ui, c) = make();
    let rev = ui.rev();
    for lang in ["zh", "en"] {
        ui.prefs["language"] = json!(lang);
        for (lane, index, time) in [(0, 1, 4.), (1, 2, 7.), (2, 1, 6.), (3, 1, 1.75)] {
            let id = format!("clip:{lane}:{index}");
            for keyboard in [false, true] {
                ui.screen.timeline.selection = vec![(1, 0), (2, 0)];
                ui.screen.timeline.range = [Some(2.), Some(5.)];
                ui.screen.clock = 3.;
                c.render(&mut ui, AREA);
                let h = ui.hits.iter().find(|h| h.id == id).unwrap().clone();
                ui.pt.focus = id.clone();
                if keyboard {
                    ui.key(13)
                } else {
                    ui.click(h)
                }
                assert_eq!(ui.screen.timeline.selection, [(lane, index)]);
                assert_eq!(ui.screen.timeline.range, [None, None]);
                assert_eq!(
                    ui.proof()[if lane == 2 { "left" } else { "right" }],
                    ["video", "zoom", "caption", "mark"][lane]
                );
                near(ui.time(), time);
                assert_eq!(ui.rev(), rev);
            }
        }
    }
    ui.screen.timeline.zoom = 2.;
    ui.screen.timeline.scroll = 2.;
    c.render(&mut ui, AREA);
    ui.pt.focus = "clip:0:0".into();
    ui.key(13);
    assert_eq!(ui.screen.timeline.selection, [(0, 0)]);
    near(ui.time(), 2.);
    ui.shutdown()
}

#[test]
#[ignore="Private Win32 desktop. Capture and release owned by the generated window."]
fn private_win32_ctrl_marquee_and_resized_rows_abort(){
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetCapture,ReleaseCapture,GetCapture};
    private_desktop(||isolated_window(|hwnd,_|unsafe{
        let (mut ui,c)=make();
        let _keys=LocalKeys::clear();
        let rev=ui.rev();
        ui.screen.clock=10.;
        let range=[Some(1.5),Some(4.25)];
        ui.screen.timeline.range=range;
        ui.screen.timeline.selection=vec![(3,0)];
        let send=|msg,key,x:f32,y:f32|{
            let pos=((y.round()as isize)<<16)|(x.round()as isize&65535);
            SendMessageW(hwnd,msg,key,pos);
        };
        let cancel=|ui:&mut Ui|{
            assert_eq!(GetCapture(),hwnd);
            assert_ne!(ReleaseCapture(),0);
            assert!(GetCapture().is_null());
            assert_eq!(drain(ui),[WM_CAPTURECHANGED]);
            assert_eq!(ui.rev(),rev);
            assert_eq!(ui.screen.timeline.selection,[(3,0)]);
            assert_eq!(ui.screen.timeline.range,range);
            assert!(ui.drag().is_empty());
            near(ui.time(),10.);
        };
        let _=queued_input();
        for (lane,n) in [(0,0),(1,0),(1,1),(2,0),(3,1),(4,0)]{
            c.render(&mut ui,AREA);
            let id=format!("row_size:{lane}:{n}");
            let grip=point(&ui,&id);
            let old=ui.screen.timeline.row_height(&ui.prefs,lane,n);
            SetCapture(hwnd);
            send(WM_LBUTTONDOWN,1,grip.x(),grip.y());
            send(WM_MOUSEMOVE,1,grip.x(),grip.y()+12.);
            assert_eq!(drain(&mut ui),[WM_LBUTTONDOWN,WM_MOUSEMOVE]);
            assert_eq!(ui.drag(),id);
            assert_eq!(ui.screen.timeline.row_height(&ui.prefs,lane,n),old+12.);
            cancel(&mut ui);
            assert_eq!(ui.screen.timeline.row_height(&ui.prefs,lane,n),old);
        }
        let zoom=point(&ui,"clip:1:0");
        let caption=point(&ui,"clip:2:0");
        SetCapture(hwnd);
        send(WM_LBUTTONDOWN,9,px(5.),caption.y());
        send(WM_MOUSEMOVE,9,px(1.),zoom.y());
        assert_eq!(drain(&mut ui),[WM_LBUTTONDOWN,WM_MOUSEMOVE]);
        let selected=&ui.screen.timeline.selection;
        for id in [(3,0),(2,0),(1,0),(1,1)]{assert!(selected.contains(&id),"{selected:?}");}
        assert_eq!(ui.screen.timeline.range,[None,None]);
        cancel(&mut ui);
        ui.shutdown();
    }));
}
