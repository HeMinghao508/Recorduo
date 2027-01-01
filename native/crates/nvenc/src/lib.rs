//! Device-resident NVENC 13.0 on the renderer's Direct3D device.
//! Each slot retains its texture until its matching bitstream is unlocked.
mod packets;
use mio_gpu::{GpuShutter, Nv12Target};
use packets::Packets;
use std::{collections::VecDeque, ffi::c_void, fs::File, io::BufWriter, ptr::null_mut};
use windows::{
    Win32::{Foundation::E_FAIL, Graphics::Direct3D11::ID3D11Device},
    core::{Error, Interface, Result},
};

#[repr(C)]
#[derive(Default)]
struct Slot {
    registered: *mut c_void,
    mapped: *mut c_void,
    output: *mut c_void,
}
unsafe extern "C" {
    fn nv_open(
        handle: &mut *mut c_void,
        device: *mut c_void,
        width: u32,
        height: u32,
        fps: u32,
        cq: u8,
        gop: &mut u32,
        step: &mut u32,
        look: &mut u32,
    ) -> i32;
    fn nv_register(handle: *mut c_void, slot: &mut Slot, texture: *mut c_void) -> i32;
    fn nv_submit(handle: *mut c_void, slot: &mut Slot, frame: u32) -> i32;
    fn nv_read(
        handle: *mut c_void,
        slot: &mut Slot,
        data: &mut *mut u8,
        len: &mut u32,
        pts: &mut u64,
    ) -> i32;
    fn nv_release(handle: *mut c_void, slot: &mut Slot) -> i32;
    fn nv_drain(handle: *mut c_void) -> i32;
    fn nv_unregister(handle: *mut c_void, slot: &mut Slot);
    fn nv_close(handle: *mut c_void);
}
fn check(stage: &str, n: i32) -> Result<()> {
    if n == 0 {
        Ok(())
    } else {
        Err(Error::new(E_FAIL, format!("NVENC {stage}: {n}")))
    }
}

