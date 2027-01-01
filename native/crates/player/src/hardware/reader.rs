//! Local, video-only Source Reader. Each sample owns its DXGI subresource
//! until the renderer has copied it on the same protected immediate context.
use std::{marker::PhantomData, path::Path, rc::Rc};
use windows::{
    Win32::{
        Foundation::E_INVALIDARG,
        Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_NV12},
        Media::MediaFoundation::*,
        System::Com::*,
    },
    core::{Error, GUID, HSTRING, IUnknown, Interface, Result},
};

fn invalid(msg: &str) -> Error {
    Error::new(E_INVALIDARG, msg)
}
pub struct Session(PhantomData<Rc<()>>);
impl Session {
    pub fn new() -> Result<Self> {
        // SAFETY: COM and MF are balanced on the current thread. The !Send
        // guard is dropped last after the manager, reader and samples.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(e);
            }
        }
        Ok(Session(PhantomData))
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}
pub fn manager(device: &ID3D11Device) -> Result<IMFDXGIDeviceManager> {
    let mut token = 0;
    let mut handle = None;
    // SAFETY: renderer creates its own non-SINGLETHREADED device. Protect the
    // context before exposing it to any Media Foundation worker.
    unsafe {
        let protected: ID3D11Multithread = device.cast()?;
        let _ = protected.SetMultithreadProtected(true);
        if !protected.GetMultithreadProtected().as_bool() {
            return Err(invalid("Unprotected video device"));
        }
        MFCreateDXGIDeviceManager(&mut token, &mut handle)?;
        let handle = handle.ok_or_else(|| invalid("DXGI manager"))?;
        handle.ResetDevice(device, token)?;
        Ok(handle)
    }
}
pub fn attrs(manager: &IMFDXGIDeviceManager, kind: &GUID) -> Result<IMFAttributes> {
    let mut props = None;
    unsafe {
        MFCreateAttributes(&mut props, 5)?;
        let a = props.ok_or_else(|| invalid("MF attributes"))?;
        a.SetUnknown(kind, manager)?;
        a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        a.SetUINT32(&MF_READWRITE_D3D_OPTIONAL, 0)?;
        Ok(a)
    }
}
pub fn media(kind: &GUID, w: u32, h: u32, n: u32, d: u32) -> Result<IMFMediaType> {
    unsafe {
        let video = MFCreateMediaType()?;
        video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        video.SetGUID(&MF_MT_SUBTYPE, kind)?;
        video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        video.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        video.SetUINT64(&MF_MT_FRAME_RATE, ((n as u64) << 32) | d as u64)?;
        video.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        Ok(video)
    }
}
/// Decoder surfaces can be padded to 16 rows. Only accept an explicit,
/// top-left aperture matching the unscaled FFmpeg dimensions. No implicit
/// crop, repositioning or aspect correction on a mid-stream format change.
fn valid_layout(t: &IMFMediaType, display: u64) -> Result<bool> {
    unsafe {
        if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12
            || t.GetUINT32(&MF_MT_PAN_SCAN_ENABLED).unwrap_or_default() != 0
        {
            return Ok(false);
        }
        let actual = t.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((display >> 32) as u32, display as u32);
        let (cw, ch) = ((actual >> 32) as u32, actual as u32);
        let mut explicit = false;
        for key in [MF_MT_GEOMETRIC_APERTURE, MF_MT_MINIMUM_DISPLAY_APERTURE] {
            if let Ok(length) = t.GetBlobSize(&key) {
                // MFVideoArea consists of two MFOffset fields (16.16),
                // followed by a SIZE. Decode fixed layout without pointer casts.
                if length != 16 {
                    return Ok(false);
                }
                let mut bytes = [0u8; 16];
                t.GetBlob(&key, &mut bytes, None)?;
                if bytes[..8] != [0; 8]
                    || bytes[8..12] != w.to_le_bytes()
                    || bytes[12..] != h.to_le_bytes()
                {
                    return Ok(false);
                }
                explicit = true;
            }
        }
        Ok(actual == display
            || (explicit && cw == w.next_multiple_of(16) && ch == h.next_multiple_of(16)))
    }
}
const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
pub struct Reader {
    source: IMFSourceReader,
    pub _manager: IMFDXGIDeviceManager,
    owner: IUnknown,
    _session: Session,
    dimensions: u64,
    fps: f64,
    start: Option<i64>,
    next: u64,
    after_seek: bool,
}
pub struct Frame {
    lease: IMFSample,
    pub pts: i64,
}
impl Reader {
    pub fn open(path: &Path, device: &ID3D11Device, w: u32, h: u32, fps: f64) -> Result<Self> {
        Self::with_latency(path, device, w, h, fps, false)
    }
    pub fn with_latency(
        path: &Path, device: &ID3D11Device, w: u32, h: u32, fps: f64, low_latency: bool,
    ) -> Result<Self> {
        let path = path
            .canonicalize()
            .map_err(|_| invalid("Local video is unavailable"))?;
        if !path.is_file()
            || !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("mp4"))
        {
            return Err(invalid("Unsupported local container"));
        }
        let raw = path.to_str().ok_or_else(|| invalid("Non-Unicode path"))?;
        let drive = raw.strip_prefix(r"\\?\").unwrap_or(raw);
        if drive.as_bytes().get(1..3) != Some(b":\\") || !drive.as_bytes()[0].is_ascii_alphabetic()
        {
            return Err(invalid("Local drive required"));
        }
        let session = Session::new()?;
        let manager = manager(device)?;
        let a = attrs(&manager, &MF_SOURCE_READER_D3D_MANAGER)?;
        if low_latency {
            unsafe { a.SetUINT32(&MF_LOW_LATENCY, 1)?; }
        }
        // SAFETY: a canonical local path never enters the URL as a scheme.
        // Reject size, timing, rotation and decoder changes before use.
        unsafe {
            let source = MFCreateSourceReaderFromURL(&HSTRING::from(drive), &a)?;
            source.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            source.SetStreamSelection(VIDEO, true)?;
            let native = source.GetNativeMediaType(VIDEO, 0)?;
            let rate = native.GetUINT64(&MF_MT_FRAME_RATE)?;
            let (n, d) = ((rate >> 32) as u32, rate as u32);
            if d == 0
                || n == 0
                || !fps.is_finite()
                || ((n as f64) / (d as f64) - fps).abs() > 1e-6
                || native.GetUINT64(&MF_MT_FRAME_SIZE)? != ((w as u64) << 32) | h as u64
                || native.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_H264
                || native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or_default() != 0
            {
                return Err(invalid("Incompatible coded video or frame rate"));
            }
            source.SetCurrentMediaType(VIDEO, None, &media(&MFVideoFormat_NV12, w, h, n, d)?)?;
            let t = source.GetCurrentMediaType(VIDEO)?;
            if !valid_layout(&t, ((w as u64) << 32) | h as u64)? {
                return Err(invalid("Non-native decoder layout"));
            }
            Ok(Self {
                source,
                _manager: manager,
                owner: device.cast()?,
                _session: session,
                dimensions: ((w as u64) << 32) | h as u64,
                fps,
                start: None,
                next: 0,
                after_seek: false,
            })
        }
    }
    /// Preview-only random access. MF is allowed to land at an earlier sync
    /// sample. Derive the actual ordinal from its PTS, never from the request.
    pub fn reposition(&mut self, index: u64) -> Result<()> {
        let origin = self.start.ok_or_else(|| invalid("Missing source origin"))?;
        let pts = origin
            .checked_add((index as f64 * 10_000_000. / self.fps).floor() as i64)
            .ok_or_else(|| invalid("Time overflow"))?;
        let position = StructuredStorage::PROPVARIANT::from(pts);
        unsafe {
            self.source.SetCurrentPosition(&GUID::zeroed(), &position)?;
        }
        self.after_seek = true;
        Ok(())
    }
    // Cancellation may fall between SetCurrentPosition and ReadSample.
    pub fn pending_seek(&self) -> bool {
        self.after_seek
    }
    pub fn next(&mut self) -> Result<Option<Frame>> {
        let (mut pts, mut flags, mut next) = (0, 0, None);
        // SAFETY: synchronous source reader. The returned sample owns the
        // array slice addressed by GetSubresourceIndex until copy submission.
        unsafe {
            self.source.ReadSample(
                VIDEO,
                0,
                None,
                Some(&mut flags),
                Some(&mut pts),
                Some(&mut next),
            )?;
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
            if self.next == 0 && flags == MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 {
                let mt = self.source.GetCurrentMediaType(VIDEO)?;
                if valid_layout(&mt, self.dimensions)? {
                    flags = 0;
                }
            }
            if flags != 0 {
                return Err(invalid(&format!(
                    "Decoder discontinuity {flags:#x} at {}",
                    self.next
                )));
            }
            let sample = next.ok_or_else(|| invalid("Missing sample"))?;
            let origin = *self.start.get_or_insert(pts);
            let relative = pts
                .checked_sub(origin)
                .ok_or_else(|| invalid("Time overflow"))?;
            if self.after_seek {
                if relative < 0 {
                    return Err(invalid("Negative presentation time"));
                }
                self.next = (relative as f64 * self.fps / 10_000_000.).round() as u64;
                self.after_seek = false;
            }
            let ideal = (self.next as f64 * 10_000_000. / self.fps).round() as i64;
            if sample.GetSampleTime()? != pts || relative.abs_diff(ideal) > 1 {
                return Err(invalid("Source is not constant frame rate"));
            }
            self.next += 1;
            Ok(Some(Frame { lease: sample, pts: relative }))
        }
    }

    /// Keep the sample alive through upload. Preroll needs only the validated
    /// timestamp, so never request a DXGI resource for a discarded sample.
    pub fn surface(&self, frame: &Frame) -> Result<(ID3D11Texture2D, u32)> {
        unsafe {
            let surface: IMFDXGIBuffer = frame.lease.GetBufferByIndex(0)?.cast()?;
            let mut texture = None::<ID3D11Texture2D>;
            surface.GetResource(&ID3D11Texture2D::IID, (&raw mut texture).cast())?;
            let texture = texture.ok_or_else(|| invalid("Empty decoder texture"))?;
            let mut info = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut info);
            let index = surface.GetSubresourceIndex()?;
            if self.owner != texture.GetDevice()?.cast::<IUnknown>()?
                || info.Format != DXGI_FORMAT_NV12
                || info.ArraySize <= index
            {
                return Err(invalid("Incompatible decoder surface"));
            }
            Ok((texture, index))
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            let _ = self.source.Flush(VIDEO);
        }
    }
}
