//! Seekable mono PCM / IEEE float WAV and RF64. The length is checked before
//! any caption callback and again on every read, including after a quiet split.
use super::{RATE, Result};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};
pub(crate) struct Wave {
    file: File,
    start: u64,
    pub total: u64,
    width: usize,
    float: bool,
}
fn exact<const N: usize>(file: &mut File) -> Result<[u8; N]> {
    let mut out = [0; N];
    file.read_exact(&mut out)
        .map_err(|_| "语音波形文件不完整")?;
    Ok(out)
}
impl Wave {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).map_err(|e| e.to_string())?;
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let header = exact::<12>(&mut file)?;
        let rf64 = &header[..4] == b"RF64";
        if (!rf64 && &header[..4] != b"RIFF") || &header[8..] != b"WAVE" {
            return Err("无效的语音波形文件".into());
        }
        let mut large = None;
        let mut format = None;
        for _ in 0..4096 {
            let id = exact::<4>(&mut file)?;
            let mut size = u32::from_le_bytes(exact(&mut file)?) as u64;
            let start = file.stream_position().map_err(|e| e.to_string())?;
            if &id == b"data" && rf64 && size == u32::MAX as u64 {
                size = large.ok_or("缺少 RF64 长度")?;
            }
            if size > len.saturating_sub(start) {
                return Err("语音音频提前结束".into());
            }
            match &id {
                b"ds64" if size >= 28 && rf64 => {
                    let _riff = exact::<8>(&mut file)?;
                    large = Some(u64::from_le_bytes(exact(&mut file)?));
                }
                b"fmt " if size >= 16 => {
                    let mut tag = u16::from_le_bytes(exact(&mut file)?);
                    let channels = u16::from_le_bytes(exact(&mut file)?);
                    let rate = u32::from_le_bytes(exact(&mut file)?);
                    let _byte_rate = exact::<4>(&mut file)?;
                    let width = u16::from_le_bytes(exact(&mut file)?);
                    let bits = u16::from_le_bytes(exact(&mut file)?);
                    if tag == 0xfffe && size >= 40 {
                        let _extra = exact::<8>(&mut file)?;
                        let guid = exact::<16>(&mut file)?;
                        if guid[2..] != [0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113] {
                            return Err("不支持的语音子格式".into());
                        }
                        tag = u16::from_le_bytes([guid[0], guid[1]]);
                    }
                    if rate != RATE as u32
                        || channels != 1
                        || !matches!((tag, width), (1, 1..=4) | (3, 4))
                        || bits != width * 8
                    {
                        return Err("需要单声道 16 kHz PCM 或浮点语音".into());
                    }
                    format = Some((width as usize, tag == 3));
                }
                b"data" => {
                    let (width, float) = format.ok_or("缺少语音格式")?;
                    if size % width as u64 != 0 {
                        return Err("语音样点不完整".into());
                    }
                    return Ok(Self {
                        file,
                        start,
                        total: size / width as u64,
                        width,
                        float,
                    });
                }
                _ => {}
            }
            file.seek(SeekFrom::Start(start + size + (size & 1)))
                .map_err(|e| e.to_string())?;
        }
        Err("波形文件分块过多".into())
    }
    pub fn read(&mut self, offset: u64, out: &mut [f32]) -> Result<()> {
        self.file
            .seek(SeekFrom::Start(self.start + offset * self.width as u64))
            .map_err(|e| e.to_string())?;
        let mut block = [0; 32_768];
        for dst in out.chunks_mut(8192) {
            let buf = &mut block[..dst.len() * self.width];
            self.file.read_exact(buf).map_err(|_| "语音音频提前结束")?;
            for (x, bytes) in dst.iter_mut().zip(buf.chunks_exact(self.width)) {
                *x = match self.width {
                    1 => (bytes[0] as f32 - 128.) / 128.,
                    2 => i16::from_le_bytes(bytes.try_into().unwrap()) as f32 / 32768.,
                    3 => i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) as f32 / 2147483648.,
                    _ if self.float => f32::from_le_bytes(bytes.try_into().unwrap()),
                    _ => i32::from_le_bytes(bytes.try_into().unwrap()) as f32 / 2147483648.,
                };
                if !x.is_finite() {
                    return Err("无效的语音样点".into());
                }
            }
        }
        Ok(())
    }
}
