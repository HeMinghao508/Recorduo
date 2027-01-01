use super::*;
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn planar_420_all_triplets() {
    const W: usize = 4096;
    const H: usize = 2048;
    let n = W * H;
    let mut canvas = GpuCanvas::new(FrameSize::new(W, H).unwrap()).unwrap();
    assert!(canvas.upload_420(W, H, &[]).is_err());
    let mut seen = vec![false; 1 << 24];
    for part in 0..2 {
        let mut bytes = vec![0u8; n * 3 / 2];
        for y in 0..H {
            for x in 0..W {
                let c = y / 2 * (W / 2) + x / 2;
                let lum = ((c >> 16) * 4 + part * 128 + 2 * (y % 2) + x % 2) as u8;
                bytes[y * W + x] = lum;
                bytes[n + c] = c as u8;
                bytes[n + n / 4 + c] = (c >> 8) as u8;
                seen[(c % 65536) * 256 + lum as usize] = true;
            }
        }
        canvas.upload_420(W, H, &bytes).unwrap();
        let gpu = &mut canvas.gpu;
        let pool = gpu.pool.as_ref().unwrap();
        unsafe {
            gpu.context.CopyResource(
                &pool.surfaces[pool.current].image,
                &canvas.source.as_ref().unwrap().1.image,
            );
        }
        let mut actual = vec![0; n * 4];
        canvas.read_bgra(&mut actual, W * 4).unwrap();

        let ff = std::path::PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap())
            .join("ffmpeg.exe");
        assert!(ff.is_absolute());
        let mut child = Command::new(ff)
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "rawvideo",
                "-pixel_format",
                "yuv420p",
                "-video_size",
                "4096x2048",
                "-i",
                "pipe:0",
                "-filter_threads",
                "2",
                "-vf",
                "fps=60:start_time=0:round=near,scale=4096:2048:flags=bilinear",
                "-frames:v",
                "1",
                "-pix_fmt",
                "bgra",
                "-threads:v",
                "1",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&bytes).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), actual.len());
        let wrong = output
            .stdout
            .iter()
            .zip(&actual)
            .filter(|(x, y)| x != y)
            .count();
        println!(
            "I420 half {part}: {} bytes, {wrong} different",
            actual.len()
        );
        assert_eq!(wrong, 0);
    }
    assert!(seen.iter().all(|p| *p));
}
