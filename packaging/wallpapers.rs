//! Recorduo original Midnight wallpaper. No input textures, fonts or network.
//! Build with rustc -O --edition=2024 and pass an empty output folder and ffmpeg.exe.
use std::{env, fs, io::Write, process::{Command, Stdio}};

fn rgb(h: u32) -> [f32; 3] {
    [16, 8, 0].map(|i| ((h >> i) & 255) as f32)
}
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.))
}
fn main() {
    let mut args = env::args_os().skip(1);
    let out = std::path::PathBuf::from(args.next().unwrap());
    let encoder = args.next().unwrap();
    fs::create_dir_all(&out).unwrap();
    let (w, h) = (4096, 2560);
    let [sky, mid, glow, rim, base] = [0x080b1d,0x272944,0x515585,0xb6c8ff,0x0a0c18].map(rgb);
    let (angle, phase) = (0.50f32, 2.9f32);
    let (s, c) = angle.sin_cos();
    let mut pixels = Vec::with_capacity(w*h*3);
    let mut seed = 41u32;
    for y in 0..h {
        let dy = y as f32 / h as f32 - 0.5;
        for x in 0..w {
            let dx = (x as f32 - w as f32 * 0.5) / h as f32;
            let (u, v) = (c*dx - s*dy, s*dx + c*dy);
            let mut color = mix(sky, mid, 1.0-((u+0.25).powi(2)+(v+0.2).powi(2))*1.8);
            // Backlit curves with soft penumbrae and narrow highlights.
            for layer in 0..5 {
                let i = layer as f32;
                let wave = (2.5*u + phase + i*0.83).sin();
                let z = v + 0.44 - 0.22*i + 0.21*wave + 0.13*(u-0.22*i).powi(2);
                let light = (0.56 + 0.42*(3.8*u + phase - i*1.6).cos()).clamp(0.,1.);
                let top = mix(mid, glow, light * (1.06 - 0.12*i));
                let sheet = mix(top, base, 1.0-(-z.max(0.)*(3.0+light*5.)).exp());
                let edge = (-z.abs()*(105.0 + i*13.0)).exp();
                color = mix(color, sheet, 0.5+z*680.);
                color = mix(color, rim, edge*(0.12+0.65*light));
            }
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let dither = (seed >> 16) as f32 / 65536.;
            pixels.extend(color.map(|channel| (channel + dither) as u8));
        }
    }
    let mut child = Command::new(&encoder)
        .args(["-nostdin","-loglevel","error","-n","-f","rawvideo","-pix_fmt","rgb24",
            "-s","4096x2560","-i","pipe:0","-frames:v","1","-q:v","2","-pix_fmt","yuvj444p"])
        .arg(out.join("Midnight.jpg")).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(&pixels).unwrap();
    assert!(child.wait().unwrap().success());
}
