//! Rasterize the camera's independent, transparent tile while the owner submits
//! the main scene. Skia objects never cross a thread boundary. The immediate
//! context stays on its owner and composites the tile after lens exposure.
use super::*;
use std::{
    sync::mpsc::{Receiver, SyncSender, sync_channel},
    thread::{Builder, JoinHandle},
};

// Reuse the worker and its thread-local Skia assets for placement-only
// edits. A pose is delivered with the exact frame that uses it.
#[derive(Clone, Copy)]
struct Pose {
    fixed: Option<mio_core::preferences::Placement>,
    size: Option<f32>,
    margin: f32,
    avoid: bool,
}
struct Task {
    pose: Option<Pose>,
    camera: Arc<Camera>,
    frame: Rect,
    time: f64,
    size: FrameSize,
    still: bool,
    pixels: Option<Arc<Vec<u8>>>,
    dims: [u32; 2],
    recycle: Option<Tile>,
}
pub(super) struct Tile {
    pub data: Vec<u8>,
    pub offset: usize,
    pub pitch: usize,
    pub dims: [usize; 2],
    pub origin: [f32; 2],
    pub plan: Option<ExposurePlan>,
    pub spare: bool,
}
struct Painted {
    tile: Tile,
    live: Option<[usize; 4]>,
}
impl Tile {
    /// Inspect only the margin. Every skipped BGRA byte is zero, including
    /// the blurred shadow and any offscreen portion used by the shutter.
    fn painted(self) -> Painted {
        let [w, h] = self.dims;
        let line = |y: usize| {
            let start = self.offset + y * self.pitch;
            &self.data[start..start + w * 4]
        };
        let empty = |row: &[u8]| {
            row.chunks_exact(16).all(|c| c == [0u8; 16])
                && row.chunks_exact(16).remainder().iter().all(|&c| c == 0)
        };
        let Some(top) = (0..h).find(|&y| !empty(line(y))) else {
            return Painted {
                tile: self,
                live: None,
            };
        };
        let bottom = (top..h).rfind(|&y| !empty(line(y))).unwrap() + 1;
        let (mut left, mut right) = (w, 0usize);
        for y in top..bottom {
            let row = line(y);
            if left > 0 {
                left = row[..left * 4]
                    .chunks_exact(32)
                    .take_while(|block| **block == [0u8; 32])
                    .count()
                    * 8;
            }
            if right < w {
                right = w - row[right * 4..]
                    .rchunks_exact(32)
                    .take_while(|block| **block == [0u8; 32])
                    .count()
                    * 8;
            }
            if left == 0 && right == w {
                break;
            }
        }
        let live = if (right - left) * (bottom - top) * 16 >= w * h * 15 {
            [0, 0, w, h]
        } else {
            [left, top, right, bottom]
        };
        Painted {
            tile: self,
            live: Some(live),
        }
    }
    fn stamp(&self, gpu: &mut GpuCanvas, live: [usize; 4]) -> Result<()> {
        let [width, height] = self.dims;
        let sprite = gpu
            .exposed_region(
                Bgra {
                    pixels: &self.data[self.offset..],
                    pitch: self.pitch,
                    width,
                    height,
                },
                self.plan.as_ref().map_or(&[][..], ExposurePlan::passes),
                live,
            )
            .map_err(|e| e.to_string())?;
        let output = Placement {
            rect: mio_gpu::Rect {
                left: 0.,
                top: 0.,
                right: width as f32,
                bottom: height as f32,
            },
            center: self.origin,
            angle: 0.,
            axes: [1., 1.],
            scale: [1., 1.],
            taps: 1,
            opacity: 1.,
        };
        gpu.stamp(
            &sprite,
            &[Stamp {
                output,
                strip: None,
            }],
        )
        .map_err(|e| e.to_string())
    }
}
pub(in crate::native) struct Worker {
    send: Option<SyncSender<Task>>,
    result: Receiver<Result<Option<Painted>>>,
    handle: Option<JoinHandle<()>>,
    pixels: Option<Arc<Vec<u8>>>,
    dims: [u32; 2],
    track: Track,
    free: Option<Tile>,
    pending: bool,
    pose: Option<Pose>,
    has_pointer: bool,
}
const STOP: &str = "摄像头合成线程已退出";
impl Worker {
    pub fn new(model: &Model, p: &PointerTrack) -> Result<Option<Self>> {
        let Some(track) = Track::read(model)?.filter(|t| t.visible) else {
            return Ok(None);
        };
        let pointer = EditedPointer::from_model(model, p)?;
        let avoid =
            track.avoid_cursor && Style::from_model(model)?.visible && !p.samples.is_empty();
        let settings = track.clone();
        let (send, inbox) = sync_channel::<Task>(1);
        let (done, result) = sync_channel(1);
        let (ready, init) = sync_channel(1);
        let handle = Builder::new()
            .name("mio-inset".into())
            .spawn(move || {
                let mut renderer = match Inset::build(track, pointer, avoid) {
                    Ok(x) => x,
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                while let Ok(task) = inbox.recv() {
                    if let Some(pose) = task.pose {
                        renderer.track.fixed = pose.fixed;
                        renderer.track.size = pose.size;
                        renderer.track.margin = pose.margin;
                        renderer.avoid = pose.avoid;
                    }
                    if let Some(tile) = task.recycle {
                        if tile.spare {
                            renderer.spare = tile.data
                        } else {
                            renderer.tile = tile.data
                        }
                    }
                    let prepared = renderer.source(task.pixels, task.dims).and_then(|()| {
                        renderer.render(&task.camera, task.frame, task.time, task.size, task.still)
                    });
                    if done.send(prepared.map(|t| t.map(Tile::painted))).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        if let Err(e) = init.recv().unwrap_or_else(|_| Err(STOP.into())) {
            let _ = handle.join();
            return Err(e);
        }
        Ok(Some(Self {
            send: Some(send),
            result,
            handle: Some(handle),
            pixels: None,
            dims: [0; 2],
            track: settings,
            free: None,
            pending: false,
            pose: None,
            has_pointer: !p.samples.is_empty(),
        }))
    }
    pub fn reposition(&mut self, model: &Model) -> Result<bool> {
        let Some(t) = Track::read(model)?.filter(|t| t.visible) else {
            return Ok(false);
        };
        let avoid = t.avoid_cursor && self.has_pointer && Style::from_model(model)?.visible;
        self.track = t.clone();
        self.pose = Some(Pose {
            fixed: t.fixed,
            size: t.size,
            margin: t.margin,
            avoid,
        });
        Ok(true)
    }
    pub fn source(&mut self, pixels: Option<Arc<Vec<u8>>>, dims: [u32; 2]) {
        self.pixels = pixels;
        self.dims = dims
    }
    pub fn layout(
        &self,
        m: &Model,
        size: FrameSize,
        time: f64,
        still: bool,
        zoom: f32,
    ) -> Option<[mio_gpu::WebcamPose; 2]> {
        layout::sample(m, &self.track, size, time, still, zoom)
    }

    pub fn composite(
        &self,
        gpu: &mut GpuCanvas,
        poses: [mio_gpu::WebcamPose; 2],
        size: FrameSize,
    ) -> Result<()> {
        if poses.iter().all(|p| p.opacity <= 0.) {
            return Ok(());
        }
        let [width, height] = self.dims.map(|n| n as usize);
        let pixels = self.pixels.as_deref().ok_or("摄像头源未就绪")?;
        let mut border = mio_gpu::Border {
            color: [0; 4],
            width: 0.,
        };
        if let Some(o) = self.track.outline.as_ref().filter(|o| o.enabled) {
            border.width = o.width * size.width().min(size.height()) as f32 / 1080.;
            border.color = super::super::color(&o.color, [107, 103, 103, 255]);
            border.color[3] = (255. * o.opacity).round() as u8;
        }
        gpu.compose_webcam(
            Bgra {
                pixels,
                pitch: width * 4,
                width,
                height,
            },
            poses,
            self.track.mirror,
            border,
            mio_gpu::WebcamShadow {
                strength: self.track.shadow,
                physical: self.track.physical_shadow,
                angle: self.track.light_angle,
                softness: self.track.softness,
            },
        )
        .map_err(|e| e.to_string())
    }
    pub fn begin(
        &mut self,
        camera: Arc<Camera>,
        frame: Rect,
        time: f64,
        size: FrameSize,
        still: bool,
    ) -> Result<()> {
        // Discard the unconsumed tile if a prior scene pass exited with an error.
        if self.pending {
            self.pending = false;
            self.free = self.result.recv().map_err(|_| STOP)??.map(|p| p.tile)
        }
        self.send
            .as_ref()
            .ok_or(STOP)?
            .send(Task {
                pose: self.pose,
                camera,
                frame,
                time,
                size,
                still,
                pixels: self.pixels.clone(),
                dims: self.dims,
                recycle: self.free.take(),
            })
            .map_err(|_| STOP)?;
        self.pending = true;
        Ok(())
    }
    pub fn finish(&mut self, gpu: &mut GpuCanvas) -> Result<()> {
        if !self.pending {
            return Err("未调度摄像头帧".into());
        }
        self.pending = false;
        if let Some(painted) = self.result.recv().map_err(|_| STOP)?? {
            if let Some(live) = painted.live {
                painted.tile.stamp(gpu, live)?;
            }
            self.free = Some(painted.tile);
        }
        Ok(())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        // At most one task in flight and a one-slot reply channel, including on error.
        self.send.take();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
