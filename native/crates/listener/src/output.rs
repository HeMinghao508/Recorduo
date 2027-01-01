//! Native waveOut, CALLBACK_EVENT mode. WinMM never calls into Rust.
//! The only owner of a queued header is the driver until Unprepare succeeds.
use super::{BLOCK, DEVICE_BUFFERS, Device, Result, Stereo};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_FAILED},
    Media::{Audio::*, MMTIME, Multimedia::WAVE_FORMAT_IEEE_FLOAT, TIME_BYTES},
    System::Threading::{CreateEventW, WaitForSingleObject},
};

const HEADER: u32 = size_of::<WAVEHDR>() as u32;

fn check(status: u32, operation: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("音频设备 {operation} 失败 ({status})"))
    }
}

struct Slot {
    header: Box<WAVEHDR>,
    samples: Box<[Stereo]>,
    prepared: bool,
}
impl Slot {
    fn new() -> Self {
        Self {
            header: Box::default(),
            samples: vec![[0.; 2]; BLOCK].into_boxed_slice(),
            prepared: false,
        }
    }
}
pub(super) struct WaveOut {
    handle: HWAVEOUT,
    event: HANDLE,
    slots: [Slot; DEVICE_BUFFERS],
}
impl WaveOut {
    pub(super) fn open() -> Result<Self> {
        // SAFETY: default security descriptor and unnamed auto-reset event.
        let event = unsafe { CreateEventW(null_mut(), 0, 0, null_mut()) };
        if event.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 2,
            nSamplesPerSec: 48000,
            nAvgBytesPerSec: 384000,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let mut handle = null_mut();
        // SAFETY: format is valid for this synchronous call; event outlives handle.
        let status = unsafe {
            waveOutOpen(
                &mut handle,
                WAVE_MAPPER,
                &format,
                event as usize,
                0,
                CALLBACK_EVENT,
            )
        };
        if let Err(e) = check(status, "waveOutOpen") {
            unsafe {
                CloseHandle(event);
            }
            return Err(e);
        }
        Ok(Self {
            handle,
            event,
            slots: std::array::from_fn(|_| Slot::new()),
        })
    }
}
impl Device for WaveOut {
    fn available(&mut self, slot: usize) -> Result<bool> {
        let block = &mut self.slots[slot];
        if !block.prepared {
            return Ok(true);
        }
        // SAFETY: prepared storage remains at a stable address. Use WinMM itself
        // for ownership transfer; never race the driver by polling dwFlags.
        let status = unsafe { waveOutUnprepareHeader(self.handle, &raw mut *block.header, HEADER) };
        if status == WAVERR_STILLPLAYING {
            return Ok(false);
        }
        check(status, "waveOutUnprepareHeader")?;
        block.prepared = false;
        Ok(true)
    }
    fn position(&mut self) -> Option<u32> {
        let mut t = MMTIME {
            wType: TIME_BYTES,
            ..Default::default()
        };
        // SAFETY: inspect the union only if the device returned bytes.
        let status = unsafe { waveOutGetPosition(self.handle, &mut t, size_of::<MMTIME>() as u32) };
        if status == 0 && t.wType == TIME_BYTES {
            Some(unsafe { t.u.cb })
        } else {
            None
        }
    }
    fn submit(&mut self, slot: usize, data: &[Stereo]) -> Result<()> {
        let block = &mut self.slots[slot];
        if block.prepared || data.len() > BLOCK {
            return Err("播放缓冲区仍被使用".into());
        }
        block.samples[..data.len()].copy_from_slice(data);
        *block.header = WAVEHDR {
            lpData: block.samples.as_mut_ptr().cast(),
            dwBufferLength: std::mem::size_of_val(data) as u32,
            ..Default::default()
        };
        let header = &raw mut *block.header;
        // SAFETY: header and sample allocations are owned until successfully
        // unprepared. A failed submission also goes through Drop's reset path.
        check(
            unsafe { waveOutPrepareHeader(self.handle, header, HEADER) },
            "waveOutPrepareHeader",
        )?;
        block.prepared = true;
        check(
            unsafe { waveOutWrite(self.handle, header, HEADER) },
            "waveOutWrite",
        )
    }
    fn wait(&mut self) -> Result<()> {
        // SAFETY: the event handle belongs to this playback thread. Short timeout
        // keeps cancellation responsive even when callbacks stop arriving.
        if unsafe { WaitForSingleObject(self.event, 10) } == WAIT_FAILED {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }
}
impl Drop for WaveOut {
    fn drop(&mut self) {
        // SAFETY: reset returns all queued buffers before normal unprepare.
        // Never release storage if a malfunctioning driver still owns a header.
        unsafe {
            waveOutReset(self.handle);
        }
        for slot in &mut self.slots {
            if slot.prepared
                && unsafe { waveOutUnprepareHeader(self.handle, &raw mut *slot.header, HEADER) }
                    != 0
            {
                std::mem::forget(std::mem::replace(slot, Slot::new()));
            }
        }
        if unsafe { waveOutClose(self.handle) } == 0 {
            unsafe {
                CloseHandle(self.event);
            }
        }
    }
}
