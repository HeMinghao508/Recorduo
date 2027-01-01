use super::{
    Cancellation, Codecs, MediaInfo,
    process::{bounded, number, run},
    runtime::media_file,
};
use std::{io::Read, path::Path, time::Duration};

#[derive(Debug, PartialEq)]
pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

fn source_grid(info: MediaInfo, seconds: f64, recording: bool) -> (f64, f64) {
    let rate = if recording {
        info.fps.max(30.)
    } else {
        info.fps
    };
    let total = (info.duration * rate).round().max(1.);
    let index = (seconds * rate + 1e-6).floor().clamp(0., total - 1.);
    (index / rate, rate)
}

impl Codecs {
    /// A single original-size source frame for inspection. This is not a
    /// presentation clock, GPU preview surface or project compositor.
    pub fn frame_png(&self, path: &Path, source_time: f64) -> Result<Vec<u8>, String> {
        self.frame_png_cancellable(path, source_time, false, &Cancellation::default())
    }

    /// Pass recording=true for projects with an associated pointer track.
    pub fn frame_png_cancellable(
        &self,
        path: &Path,
        source_time: f64,
        recording: bool,
        cancel: &Cancellation,
    ) -> Result<Vec<u8>, String> {
        if !source_time.is_finite() {
            return Err("Invalid frame time".into());
        }
        cancel.check()?;
        let file = media_file(path)?;
        let info = self.probe_cancellable(&file, cancel)?;
        if info.width == 0 {
            return Err("No video stream".into());
        }
        let (at, rate) = source_grid(info, source_time, recording);
        let preroll = if recording { at.min(1.) } else { 0. };
        // The screen recorder assigns long idle durations to the *next*
        // update. Carry the previous picture forward to the last interval.
        let timing = if recording {
            concat!(
                "tpad=stop=1:stop_mode=clone,tblend=all_opacity=0,",
                "setpts='max(PREV_INPTS,PTS-round(1/(max(FRAME_RATE,30)*TB)))',"
            )
        } else {
            ""
        };
        let filter = format!(
            "{timing}fps={}:start_time=0:round=near,scale={}:{}:flags=bilinear,format=bgra,format=rgb24",
            number(rate),
            info.width,
            info.height
        );
        let mut cmd = self.command(false)?;
        cmd.args([
            "-ss",
            &number(at - preroll),
            "-itsoffset",
            &number(-preroll),
            "-noaccurate_seek",
            "-threads",
            "4",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(file)
        .args([
            "-map",
            "0:V:0",
            "-an",
            "-filter_threads",
            "2",
            "-vf",
            &filter,
            "-frames:v",
            "1",
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgb24",
            "-threads:v",
            "1",
            "-c:v",
            "png",
            "-compression_level",
            "1",
            "-f",
            "image2pipe",
            "pipe:1",
        ]);
        let limit = info.width as usize * info.height as usize * 4 + 65536;
        let png = run(&mut cmd, Duration::from_secs(30), cancel, |input| {
            bounded(input, limit)
        })?;
        if png.len() < 45
            || &png[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
            || png[16..20] != info.width.to_be_bytes()
            || png[20..24] != info.height.to_be_bytes()
            || !png.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
        {
            return Err("Incomplete or missing PNG frame".into());
        }
        Ok(png)
    }

    pub fn thumbnails(&self, path: &Path, count: usize) -> Result<Vec<Thumbnail>, String> {
        self.thumbnails_cancellable(path, count, &Cancellation::default())
    }

    pub fn thumbnails_cancellable(
        &self,
        path: &Path,
        count: usize,
        cancel: &Cancellation,
    ) -> Result<Vec<Thumbnail>, String> {
        cancel.check()?;
        let file = media_file(path)?;
        let info = self.probe_cancellable(&file, cancel)?;
        if info.width == 0 || count == 0 {
            return Ok(vec![]);
        }
        let count = count.min(128);
        let width = 128;
        let height = (128. * f64::from(info.height) / f64::from(info.width))
            .round_ties_even()
            .clamp(1., 512.) as u32;
        let bytes = (width * height * 4) as usize;
        let seek = info.duration * info.fps > 120. * count as f64;
        let mut frames = Vec::with_capacity(count);
        let grid = if seek {
            String::new()
        } else {
            format!("fps={}:round=up,", number(count as f64 / info.duration))
        };
        let filter = format!("{grid}scale={width}:{height}:flags=fast_bilinear");
        let requests = if seek { count } else { 1 };
        let take = if seek { 1 } else { count };
        for i in 0..requests {
            cancel.check()?;
            let mut cmd = self.command(false)?;
            cmd.args([
                "-ss",
                &number(info.duration * i as f64 / count as f64),
                "-threads",
                "2",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(&file)
            .args([
                "-map",
                "0:V:0",
                "-an",
                "-filter_threads",
                "1",
                "-vf",
                &filter,
                "-frames:v",
                &take.to_string(),
                "-pix_fmt",
                "bgra",
                "-f",
                "rawvideo",
                "pipe:1",
            ]);
            run(&mut cmd, Duration::from_secs(60), cancel, |mut input| {
                for _ in 0..take {
                    let mut bgra = vec![0; bytes];
                    if input.read(&mut bgra[..1]).map_err(|e| e.to_string())? == 0 {
                        break;
                    }
                    input
                        .read_exact(&mut bgra[1..])
                        .map_err(|_| "Incomplete thumbnail")?;
                    frames.push(Thumbnail {
                        width,
                        height,
                        bgra,
                    });
                }
                Ok(())
            })?;
        }
        Ok(frames)
    }
}
impl Codecs {
    /// Shared by the extractor and the shelf's BGRA packet validator.
    pub const COVER_LIMIT: (u32, u32) = (512, 320);

    /// Bounded home cover. No timeline player, camera or pointer assets involved.
    pub fn cover(
        &self,
        path: &Path,
        at: f64,
        w: u32,
        h: u32,
        cancel: &Cancellation,
    ) -> Result<Thumbnail, String> {
        cancel.check()?;
        if !at.is_finite() || at < 0. || w == 0 || h == 0 || w.max(h) > 16384 {
            return Err("Invalid cover".into());
        }
        let file = media_file(path)?;
        // Both views center-fill a landscape frame. Crop unused margins
        // before scaling so portrait recordings retain their horizontal detail.
        let (max_w, max_h) = Self::COVER_LIMIT;
        let crop_w = w.min(2 * h);
        let crop_h = h.min((w * max_h).div_ceil(max_w));
        let width = crop_w.min(max_w);
        let height = ((crop_h * width + crop_w / 2) / crop_w).clamp(1, max_h);
        let filter = format!(
            "crop=iw*{crop_w}/{w}:ih*{crop_h}/{h}:exact=1,scale={width}:{height}:flags=lanczos+accurate_rnd"
        );
        let mut cmd = self.command(false)?;
        cmd.args([
            "-ss",
            &number(at),
            "-threads",
            "2",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(&file)
        .args([
            "-map",
            "0:V:0",
            "-an",
            "-filter_threads",
            "1",
            "-vf",
            &filter,
            "-frames:v",
            "1",
            "-pix_fmt",
            "bgra",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        let mut bgra = vec![0; (4 * width * height) as usize];
        run(&mut cmd, Duration::from_secs(5), cancel, |mut input| {
            input
                .read_exact(&mut bgra)
                .map_err(|_| "Incomplete cover".to_string())?;
            Ok(())
        })?;
        Ok(Thumbnail {
            width,
            height,
            bgra,
        })
    }
}
