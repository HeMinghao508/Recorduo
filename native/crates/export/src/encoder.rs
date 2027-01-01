use super::{
    Cancel, ExportOptions, Result,
    process::{Encoder, command},
};
use std::{
    path::Path,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Session {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub quality: i32,
}
impl From<&ExportOptions> for Session {
    fn from(v: &ExportOptions) -> Self {
        Self {
            width: v.width,
            height: v.height,
            fps: v.fps,
            quality: v.quality,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Codec {
    Nvenc,
    Qsv,
    Amf,
    Cpu,
    Gif,
}
const PRIORITY: [Codec; 3] = [Codec::Nvenc, Codec::Qsv, Codec::Amf];
static LAST: Mutex<Option<(Session, Codec)>> = Mutex::new(None);
impl Codec {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Amf => "h264_amf",
            Self::Cpu => "libx264",
            Self::Gif => "gif",
        }
    }
    fn options(self, quality: i32) -> Vec<&'static str> {
        let q = match quality {
            0 => "27",
            2 => "16",
            _ => "21",
        };
        match self {
            Self::Nvenc => vec!["-preset", "p4", "-rc", "vbr", "-cq", q, "-b:v", "0"],
            Self::Qsv => vec!["-preset", "faster", "-global_quality", q],
            Self::Amf => vec!["-quality", "balanced", "-rc", "cqp", "-qp_i", q, "-qp_p", q],
            Self::Cpu => vec!["-preset", "veryfast", "-crf", q, "-threads", "6"],
            Self::Gif => unreachable!(),
        }
    }
}

pub(super) enum Failure {
    Codec(String),
    Caller(String),
}
impl Failure {
    fn message(self) -> String {
        match self {
            Self::Codec(e) | Self::Caller(e) => e,
        }
    }
}

pub(super) fn run(
    session: Session,
    hardware: bool,
    gif: bool,
    cancel: &Cancel,
    mut probe: impl FnMut(Codec) -> Result<bool>,
    mut attempt: impl FnMut(Codec) -> std::result::Result<(), Failure>,
) -> Result<Codec> {
    cancel.check()?;
    if hardware && !gif {
        let last = *LAST.lock().unwrap();
        let mut selected = last
            .filter(|(key, _)| *key == session)
            .map(|(_, codec)| codec);
        if selected.is_none() {
            for codec in PRIORITY {
                if probe(codec)? {
                    selected = Some(codec);
                    break;
                }
                cancel.check()?;
            }
        }
        if let Some(codec) = selected {
            cancel.check()?;
            let result = attempt(codec);
            cancel.check()?;
            match result {
                Ok(()) => {
                    *LAST.lock().unwrap() = Some((session, codec));
                    return Ok(codec);
                }
                Err(Failure::Caller(error)) => return Err(error),
                Err(Failure::Codec(_)) => {
                    // Preserve a newer, unrelated successful session.
                    let mut cached = LAST.lock().unwrap();
                    if *cached == last {
                        *cached = None;
                    }
                }
            }
        }
    }
    cancel.check()?;
    let codec = if gif { Codec::Gif } else { Codec::Cpu };
    attempt(codec).map_err(|e| cancel.error(e.message()))?;
    cancel.check()?;
    Ok(codec)
}
pub(super) fn probe(dir: &Path, s: Session, codec: Codec, cancel: &Cancel) -> Result<bool> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut cmd = command(dir);
    cmd.args([
        "-f",
        "lavfi",
        "-i",
        &format!("color=size={}x{}", s.width, s.height),
        "-frames:v",
        "1",
        "-c:v",
        codec.name(),
    ])
    .args(codec.options(s.quality))
    .args(["-f", "null", "-"]);
    let mut encoder = Encoder::spawn(&mut cmd, false, cancel)?;
    let ok = encoder.finish(cancel, Some(deadline)).is_ok();
    cancel.check()?;
    Ok(ok)
}

