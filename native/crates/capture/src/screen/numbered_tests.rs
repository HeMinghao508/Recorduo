//! Opt-in 1080p60 WGC regression. The only input is the checked 12-second
//! synthetic numbered clip, and the only capture target is this test's HWND.
use super::*;
use crate::{
    Result,
    protocol::{Command, Stage},
    screen::record::{Commands, Packets, main_loop},
    wasapi::now,
};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc,
};

const W: u32 = 1920;
const H: u32 = 1080;
const SOURCE: &str = "394E0C148C11E3AE03FC57A679D00BB335DFB7E468113C5DBE0B96331F1A21D5";

struct Control {
    start: mpsc::Sender<i64>,
    stop: mpsc::Receiver<()>,
    slots: RefCell<Vec<(u64, u64, i64, i64, u32)>>,
}
impl Commands for Control {
    fn stage(&self, stage: Stage) -> Result<()> {
        if stage == Stage::Recording {
            self.start.send(now()).unwrap();
        }
        Ok(())
    }
    fn next(&self, wait: Duration) -> Result<Option<Command>> {
        match self.stop.recv_timeout(wait) {
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            _ => Ok(Some(Command::Stop)),
        }
    }
    fn observed(&self, poll: u64, slot: u64, qpc: i64, arrival: i64, skipped: u32) {
        self.slots
            .borrow_mut()
            .push((poll, slot, qpc, arrival, skipped));
    }
}
struct Silent;
impl Packets for Silent {
    fn packet(&mut self) -> Result<Option<(i64, &[i16])>> {
        unreachable!()
    }
}

fn draw(window: &Fixture, pixels: &[u8]) {
    let mut format = BITMAPINFO::default();
    format.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    format.bmiHeader.biWidth = W as _;
    format.bmiHeader.biHeight = -(H as i32);
    format.bmiHeader.biPlanes = 1;
    format.bmiHeader.biBitCount = 32;
    assert_eq!(pixels.len(), (W * H * 4) as usize);
    unsafe {
        let dc = GetDC(window.0);
        let lines = SetDIBitsToDevice(
            dc,
            0,
            0,
            W,
            H,
            0,
            0,
            0,
            H,
            pixels.as_ptr().cast(),
            &format,
            DIB_RGB_COLORS,
        );
        GdiFlush();
        ReleaseDC(window.0, dc);
        assert_eq!(lines, H as i32);
    }
}

fn decode_ids(dir: &Path, path: &Path) -> Vec<usize> {
    let out = crate::files::ffmpeg(dir)
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(path)
        .args([
            "-vf",
            "crop=1152:2:384:538",
            "-pix_fmt",
            "gray",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert!(out.status.success() && out.stdout.len().is_multiple_of(2304));
    out.stdout
        .chunks_exact(2304)
        .map(|row| {
            assert!(
                row[48] > 192 && row[1104] < 64,
                "lost synchronization pattern"
            );
            (0..10).fold(0, |id, i| id | (usize::from(row[144 + i * 96] > 127) << i))
        })
        .collect()
}

#[test]
#[ignore = "Only the generated clip. Predecode requires 5.6 GiB free RAM for the signal generator."]
fn numbered_1080p60() {
    let dir = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
    let _lease = mio_media::Codecs::open(&dir).unwrap();
    let file =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.local/fixtures/numbered/source.mp4");
    assert!(file.metadata().unwrap().len() < 40_000_000);
    assert_eq!(
        format!("{:X}", Sha256::digest(std::fs::read(&file).unwrap())),
        SOURCE
    );
    let mut ff = crate::files::ffmpeg(&dir)
        .args(["-protocol_whitelist", "file", "-i"])
        .arg(file)
        .args(["-an", "-pix_fmt", "bgra", "-f", "rawvideo", "pipe:1"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stream = ff.stdout.take().unwrap();
    let frames: Vec<_> = (0..720)
        .map(|_| {
            let mut frame = vec![0; (W * H * 4) as usize];
            stream.read_exact(&mut frame).unwrap();
            frame
        })
        .collect();
    drop(stream);
    assert!(ff.wait().unwrap().success());
    let target = Fixture::new(
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        310,
        230,
        W as _,
        H as _,
        0,
    );
    let source = target.source();
    let path = std::env::temp_dir().join(format!("numbered-{}.mp4", uuid::Uuid::new_v4()));
    let (start, ready) = mpsc::channel();
    let (finish, stop) = mpsc::channel();
    let dest = path.clone();
    draw(&target, &frames[0]);
    let recorder = thread::spawn(move || {
        let _runtime = Runtime::init().unwrap();
        let gpu = Gpu::create().unwrap();
        let mut cap = Capture::open(&gpu, &source, 60).unwrap();
        assert_eq!((cap.width, cap.height), (W, H));
        let mut sink = Sink::new(&gpu, &dest, W, H, 60, false).unwrap();
        let control = Control {
            start,
            stop,
            slots: RefCell::default(),
        };
        main_loop(
            60,
            &control,
            &gpu,
            &mut cap,
            &mut sink,
            None::<Silent>,
            None,
        )
        .unwrap();
        drop(cap);
        sink.finish().unwrap();
        control.slots.into_inner()
    });
    let limit = Instant::now() + Duration::from_secs(18);
    let base = loop {
        if let Ok(t) = ready.try_recv() {
            break t;
        }
        assert!(Instant::now() < limit && !recorder.is_finished());
        pump();
    };
    let epoch = base + 48_000;
    let mut late = 0;
    for (i, frame) in frames.iter().enumerate() {
        let t = epoch + i as i64 * 800;
        while now() + 72 < t {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        while now() < t {
            std::hint::spin_loop()
        }
        draw(&target, frame);
        late += usize::from(now() >= t + 800);
    }
    while now() < epoch + 13 * 48_000 {
        pump()
    }
    finish.send(()).unwrap();
    let slots = recorder.join().unwrap();
    drop(target);
    drop(frames);
    let ids = decode_ids(&dir, &path);
    let mut seen = [0; 720];
    let mut offset = vec![];
    for (slot, &id) in ids.iter().enumerate() {
        assert!(id < 720);
        seen[id] += 1;
        if (60..660).contains(&id) && seen[id] == 1 {
            offset.push(slot as i64 - id as i64 - 60);
        }
    }
    let missing = seen[60..660].iter().filter(|&&x| x == 0).count();
    let extra: i32 = seen[60..660].iter().map(|&x| (x - 1).max(0)).sum();
    let reversed = ids.windows(2).filter(|x| x[0] > x[1]).count();
    offset.sort_unstable();
    println!(
        "frames={} missing={missing}/600 repeated={extra} reversed={reversed} late={late} offset_slots_median={} observed={} file={}",
        ids.len(),
        offset[offset.len() / 2],
        slots.len(),
        path.display()
    );
    std::fs::write(path.with_extension("json"), serde_json::to_vec(&serde_json::json!({
        "ids": ids, "observations": slots, "missing":missing, "duplicates":extra, "late":late, "offset":offset,
    })).unwrap()).unwrap();
    assert_eq!(reversed, 0);
    assert!(late <= 2, "test signal missed its own deadlines");
    assert!(
        missing < 30 && extra < 30,
        "over 5% of source frames lost or repeated"
    );
    assert!(offset[offset.len() / 2].abs() <= 2);
}
