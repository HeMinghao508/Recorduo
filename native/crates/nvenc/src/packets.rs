//! A single-program H.264 transport stream for FFmpeg's stream-copy muxer.
//! NVENC emits B-frames in decode order. Each PES carries the encoder's own
//! presentation index and a separate monotone decoding timestamp.
use std::io::{self, Write};

pub struct Packets<W> {
    out: W,
    continuity: u8,
    ticks: u64,
}
const VIDEO: u16 = 0x100;
const PMT: u16 = 0x1000;
fn crc32_mpeg(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &b in bytes {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc >> 31 != 0 {
                (crc << 1) ^ 0x04c11db7
            } else {
                crc << 1
            };
        }
    }
    crc
}
fn clock(value: u64, tag: u8) -> [u8; 5] {
    [
        tag << 4 | ((value >> 29) as u8 & 14) | 1,
        (value >> 22) as u8,
        ((value >> 14) as u8 & 254) | 1,
        (value >> 7) as u8,
        ((value << 1) as u8 & 254) | 1,
    ]
}
impl<W: Write> Packets<W> {
    pub fn new(mut out: W, fps: u32) -> io::Result<Self> {
        let tables: [(u16, &[u8]); 2] = [
            (0, &[0, 0xb0, 13, 0, 1, 0xc1, 0, 0, 0, 1, 0xf0, 0]),
            (
                PMT,
                &[
                    2, 0xb0, 18, 0, 1, 0xc1, 0, 0, 0xe1, 0, 0xf0, 0, 0x1b, 0xe1, 0, 0xf0, 0,
                ],
            ),
        ];
        for (pid, section) in tables {
            let mut ts = [0xff; 188];
            ts[..5].copy_from_slice(&[0x47, 0x40 | (pid >> 8) as u8, pid as u8, 0x10, 0]);
            let end = 5 + section.len();
            ts[5..end].copy_from_slice(section);
            ts[end..end + 4].copy_from_slice(&crc32_mpeg(section).to_be_bytes());
            out.write_all(&ts)?;
        }
        Ok(Self {
            out,
            continuity: 0,
            ticks: 90000 / fps as u64,
        })
    }
    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
    pub fn frame(&mut self, data: &[u8], display: u64, decode: u64) -> io::Result<()> {
        // A four-frame lead accommodates the preset's B-frame reordering.
        // The CLI normalizes presentation zero when remuxing.
        let pts = (display + 4) * self.ticks;
        let dts = decode * self.ticks;
        if dts > pts {
            return Err(io::Error::other("Unexpected NVENC reorder distance"));
        }
        let mut first = true;
        let mut pending = data;
        while !pending.is_empty() {
            let mut ts = [0xff; 188];
            let packet_data = if first { 157 } else { 184 };
            let n = pending.len().min(packet_data);
            let adapt = 184 - n - if first { 19 } else { 0 };
            ts[..4].copy_from_slice(&[
                0x47,
                (VIDEO >> 8) as u8 | if first { 0x40 } else { 0 },
                VIDEO as u8,
                (if adapt == 0 { 0x10 } else { 0x30 }) | self.continuity,
            ]);
            self.continuity = (self.continuity + 1) & 15;
            if adapt > 0 {
                ts[4] = (adapt - 1) as u8;
                if adapt > 1 {
                    ts[5] = 0;
                }
            }
            if first {
                ts[5] = 0x10;
                ts[6..12].copy_from_slice(&[
                    (dts >> 25) as u8,
                    (dts >> 17) as u8,
                    (dts >> 9) as u8,
                    (dts >> 1) as u8,
                    (dts << 7) as u8 | 0x7e,
                    0,
                ]);
                let pes = &mut ts[4 + adapt..][..19];
                pes[..9].copy_from_slice(&[0, 0, 1, 0xe0, 0, 0, 0x80, 0xc0, 10]);
                pes[9..14].copy_from_slice(&clock(pts, 3));
                pes[14..19].copy_from_slice(&clock(dts, 1));
            }
            ts[188 - n..].copy_from_slice(&pending[..n]);
            self.out.write_all(&ts)?;
            pending = &pending[n..];
            first = false;
        }
        Ok(())
    }
}
