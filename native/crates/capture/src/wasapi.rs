//! Device polling happens on the owning MTA only. The microphone and passive
//! speaker monitor have separate lifetimes from a recording loopback stream.
use super::{
    Result,
    device::{
        Kind,
        native::{Com, endpoint},
    },
};
use mio_audio::{RATE, microphone::{packet_start, qpc_frame}};
use windows::Win32::{Media::Audio::*, System::Com::CLSCTX_ALL};

pub(crate) fn now() -> i64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let mut t = 0;
    let mut f = 0;
    unsafe {
        QueryPerformanceCounter(&mut t);
        QueryPerformanceFrequency(&mut f);
    }
    qpc_frame(((t as i128 * 10_000_000) / f.max(1) as i128) as i64)
}
const MAX_BUFFER_FRAMES: i64 = 2 * RATE;
// A valid timestamp is at most one second old. The fallback uses the previous
// packet only within 50 ms of (now - length), even at maximum buffer size.
pub(crate) const MAX_PACKET_AGE: i64 = MAX_BUFFER_FRAMES + RATE / 20;

fn position(next: &mut i64, ticks: i64, wall: i64, frames: usize, flags: u32) -> i64 {
    // A reported discontinuity breaks the previous packet's prediction.
    // A valid QPC still wins. Never rewind the predictor on a delayed packet.
    let previous = if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
        0
    } else {
        *next
    };
    let first = packet_start(
        ticks,
        wall,
        previous,
        frames,
        flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0,
    );
    *next = (*next).max(first + frames as i64);
    first
}

pub(crate) struct Stream {
    packets: IAudioCaptureClient,
    client: IAudioClient,
    _device: IMMDevice,
    _com: Com,
    scratch: Vec<i16>,
    channels: usize,
    next: i64,
}
impl Stream {
    pub fn open(kind: Kind, id: &str) -> Result<Self> {
        let com = Com::init()?;
        let device = endpoint(kind, id)?;
        let channels = if kind == Kind::Microphone { 1 } else { 2 };
        let format = WAVEFORMATEX {
            wFormatTag: 1,
            nChannels: channels,
            nSamplesPerSec: 48000,
            nAvgBytesPerSec: 48000 * channels as u32 * 2,
            nBlockAlign: channels * 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut flags =
            AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if kind == Kind::Speakers {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        unsafe {
            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| e.to_string())?;
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, &format, None)
                .map_err(|e| e.to_string())?;
            let packets = client.GetService().map_err(|e| e.to_string())?;
            let capacity = client.GetBufferSize().map_err(|e| e.to_string())? as usize;
            if capacity == 0 || capacity > MAX_BUFFER_FRAMES as usize {
                return Err("音频端点缓冲大小无效".into());
            }
            let scratch = vec![0; capacity * channels as usize];
            client.Start().map_err(|e| e.to_string())?;
            Ok(Self {
                packets,
                client,
                _device: device,
                _com: com,
                scratch,
                channels: channels as usize,
                next: 0,
            })
        }
    }
    pub fn packet(&mut self) -> Result<Option<(i64, &[i16])>> {
        Ok(self.packet_with_discontinuity()?.map(|(t, pcm, _)| (t, pcm)))
    }
    pub(crate) fn packet_with_discontinuity(&mut self) -> Result<Option<(i64, &[i16], bool)>> {
        unsafe {
            if self
                .packets
                .GetNextPacketSize()
                .map_err(|e| e.to_string())?
                == 0
            {
                return Ok(None);
            }
            let (mut raw, mut count, mut flags, mut ticks) = (std::ptr::null_mut(), 0, 0, 0);
            self.packets
                .GetBuffer(&mut raw, &mut count, &mut flags, None, Some(&mut ticks))
                .map_err(|e| e.to_string())?;
            let n = count as usize * self.channels;
            let valid = copy_packet(&mut self.scratch, raw, n, flags);
            self.packets
                .ReleaseBuffer(count)
                .map_err(|e| e.to_string())?;
            if !valid {
                return Err("无效的音频包".into());
            }
            let first = position(&mut self.next, ticks as i64, now(), count as usize, flags);
            let discontinuity = flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0;
            Ok(Some((first, &self.scratch[..n], discontinuity)))
        }
    }
}
/// When not silent, WASAPI supplies at least n PCM16 samples until ReleaseBuffer.
unsafe fn copy_packet(dst: &mut [i16], raw: *const u8, n: usize, flags: u32) -> bool {
    if n > dst.len() {
        return false;
    }
    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
        dst[..n].fill(0);
    } else if raw.is_null() {
        return false;
    } else {
        unsafe {
            std::ptr::copy_nonoverlapping(raw, dst.as_mut_ptr().cast::<u8>(), n * 2);
        }
    }
    true
}
#[test]
fn silent_and_invalid_packets_and_qpc_jumps() {
    use mio_audio::microphone::qpc_frame;
    let pcm = [123i16, -99, 2, 4];
    let mut target = [999; 4];
    unsafe {
        assert!(copy_packet(&mut target, pcm.as_ptr().cast(), 4, 0));
        assert_eq!(target, pcm);
        assert!(copy_packet(
            &mut target,
            std::ptr::null(),
            2,
            AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
        ));
        assert_eq!(target, [0, 0, 2, 4]);
        assert!(!copy_packet(&mut target, std::ptr::null(), 2, 0));
        assert!(!copy_packet(&mut target, pcm.as_ptr().cast(), 5, 0));
    }
    assert_eq!((qpc_frame(104), qpc_frame(105)), (0, 1));
    let now = 96000;
    let estimate = now - 480;
    assert_eq!(packet_start(10_000_000, now, 0, 480, false), 48000);
    for (qpc, bad) in [(9_999_000, false), (20_000_000, false), (10_000_000, true)] {
        for (previous, expected) in [
            (0, estimate),
            (estimate + 1, estimate),
            (estimate - 2399, estimate - 2399),
            (estimate - 2400, estimate),
        ] {
            assert_eq!(packet_start(qpc, now, previous, 480, bad), expected);
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

#[test]
fn long_clock_discontinuity_retains_gap_and_late_packets_do_not_rewind() {
    let base = 170 * 86_400 * RATE;
    let qpc = |samples: i64| ((samples as i128 * 10_000_000 + 24_000) / RATE as i128) as i64;
    let lost = AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32;
    let bad = AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32;
    let mut next = base;
    assert_eq!(position(&mut next, 0, base + 960, 480, bad), base);
    // A missing 480-frame block must not be collapsed by jitter smoothing.
    assert_eq!(position(&mut next, 0, base + 1440, 480, lost | bad), base + 960);
    assert_eq!(next, base + 1440);
    assert_eq!(position(&mut next, qpc(base), base + 1500, 480, 0), base);
    assert_eq!(next, base + 1440);
    assert_eq!(position(&mut next, 0, base + 2040, 480, bad), base + 1440);
    let packet = base + 2201;
    assert_eq!(position(&mut next, qpc(packet), base + 3100, 480, lost), packet);
    assert_eq!(next, packet + 480);
}
