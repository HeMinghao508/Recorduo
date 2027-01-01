//! Compiled only for the opt-in generated-window integration executable.
//! No endpoint opens, device enumeration or user samples on this path.
use super::*;

pub const GENERATED_MIC: &str = "fixture/mono-2k";
pub const GENERATED_LOOPBACK: &str = "fixture/stereo-1k";

// Real-time 10 ms packets with a common QPC origin, polled independently by
// the microphone and screen workers. Pulses continue throughout a pause.
// Both workers must preserve exactly the same pieces of that signal.
struct Signal {
    origin: i64,
    next: i64,
    tone: Vec<i16>,
    silent: Vec<i16>,
}

impl Signal {
    fn new(origin: i64, channels: usize, hz: f64) -> Self {
        let tone = (0..480)
            .flat_map(|i| {
                let x = (9_000. * (std::f64::consts::TAU * i as f64 * hz / 48_000.).sin()) as i16;
                std::iter::repeat_n(x, channels)
            })
            .collect();
        Self {
            origin,
            next: origin,
            tone,
            silent: vec![0; 480 * channels],
        }
    }

    fn poll(&mut self) -> Result<Option<(i64, &[i16])>> {
        let at = self.next;
        if now() < at + 480 {
            return Ok(None);
        }
        self.next += 480;
        let high = (at - self.origin) % 12_000 < 4_800;
        Ok(Some((at, if high { &self.tone } else { &self.silent })))
    }
}

impl Packets for Signal {
    fn packet(&mut self) -> Result<Option<(i64, &[i16])>> {
        self.poll()
    }
}
impl crate::microphone::Packets for Signal {
    fn get(&mut self) -> Result<Option<(i64, &[i16])>> {
        self.poll()
    }
}

pub fn record_generated(req: Request, ctl: &Control, ffmpeg: &Path) -> Result<()> {
    if req.display.is_some()
        || req.window == 0
        || req.fps != 60
        || req.speakers.as_deref() != Some(GENERATED_LOOPBACK)
        || req.microphone.as_deref() != Some(GENERATED_MIC)
    {
        return Err("Expected the generated window and both synthetic tracks".into());
    }
    record_with(req, ctl, |req| {
        let origin = now();
        let mic = Microphone::launch(
            ffmpeg.to_owned(),
            files::stage(&req.path, req.take),
            move || Ok(Signal::new(origin, 1, 2000.)),
            now,
        )?;
        Ok((Some(Signal::new(origin, 2, 1000.)), Some(mic)))
    })
}
