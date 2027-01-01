use super::{
    Result, Stop,
    child::{Worker, last},
};
use mio_core::model::{MAX_PROJECT, Model};
use std::{
    io::{Read, Write},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{ChildStdin, ChildStdout, Command, Stdio},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, Threading::GetCurrentProcess},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub camera_edge: u32,
    pub fps: u32,
}
impl Spec {
    pub fn bytes(self) -> usize {
        self.width as usize * self.height as usize * 4
    }
    fn input(self) -> usize {
        self.source_width as usize * self.source_height as usize * 4
    }
    pub(crate) fn validate(self) -> Result<()> {
        if !(2..=8192).contains(&self.width)
            || !(2..=8192).contains(&self.height)
            || !(1..=16384).contains(&self.source_width)
            || !(1..=16384).contains(&self.source_height)
            || self.source_width * self.source_height > 67108864
            || !(1..=8192).contains(&self.camera_edge)
            || self.fps > 240
        {
            return Err("画面尺寸无效".into());
        }
        Ok(())
    }
}
struct Map(MEMORY_MAPPED_VIEW_ADDRESS);
impl Drop for Map {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}
pub struct Bridge {
    owner: Worker,
    send: ChildStdin,
    receive: ChildStdout,
    section: Map,
    spec: Spec,
    stop: Stop,
    reference: bool,
}
fn io(e: std::io::Error) -> String {
    e.to_string()
}
impl Bridge {
    pub fn open(home: &Path, m: &Model, spec: Spec, stop: Stop) -> Result<Self> {
        Self::start(home, m, spec, stop, false)
    }
    #[cfg(test)]
    pub(crate) fn reference(home: &Path, m: &Model, spec: Spec, stop: Stop) -> Result<Self> {
        Self::start(home, m, spec, stop, true)
    }
    fn start(home: &Path, m: &Model, spec: Spec, stop: Stop, reference: bool) -> Result<Self> {
        if cfg!(feature="desktop-native"){return Err("External scene host disabled in desktop builds".into())}
        spec.validate()?;
        let dir = home.join("SceneCompat");
        if !dir.is_absolute() || dir.symlink_metadata().map_err(io)?.is_symlink() {
            return Err("缺少本地合成组件".into());
        }
        let mut cmd = Command::new(dir.join("SceneCompat.exe"));
        cmd.current_dir(&dir)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .stdout(Stdio::piped());
        if reference {
            cmd.arg("--reference");
        }
        let mut owner = Worker::start(&mut cmd, &stop)?;
        let mut send = owner.process.stdin.take().unwrap();
        let receive = owner.process.stdout.take().unwrap();
        let size = spec.input() + spec.bytes();
        let mut remote = null_mut();
        // SAFETY: anonymous paging section, never opens a named object. Only a
        // duplicated handle is sent to our own child through its private stdin.
        let section = unsafe {
            let h = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                size as u32,
                null(),
            );
            if h.is_null() {
                return Err(last());
            }
            let file = OwnedHandle::from_raw_handle(h);
            if DuplicateHandle(
                GetCurrentProcess(),
                h,
                owner.process.as_raw_handle(),
                &mut remote,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) == 0
            {
                return Err(last());
            }
            let view = MapViewOfFile(
                file.as_raw_handle(),
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                0,
                size,
            );
            if view.Value.is_null() {
                return Err(last());
            }
            Map(view)
        };
        send.write_all(&0x4D494F32u32.to_le_bytes()).map_err(io)?;
        send.write_all(&(remote as u64).to_le_bytes()).map_err(io)?;
        for v in [
            spec.width,
            spec.height,
            spec.source_width,
            spec.source_height,
            spec.camera_edge,
            spec.fps,
        ] {
            send.write_all(&v.to_le_bytes()).map_err(io)?
        }
        let mut instance = Self {
            owner,
            send,
            receive,
            section,
            spec,
            stop,
            reference,
        };
        instance.model(m)?;
        Ok(instance)
    }
    fn ack(&mut self) -> Result<()> {
        let mut buf = [0u8; 4];
        if let Err(e) = self.receive.read_exact(&mut buf) {
            self.stop.check()?;
            return Err(format!("合成组件已退出。{e}"));
        }
        let len = u32::from_le_bytes(buf) as usize;
        if len > 4096 {
            return Err("合成组件响应无效".into());
        }
        if len > 0 {
            let mut msg = vec![0; len];
            self.receive.read_exact(&mut msg).map_err(io)?;
            return Err(String::from_utf8_lossy(&msg).into_owned());
        }
        self.stop.check()
    }
    fn model(&mut self, m: &Model) -> Result<()> {
        let bytes = serde_json::to_vec(&m.to_document()).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_PROJECT {
            return Err("工程数据超过 32 MiB".into());
        }
        self.send
            .write_all(&(bytes.len() as u32).to_le_bytes())
            .map_err(io)?;
        self.send.write_all(&bytes).map_err(io)?;
        self.ack()
    }
    pub fn update(&mut self, m: &Model) -> Result<()> {
        self.stop.check()?;
        self.send.write_all(&[2]).map_err(io)?;
        self.model(m)
    }
    pub fn draw(
        &mut self,
        raw: &[u8],
        time: f64,
        playing: bool,
        blur: bool,
        out: &mut [u8],
    ) -> Result<()> {
        self.stop.check()?;
        if out.len() != self.spec.bytes() {
            return Err("帧缓冲无效".into());
        }
        self.render(raw, time, playing, blur)?;
        out.copy_from_slice(self.view());
        Ok(())
    }
    pub(crate) fn render(
        &mut self,
        raw: &[u8],
        time: f64,
        playing: bool,
        blur: bool,
    ) -> Result<()> {
        self.stop.check()?;
        let len = self.spec.input();
        if !time.is_finite() || (!self.reference && raw.len() != len) {
            return Err("帧缓冲无效".into());
        }
        let ptr = self.section.0.Value.cast::<u8>();
        // SAFETY: only one request may be in flight. Writes to the input
        // precede the command. The child's reply releases its output bytes.
        if !self.reference {
            unsafe { std::ptr::copy_nonoverlapping(raw.as_ptr(), ptr, len) }
        }
        let mut cmd = [0u8; 11];
        cmd[0] = 1;
        cmd[1..9].copy_from_slice(&time.to_le_bytes());
        cmd[9] = playing as u8;
        cmd[10] = blur as u8;
        self.send.write_all(&cmd).map_err(io)?;
        self.ack()
    }
}
impl Bridge {
    // No writer can be active between the acknowledgement and the next &mut borrow.
    pub(crate) fn view(&self) -> &[u8] {
        unsafe {
            std::slice::from_raw_parts(
                self.section.0.Value.cast::<u8>().add(self.spec.input()),
                self.spec.bytes(),
            )
        }
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        if !self.stop.cancelled() && self.send.write_all(&[0]).is_ok() {
            let start = std::time::Instant::now();
            while start.elapsed().as_millis() < 150
                && matches!(self.owner.process.try_wait(), Ok(None))
            {
                std::thread::sleep(std::time::Duration::from_millis(2))
            }
        }
    }
}
