use super::{
    Cancellation, Codecs,
    process::{bounded, number, run},
    runtime::media_file,
};
use serde_json::Value;
use std::{io::Read, path::Path, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaInfo {
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub fps: f64,
    pub has_audio: bool,
}

#[derive(Clone, Copy, Default)]
pub struct RecordingScan {
    pub regular: bool,
    pub high444: bool,
    exact_rate: Option<u32>,
    key_interval: u16,
}

impl RecordingScan {
    /// Presentation indices, including reordered B pictures. Unknown or
    /// irregular key spacing gives no permission to extend a forward read.
    pub fn same_gop(self, from: u64, to: u64) -> bool {
        let step = u64::from(self.key_interval);
        self.regular && step != 0 && from / step == to / step
    }

    /// The checked stream contains one progressive frame per packet and no
    /// picture reordering. A different output rate must retain the fps filter.
    pub fn direct_frames(self, rate: f64) -> bool {
        self.regular && self.high444 && self.exact_rate.is_some_and(|r| rate == r as f64)
    }
}

impl From<bool> for RecordingScan {
    fn from(regular: bool) -> Self {
        Self {
            regular,
            ..Self::default()
        }
    }
}

const FIELDS: &str = concat!(
    "format=duration:stream=codec_type,width,height,avg_frame_rate,r_frame_rate,duration,duration_ts,time_base:",
    "stream_disposition=attached_pic:stream_side_data=rotation"
);
const MAX_JSON: usize = 4 * 1024 * 1024;

fn rate(value: &Value) -> Option<f64> {
    let (n, d) = value.as_str()?.split_once('/')?;
    let n: i64 = n.parse().ok()?;
    let d: i64 = d.parse().ok()?;
    let fps = n as f64 / d as f64;
    (d > 0 && (1.0..=240.0).contains(&fps)).then_some(fps)
}

fn seconds(stream: &Value) -> Option<f64> {
    let value = &stream["duration"];
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

// ffprobe rounds stream.duration to microseconds. For instance, 349/60
// becomes 5.816667, which crosses an exact CFR boundary when exporting.
// Recover the rational only when the two fields agree to that precision.
fn video_seconds(stream: &Value) -> Option<f64> {
    let rounded = seconds(stream)?;
    let precise = || {
        let ticks = stream["duration_ts"].as_u64()?;
        let (n, d) = stream["time_base"].as_str()?.split_once('/')?;
        let (n, d) = (n.parse::<u32>().ok()?, d.parse::<u32>().ok()?);
        if n == 0 || d == 0 || ticks == 0 {
            return None;
        }
        Some(ticks as f64 * n as f64 / d as f64)
    };
    Some(
        precise()
            .filter(|v| (v - rounded).abs() <= 0.000_000_501)
            .unwrap_or(rounded),
    )
}

fn parse(json: &[u8]) -> Result<MediaInfo, String> {
    let root: Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let streams = root["streams"].as_array().ok_or("No stream information")?;
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let video = streams.iter().find(|s| {
        s["codec_type"] == "video" && s["disposition"]["attached_pic"].as_i64() == Some(0)
    });
    let (width, height, fps) = if let Some(v) = video {
        let mut width = v["width"].as_u64().ok_or("Invalid video width")?;
        let mut height = v["height"].as_u64().ok_or("Invalid video height")?;
        if !(1..=16384).contains(&width)
            || !(1..=16384).contains(&height)
            || width * height > 67_108_864
        {
            return Err("Unsupported video dimensions".into());
        }
        if v["side_data_list"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(|item| item["rotation"].as_i64().is_some_and(|r| r % 180 != 0))
        }) {
            std::mem::swap(&mut width, &mut height);
        }
        let fps = rate(&v["avg_frame_rate"])
            .or_else(|| rate(&v["r_frame_rate"]))
            .unwrap_or(30.);
        (width as u32, height as u32, fps)
    } else if has_audio {
        (0, 0, 0.)
    } else {
        return Err("No playable video or audio stream".into());
    };
    let duration = match video.and_then(video_seconds) {
        Some(n) if !n.is_finite() => return Err("Invalid media duration".into()),
        Some(n) if n > 0. => n,
        _ => seconds(&root["format"]).ok_or("Unknown media duration")?,
    };
    if !duration.is_finite() || duration <= 0.0 {
        return Err("Invalid media duration".into());
    }
    Ok(MediaInfo {
        width,
        height,
        duration,
        fps,
        has_audio,
    })
}

// A regular grid allows short preroll. Direct frame indexing additionally
// requires exact integer ticks in presentation order, no B frames and a
// usable keyframe within two seconds. Reject malformed data conservatively.
fn recording_grid(bytes: &[u8], fps: f64, total: u64) -> Option<(bool, u16)> {
    if !(1..=36000).contains(&total) || !(30.0..=240.0).contains(&fps) {
        return None;
    }
    // Reuse the existing one-byte presence table for sync flags. Packet
    // order is not presentation order on H.264 with B frames.
    let mut seen = vec![0u8; total as usize];
    let (mut stream, mut format) = (false, false);
    let mut exact = fps.fract() == 0.;
    let mut last_key = None;
    let mut ticks = 0u32;
    let mut packets = 0u64;
    for line in std::str::from_utf8(bytes).ok()?.lines() {
        let mut fields = line.split(',');
        match fields.next()? {
            "packet" => {
                let pts = fields.next()?;
                let value = fields.next()?.parse::<f64>().ok()?;
                let dts = fields.next()?;
                let duration = fields.next()?;
                let flags = fields.next()?;
                let id = (value * fps).round();
                let marker = match flags {
                    "___" => 1,
                    "K__" => 2,
                    _ => 3,
                };
                if !value.is_finite()
                    || value < 0.
                    || id >= total as f64
                    || (value - id / fps).abs() > 0.000001
                    || std::mem::replace(&mut seen[id as usize], marker) != 0
                {
                    return None;
                }
                if exact {
                    if packets == 0 {
                        ticks = duration.parse().unwrap_or(0);
                    }
                    if flags == "K__" {
                        last_key = Some(packets);
                    }
                    exact = ticks > 0
                        && duration.parse::<u32>() == Ok(ticks)
                        && pts == dts
                        && pts.parse::<u64>() == Ok(packets * u64::from(ticks))
                        && id == packets as f64
                        && matches!(flags, "K__" | "___")
                        && last_key.is_some_and(|key| packets - key < 2 * fps as u64);
                }
                packets += 1;
            }
            "stream" if !stream => {
                let codec = fields.next()?;
                let profile = fields.next()?;
                let reorder = fields.next()?;
                let pixels = fields.next()?;
                let field = fields.next()?;
                let (n, d) = fields.next()?.split_once('/')?;
                let n = n.parse::<u32>().ok()?;
                let d = d.parse::<u32>().ok()?;
                let base = fields.next()?;
                let start = fields.next()?.parse::<f64>().ok()?;
                let duration = fields.next()?;
                if start != 0. || d == 0 || (n as f64 / d as f64 - fps).abs() > 1e-6 {
                    return None;
                }
                exact = exact
                    && packets == total
                    && codec == "h264"
                    && profile == "High 4:4:4 Predictive"
                    && reorder == "0"
                    && pixels == "yuv420p"
                    && field == "progressive"
                    && u64::from(n) == u64::from(d) * fps as u64
                    && duration.parse::<u64>() == Ok(total * u64::from(ticks))
                    && base.split_once('/').is_some_and(|(a, b)| {
                        let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else {
                            return false;
                        };
                        a > 0 && u128::from(a) * u128::from(ticks) * fps as u128 == u128::from(b)
                    });
                stream = true;
            }
            "format" if !format && fields.next()?.parse::<f64>().ok()? == 0. => format = true,
            _ => return None,
        }
        if fields.next().is_some() {
            return None;
        }
    }
    if !stream || !format || packets != total {
        return None;
    }
    // Require two sync points and verify every slot, including the final
    // partial GOP. The scan already caps the stream at 36,000 packets.
    let interval = seen[1..]
        .iter()
        .position(|&mark| mark == 2)
        .map(|i| i + 1)
        .filter(|&step| {
            seen.iter()
                .enumerate()
                .all(|(i, &mark)| mark == if i % step == 0 { 2 } else { 1 })
        })
        .unwrap_or(0);
    Some((exact, interval as u16))
}

impl Codecs {
    /// Permit short preroll only after proving every packet has a unique,
    /// regularly spaced timestamp. Long and variable-rate recordings retain
    /// the original timeline filter and its one-second history.
    pub fn regular_recording(
        &self,
        path: &Path,
        fps: f64,
        total: u64,
        cancel: &Cancellation,
    ) -> Result<bool, String> {
        Ok(self.scan_recording(path, fps, total, cancel)?.regular)
    }

    pub fn scan_recording(
        &self,
        path: &Path,
        fps: f64,
        total: u64,
        cancel: &Cancellation,
    ) -> Result<RecordingScan, String> {
        if !(1..=36000).contains(&total) || !(30.0..=240.0).contains(&fps) {
            return Ok(RecordingScan::default());
        }
        let mut cmd = self.command(true)?;
        cmd.args([
            "-select_streams",
            "V:0",
            "-show_entries",
            "packet=pts,pts_time,dts,duration,flags:stream=codec_name,profile,has_b_frames,pix_fmt,field_order,r_frame_rate,time_base,start_time,duration_ts:format=start_time",
            "-of",
            "csv=p=1",
            "-protocol_whitelist",
            "file",
        ])
        .arg(media_file(path)?);
        let bytes = run(&mut cmd, Duration::from_secs(2), cancel, |r| {
            bounded(r, 2_097_152)
        })?;
        let grid = recording_grid(&bytes, fps, total);
        Ok(RecordingScan {
            regular: grid.is_some(),
            exact_rate: grid.is_some_and(|(exact, _)| exact).then_some(fps as u32),
            key_interval: grid.map_or(0, |(_, interval)| interval),
            high444: bytes
                .split(|&b| b == b'\n')
                .any(|line| line.starts_with(b"stream,h264,High 4:4:4 Predictive,")),
        })
    }

    /// Only bypass swscale on an unscaled progressive 8-bit TV-range BT.601 stream.
    /// Unknown matrix/range use this locked FFmpeg build's original defaults.
    pub fn native420(
        &self,
        path: &Path,
        w: u32,
        h: u32,
        cancel: &Cancellation,
    ) -> Result<bool, String> {
        cancel.check()?;
        let mut cmd = self.command(true)?;
        cmd.args(["-select_streams","V:0","-show_entries",
            "stream=width,height,pix_fmt,color_space,color_range,field_order,chroma_location,start_time:stream_side_data=rotation",
            "-of","json","-protocol_whitelist","file"]).arg(media_file(path)?);
        let bytes = run(&mut cmd, Duration::from_secs(5), cancel, |r| {
            bounded(r, MAX_JSON)
        })?;
        let json: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        let s = &json["streams"][0];
        Ok(s["width"] == w
            && s["height"] == h
            && s["pix_fmt"] == "yuv420p"
            && s["start_time"]
                .as_str()
                .is_some_and(|t| t.parse::<f64>() == Ok(0.0))
            && matches!(
                s["field_order"].as_str(),
                None | Some("progressive" | "unknown")
            )
            && matches!(
                s["color_space"].as_str(),
                None | Some("unknown" | "smpte170m" | "bt470bg")
            )
            && matches!(s["color_range"].as_str(), None | Some("unknown" | "tv"))
            && matches!(
                s["chroma_location"].as_str(),
                None | Some("left" | "unspecified")
            )
            && s["side_data_list"]
                .as_array()
                .is_none_or(|a| a.iter().all(|d| d["rotation"].as_i64().unwrap_or(0) == 0)))
    }
    pub fn probe(&self, path: &Path) -> Result<MediaInfo, String> {
        self.probe_cancellable(path, &Cancellation::default())
    }

    pub fn probe_cancellable(
        &self,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<MediaInfo, String> {
        cancel.check()?;
        let file = media_file(path)?;
        let mut cmd = self.command(true)?;
        cmd.args([
            "-show_entries",
            FIELDS,
            "-of",
            "json",
            "-protocol_whitelist",
            "file",
        ])
        .arg(file);
        let bytes = run(&mut cmd, Duration::from_secs(30), cancel, |input| {
            bounded(input, MAX_JSON)
        })?;
        parse(&bytes)
    }

    pub fn waveform(&self, path: &Path, bins: usize) -> Result<Vec<f32>, String> {
        self.waveform_cancellable(path, bins, &Cancellation::default())
    }

    pub fn waveform_cancellable(
        &self,
        path: &Path,
        bins: usize,
        cancel: &Cancellation,
    ) -> Result<Vec<f32>, String> {
        let info = self.probe_cancellable(path, cancel)?;
        if !info.has_audio {
            return Ok(Vec::new());
        }
        self.waveform_range(path, bins, 0., info.duration, cancel)
    }

    /// The caller already knows the input has an audio stream. Read only this
    /// range, keeping a fixed amount of PCM regardless of source duration.
    pub fn waveform_range(
        &self,
        path: &Path,
        bins: usize,
        start: f64,
        end: f64,
        cancel: &Cancellation,
    ) -> Result<Vec<f32>, String> {
        cancel.check()?;
        let duration = end - start;
        if bins == 0 || start < 0.0 || !duration.is_finite() || duration <= 0.0 {
            return Ok(vec![]);
        }
        let file = media_file(path)?;
        let mut cmd = self.command(false)?;
        cmd.args([
            "-ss",
            &number(start),
            "-threads",
            "1",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(file)
        .args([
            "-t",
            &number(duration),
            "-map",
            "0:a:0",
            "-vn",
            "-filter_threads",
            "1",
            "-ac",
            "1",
            "-af",
            "aresample=async=1:first_pts=0",
            "-ar",
            "8000",
            "-f",
            "f32le",
            "pipe:1",
        ]);
        let bins = bins.min(200_000);
        let timeout = Duration::from_secs_f64(30. + duration.min(7. * 86400.));
        run(&mut cmd, timeout, cancel, |mut input| {
            let mut peaks = vec![0_f32; bins];
            let mut bytes = vec![0; 8192 * 4];
            let scale = bins as f64 / (8000. * duration);
            let mut offset = 0_usize;
            let mut index = 0_u64;
            loop {
                let n = input
                    .read(&mut bytes[offset..])
                    .map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                let used = offset + n;
                for sample in bytes[..used].chunks_exact(4) {
                    let value = f32::from_le_bytes(sample.try_into().unwrap());
                    if !value.is_finite() {
                        return Err("Invalid waveform sample".into());
                    }
                    let bin = ((index as f64 * scale) as usize).min(bins - 1);
                    peaks[bin] = peaks[bin].max(value.abs().min(1.0));
                    index += 1;
                }
                offset = used % 4;
                bytes.copy_within(used - offset..used, 0);
            }
            if offset != 0 {
                return Err("Incomplete waveform sample".into());
            }
            Ok(peaks)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn short_preroll_requires_unambiguous_zero_based_timestamps() {
        let valid = "packet,0,0,0,1,K__\npacket,2,0.033333,1,1,___\npacket,1,0.016667,2,1,___\nstream,h264,High,2,yuv420p,progressive,60/1,1/60,0,3\nformat,0\n";
        let accepts = |s: &str| recording_grid(s.as_bytes(), 60., 3).is_some();
        assert!(accepts(valid)); // Packet order may differ from display order.
        for (old, new) in [
            ("0.016667", "0.01670"),
            ("0.016667", "0.033333"),
            ("0.016667", "NaN"),
            ("60/1", "30/1"),
            ("60/1", "60/0"),
            ("1/60,0", "1/60,1"),
            ("format,0", "format,-0.020"),
            ("format,0\n", ""),
            ("packet,0,0,0,1,K__\n", ""),
        ] {
            assert!(!accepts(&valid.replace(old, new)));
        }
    }

    #[test]
    fn seek_interval_requires_regular_sync_samples_in_presentation_order() {
        let packets = |bad: Option<(usize, &str)>| {
            let mut bytes = String::new();
            for id in [0, 2, 1, 3, 4, 6, 5, 7, 8, 10, 9, 11, 12, 14, 13] {
                let mut flag = if id % 4 == 0 { "K__" } else { "___" };
                if let Some((i, forced)) = bad && id == i {
                    flag = forced;
                }
                bytes.push_str(&format!("packet,{id},{:.6},0,1,{flag}\n", id as f64 / 60.));
            }
            bytes.push_str("stream,h264,High,2,yuv420p,progressive,60/1,1/60,0,15\nformat,0\n");
            bytes
        };
        let valid = packets(None);
        let (direct, key_interval) = recording_grid(valid.as_bytes(), 60., 15).unwrap();
        assert!(!direct);
        assert_eq!(key_interval, 4);
        let scan = RecordingScan { regular: true, key_interval, ..Default::default() };
        assert!(scan.same_gop(4, 7) && scan.same_gop(12, 14));
        assert!(!scan.same_gop(3, 4) && !scan.same_gop(4, 8));
        for bad in [(0, "___"), (3, "K__"), (4, "___"), (7, "_D_"), (8, "___")] {
            let bytes = packets(Some(bad));
            // Irregular sync flags do not change the existing grid verdict.
            assert_eq!(recording_grid(bytes.as_bytes(), 60., 15), Some((false, 0)));
        }
        assert!(recording_grid(valid.as_bytes(), 30., 15).is_none());
        assert!(recording_grid(valid.as_bytes(), 60., 16).is_none());
        assert!(recording_grid(valid.replace("0.050000", "0.052000").as_bytes(), 60., 15).is_none());
    }

    #[test]
    fn direct_scrub_requires_monotonic_ticks_stable_duration_and_a_keyframe() {
        let valid = "packet,0,0,0,2,K__\npacket,2,0.016667,2,2,___\npacket,4,0.033333,4,2,___\nstream,h264,High 4:4:4 Predictive,0,yuv420p,progressive,60/1,1/120,0,6\nformat,0\n";
        let direct = |s: &str| recording_grid(s.as_bytes(), 60., 3).is_some_and(|(ok, _)| ok);
        assert!(direct(valid));
        for (old, new) in [
            ("K__", "___"),
            ("___", "_D_"),
            ("2,0.016667,2", "2,0.016667,1"),
            ("4,0.033333", "4,0.016667"),
            ("4,0.033333", "5,0.033333"),
            ("2,2,___", "2,3,___"),
            ("Predictive,0", "Predictive,1"),
            ("progressive", "tt"),
            ("60/1", "60000/1001"),
            ("1/120", "1/1000"),
            ("1/120,0", "1/120,0.0001"),
            ("0,6", "0,5"),
            ("format,0", "format,-0.1"),
            (
                "packet,2,0.016667,2,2,___\npacket,4,0.033333,4",
                "packet,4,0.033333,4,2,___\npacket,2,0.016667,2",
            ),
        ] {
            assert!(!direct(&valid.replace(old, new)), "accepted {old} => {new}");
        }
        let fractional = "packet,0,0,0,1001,K__\nstream,h264,High 4:4:4 Predictive,0,yuv420p,progressive,60000/1001,1/60000,0,1001\nformat,0\n";
        assert_eq!(
            recording_grid(fractional.as_bytes(), 60000. / 1001., 1),
            Some((false, 0))
        );
    }

    #[test]
    fn rational_video_duration_prevents_extra_cfr_tail_without_trimming_real_edits() {
        let mut stream = json!({"duration":"5.816667","duration_ts":349_000,"time_base":"1/60000"});
        let seconds = video_seconds(&stream).unwrap();
        assert_eq!(seconds, 349. / 60.);
        assert_eq!(((seconds - 0.70) * 60. - 1e-7).ceil(), 307.);
        stream["duration_ts"] = json!(349_001);
        stream["duration"] = json!("5.816683");
        assert_eq!(
            ((video_seconds(&stream).unwrap() - 0.70) * 60. - 1e-7).ceil(),
            308.
        );
        for base in ["1/0", "no", "0/1", "-1/60000", "1/1000"] {
            stream["time_base"] = json!(base);
            assert_eq!(video_seconds(&stream), Some(5.816683));
        }
    }

    #[test]
    fn stream_selection_rotation_fps_and_duration_fallbacks() {
        let mut data = json!({
            "format":{"duration":"7.5"},
            "streams":[
                {"codec_type":"video","disposition":{"attached_pic":1}},
                {"codec_type":"audio","duration":"3.0"},
                {"codec_type":"video","disposition":{"attached_pic":0},"duration":"2.5",
                  "width":640,"height":360,"avg_frame_rate":"0/0","r_frame_rate":"30000/1001",
                  "side_data_list":[{"rotation":-90}]}
            ]
        });
        let inspect = |data: &Value| parse(data.to_string().as_bytes()).unwrap();
        assert_eq!(
            inspect(&data),
            MediaInfo {
                width: 360,
                height: 640,
                duration: 2.5,
                fps: 30000.0 / 1001.0,
                has_audio: true
            }
        );
        data["streams"][2]["duration"] = json!("N/A");
        data["streams"][2]["r_frame_rate"] = json!("241/1");
        assert_eq!(inspect(&data).duration, 7.5);
        assert_eq!(inspect(&data).fps, 30.);
        data["streams"][2]["avg_frame_rate"] = json!("240/1");
        assert_eq!(inspect(&data).fps, 240.);
        data["streams"].as_array_mut().unwrap().pop();
        assert_eq!(inspect(&data).width, 0);
        assert!(inspect(&data).has_audio);
    }

    #[test]
    fn dimensions_duration_and_metadata_caps() {
        for (w, h, valid) in [
            (0, 2, false),
            (1, 1, true),
            (16384, 4096, true),
            (16384, 4097, false),
            (16385, 1, false),
            (1, 16385, false),
            (8192, 8192, true),
            (8193, 8192, false),
        ] {
            let v = json!({"streams":[{"codec_type":"video","width":w,"height":h,"duration":"1","disposition":{"attached_pic":0}}]});
            assert_eq!(parse(v.to_string().as_bytes()).is_ok(), valid);
        }
        for time in ["0", "-1", "NaN", "Infinity", "N/A"] {
            let v = json!({"format":{"duration":time},"streams":[{"codec_type":"audio"}]});
            assert!(parse(v.to_string().as_bytes()).is_err());
        }
        assert!(parse(br#"{"streams":[]}"#).is_err());
        assert!(bounded(std::io::repeat(1), MAX_JSON).is_err());
    }
}
