//! The renderer, swap chain and all decoder views belong to one render thread.
//! Export reuses exactly the same selection and project clock as the monitor.
use super::*;
use crate::hardware::Hardware;
use mio_media::Codecs;
use mio_pointer::PointerTrack;
use mio_scene::NativeRenderer;
use present::Presenter;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, sync_channel},
    thread::JoinHandle,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Preview(u32),
    Movie {
        width: u32,
        height: u32,
        fps: u32,
        read_ahead: Option<u64>,
    },
}
impl Output {
    pub fn spec(self, m: &Model) -> Result<(Spec, Grid)> {
        let (width, height, camera_edge, limit, fps) = match self {
            Self::Preview(long) => {
                let (w, h) = preview_size(m, long);
                (
                    w,
                    h,
                    long,
                    long.min((long as f64 * m.width as f64 / m.height as f64).ceil() as u32),
                    0,
                )
            }
            Self::Movie {
                width, height, fps, ..
            } => {
                if fps == 0 {
                    return Err("无效帧率".into());
                }
                (width, height, width.min(height), m.width, fps)
            }
        };
        let grid = Grid::source(m, limit)?;
        let spec = Spec {
            width,
            height,
            source_width: grid.width,
            source_height: grid.height,
            camera_edge,
            fps,
        };
        spec.validate()?;
        Ok((spec, grid))
    }
}
type Pixels = Arc<Vec<u8>>;
struct ReadAhead {
    rx: Option<Receiver<(u64, Result<Pixels>)>>,
    task: Option<JoinHandle<()>>,
}
impl ReadAhead {
    fn new(mut decoder: Decoder, fps: u32, count: u64) -> Result<Self> {
        let (tx, rx) = sync_channel(0);
        let task = std::thread::Builder::new()
            .name("mio-source".into())
            .spawn(move || {
                for index in 0..count {
                    let frame = decoder.frame(index as f64 / fps as f64, false);
                    let failed = frame.is_err();
                    if tx.send((index, frame)).is_err() || failed {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            rx: Some(rx),
            task: Some(task),
        })
    }
    fn get(&self, index: u64) -> Result<Pixels> {
        let (i, data) = self
            .rx
            .as_ref()
            .unwrap()
            .recv()
            .map_err(|_| "源帧读取已中断")?;
        if index != i {
            return Err("源帧读取次序错误".into());
        }
        data
    }
}
impl Drop for ReadAhead {
    fn drop(&mut self) {
        self.rx.take();
        if let Some(t) = self.task.take() {
            let _ = t.join();
        }
    }
}
enum Reader {
    Live(Box<Decoder>),
    Ahead(ReadAhead),
    Retired,
}
enum Renderer {
    Native(Box<NativeRenderer>),
    Compat(Bridge),
    Failed(String),
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub screen: std::time::Duration,
    pub camera: std::time::Duration,
    pub commands: std::time::Duration,
    pub readback: std::time::Duration,
}
#[derive(Clone, Copy)]
struct PreviewRequest<'a> {
    stop: &'a Stop,
    // Called after screen decode, before camera decode and compositing.
    compose: Option<&'a dyn Fn() -> bool>,
    // Given the currently accepted project time, offer a more recent input.
    latest: Option<&'a dyn Fn(f64) -> Option<f64>>,
}

// These are distinct source representations. A downscaled software frame
// cannot stand in for an uploaded, full-resolution MF frame at the same PTS.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ScreenSlot {
    Software(u64),
    Interactive(u64),
}

pub struct Engine {
    pointer_owner: Arc<PointerTrack>,
    software_retry:bool,
    last: Timing,
    pending: Option<(u64, mio_gpu::StagingFrame)>,
    compat_ready: Option<u64>,
    spare: Option<mio_gpu::StagingFrame>,
    presenter: Option<Presenter>,
    staged: bool,
    src: Reader,
    hardware: Option<Hardware>,
    interactive: Option<Hardware>,
    seek_checked: bool,
    scrub_once: bool,
    exact_release: bool,
    surface_seeks: u64,
    decoder_stop: Stop,
    codecs: Codecs,
    grid: Grid,
    prepared: Option<(f64, bool, bool)>,
    #[cfg(test)]
    inject_loss: bool,
    #[cfg(all(test, feature = "desktop-native"))]
    inject_draw_loss: Option<u64>,
    decoded_surfaces: u64,
    last_surface: Option<u64>,
    pipelined: bool,
    transport_error: Option<String>,
    renderer: Renderer,
    webcam: Option<webcam::WebcamSource>,
    stop: Stop,
    path: PathBuf,
    spec: Spec,
    model: Arc<Model>,

