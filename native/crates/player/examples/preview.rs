//! Native playback acceptance. Presents the five original WPF benchmark
//! projects at 3840x2160. An invisible HWND isolates the user's desktop.
#[path = "support/complex.rs"]
mod complex;
#[path = "../../scene/examples/support/fence.rs"]
mod fence;
#[path = "support/long.rs"]
mod long_program;
use mio_core::model::Model;
use mio_media::Codecs;
use mio_player::{Engine, Output, Stop};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::HWND, UI::WindowsAndMessaging::*},
    core::w,
};

struct Screen(HWND);
impl Screen {
    fn new() -> Result<Self, String> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Recorduo private test"),
                WS_POPUP,
                0,
                0,
                3840,
                2160,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|e| e.to_string())?;
        Ok(Self(hwnd))
    }
    fn pump(&self) {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(self.0), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
fn ms(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.
}
fn stats(mut values: Vec<f64>) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let q = |p: usize| values[(n * p).div_ceil(100) - 1];
    let round = |v: f64| (v * 1000.).round() / 1000.;
    json!({"n":n,"mean":round(values.iter().sum::<f64>()/n as f64),"p50":round(q(50)),"p95":round(q(95)),"p99":round(q(99)),"max":round(values[n-1]),"late":values.iter().filter(|x|**x>1000./60.).count()})
}
fn main() -> Result<(), String> {
    let dir = PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap()).join("bench");
    let ff = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let codecs = Codecs::open(&ff)?;
    let name = std::env::args().nth(1).unwrap_or_default();
    let long = name == "long";
    let layered = long || name == "complex";
    let cases: Vec<Value> = if long {
        vec![long_program::long(dir.parent().unwrap())]
    } else if layered {
        vec![complex::project(dir.parent().unwrap())]
    } else {
        serde_json::from_slice(&fs::read(dir.join("preview.json")).unwrap()).unwrap()
    };
    for scene in cases {
        if !name.is_empty() && scene["name"] != name {
            continue;
        }
        let model = Arc::new(Model::parse(scene["model"].clone())?);
        let pointer =
            Arc::new(serde_json::from_value(scene["pointer"].clone()).map_err(|e| e.to_string())?);
        assert_eq!(mio_player::preview_size(&model, 3840), (3840, 2160));
        let _scheduling = mio_player::pacing::PreviewThread::enter();
        let screen = Screen::new()?;
        let start = Instant::now();
        let mut engine = Engine::new(
            ff.parent().unwrap(),
            model,
            &pointer,
            codecs.clone(),
            Output::Preview(3840),
            Stop::default(),
        )?;
        let render = |engine: &mut Engine, i: usize, play: bool| -> Result<(), String> {
            screen.pump();
            engine.prepare(i as f64 / 60., play, true)?;
            engine.present(screen.0.0 as isize)
        };
        render(&mut engine, 0, false)?;
        let first = ms(start.elapsed());
        let active = engine
            .native_scene()
            .ok_or("Diagnostics require native composition")?;
        let fence = fence::Fence::new(active).map_err(|e| e.to_string())?;
        let mut peak = active.gpu().local_memory().map_err(|e| e.to_string())?.0;
        let mut recordings = Vec::new();
        let mut submissions = Vec::new();
        let mut decode = Vec::new();
        let mut present = Vec::new();
        for i in 1..=100 {
            let t = Instant::now();
            render(&mut engine, i, true)?;
            let elapsed = ms(t.elapsed());
            if i > 10 {
                let d = engine.stages();
                recordings.push(elapsed);
                submissions.push(ms(d.commands));
                decode.push(ms(d.screen + d.camera));
                present.push(elapsed - ms(d.screen + d.camera + d.commands));
            }
            if i % 10 == 0 {
                peak = peak.max(
                    engine
                        .native_scene()
                        .unwrap()
                        .gpu()
                        .local_memory()
                        .map_err(|e| e.to_string())?
                        .0,
                )
            }
        }
        fence.wait().map_err(|e| e.to_string())?;
        for i in (20..=100).step_by(20).chain([0]) {
            render(&mut engine, i, true)?;
        }
        fence.wait().map_err(|e| e.to_string())?;
        let mut times = Vec::new();
        let mut lag = Vec::new();
        let requested = if long {
            156 * 24
        } else if layered {
            156usize
        } else {
            180
        };
        let seconds = requested as f64 / 60.;
        let mut submitted = 0;
        let mut trace = Vec::new();
        let mut prepare = Vec::new();
        let mut queue = Vec::new();
        let timer = mio_player::pacing::Deadline::default();
        let clock = Instant::now();
        let stop = clock + Duration::from_secs_f64(seconds);
        let mut index = 0;
        // Single-slot playback. Work on the next frame can overlap the
        // preceding refresh interval, but never present it early. Log both
        // the actual work and the exact offset from each presentation slot.
        while index < requested {
            screen.pump();
            let now = Instant::now();
            if now >= stop {
                break;
            }
            index = index.max((now.duration_since(clock).as_secs_f64() * 60.).floor() as usize);
            if index >= requested {
                break;
            }
            let due = clock + Duration::from_secs_f64(index as f64 / 60.);
            let pos = (index + usize::from(!layered)) as f64 / 60.;
            engine.prepare(pos, true, true)?;
            if Instant::now() < due {
                engine.stage_display();
            }
            let prepared = Instant::now();
            if prepared < due {
                timer.wait_until(due, || true);
            }
            let mark = Instant::now();
            engine.present(screen.0.0 as isize)?;
            let at = Instant::now();
            let step = engine.stages();
            trace.push(json!([
                index + 1,
                ms(step.screen),
                ms(step.commands),
                engine.native_scene().unwrap().submission.map(ms),
                ms((prepared - now) + (at - mark)),
                ms(at.duration_since(due))
            ]));
            prepare.push(ms((prepared - now) + (at - mark)));
            queue.push(ms(at.duration_since(mark)));
            submitted += 1;
            if at <= stop {
                times.push(ms(at.duration_since(clock)));
                lag.push(ms(at.duration_since(due)));
            }
            index += 1;
        }
        fence.wait().map_err(|e| e.to_string())?;
        let active = engine.native_scene().ok_or("Unexpected fallback")?;
        let gpu = active.gpu();
        peak = peak.max(gpu.local_memory().map_err(|e| e.to_string())?.0);
        let t = gpu.transfers();
        assert_eq!(t.readbacks, 0);
        let accepted = times.len();
        let mut seek_latency = Vec::new();
        if long {
            for i in [
                93, 1, 67, 29, 94, 31, 44, 6, 65, 64, 65, 1, 28, 57, 16, 4, 61, 21, 51, 90, 87, 32,
                84, 12, 38, 60, 41, 22, 80, 2, 79, 0,
            ] {
                let before = Instant::now();
                render(&mut engine, i * 39, false)?;
                fence.wait().map_err(|e| e.to_string())?;
                seek_latency.push(ms(before.elapsed()));
            }
        }
        let gpu = engine.native_scene().unwrap().gpu();
        let result = json!({"seekLatency":stats(seek_latency),"surfaces":engine.decoded_surfaces(),"decodePath":engine.decode_path(),"transfer":engine.transfer_reason(),"trace":trace,"planar":engine.planar(),"seeks":engine.seeks(),"name":scene["name"],"firstMs":first,"serial":stats(recordings),"decode":stats(decode),"commands":stats(submissions),"present":stats(present),"timedWork":stats(prepare),"timedPresent":stats(queue),"gap":stats(times.windows(2).map(|w|w[1]-w[0]).collect()),"latency":stats(lag),"requested":requested,"submitted":submitted,"accepted":accepted,"dropped":requested-accepted,"fps":accepted as f64/seconds,"adapter":gpu.adapter_name(),"peakMiB":peak as f64/1048576.,"uploadBytes":t.frame_upload_bytes,"insetBytes":t.inset_upload_bytes,"fullInsetBytes":t.inset_full_bytes,"insetAllocations":t.inset_allocations,"readbackBytes":t.readback_bytes,"uploads":t.frame_uploads,"readbacks":t.readbacks,"dispatches":t.dispatches});
        println!("{result}");
    }
    Ok(())
}