pub(super) fn video(
    dir: &Path,
    s: Session,
    codec: Codec,
    movie: &Path,
    audio: Option<&Path>,
    input: &str,
) -> Command {
    let mut cmd = command(dir);
    cmd.args([
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "bgra",
        "-video_size",
        &format!("{}x{}", s.width, s.height),
        "-framerate",
        &s.fps.to_string(),
        "-i",
        input,
        "-filter_threads",
        "2",
    ]);
    if let Some(file) = audio {
        cmd.arg("-i").arg(file).args(["-c:a", "copy"]);
    }
    if codec == Codec::Gif {
        let colors = match s.quality {
            0 => 96,
            2 => 256,
            _ => 192,
        };
        cmd.args(["-filter_complex",&format!("split[a][b];[a]palettegen=stats_mode=single:max_colors={colors}:reserve_transparent=0[p];[b][p]paletteuse=new=1:dither=bayer:bayer_scale=3"),"-loop","0"]);
    } else {
        cmd.args(["-c:v", codec.name()])
            .args(codec.options(s.quality))
            .args([
                "-pix_fmt",
                "yuv420p",
                "-vf",
                // Keep the original pixel conversion. FFmpeg 9.1 otherwise drops the transfer and primaries flags.
                "scale=out_color_matrix=bt709,setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709",
                "-colorspace",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_primaries",
                "bt709",
                "-movflags",
                "+faststart",
            ]);
    }
    cmd.arg(movie);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session() -> Session {
        Session {
            width: 1920,
            height: 1080,
            fps: 60,
            quality: 1,
        }
    }
    #[test]
    fn codec_arguments() {
        for (quality, q, colors) in [
            (0, "27", "96"),
            (1, "21", "192"),
            (2, "16", "256"),
            (9, "21", "192"),
        ] {
            assert_eq!(
                Codec::Nvenc.options(quality),
                ["-preset", "p4", "-rc", "vbr", "-cq", q, "-b:v", "0"]
            );
            assert_eq!(
                Codec::Qsv.options(quality),
                ["-preset", "faster", "-global_quality", q]
            );
            assert_eq!(
                Codec::Amf.options(quality),
                ["-quality", "balanced", "-rc", "cqp", "-qp_i", q, "-qp_p", q]
            );
            assert_eq!(
                Codec::Cpu.options(quality),
                ["-preset", "veryfast", "-crf", q, "-threads", "6"]
            );
            let test = Path::new("test");
            let cmd = video(
                test,
                Session {
                    quality,
                    ..session()
                },
                Codec::Gif,
                test,
                None,
                "pipe:0",
            );
            let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
            assert!(args.contains(&format!("split[a][b];[a]palettegen=stats_mode=single:max_colors={colors}:reserve_transparent=0[p];[b][p]paletteuse=new=1:dither=bayer:bayer_scale=3").as_str()));
            assert!(args.windows(2).any(|v| v == ["-loop", "0"]));
        }
    }
    #[test]
    fn hardware_policy() {
        use Codec::*;
        *LAST.lock().unwrap() = None;
        let c = Cancel::default();
        let s = session();
        let mut history = vec![];
        assert_eq!(
            run(
                s,
                true,
                false,
                &c,
                |codec| {
                    history.push(codec);
                    Ok(false)
                },
                |_| Ok(())
            )
            .unwrap(),
            Cpu
        );
        assert_eq!(history, [Nvenc, Qsv, Amf]);
        assert!(LAST.lock().unwrap().is_none());
        assert_eq!(
            run(s, true, false, &c, |codec| Ok(codec == Qsv), |_| Ok(())).unwrap(),
            Qsv
        );
        assert_eq!(
            run(
                s,
                true,
                false,
                &c,
                |_| panic!("unnecessary probe"),
                |_| Ok(())
            )
            .unwrap(),
            Qsv
        );
        for changed in [
            Session { width: 1280, ..s },
            Session { height: 720, ..s },
            Session { quality: 2, ..s },
            Session { fps: 24, ..s },
        ] {
            assert_eq!(
                run(changed, true, false, &c, |_| Ok(false), |_| Ok(())).unwrap(),
                Cpu
            );
        }
        assert!(
            run(
                s,
                true,
                false,
                &c,
                |_| unreachable!(),
                |_| Err(Failure::Caller("render".into()))
            )
            .is_err()
        );
        assert_eq!(*LAST.lock().unwrap(), Some((s, Qsv)));
        history.clear();
        assert_eq!(
            run(
                s,
                true,
                false,
                &c,
                |_| unreachable!(),
                |codec| {
                    history.push(codec);
                    if codec != Cpu {
                        Err(Failure::Codec("driver".into()))
                    } else {
                        Ok(())
                    }
                }
            )
            .unwrap(),
            Cpu
        );
        assert_eq!(history, [Qsv, Cpu]);
        assert!(LAST.lock().unwrap().is_none());
        assert_eq!(
            run(s, false, false, &c, |_| unreachable!(), |_| Ok(())).unwrap(),
            Cpu
        );
        assert_eq!(
            run(s, true, true, &c, |_| unreachable!(), |_| Ok(())).unwrap(),
            Gif
        );
        assert_eq!(
            run(s, true, false, &c, |_| Ok(true), |_| Ok(())).unwrap(),
            Nvenc
        );
        assert!(
            run(
                s,
                true,
                false,
                &c,
                |_| unreachable!(),
                |codec| {
                    assert_eq!(codec, Nvenc);
                    c.cancel();
                    Err(Failure::Codec("driver".into()))
                }
            )
            .is_err()
        );
        assert_eq!(*LAST.lock().unwrap(), Some((s, Nvenc)));
    }
}