    resident: std::sync::Weak<Vec<u8>>,
    // Index belongs exclusively to this engine's decoded screen texture.
    // An inset has its own upload path. Neither cache pins another image.
    resident_slot: Option<ScreenSlot>,
    planar: bool,
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.cancel()
    }
}
fn eligible(m: &Model) -> bool {
    m.visual[2].iter().all(|c| {
        matches!(
            c.detail["Kind"].as_str(),
            Some(
                "spotlight"
                    | "loupe"
                    | "rect"
                    | "dashed"
                    | "arrow"
                    | "line"
                    | "ellipse"
                    | "text"
                    | "blur"
                    | "magnify"
            )
        )
    })
}
impl Engine {
    pub fn new(
        home: &Path,
        model: Arc<Model>,
        pointer: &Arc<PointerTrack>,
        codecs: Codecs,
        output: Output,
        stop: Stop,
    ) -> Result<Self> {
        stop.check()?;
        let (spec, grid) = output.spec(&model)?;
        let decoder_stop = stop.fork()?;
        let mut decoder = Decoder::new(
            model.clone(),
            codecs.clone(),
            grid,
            spec.fps,
            decoder_stop.clone(),
        )?;
        #[cfg(feature="desktop-native")]
        let native = {
            if !eligible(&model){return Err("工程含有未知标注类型".into())}
            mio_scene::configure_native_assets(codecs.component_root())?;
            let make=||NativeRenderer::new_with_pointer(model.clone(),&camera_input(pointer),pointer.clone(),spec.width,spec.height);
            Some(make().or_else(|_|mio_gpu::adapter::with_recovery(2,make))
                .or_else(|_|mio_gpu::adapter::with_recovery(3,make))?)
        };
        #[cfg(not(feature="desktop-native"))]
        let native = if eligible(&model) && mio_scene::configure_native_assets(home).is_ok() {
            NativeRenderer::new_with_pointer(
                model.clone(),
                &camera_input(pointer),
                pointer.clone(),
                spec.width,
                spec.height,
            )
            .ok()
        } else {
            None
        };
        let planar = native.is_some() && decoder.prefer_planar();
        let mut transport_error = None;
        let hardware = if planar && !grid.recording && std::env::var_os("MIO_CPU_DECODE").is_none()
        {
            let path = Path::new(model.metadata["Source"].as_str().ok_or("缺少视频")?);
            Hardware::open(path, grid, native.as_ref().unwrap(), false)
                .map_err(|e| transport_error = Some(e))
                .ok()
        } else {
            None
        };
        let renderer = if let Some(mut gpu) = native {
            gpu.set_wallpaper_dir(&home.join("Wallpapers"));
            Renderer::Native(Box::new(gpu))
        } else {
            Renderer::Compat(Bridge::open(home, &model, spec, stop.clone())?)
        };
        let webcam = if matches!(renderer, Renderer::Native(_)) {
            Some(webcam::WebcamSource::for_output(
                model.clone(),
                codecs.clone(),
                spec,
                stop.clone(),
            )?)
        } else {
            None
        };
        let src = match output {
            Output::Movie {
                fps,
                read_ahead: Some(count),
                ..
            } if hardware.is_none() => Reader::Ahead(ReadAhead::new(decoder, fps, count)?),
            _ => Reader::Live(Box::new(decoder)),
        };
        Ok(Self {
            pointer_owner:pointer.clone(),
            software_retry:false,
            hardware,
            interactive: None,
            seek_checked: false,
            scrub_once: false,
            exact_release: false,
            surface_seeks: 0,
            decoder_stop,
            codecs,
            grid,
            prepared: None,
            #[cfg(test)]
            inject_loss: false,
            #[cfg(all(test, feature = "desktop-native"))]
            inject_draw_loss: None,
            decoded_surfaces: 0,
            last_surface: None,
            transport_error,
            pipelined: matches!(
                output,
                Output::Movie {
                    read_ahead: Some(_),
                    ..
                }
            ),
            presenter: None,
            staged: false,
            last: Timing::default(),
            pending: None,
            spare: None,
            compat_ready: None,
            webcam,
            renderer,
            src,
            stop,
            path: home.to_owned(),
            spec,
            model,

            resident: Default::default(),
            resident_slot: None,
            planar,
        })
    }
    /// Keep only the front buffer visible. The decoder, CPU caches, scene
    /// textures, staging frames and the D3D worker reservation expire here.
    pub fn freeze(mut self) -> Option<Presenter> {
        self.presenter.take()
    }
    pub fn device_removed(&self) -> bool {
        self.presenter.as_ref().is_some_and(Presenter::removed)
    }
    pub fn surface_seeks(&self) -> u64 {
        self.surface_seeks
    }
    pub fn enable_scrub_cache(&mut self, release: bool) {
        self.scrub_once = true;
        self.exact_release = release;
        if self.spec.fps == 0
            && let Reader::Live(dec) = &mut self.src
        {
            dec.cache_seeks(release);
        }
    }
    pub fn decoded_surfaces(&self) -> u64 {
        self.decoded_surfaces
    }
    pub fn transfer_reason(&self) -> Option<&str> {
        self.transport_error.as_deref()
    }
    pub fn decode_path(&self) -> &'static str {
        if self.hardware.is_some() {
            "DXGI NV12"
        } else if self.planar {
            "FFmpeg I420"
        } else {
            "FFmpeg BGRA"
        }
    }
    pub fn planar(&self) -> bool {
        self.planar
    }
    pub fn seeks(&self) -> Option<u64> {
        if let Reader::Live(dec) = &self.src {
            Some(dec.seeks())
        } else {
            None
        }
    }
    pub fn stages(&self) -> Timing {
        self.last
    }
    pub fn native_scene(&self) -> Option<&NativeRenderer> {
        match &self.renderer {
            Renderer::Native(gpu) => Some(gpu),
            _ => None,
        }
    }
    pub fn backend(&self) -> &'static str {
        match self.renderer {
            Renderer::Native(_) => "D3D11 / HLSL",
            Renderer::Compat(_) => "SceneCompat / D3D11",
            Renderer::Failed(_) => "Unavailable",
        }
    }
    pub fn refresh(
        &mut self,
        m: Arc<Model>,
        p: &Arc<PointerTrack>,
        target: Output,
    ) -> Result<bool> {
        let Reader::Live(dec) = &self.src else {
            return Ok(false);
        };
        if matches!(self.renderer, Renderer::Failed(_)) || self.stop.cancelled()
            || !dec.compatible(&m) || self.spec != target.spec(&m)?.0 {
            return Ok(false);
        }
        let same_pointer=Arc::ptr_eq(&self.pointer_owner,p);
        if !Arc::ptr_eq(&self.model, &m) || !same_pointer {
            match &mut self.renderer {
                Renderer::Native(gpu) => {
                    if !eligible(&m){return Ok(false)}
                    // A clip layout edit retains timing and metadata. Even if the
                    // GPU can reuse the scene, the camera source needs the new model.
                    let reused = same_pointer
                        && (gpu.replace_annotations(m.clone(), || camera_input(p))?
                            || gpu.replace_webcam_placement(m.clone())?);
                    if !reused && gpu
                            .replace_with_pointer(m.clone(), &camera_input(p), p.clone())
                            .is_err()
                    {
                        return Ok(false);
                    }
                }
                Renderer::Compat(worker) => {
                    if eligible(&m)
                        && (!self.model.visual[1].is_empty() || !self.model.visual[2].is_empty())
                    {
                        return Ok(false);
                    }
                    worker.update(&m)?;
                }
                Renderer::Failed(_) => return Ok(false),
            }
            if let Some(cam) = &mut self.webcam {
                cam.update(m.clone())?
            }
            self.pointer_owner=p.clone();
            self.model = m;
        }
        Ok(true)
    }
    fn scrub_surface(&mut self, t: &mut f64, preview: PreviewRequest<'_>) -> Result<bool> {
        let request = preview.stop;
        let Renderer::Native(gpu) = &mut self.renderer else {
            return Ok(false);
        };
        if self.hardware.is_some() {
            return Ok(false);
        }
        if !self.seek_checked {
            self.seek_checked = true;
            if let Reader::Live(dec)=&mut self.src && dec.prefer_software_seek() {
                return Ok(false);
            }
            let m = &self.model;
            let path = Path::new(m.metadata["Source"].as_str().ok_or("缺少视频")?);
            if std::env::var_os("MIO_CPU_DECODE").is_none()
                && m.width <= 4096
                && m.height <= 4096
                && m.width % 32 == 0
                && m.height % 4 == 0
                && self.grid.rate == m.fps
                && !self.grid.square
                && self
                    .codecs
                    .native420(path, m.width, m.height, &self.stop.media())
                    .unwrap_or(false)
            {
                let grid = Grid {
                    width: m.width,
                    height: m.height,
                    downscale: false,
                    ..self.grid
                };
                self.interactive = Hardware::open(path, grid, gpu, true)
                    .map_err(|e| eprintln!("DXGI seek init: {e}"))
                    .ok();
            }
        }
        let (Some(reader), Reader::Live(dec)) = (&mut self.interactive, &mut self.src) else {
            return Ok(false);
        };
        // Only a proven, continuous packet grid may bypass the reference
        // timestamp filter at release. Irregular recordings still settle via FFmpeg.
        if self.exact_release && !dec.verified_grid() {
            return Ok(false);
        }
        let (i, source) = self.model.timeline.locate(*t);
        let mut index = self.grid.index(self.model.timeline.clips()[i], source);
        request.check()?;
        let from = match self.resident_slot {
            Some(ScreenSlot::Interactive(n)) if dec.continue_scrub(n, n) => Some(n),
            _ => None,
        };
        if from == Some(index) {
            return Ok(true);
        }
        let forward = from.is_some_and(|n| reader.at(n) && dec.continue_scrub(n, index));
        // A cancelled read may advance the MF cursor without uploading.
        // Only a successful upload can associate it with the source texture.
        self.resident_slot = None;
        let mut chosen = (*t, index);
        let result = reader.scrub(index, gpu, &self.stop, request, forward, from, |cursor, goal| {
            let time = preview.latest?(chosen.0)?;
            if !time.is_finite() || time < 0. || time >= chosen.0 {
                return None;
            }
            let (clip, at) = self.model.timeline.locate(time);
            if clip != i {
                return None;
            }
            let wanted = self.grid.index(self.model.timeline.clips()[i], at);
            if !(cursor..goal).contains(&wanted) || !dec.continue_scrub(wanted, goal) {
                return None;
            }
            chosen = (time, wanted);
            Some(wanted)
        });
        match result {
            Ok(sought) => {
                (*t, index) = chosen;
                dec.release_cpu_seek();
                if sought {
                    self.surface_seeks += 1;
                }
                self.resident_slot = Some(ScreenSlot::Interactive(index));
                self.resident = Default::default();
                Ok(true)
            }
            Err(e) => {
                // A failed or interrupted upload may have overwritten the
                // resident texture. Force software fallback to upload again.
                self.resident = Default::default();
                self.stop.check()?;
                request.check()?;
                self.interactive.take();
                eprintln!("DXGI seek fallback: {e}");
                Ok(false)
            }
        }
    }
    fn prepare_surface(&mut self, t: f64, request: Option<&Stop>) -> Result<bool> {
        let (Reader::Live(dec), Renderer::Native(gpu), Some(hw)) =
            (&self.src, &mut self.renderer, &mut self.hardware)
        else {
            return Ok(false);
        };
        if !t.is_finite() {
            return Err("无效的成片时间".into());
        }
        let (i, source) = self.model.timeline.locate(t);
        let grid = dec.grid();
        let index = grid.index(self.model.timeline.clips()[i], source);
        self.resident_slot = None;
        // Reopen for short backwards seeks, preserving the original index zero.
        // Long random seeks fall back to the exact software time grid.
        let result =
            if self.last_surface.is_some_and(|n| index < n) && index <= grid.rate.ceil() as u64 {
                let path = Path::new(self.model.metadata["Source"].as_str().ok_or("缺少视频")?);
                Hardware::open(path, grid, gpu, false).and_then(|mut fresh| {
                    fresh.prepare_cancellable(index, gpu, &self.stop, request)?;
                    *hw = fresh;
                    Ok(())
                })
            } else {
                hw.prepare_cancellable(index, gpu, &self.stop, request)
            };
        match result {
            Ok(()) => {
                if self.last_surface != Some(index) {
                    self.decoded_surfaces += 1;
                }
                self.last_surface = Some(index);
                Ok(true)
            }
            Err(e) => {
                self.hardware.take();
                self.transport_error = Some(e);
                self.resident = Default::default();
                self.stop.check()?;
                if let Some(r) = request {
                    r.check()?;
                }
                Ok(false)
            }
        }
    }
    fn draw(
        &mut self,
        index: u64,
        t: f64,
        play: bool,
        blur: bool,
        output: Option<&mut [u8]>,
        preview: Option<PreviewRequest<'_>>,
    ) -> Result<()> {
        self.stop.check()?;
        if let Renderer::Failed(e) = &self.renderer { return Err(e.clone()); }
        // A direct encoder owns registrations on this exact device. Never
        // hand it a replacement texture from a software or different adapter.
        let direct_surface = output.is_none();
        let out = output.unwrap_or(&mut []);
        let request = preview.map(|v| v.stop);
        let mut t = if play {
            preview_time(&self.model, t)
        } else {
            t
        };
        let start = std::time::Instant::now();
        self.last = Timing::default();
        self.staged = false;
        let scrub = std::mem::take(&mut self.scrub_once);
        let direct = if let Some(p) = preview.filter(|_| scrub && !play && self.spec.fps == 0) {
            self.scrub_surface(&mut t, p)?
        } else {
            false
        };
        // All layers, including captions, camera and guides, use the same
        // project time as the source texture selected during preroll.
        self.prepared = Some((t, play, blur));
        let uploaded = direct || self.prepare_surface(t, request)?;
        let mut slot = if direct { self.resident_slot } else { None };
        if let Reader::Live(dec) = &mut self.src {
            dec.fast_recording(scrub && !uploaded);
            if cfg!(feature = "desktop-native")
                && !uploaded && !play && self.spec.fps == 0 && !self.planar
                && self.hardware.is_none() && self.interactive.is_none()
                && matches!(self.renderer, Renderer::Native(_))
            {
                let previous = match self.resident_slot {
                    Some(ScreenSlot::Software(index)) => Some(index),
                    _ => None,
                };
                slot = dec.preview_source_slot(t, previous, request)?.map(ScreenSlot::Software);
            }
        }
        // A hit saves only the screen decode and upload. Camera and scene still
        // evaluate the requested time, including subframe changes and edits.
        let surface = uploaded || (slot.is_some() && slot == self.resident_slot);
        let raw = if surface {
            Arc::default()
        } else {
            match &mut self.src {
                Reader::Live(dec) => match request {
                    Some(stop) => dec.frame_cancellable(t, play, stop)?,
                    None => dec.frame(t, play)?,
                },
                Reader::Ahead(a) => a.get(index)?,
                Reader::Retired => return Err("源帧读取已中断".into()),
            }
        };
        self.stop.check()?;
        let spec = self.spec;
        self.last.screen = start.elapsed();
        if let Some(compose) = preview.and_then(|v| v.compose)
            && !compose()
        {
            // Keep the exact source position and the decoder's seek cache.
            // The last displayed image still belongs to the previous draw.
            self.prepared = None;
            return Ok(());
        }
        let cam_start = std::time::Instant::now();
        if let Renderer::Native(gpu) = &mut self.renderer {
            if let Some(cam) = &mut self.webcam {
                let pixels = match request {
                    Some(c) => cam.frame_cancellable(t, play, c)?,
                    None => cam.frame(t, play)?,
                };
                let (width, height) = cam.dimensions();
                gpu.set_webcam_frame(pixels, width, height)?;
            }
            self.last.camera = cam_start.elapsed();
            let command_start = std::time::Instant::now();
            let (sw, sh) = (spec.source_width, spec.source_height);
            let pitch = sw as usize * 4;
            let still = self
                .resident
                .upgrade()
                .is_some_and(|x| Arc::ptr_eq(&x, &raw));
            if play || spec.fps > 0 {
                let hz = if spec.fps > 0 { spec.fps as f64 } else { 60. };
                let next = t + 1. / hz;
                if next < self.model.timeline.duration() {
                    gpu.predict_edge_after_draw(next)
                }
            }
            let dragging = preview.is_some_and(|p| p.compose.is_some());
            gpu.set_sr_mode(spec.fps > 0, play, dragging);
            let paused_no_blur = !play && !blur && spec.fps == 0;
            // With no new planes compose_420 redraws the resident source
            // (including BGRA) and still applies the paused blur override.
            let frame = if self.planar || surface || (still && paused_no_blur) {
                gpu.compose_420(
                    t,
                    (!surface && !still).then_some(raw.as_slice()),
                    sw,
                    sh,
                    paused_no_blur.then_some(0.),
                )
            } else if paused_no_blur {
                gpu.compose_preview(
                    t,
                    mio_gpu::Bgra {
                        width: sw as usize,
                        height: sh as usize,
                        pitch,
                        pixels: &raw,
                    },
                    0.,
                )
            } else if still {
                gpu.compose_resident(t)
            } else {
                gpu.compose(t, &raw, sw, sh, pitch)
            };
            let frame = frame.and_then(|()| {
                #[cfg(all(test, feature = "desktop-native"))]
                if self.inject_draw_loss == Some(index) {
                    self.inject_draw_loss = None;
                    return Err("simulated GPU composition failure".into());
                }
                self.last.commands = command_start.elapsed();
                if spec.fps > 0 && !out.is_empty() {
                    let wait = std::time::Instant::now();
                    gpu.read_bgra(out, spec.width as usize * 4)?;
                    self.last.readback = wait.elapsed();
                }
                Ok(())
            });
            let Err(error) = frame else {
                // Superseded decode-only requests never replace the actual texture.
                self.resident_slot = slot;
                if !surface {
                    self.resident = Arc::downgrade(&raw);
                }
                return self.stop.check();
            };
            // A failed draw may already have replaced the source.
            self.resident_slot = None;
            self.resident = Default::default();
            self.transport_error = Some(error.clone());
            if direct_surface {
                self.retire(&error);
                return Err(error);
            }
            if spec.fps == 0 && (crate::present::device_error(&error) || self.device_removed()) {
                return Err(error);
            }
            if cfg!(feature="desktop-native"){
                self.recover(error)?;
                // A queued movie caller owns the first outstanding frame,
                // which may precede this failed lookahead by one position.
                if spec.fps > 0 && out.is_empty() { return Ok(()); }
                return self.draw(index,t,play,blur,Some(out),preview)
            }
            // A failed GPU pass must never produce a half-drawn project.
            self.stop.check()?;
            self.presenter.take();
            self.hardware.take();
            self.interactive.take();
            self.webcam.take();
            self.renderer = Renderer::Compat(Bridge::open(
                &self.path,
                &self.model,
                spec,
                self.stop.clone(),
            )?);
        }
        if let Renderer::Compat(worker) = &mut self.renderer {
            let raw = if surface {
                let Reader::Live(dec) = &mut self.src else {
                    return Err("无效的硬件解码状态".into());
                };
                if let Some(stop) = request {
                    dec.frame_cancellable(t, play, stop)?
                } else {
                    dec.frame(t, play)?
                }
            } else {
                raw
            };
            let rgba;
            let raw = if self.planar {
                rgba = super::planar::convert(
                    &raw,
                    spec.source_width as usize,
                    spec.source_height as usize,
                )?;
                &rgba
            } else {
                raw.as_ref()
            };
            if spec.fps == 0 || out.is_empty() {
                worker.render(&raw, t, play, blur)?
            } else {
                worker.draw(&raw, t, play, blur, out)?
            }
        }
        self.stop.check()
    }
    fn retire(&mut self, why: &str) {
        self.decoder_stop.cancel();
        self.src = Reader::Retired;
        self.resident_slot = None;
        self.resident = Default::default();
        self.prepared = None;
        self.staged = false;
        self.pipelined = false;
        self.pending.take();
        self.spare.take();
        self.compat_ready = None;
        self.presenter.take();
        self.hardware.take();
        self.interactive.take();
        self.webcam.take();
        // Preview and export may already occupy both process-wide slots.
        // Drop the failed canvas before constructing another, and prevent
        // its device from entering the preview thread's reuse cache.
        mio_gpu::adapter::with_recovery(3, || self.renderer = Renderer::Failed(why.into()));
    }
    /// A failed staging operation may have consumed two positions from the
    /// sequential reader. Retire that reader before replaying the exact time.
    fn recover(&mut self, why: String) -> Result<()> {
        self.retire(&why);
        self.stop.check()?;
        if cfg!(feature="desktop-native") && self.software_retry {return Err(why)}
        self.transport_error = Some(why);
        self.decoder_stop = self.stop.fork()?;
        self.src = Reader::Live(Box::new(Decoder::new(
            self.model.clone(),
            self.codecs.clone(),
            self.grid,
            self.spec.fps,
            self.decoder_stop.clone(),
        )?));
        self.planar = false;
        if cfg!(feature="desktop-native"){
            self.software_retry=true;
            self.seek_checked=true;
            self.last_surface=None;
            let mut gpu=mio_gpu::adapter::with_recovery(3,||NativeRenderer::new_with_pointer(self.model.clone(),&camera_input(&self.pointer_owner),self.pointer_owner.clone(),self.spec.width,self.spec.height))?;
            gpu.set_wallpaper_dir(&self.path.join("Wallpapers"));
            self.webcam = Some(webcam::WebcamSource::for_output(
                self.model.clone(),
                self.codecs.clone(),
                self.spec,
                self.stop.clone(),
            )?);
            self.renderer=Renderer::Native(Box::new(gpu));
            return Ok(())
        }
        self.renderer = Renderer::Compat(Bridge::open(
            &self.path,
            &self.model,
            self.spec,
            self.stop.clone(),
        )?);
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn simulate_device_loss(&mut self) {
        self.inject_loss = true;
    }
    #[cfg(all(test, feature = "desktop-native"))]
    pub(super) fn simulate_draw_loss(&mut self, index: u64) {
        self.inject_draw_loss = Some(index);
    }
    fn fault(&mut self) -> bool {
        #[cfg(test)]
        {
            std::mem::take(&mut self.inject_loss)
        }
        #[cfg(not(test))]
        {
            false
        }
    }
    /// Sequential movie callback with at most one future composition. A
    /// fallback after queueing the previous frame keeps that frame alive.
    pub fn export_pipelined(
        &mut self,
        index: u64,
        t: f64,
        count: u64,
        out: &mut [u8],
    ) -> Result<()> {
        self.stop.check()?;
        let fps = self.spec.fps;
        if fps == 0
            || out.len() != self.spec.bytes()
            || index >= count
            || t != index as f64 / fps as f64
        {
            return Err("导出时间或缓冲无效".into());
        }
        if self.spec.bytes() > 32 * 1024 * 1024 || !self.pipelined {
            return self.export(index, t, out);
        }
        let mut current = if let Some((i, slot)) = self.pending.take() {
            if index != i {
                return Err("导出时序不连续".into());
            }
            slot
        } else {
            if let Renderer::Compat(worker) = &self.renderer {
                if self.compat_ready.take() == Some(index) {
                    out.copy_from_slice(worker.view());
                    return Ok(());
                }
                return self.export(index, t, out);
            }
            self.draw(index, t, false, true, Some(&mut []), None)?;
            if !self.pipelined { return self.export(index, t, out); }
            match &mut self.renderer {
                Renderer::Native(gpu) => match gpu.enqueue_readback(self.spare.take()) {
                    Ok(slot) => slot,
                    Err(e) => {
                        self.recover(e)?;
                        return self.export(index, t, out);
                    }
                },
                Renderer::Compat(worker) => {
                    out.copy_from_slice(worker.view());
                    return Ok(());
                }
                Renderer::Failed(e) => return Err(e.clone()),
            }
        };
        if index + 1 < count {
            self.draw(
                index + 1,
                (index + 1) as f64 / fps as f64,
                false,
                true,
                Some(&mut []),
                None,
            )?;
            if !self.pipelined {
                drop(current);
                return self.export(index, t, out);
            }
            if let Renderer::Native(gpu) = &mut self.renderer {
                match gpu.enqueue_readback(self.spare.take()) {
                    Ok(slot) => self.pending = Some((index + 1, slot)),
                    Err(e) => {
                        drop(current);
                        self.recover(e)?;
                        return self.export(index, t, out);
                    }
                }
            } else {
                self.compat_ready = Some(index + 1);
            }
        }
        let map = if self.fault() {
            Err("simulated GPU readback failure".into())
        } else {
            current
                .consume(out, self.spec.width as usize * 4)
                .map_err(|e| e.to_string())
        };
        if let Err(e) = map {
            drop(current);
            self.recover(e)?;
            return self.export(index, t, out);
        }
        self.spare = Some(current);
        self.stop.check()
    }
    pub fn export(&mut self, index: u64, t: f64, out: &mut [u8]) -> Result<()> {
        if self.spec.fps == 0 || out.len() != self.spec.bytes() {
            return Err("无效的导出缓冲".into());
        }
        self.draw(index, t, false, true, Some(out), None)
    }
    pub fn prepare(&mut self, t: f64, play: bool, blur: bool) -> Result<()> {
        if self.spec.fps != 0 {
            return Err("无效的预览源".into());
        }
        self.draw(0, t, play, blur, Some(&mut []), None)
    }
    pub fn prepare_cancellable(
        &mut self,
        t: f64,
        play: bool,
        blur: bool,
        request: &Stop,
    ) -> Result<()> {
        if self.spec.fps != 0 {
            return Err("无效的预览源".into());
        }
        self.draw(0, t, play, blur, Some(&mut []), Some(PreviewRequest { stop: request, compose: None, latest: None }))
    }
    /// Coalesce only obsolete paused frames. A skipped frame is still useful
    /// for subsequent decoding and must never be handed to the presenter.
    pub fn prepare_scrub_if(
        &mut self, t: f64, blur: bool, stop: &Stop, compose: impl Fn() -> bool,
    ) -> Result<bool> {
        self.prepare_scrub_tracking(t, blur, stop, compose, |_| None).map(|v| v.is_some())
    }
    /// Only a live drag can supply an updated target. Return the actual
    /// project time drawn, or None for a coalesced request.
    pub fn prepare_scrub_tracking(
        &mut self, t: f64, blur: bool, stop: &Stop, compose: impl Fn() -> bool,
        latest: impl Fn(f64) -> Option<f64>,
    ) -> Result<Option<f64>> {
        if self.spec.fps != 0 {
            return Err("无效的预览源".into());
        }
        self.draw(0, t, false, blur, Some(&mut []), Some(PreviewRequest {
            stop, compose: Some(&compose), latest: Some(&latest),
        }))?;
        Ok(self.prepared.map(|(at, _, _)| at))
    }
    /// While the renderer is ahead, queue the final full-resolution BGRA
    /// pass in the same batch. Only flip at the media deadline. A failed or
    /// interrupted staging operation uses the regular present/recovery path.
    pub fn stage_display(&mut self) {
        if let Renderer::Native(scene) = &self.renderer {
            let device = scene.gpu();
            self.staged = match (
                &self.presenter,
                device.current_texture(),
                device.current_view(),
            ) {
                (Some(target), Some(tex), Some(view)) => target.stage(tex, view).is_ok(),
                _ => false,
            };
            device.submit();
        }
    }
    pub fn present(&mut self, child: isize) -> Result<()> {
        self.present_guided(child, None)
    }
    pub fn present_guided(&mut self, child: isize, guides: Option<&present::Guides>) -> Result<()> {
        if child==0 {return Err("Invalid window".into())}
        self.present_target(Some(child),guides)
    }
    /// A composition engine keeps its target kind for the lifetime of its presenter.
    pub fn present_composed(&mut self, guides:Option<&present::Guides>)->Result<(windows::Win32::Graphics::Dxgi::IDXGISwapChain1,u32,u32)> {
        self.present_target(None,guides)?;
        self.presenter.as_ref().map(Presenter::layer).ok_or_else(||"Missing presentation surface".into())
    }
    fn present_target(&mut self,child:Option<isize>,guides:Option<&present::Guides>)->Result<()> {
        let result = if self.fault() {
            Err("simulated GPU present failure".into())
        } else {
            self.present_once(child, guides)
        };
        match result {
            Err(e)
                if self.spec.fps == 0 && (self.device_removed() || present::device_error(&e)) =>
            {
                self.resident_slot = None;
                self.resident = Default::default();
                Err(e)
            }
            Err(e) if self.prepared.is_some() && matches!(self.renderer, Renderer::Native(_)) => {
                let (t, play, blur) = self.prepared.unwrap();
                self.recover(e)?;
                self.prepare(t, play, blur)?;
                self.present_once(child, guides)
            }
            other => other,
        }
    }
    fn present_once(&mut self, child: Option<isize>, guides: Option<&present::Guides>) -> Result<()> {
        self.stop.check()?;
        if std::mem::take(&mut self.staged)
            && guides.is_none()
            && let Some(p) = &self.presenter
        {
            return p.flip().map_err(|e| format!("Present: {e}"));
        }
        let (tex, pixels) = match &self.renderer {
            Renderer::Native(gpu) => (Some(gpu.gpu().current_texture().ok_or("合成纹理尚未就绪")?), &[][..]),
            Renderer::Compat(worker) => (None, worker.view()),
            Renderer::Failed(e) => return Err(e.clone()),
        };
        if self.presenter.is_none() {
            self.presenter = Some(
                Presenter::build(child, self.spec.width, self.spec.height, tex)
                    .map_err(|e| format!("DXGI: {e}"))?,
            );
        }
        self.presenter
            .as_ref()
            .unwrap()
            .show_guided(tex, pixels, guides)
            .map_err(|e| format!("Present: {e}"))
    }
}
#[cfg(test)]
impl Engine {
    pub(super) fn inspect(&mut self, out: &mut [u8], pitch: usize) -> Result<()> {
        let Renderer::Native(scene) = &mut self.renderer else {
            return Err("Unexpected compatibility path".into());
        };
        scene.read_bgra(out, pitch)
    }
}

impl Engine {
    /// Compose exactly one movie frame for an encoder on this same device.
    /// No readback is scheduled. A failed GPU pass must be visible to the
    /// caller, since a CPU compatibility frame has no valid input texture.
    pub fn export_surface(&mut self, index: u64) -> Result<&mio_gpu::GpuShutter> {
        let fps = self.spec.fps;
        if fps == 0 || self.pending.is_some() || self.native_scene().is_none() {
            return Err("显存直连需要原生 D3D11 导出画布".into());
        }
        self.draw(index, index as f64 / fps as f64, false, true, None, None)?;
        self.native_scene().map(|scene| scene.gpu()).ok_or_else(|| {
            self.transfer_reason()
                .unwrap_or("D3D11 画布已切换至兼容模式")
                .to_owned()
        })
    }
}
