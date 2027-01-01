use super::{Codecs, process::number, runtime::media_file};
use std::{path::Path, process::Command};

/// Build the original BGRA timing grid using the pinned ffmpeg executable.
/// The caller owns the pipe, process and lifetime of its codec lease.
#[derive(Clone)]
pub struct VideoRead {
    pub width: u32,
    pub height: u32,
    pub rate: f64,
    pub recording: bool,
    pub downscale: bool,
    pub square: bool,
}
impl Codecs {
    pub fn video_command(
        &self,
        path: &Path,
        read: &VideoRead,
        index: u64,
        stride: u32,
    ) -> Result<Command, String> {
        self.video_command_to(path, read, index, stride, None)
    }
    pub fn video_command_to(
        &self,
        path: &Path,
        read: &VideoRead,
        index: u64,
        stride: u32,
        #[cfg(windows)] pipe: Option<&super::VideoPipe>,
        #[cfg(not(windows))] _pipe: Option<()>,
    ) -> Result<Command, String> {
        #[cfg(windows)]
        return self.video_command_format(path, read, index, stride, pipe, false, &[], false);
        #[cfg(not(windows))]
        return self.video_command_format(path, read, index, stride, None, false, &[], false);
    }
    pub fn video_command_format(
        &self,
        path: &Path,
        read: &VideoRead,
        index: u64,
        stride: u32,
        #[cfg(windows)] pipe: Option<&super::VideoPipe>,
        #[cfg(not(windows))] _pipe: Option<()>,
        planar: bool,
        holes: &[(u64, u64)],
        scrub: impl Into<crate::RecordingScan>,
    ) -> Result<Command, String> {
        #[cfg(windows)]
        let destination = pipe.map_or("pipe:1", super::VideoPipe::name);
        #[cfg(not(windows))]
        let destination = "pipe:1";
        let source = media_file(path)?;
        let VideoRead {
            width,
            height,
            rate,
            recording,
            downscale,
            square,
        } = *read;
        if !(1..=16384).contains(&width)
            || !(1..=16384).contains(&height)
            || width * height > 67108864
            || !(1.0..=240.0).contains(&rate)
            || stride == 0
        {
            return Err("无效的解码请求".into());
        }
        let at = index as f64 / rate;
        let scan = scrub.into();
        let fast = scan.regular && recording && downscale && stride == 1 && holes.is_empty();
        let preroll = if recording && !fast { at.min(1.) } else { 0. };
        let scale = format!("scale={width}:{height}:flags=bilinear");
        let grid = format!("fps={}:start_time=0:round=near", number(rate));
        let timing = if recording {
            "tpad=stop=1:stop_mode=clone,tblend=all_opacity=0,setpts='max(PREV_INPTS,PTS-round(1/(max(FRAME_RATE,30)*TB)))',"
        } else {
            ""
        };
        let filter = if recording && downscale && stride == 1 {
            // Only on a proven zero-based CFR grid, begin scaling at the
            // requested sample (half a slot of tolerance for time rounding).
            // tblend with opacity zero emits this sample when the next one
            // arrives. tpad still supplies that neighbour at EOF.
            let trim = if fast {
                format!("trim=start=-{},", number(0.5 / rate))
            } else {
                String::new()
            };
            if fast && !planar && !square && scan.direct_frames(rate) {
                // Only on the proven one-frame-per-tick progressive grid,
                // the delayed previous sample and cloned tail are identical
                // to the input sequence. Keep the exact scaling operation.
                // Keep bilinear YUV scaling and the original separate
                // YUV-to-BGRA conversion. A fused scaler rounds differently.
                format!("{trim}{scale},format=yuv420p")
            } else {
                format!("{trim}{scale},{timing}{grid}")
            }
        } else {
            let select = if !holes.is_empty() {
                if !planar
                    || stride != 1
                    || holes.len() > 128
                    || holes
                        .iter()
                        .any(|(a, b)| a >= b || (*a <= index && index < *b))
                {
                    return Err("无效的连续解码范围".into());
                }
                let remove = holes
                    .iter()
                    .filter(|(a, _)| *a > index)
                    .map(|&(a, b)| format!("between(n,{},{})", a - index, b - 1 - index))
                    .collect::<Vec<_>>()
                    .join("+");
                if remove.is_empty() {
                    String::new()
                } else {
                    format!("select='not({remove})',")
                }
            } else if stride > 1 {
                format!("select='not(mod(n,{stride}))',")
            } else {
                String::new()
            };
            let crop = if square {
                "crop=w='min(iw,ih)':h='min(iw,ih)':exact=1,"
            } else {
                ""
            };
            format!("{timing}{grid},{select}{crop}{scale}")
        };
        let mut command = self.command(false)?;
        command
            .args([
                "-y",
                "-ss",
                &number(at - preroll),
                "-itsoffset",
                &number(-preroll),
                "-noaccurate_seek",
                "-threads",
                // Short random reads should not queue eight full-resolution
                // frame workers before the first scaled sample is available.
                "4",
                "-protocol_whitelist",
                "file",
                "-i",
            ])
            .arg(source)
            .args([
                "-map",
                "0:V:0",
                "-an",
                "-filter_threads",
                "2",
                "-vf",
                &filter,
                "-fps_mode",
                "passthrough",
                "-pix_fmt",
                if planar { "yuv420p" } else { "bgra" },
                "-threads:v",
                "1",
                "-f",
                "rawvideo",
                destination,
            ]);
        Ok(command)
    }
}
