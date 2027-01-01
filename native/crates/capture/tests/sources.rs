//! Synthetic desktop and endpoint fixtures. Never enumerate user windows or devices.
use mio_capture::{Result, device::*, source::*};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
struct Mock {
    owner: u32,
    minimized: bool,
    removed: bool,
    offscreen: bool,
    taskbar: i32,
    dwm: bool,
}
impl Default for Mock {
    fn default() -> Self {
        Self {
            owner: 42,
            minimized: false,
            removed: false,
            offscreen: false,
            taskbar: 40,
            dwm: true,
        }
    }
}
fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Bounds {
    Bounds {
        left,
        top,
        right,
        bottom,
    }
}
impl Desktop for Mock {
    fn process(&self) -> u32 {
        1
    }
    fn displays(&self) -> Result<Vec<Display>> {
        Ok([2, 1].into_iter().filter_map(|h| self.display(h)).collect())
    }
    fn windows(&self) -> Result<Vec<Window>> {
        Ok(["同名", "   ", "同名", "控制条", "最小化", "不可见"]
            .iter()
            .enumerate()
            .map(|(i, t)| Window {
                handle: i as isize + 10,
                owner: if i == 3 { 1 } else { self.owner },
                title: t.to_string(),
                visible: i != 5,
                minimized: i == 4 || self.minimized,
            })
            .collect())
    }
    fn owner(&self, window: isize) -> u32 {
        match window {
            10..=12 => self.owner,
            13 => 1,
            _ => 0,
        }
    }
    fn visible(&self, w: isize) -> bool {
        (10..=13).contains(&w) && !self.minimized
    }
    fn visible_frame(&self, _: isize) -> Option<Bounds> {
        self.dwm.then(|| rect(-210, -101, 1079, 300))
    }
    fn window_rect(&self, _: isize) -> Option<Bounds> {
        Some(rect(-217, -108, 1086, 307))
    }
    fn monitor(&self, w: isize, nearest: bool) -> isize {
        if self.offscreen && !nearest { return 0; }
        if w == 10 && !self.removed { 2 } else { 1 }
    }
    fn display(&self, h: isize) -> Option<Display> {
        let screen = match h {
            2 if !self.removed => rect(-2560, -80, 0, 1360),
            1 => rect(0, 0, 3840, 2160),
            _ => return None,
        };
        Some(Display {
            handle: h,
            name: format!(r"\\.\DISPLAY{h}"),
            primary: h == 1,
            screen,
            work: Bounds {
                bottom: screen.bottom - self.taskbar,
                ..screen
            },
        })
    }
}
#[test]
fn primary_duplicate_titles_physical_rects_and_hotplug() {
    let mut d = Mock::default();
    let list = Target::enumerate(&d).unwrap();
    assert_eq!(list.len(), 4);
    assert_eq!(list[0].name, "Display 1  ·  3840 × 2160");
    assert_eq!(list[1].name, "Display 2  ·  2560 × 1440");
    assert_eq!(list[2].name, list[3].name);
    let display = &list[1].source;
    let window = &list[2].source;
    assert!(display.includes_commands(&d, 10));
    assert!(!display.includes_commands(&d, 12));
    assert!(!display.includes_window(&d, 13));
    assert!(!window.includes_window(&d, 12));
    assert_eq!(
        window.checked_bounds(&d).unwrap(),
        rect(-210, -101, 1079, 300)
    );
    d.dwm = false;
    assert_eq!(
        window.checked_bounds(&d).unwrap(),
        rect(-217, -108, 1086, 307)
    );
    assert_eq!(work_area(&d, 13, Some(window)), rect(-2560, -80, 0, 1320));
    d.taskbar = 65;
    assert_eq!(work_area(&d, 13, Some(display)).bottom, 1295);
    d.removed = true;
    assert_eq!(work_area(&d, 13, Some(display)), rect(0, 0, 3840, 2095));
    assert!(display.checked_bounds(&d).is_err());
    d.minimized = true;
    assert!(window.checked_bounds(&d).is_err());
    d.minimized = false;
    d.owner = 43;
    assert!(!window.available(&d) && !window.includes_commands(&d, 10));
    assert_eq!(Target::enumerate(&d).unwrap().len(), 3);
}
#[test]
fn offscreen_window_must_return_before_recording_but_negative_origins_are_valid() {
    let mut d = Mock::default();
    let window = Source::Window { handle: 10, owner: 42 };
    assert!(window.checked_bounds(&d).unwrap().left < 0);
    d.offscreen = true;
    assert!(window.available(&d));
    assert_eq!(window.checked_bounds(&d).unwrap_err(), OFFSCREEN_WINDOW);
    assert!(Target::enumerate(&d).unwrap()[0].source.checked_bounds(&d).is_ok());
    d.offscreen = false;
    assert!(window.checked_bounds(&d).is_ok());
}
#[test]
fn region_roundtrips_without_a_display_fallback_and_maps_negative_origins() {
    use mio_capture::{pointer::map, protocol::Request};
    let mut d = Mock::default();
    let m = d.display(2).unwrap();
    let area = rect(-710, -20, -70, 340);
    let region = |screen, rect| Source::Region {
        device: m.name.clone(), monitor: m.handle, screen, rect,
    };
    let source = region(m.screen, area);
    assert_eq!(source.checked_bounds(&d).unwrap(), area);
    assert_eq!(target_display(&d, 13, Some(&source)).unwrap().handle, 2);
    assert_eq!(map(area, area, -390, 160), Some((0.5, 0.5)));
    assert_eq!(map(area, area, -710, -20), Some((0., 0.)));
    assert!(map(area, area, -70, 5).is_none());
    assert!(map(area, area, -400, 340).is_none());
    assert!(source.includes_commands(&d, 10));
    assert!(!source.includes_commands(&d, 13));
    let remote = region(m.screen, rect(-2300, 30, -1600, 210));
    assert!(!remote.includes_commands(&d, 10));

    let path = std::env::temp_dir().join(format!("area-{}.mp4", uuid::Uuid::new_v4()));
    let req = Request::new(&source, &path, 60, None, None).unwrap();
    let mut decoded: Request = serde_json::from_str(&req.encode().unwrap()).unwrap();
    assert!(decoded.display.is_none());
    assert_eq!(decoded.resolve(&d).unwrap(), source);
    decoded.display = Some(m.name.clone());
    assert!(decoded.validate().is_err() && decoded.resolve(&d).is_err());
    decoded.display = None;
    decoded.region = None;
    assert!(decoded.validate().is_err() && decoded.resolve(&d).is_err());
    for invalid in [
        rect(-710,-20,-71,340), rect(-710,-20,-70,339),
        rect(-710,-20,-70,10), rect(-710,-20,-694,340),
        rect(-710,-20,2,340), rect(-710,-20,-710,340), rect(-710,-82,-70,340),
    ] {
        let bad = region(m.screen, invalid);
        assert!(bad.checked_bounds(&d).is_err());
        assert!(Request::new(&bad, &path, 60, None, None).is_err());
    }
    let moved = region(rect(-2560,-78,0,1362), area);
    assert!(moved.checked_bounds(&d).is_err());
    d.removed = true;
    assert!(req.resolve(&d).is_err());
    assert!(!path.exists());
}
#[test]
fn routing_and_duplicate_device_names() {
    let list = Devices {
        list: ["a", "b", "c"]
            .iter()
            .map(|id| Device {
                name: "Demo".into(),
                id: id.to_string(),
            })
            .collect(),
        default: Some("b".into()),
    };
    assert!(list.select(None).unwrap().is_none());
    assert_eq!(list.select(Some("")).unwrap().unwrap().id, "b");
    assert_eq!(list.select(Some("c")).unwrap().unwrap().id, "c");
    assert!(list.select(Some("missing")).is_err());
    assert_eq!(list.camera_index(&list.list[1]).unwrap(), 1);
    assert!(Devices::default().select(Some("")).is_err());
}
struct MeterFixture {
    drained: Arc<AtomicUsize>,
    mute: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    value: f32,
}
impl MeterFixture {
    fn new(value: f32) -> Self {
        Self {
            drained: Arc::default(),
            mute: Arc::default(),
            connected: Arc::new(AtomicBool::new(true)),
            value,
        }
    }
}
impl Endpoint for MeterFixture {
    fn drain_packet(&mut self) -> Result<bool> {
        Ok(self.drained.fetch_add(1, Ordering::SeqCst) < 3)
    }
    fn active(&self) -> Result<bool> {
        Ok(self.connected.load(Ordering::SeqCst))
    }
    fn muted(&self) -> Result<bool> {
        Ok(self.mute.load(Ordering::SeqCst))
    }
    fn peak(&self) -> Result<f32> {
        Ok(self.value)
    }
}
fn wait(m: &Meter, state: MeterState) {
    let start = Instant::now();
    while m.sample().state != state {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "meter state timeout"
        );
        thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn meter_passive_output_multi_packet_input_and_unplug() {
    for value in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
        let e = MeterFixture::new(value);
        let n = e.drained.clone();
        let meter = Meter::launch(Kind::Speakers, move || Ok(e)).unwrap();
        wait(&meter, MeterState::Ready);
        assert_eq!(meter.sample().peak, if value == 1.1 { 1. } else { 0. });
        assert_eq!(n.load(Ordering::SeqCst), 0);
        meter.stop();
        assert_eq!(meter.sample().peak, 0.);
    }
    let e = MeterFixture::new(0.4);
    let n = e.drained.clone();
    let mute = e.mute.clone();
    let plugged = e.connected.clone();
    let meter = Meter::launch(Kind::Microphone, move || Ok(e)).unwrap();
    wait(&meter, MeterState::Ready);
    assert!(n.load(Ordering::SeqCst) >= 4);
    assert_eq!(meter.sample().peak, 0.4);
    mute.store(true, Ordering::SeqCst);
    wait(&meter, MeterState::Muted);
    assert_eq!(meter.sample().peak, 0.);
    plugged.store(false, Ordering::SeqCst);
    wait(&meter, MeterState::Unavailable);
    let missing = Meter::launch::<MeterFixture>(Kind::Microphone, || Err("absent".into())).unwrap();
    wait(&missing, MeterState::Unavailable);
}
#[test]
fn meter_stalled_driver_does_not_block_teardown() {
    let (start, entered) = std::sync::mpsc::channel();
    let (release, block) = std::sync::mpsc::channel();
    let meter = Meter::launch(Kind::Microphone, move || {
        start.send(()).unwrap();
        let _ = block.recv();
        Ok(MeterFixture::new(0.8))
    })
    .unwrap();
    entered.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(meter.sample().state, MeterState::Starting);
    let t = Instant::now();
    meter.stop();
    assert!(t.elapsed() < Duration::from_secs(1));
    assert_eq!(meter.sample().state, MeterState::Unavailable);
    release.send(()).unwrap();
}