/// Driver-allocated bitstream buffers are owned by the slots. A display-order
/// bitmask and two bounded index queues permit arbitrarily long streams.
const SLOTS: usize = 32;
#[derive(Debug)]
pub struct Stats {
    pub frames: u32,
    pub peak_slots: usize,
    pub texture_bytes: u64,
    pub peak_local_bytes: u64,
}
pub struct Encoder {
    handle: *mut c_void,
    device: ID3D11Device,
    size: (u32, u32),
    pool: Vec<(Slot, Nv12Target)>,
    pending: VecDeque<usize>,
    free: Vec<usize>,
    out: Packets<BufWriter<File>>,
    seen: u64,
    next: u64,
    sent: u32,
    received: u32,
    peak_local_bytes: u64,
    delay: usize,
    ended: bool,
}
fn source_device(gpu: &GpuShutter, size: (u32, u32)) -> Result<ID3D11Device> {
    let texture = gpu
        .current_texture()
        .ok_or_else(|| Error::new(E_FAIL, "Missing composed frame"))?;
    let mut desc = Default::default();
    // SAFETY: the borrowed texture is retained by the composition context.
    unsafe {
        texture.GetDesc(&mut desc);
        if (desc.Width, desc.Height) != size {
            return Err(Error::new(E_FAIL, "NVENC texture dimensions changed"));
        }
        texture.GetDevice()
    }
}
impl Encoder {
    pub fn open(file: File, gpu: &GpuShutter, w: u32, h: u32, fps: u32, cq: u8) -> Result<Self> {
        if !matches!(fps, 24 | 25 | 30 | 50 | 60)
            || !matches!(cq, 16 | 21 | 27)
            || w % 32 != 0
            || h % 4 != 0
            || h < 16
            || u64::from(w) * u64::from(h) > 8_388_608
        {
            return Err(Error::new(
                E_FAIL,
                "Unsupported NVENC frame size, cadence or quality",
            ));
        }
        let device = source_device(gpu, (w, h))?;
        let mut this = Self {
            handle: null_mut(),
            device,
            size: (w, h),
            pool: Vec::with_capacity(SLOTS),
            pending: VecDeque::with_capacity(SLOTS),
            free: Vec::with_capacity(SLOTS),
            out: Packets::new(BufWriter::new(file), fps)
                .map_err(|e| Error::new(E_FAIL, e.to_string()))?,
            seen: 0,
            next: 0,
            sent: 0,
            received: 0,
            peak_local_bytes: 0,
            delay: 0,
            ended: false,
        };
        let (mut gop, mut step, mut look) = (0, 0, 0);
        // SAFETY: the device and slots are retained until the driver releases
        // them. The destructor also handles partially initialized sessions.
        unsafe {
            check(
                "initialize",
                nv_open(
                    &mut this.handle,
                    this.device.as_raw(),
                    w,
                    h,
                    fps,
                    cq,
                    &mut gop,
                    &mut step,
                    &mut look,
                ),
            )?;
        }
        if step > 5 || look > 32 {
            return Err(Error::new(E_FAIL, "Unsupported NVENC queue depth"));
        }
        this.delay = look as usize;
        Ok(this)
    }
    pub fn push(&mut self, gpu: &GpuShutter) -> Result<()> {
        if self.sent == u32::MAX || source_device(gpu, self.size)? != self.device {
            return Err(Error::new(E_FAIL, "Invalid or cross-device NVENC input"));
        }
        let index = if let Some(index) = self.free.pop() {
            index
        } else {
            let index = self.pool.len();
            if index >= SLOTS {
                return Err(Error::new(E_FAIL, "Encoder queue saturated"));
            }
            self.pool.push((Slot::default(), Nv12Target::new(gpu)?));
            let (slot, image) = &mut self.pool[index];
            // SAFETY: full-capacity allocation keeps slot locations stable.
            unsafe {
                check(
                    "register",
                    nv_register(self.handle, slot, image.image().as_raw()),
                )?;
            }
            index
        };
        let (slot, tex) = &mut self.pool[index];
        tex.convert(gpu)?;
        // SAFETY: input is uniquely owned and stays mapped until receive().
        let code = unsafe { nv_submit(self.handle, slot, self.sent) };
        if code != -100 {
            check("submit", code)?;
        }
        self.pending.push_back(index);
        self.sent += 1;
        if code != -100 {
            // With PTD the submission of each reference frame also releases
            // all B-frames waiting for it. Retire that complete FIFO batch,
            // reserving the preset's lookahead, if any.
            while self.pending.len() > self.delay {
                self.receive()?;
            }
        }
        let (usage, _) = gpu.local_memory()?;
        self.peak_local_bytes = self.peak_local_bytes.max(usage);
        Ok(())
    }
    fn receive(&mut self) -> Result<()> {
        let index = *self
            .pending
            .front()
            .ok_or_else(|| Error::new(E_FAIL, "Empty NVENC queue"))?;
        let (slot, _) = &mut self.pool[index];
        let (mut data, mut len, mut pts) = (null_mut(), 0, 0);
        // SAFETY: the bitstream in driver memory is borrowed only while
        // locked. Even an I/O failure unlocks and unmaps the input.
        unsafe {
            check(
                "lock",
                nv_read(self.handle, slot, &mut data, &mut len, &mut pts),
            )?;
            let result = if data.is_null() || len == 0 || len > 64 << 20 {
                Err(Error::new(E_FAIL, "Invalid compressed packet"))
            } else {
                let bytes = std::slice::from_raw_parts(data, len as usize);
                self.out
                    .frame(bytes, pts, self.received as u64)
                    .map_err(|e| Error::new(E_FAIL, e.to_string()))
            };
            check("unlock", nv_release(self.handle, slot))?;
            result?;
        }
        let offset = pts.wrapping_sub(self.next);
        if pts >= self.sent as u64 || offset >= 64 || self.seen & (1 << offset) != 0 {
            return Err(Error::new(
                E_FAIL,
                "Duplicate or unexpected NVENC timestamp",
            ));
        }
        self.seen |= 1 << offset;
        while self.seen & 1 != 0 {
            self.seen >>= 1;
            self.next += 1;
        }
        self.received += 1;
        self.pending.pop_front();
        self.free.push(index);
        Ok(())
    }
    pub fn finish(mut self) -> Result<Stats> {
        // SAFETY: active session, all input textures and outputs are retained.
        unsafe {
            check("drain", nv_drain(self.handle))?;
        }
        self.ended = true;
        while !self.pending.is_empty() {
            self.receive()?;
        }
        if self.next != self.sent as u64 || self.seen != 0 || self.sent == 0 {
            return Err(Error::new(E_FAIL, "Incomplete NVENC stream"));
        }
        self.out
            .flush()
            .map_err(|e| Error::new(E_FAIL, e.to_string()))?;
        Ok(Stats {
            frames: self.sent,
            peak_slots: self.pool.len(),
            texture_bytes: self.pool.len() as u64 * self.size.0 as u64 * self.size.1 as u64 * 3 / 2,
            peak_local_bytes: self.peak_local_bytes,
        })
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: slots are unmapped before unregistering, and the session
        // is released before destroying the retained D3D11 resources.
        unsafe {
            if self.sent > 0 && !self.ended {
                let _ = nv_drain(self.handle);
            }
            for (slot, _) in self.pool.iter_mut().rev() {
                nv_unregister(self.handle, slot);
            }
            nv_close(self.handle);
        }
    }
}
