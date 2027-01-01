//! Same-device H.264 playback. Call after the FFmpeg color/rotation probe
//! accepts the native 420 source. A seek, discontinuity or device mismatch
//! hands the request back to the regular decoder at the same source index.
mod reader;
use super::{Grid, Result, Stop};
use mio_scene::NativeRenderer;
use std::path::Path;

pub(crate) struct Hardware {
    // At most two validated samples from this reader's pool. Release before
    // repositioning or dropping the reader. No new textures or readback.
    back: [Option<(u64, reader::Frame)>; 2],
    reader: reader::Reader,
    grid: Grid,
    next: u64,
}

#[test]
#[ignore = "Check the local MF driver response to bundled lossless H.264"]
fn probe_lossless_tour_mf() {
    let source =
        std::path::PathBuf::from(std::env::var_os("MIO_TOUR_DIR").unwrap()).join("示例工程.mp4");
    let (device, _, _, desc) = mio_gpu::adapter::preferred().unwrap();
    println!("adapter={}", mio_gpu::adapter::name(&desc));
    let mut reader = match reader::Reader::open(&source, &device, 2560, 1600, 60.) {
        Ok(r) => r,
        Err(e) => {
            println!("MF open refused source: {e}");
            return;
        }
    };
    for i in [0, 241, 602, 443, 39] {
        if i != 0
            && let Err(e) = reader.reposition(i)
        {
            println!("MF reposition unavailable at {i}: {e}");
            return;
        }
        let mut reached = false;
        for _ in 0..=120 {
            match reader.next() {
                Ok(Some(frame)) => {
                    let id = (frame.pts as f64 * 60. / 1e7).round() as u64;
                    if id == i {
                        reader.surface(&frame).unwrap();
                        reached = true;
                        break;
                    }
                    if id > i {
                        break;
                    }
                }
                other => {
                    println!("No usable MF frame at {i}: {:?}", other.err());
                    return;
                }
            }
        }
        if !reached {
            println!("No exact timestamp at {i}");
            return;
        }
    }
    println!("MF produced target timestamps. Pixel equivalence has not been established.");
}
impl Hardware {
    pub(crate) fn open(source: &Path, grid: Grid, renderer: &NativeRenderer, scrub: bool) -> Result<Self> {
        if grid.downscale
            || grid.square
            || grid.width % 32 != 0
            || grid.height % 4 != 0
            || !grid.rate.is_finite()
            || !(1.0..=240.).contains(&grid.rate)
        {
            return Err("硬件解码需匹配源视频的完整采样网格".into());
        }
        let current = renderer
            .gpu()
            .current_texture()
            .ok_or("合成器纹理未初始化")?;
        let device = unsafe { current.GetDevice() }.map_err(|e| e.to_string())?;
        let open = || reader::Reader::open(source, &device, grid.width, grid.height, grid.rate);
        let reader = if scrub {
            reader::Reader::with_latency(source, &device, grid.width, grid.height, grid.rate, true)
                .or_else(|_| open())
        } else {
            open()
        }.map_err(|e| e.to_string())?;
        Ok(Self {
            back: [None, None],
            reader,
            grid,
            next: 0,
        })
    }
    fn remember(&mut self, index: u64, frame: reader::Frame) {
        self.back[1] = self.back[0].replace((index, frame));
    }
    pub(crate) fn at(&self, index: u64) -> bool {
        !self.reader.pending_seek() && self.next.checked_sub(1) == Some(index)
    }
    fn upload(&self, frame: &reader::Frame, renderer: &mut NativeRenderer) -> Result<()> {
        let (texture, slice) = self.reader.surface(frame).map_err(|e| e.to_string())?;
        renderer.upload_nv12(&texture, slice, self.grid.width, self.grid.height)
    }
    /// A dedicated reader for dragging. It never moves the playback or export
    /// decoder. Only upload an exact timestamp on the compositor's own device.
    /// Returns true for a random read, false for continuation or a cache hit.
    pub(crate) fn scrub(
        &mut self,
        index: u64,
        renderer: &mut NativeRenderer,
        stop: &Stop,
        request: &Stop,
        forward: bool,
        from: Option<u64>,
        mut earlier: impl FnMut(u64, u64) -> Option<u64>,
    ) -> Result<bool> {
        if index >= self.grid.total {
            return Err("帧超出可寻址区间".into());
        }
        stop.check()?;
        request.check()?;
        // Invalidate saved samples together with the last verified upload.
        // A hit changes the uploaded frame, not the decoder cursor.
        if from.is_none() {
            self.back = [None, None];
        }
        for slot in &mut self.back {
            if let Some((_, frame)) = slot.take_if(|(i, _)| *i == index) {
                self.upload(&frame, renderer)?;
                return Ok(false);
            }
        }
        let mut index = index;
        let mut step = from.unwrap_or(index).saturating_sub(index);
        let mut seek = false;
        if self.reader.pending_seek() || (self.next != 0
            && (index < self.next || (!forward && index > self.next + 32)))
        {
            self.back = [None, None];
            self.reader.reposition(index).map_err(|e| e.to_string())?;
            seek = true;
        }
        for _ in 0..=(self.grid.rate.ceil() as u64 * 2).min(240) {
            stop.check()?;
            request.check()?;
            let frame = self
                .reader
                .next()
                .map_err(|e| e.to_string())?
                .ok_or("解码提前结束")?;
            let ordinal = (frame.pts as f64 * self.grid.rate / 10_000_000.).round() as u64;
            self.next = ordinal + 1;
            // A reverse drag moves the goal towards the preroll cursor.
            // Reuse this read rather than finishing an obsolete seek, then
            // starting again at the same keyframe. Never rewind the cursor.
            if seek && ordinal < index
                && ordinal.is_multiple_of(4)
                && let Some(wanted) = earlier(ordinal, index)
            {
                debug_assert!((ordinal..index).contains(&wanted));
                step = index - wanted;
                index = wanted;
            }
            if ordinal > index {
                return Err("视频跳转越过目标帧".into());
            }
            if ordinal == index {
                request.check()?;
                self.upload(&frame, renderer)?;
                if forward {
                    self.remember(index, frame);
                }
                return Ok(!forward);
            }
            // On a reverse sweep the next request often lands one input
            // step earlier. Only keep an existing exact sample, never guess
            // the time to display or decode beyond the current request.
            if seek && (index - ordinal == step || index - ordinal == step.saturating_mul(2)) {
                self.remember(ordinal, frame);
            } else {
                drop(frame);
            }
            if !seek && !forward && index > self.next + 32 {
                self.back = [None, None];
                self.reader.reposition(index).map_err(|e| e.to_string())?;
                seek = true;
            }
        }
        Err("未在允许的解码范围内定位".into())
    }
    /// Accept sequential frames and bounded forward skips. A repeated index
    /// reuses the converted source held by this renderer. No extra frame queue.
    pub(crate) fn prepare_cancellable(
        &mut self,
        index: u64,
        renderer: &mut NativeRenderer,
        stop: &Stop,
        request: Option<&Stop>,
    ) -> Result<()> {
        let check = || -> Result<()> {
            stop.check()?;
            if let Some(r) = request {
                r.check()?;
            }
            Ok(())
        };
        check()?;
        if self.next.checked_sub(1) == Some(index) {
            return Ok(());
        }
        if index < self.next
            || index >= self.grid.total
            || index - self.next > self.grid.rate.ceil() as u64
        {
            return Err("需切换为可寻址解码器".into());
        }
        loop {
            check()?;
            let frame = self
                .reader
                .next()
                .map_err(|e| e.to_string())?
                .ok_or("硬件解码提前结束")?;
            debug_assert!(frame.pts >= 0);
            self.next += 1;
            if self.next - 1 == index {
                check()?;
                let (texture, slice) = self.reader.surface(&frame).map_err(|e| e.to_string())?;
                renderer.upload_nv12(&texture, slice, self.grid.width, self.grid.height)?;
                // Keep the MF lease alive until the copy command was submitted.
                drop(frame);
                return check();
            }
        }
    }
}
