use super::*;
use std::path::Path;
use windows::core::{GUID, HSTRING};

const RATE: u32 = 48_000;
fn ticks(frame: u64, rate: u32) -> i64 {
    ((frame as u128 * 10_000_000 + rate as u128 / 2) / rate as u128) as i64
}
fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}
fn attributes(count: u32) -> WinResult<IMFAttributes> {
    let mut a = None;
    unsafe {
        MFCreateAttributes(&mut a, count)?;
    }
    Ok(a.unwrap())
}
fn video(w: u32, h: u32, fps: u32, kind: &GUID) -> WinResult<IMFMediaType> {
    unsafe {
        let v = MFCreateMediaType()?;
        v.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        v.SetGUID(&MF_MT_SUBTYPE, kind)?;
        v.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        v.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
        v.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
        v.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        if *kind == MFVideoFormat_H264 {
            v.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            // The H.264 sink requires a nominal rate even in quality mode.
            let nominal = (w as u64 * h as u64 * fps as u64 / 8).clamp(1_000_000, u32::MAX as u64);
            v.SetUINT32(&MF_MT_AVG_BITRATE, nominal as u32)?;
        } else {
            v.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?;
        }
        Ok(v)
    }
}
fn audio(encoded: bool) -> WinResult<IMFMediaType> {
    unsafe {
        let a = MFCreateMediaType()?;
        a.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        a.SetGUID(
            &MF_MT_SUBTYPE,
            if encoded {
                &MFAudioFormat_AAC
            } else {
                &MFAudioFormat_PCM
            },
        )?;
        a.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
        a.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
        a.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        a.SetUINT32(
            &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            if encoded { 192000 / 8 } else { RATE * 4 },
        )?;
        if !encoded {
            a.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
        }
        Ok(a)
    }
}
struct Output {
    sink: IMFMediaSink,
    file: IMFByteStream,
}
impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            let _ = self.sink.Shutdown();
            let _ = self.file.Close();
        }
    }
}
pub(super) struct Sink {
    writer: IMFSinkWriter,
    _output: Output,
    _manager: IMFDXGIDeviceManager,
    video: u32,
    audio: Option<u32>,
    fps: u32,
    frames: u64,
    samples: u64,
}
impl Sink {
    pub fn new(
        gpu: &Gpu,
        path: &Path,
        w: u32,
        h: u32,
        fps: u32,
        speakers: bool,
    ) -> WinResult<Self> {
        unsafe {
            let mut reset = 0;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut reset, &mut manager)?;
            let manager = manager.unwrap();
            manager.ResetDevice(&gpu.device, reset)?;
            let attrs = attributes(4)?;
            attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &manager)?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            attrs.SetUINT32(&MF_READWRITE_DISABLE_CONVERTERS, 0)?;
            let file = MFCreateFile(
                MF_ACCESSMODE_WRITE,
                MF_OPENMODE_FAIL_IF_EXIST,
                MF_FILEFLAGS_NONE,
                &HSTRING::from(path),
            )?;
            let compressed = video(w, h, fps, &MFVideoFormat_H264)?;
            let aac = if speakers { Some(audio(true)?) } else { None };
            let sink = MFCreateFMPEG4MediaSink(&file, &compressed, aac.as_ref())?;
            let output = Output { sink, file };
            let writer = MFCreateSinkWriterFromMediaSink(&output.sink, &attrs)?;
            let params = attributes(2)?;
            params.SetUINT32(
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_Quality.0 as u32,
            )?;
            params.SetUINT32(&CODECAPI_AVEncCommonQuality, 82)?;
            let mut vs = None;
            let mut sound = None;
            for i in 0..output.sink.GetStreamSinkCount()? {
                let kind = output
                    .sink
                    .GetStreamSinkByIndex(i)?
                    .GetMediaTypeHandler()?
                    .GetMajorType()?;
                if kind == MFMediaType_Video {
                    vs = Some(i);
                }
                if kind == MFMediaType_Audio {
                    sound = Some(i);
                }
            }
            let vs = vs.ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL)
            })?;
            writer.SetInputMediaType(vs, &video(w, h, fps, &MFVideoFormat_ARGB32)?, &params)?;
            if let Some(index) = sound {
                writer.SetInputMediaType(index, &audio(false)?, None)?;
            }
            writer.BeginWriting()?;
            Ok(Self {
                writer,
                _output: output,
                _manager: manager,
                video: vs,
                audio: sound,
                fps,
                frames: 0,
                samples: 0,
            })
        }
    }
    pub fn frame(&mut self, texture: &ID3D11Texture2D) -> WinResult<()> {
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
            buffer.SetCurrentLength(buffer.GetMaxLength()?)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            let start = ticks(self.frames, self.fps);
            sample.SetSampleTime(start)?;
            sample.SetSampleDuration(ticks(self.frames + 1, self.fps) - start)?;
            self.writer.WriteSample(self.video, &sample)?;
            self.frames += 1;
            Ok(())
        }
    }
    pub fn pcm(&mut self, stereo: &[i16]) -> WinResult<()> {
        let Some(index) = self.audio else {
            return Ok(());
        };
        if stereo.is_empty() {
            return Ok(());
        }
        assert!(stereo.len().is_multiple_of(2) && stereo.len() <= 2 * RATE as usize);
        let bytes = size_of_val(stereo) as u32;
        let count = stereo.len() as u64 / 2;
        unsafe {
            let buf = MFCreateMemoryBuffer(bytes)?;
            let mut data = std::ptr::null_mut();
            buf.Lock(&mut data, None, None)?;
            std::ptr::copy_nonoverlapping(stereo.as_ptr().cast::<u8>(), data, bytes as usize);
            buf.Unlock()?;
            buf.SetCurrentLength(bytes)?;
            let audio = MFCreateSample()?;
            audio.AddBuffer(&buf)?;
            let start = ticks(self.samples, RATE);
            audio.SetSampleTime(start)?;
            audio.SetSampleDuration(ticks(self.samples + count, RATE) - start)?;
            self.writer.WriteSample(index, &audio)?;
            self.samples += count;
            Ok(())
        }
    }
    pub fn finish(self) -> WinResult<()> {
        unsafe { self.writer.Finalize() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(path: &Path, dir: &Path, expected: f64, foreign: f64) {
        let actual = crate::files::ffmpeg(dir)
            .args(["-protocol_whitelist", "file", "-i"])
            .arg(path)
            .args([
                "-map", "0:a:0", "-ar", "48000", "-ac", "1", "-f", "s16le", "pipe:1",
            ])
            .stdout(std::process::Stdio::piped())
            .output()
            .unwrap();
        assert!(actual.status.success());
        let signal: Vec<f64> = actual
            .stdout
            .chunks_exact(2)
            .map(|v| i16::from_le_bytes([v[0], v[1]]) as f64)
            .collect();
        assert!(signal.len() >= 96000);
        let power = |frequency: f64| {
            let (mut x, mut y) = (0., 0.);
            for (i, v) in signal[12000..60000].iter().enumerate() {
                let (s, c) = (std::f64::consts::TAU * frequency * i as f64 / 48000.).sin_cos();
                x += v * s;
                y += v * c;
            }
            x.hypot(y) / 24000.
        };
        assert!(power(expected) > 3000.);
        assert!(power(foreign) < 40.);
    }
    #[test]
    fn synthetic_d3d11_to_fragmented_mp4() {
        let _rt = Runtime::init().unwrap();
        let gpu = Gpu::create().unwrap();
        let dir = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        let codecs = mio_media::Codecs::open(&dir).unwrap();
        for (audio, mic) in [(false, false), (true, false), (true, true)] {
            let path = std::env::temp_dir()
                .join(format!("capture-synthetic-{}.mp4", uuid::Uuid::new_v4()));
            let mut sink = Sink::new(&gpu, &path, 320, 180, 30, audio).unwrap();
            let mut pixels = vec![255u8; 320 * 180 * 4];
            for i in 0..62 {
                for p in pixels.chunks_exact_mut(4) {
                    p[0] = i * 3;
                    p[1] = if i < 30 { 20 } else { 240 };
                }
                let tex = gpu.texture(320, 180, Some(&pixels)).unwrap();
                sink.frame(&tex).unwrap();
                if audio {
                    let pcm = (0..3200)
                        .map(|j| {
                            (4000. * (std::f64::consts::TAU * (j / 2) as f64 / 100.).sin()) as i16
                        })
                        .collect::<Vec<_>>();
                    sink.pcm(&pcm).unwrap();
                }
            }
            sink.finish().unwrap();
            let info = codecs.probe(&path).unwrap();
            assert_eq!((info.width, info.height, info.has_audio), (320, 180, audio));
            assert!(
                (info.duration - 62. / 30.).abs() < 0.08,
                "{}",
                info.duration
            );
            assert!(
                std::fs::read(&path)
                    .unwrap()
                    .windows(4)
                    .any(|w| w == b"moof")
            );
            assert!(codecs.frame_png(&path, 1.).is_ok());
            if audio {
                tone(&path, &dir, 480., 1200.);
            }
            if mic {
                let stage = crate::files::stage(&path, uuid::Uuid::new_v4());
                crate::microphone::tests::encode_tone(&dir, &stage, 1200., 62 * 1600);
                tone(&stage, &dir, 1200., 480.);
                std::fs::remove_file(stage).unwrap();
            }
            std::fs::remove_file(path).unwrap();
        }
    }
}
