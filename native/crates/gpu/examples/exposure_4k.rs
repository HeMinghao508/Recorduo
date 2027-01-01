//! Measures synchronized D3D11 shutter passes with and without host frame transfers.
use mio_gpu::{ExposurePass, FrameSize, GpuShutter, Rect};
use std::time::Instant;
fn main() -> windows::core::Result<()> {
    let size = FrameSize::new(3840, 2160)?;
    let stride = size.row_bytes();
    let mut input = vec![0u8; stride * size.height()];
    for (i, p) in input.iter_mut().enumerate() {
        *p = if i % 4 == 3 {
            255
        } else {
            (i * 37 + i / 17 + 23) as u8
        };
    }
    let mut output = vec![0u8; input.len()];
    let start = Instant::now();
    let mut gpu = GpuShutter::new()?;
    println!(
        "{} device+shader {:.2} ms",
        gpu.adapter_name(),
        start.elapsed().as_secs_f64() * 1000.
    );
    let resident = std::env::args().any(|s| s == "--resident");
    println!("Resident input and output = {resident}");
    for count in [5, 13] {
        let passes = (1..=count)
            .map(|i| {
                let x = i as f32 * 0.375;
                let y = i as f32 * 0.625;
                ExposurePass {
                    past: Rect {
                        left: -x,
                        top: y,
                        right: 3840. + x,
                        bottom: 2160. - y,
                    },
                    future: Rect {
                        left: x,
                        top: -y,
                        right: 3840. - x,
                        bottom: 2160. + y,
                    },
                }
            })
            .collect::<Vec<_>>();
        let reference = if count == 5 {
            Some(
                std::fs::read(
                    std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
                        .join("output-3840-5.bgra"),
                )
                .unwrap(),
            )
        } else {
            None
        };
        let mut times = Vec::new();
        gpu.upload_bgra(size, &input, stride)?;
        gpu.dispatch(&passes)?;
        gpu.read_bgra(&mut output, stride)?;
        let expected = output.clone();
        let source = if resident {
            gpu.upload_bgra(size, &input, stride)?;
            Some(Resident::new(&gpu)?)
        } else {
            None
        };
        for i in 0..100 {
            let start = Instant::now();
            if let Some(s) = &source {
                s.reset(&gpu)
            } else {
                gpu.upload_bgra(size, &input, stride)?;
            }
            gpu.dispatch(&passes)?;
            if let Some(s) = &source {
                s.wait()?;
            } else {
                gpu.read_bgra(&mut output, stride)?;
            }
            let ms = start.elapsed().as_secs_f64() * 1000.;
            if i == 0 {
                println!("{count} passes, first timed frame after reference check {ms:.2} ms");
                if let Some(ref data) = reference {
                    assert!(data == &output);
                }
            }
            if i >= 10 {
                times.push(ms);
            }
        }
        if resident {
            gpu.read_bgra(&mut output, stride)?;
        }
        assert!(output == expected);
        times.sort_by(f64::total_cmp);
        println!(
            "3840x2160; {count} passes; n=90; mean {:.3} ms; p50 {:.3}; p95 {:.3}; p99 {:.3}; within 16.667 ms: {}/90",
            times.iter().sum::<f64>() / 90.,
            times[44],
            times[85],
            times[89],
            times.iter().filter(|&&t| t <= 1000. / 60.).count()
        );
    }
    let transfers = gpu.transfers();
    println!("Total {transfers:?}");
    assert_eq!(transfers.frame_uploads, if resident { 4 } else { 202 });
    assert_eq!(transfers.readbacks, if resident { 4 } else { 202 });
    assert_eq!(transfers.dispatches, 1818);
    Ok(())
}

use windows::Win32::Graphics::Direct3D11::*;

struct Resident {
    context: ID3D11DeviceContext,
    pristine: ID3D11Texture2D,
    query: ID3D11Query,
}

impl Resident {
    fn new(gpu: &GpuShutter) -> windows::core::Result<Self> {
        let input = gpu.current_texture().expect("uploaded");
        // SAFETY: both resources use the same device and exact texture description.
        unsafe {
            let device = input.GetDevice()?;
            let context = device.GetImmediateContext()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            input.GetDesc(&mut desc);
            let mut pristine = None;
            device.CreateTexture2D(&desc, None, Some(&mut pristine))?;
            let pristine = pristine.unwrap();
            context.CopyResource(&pristine, input);
            let mut query = None;
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut query),
            )?;
            let current = Self {
                context,
                pristine,
                query: query.unwrap(),
            };
            current.wait()?;
            Ok(current)
        }
    }
    fn reset(&self, gpu: &GpuShutter) {
        // SAFETY: dispatch unbinds the views. The benchmark does not resize the pool.
        unsafe {
            self.context
                .CopyResource(gpu.current_texture().unwrap(), &self.pristine)
        }
    }
    fn wait(&self) -> windows::core::Result<()> {
        let since = Instant::now();
        // SAFETY: an event query writes one BOOL. Only one frame is outstanding.
        unsafe {
            self.context.End(&self.query);
            self.context.Flush();
            loop {
                let mut done = 0_i32;
                self.context.GetData(
                    &self.query,
                    Some((&raw mut done).cast()),
                    4,
                    D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
                )?;
                if done != 0 {
                    return Ok(());
                }
                assert!(since.elapsed().as_secs() < 5, "GPU query timed out");
                std::thread::yield_now();
            }
        }
    }
}
