use mio_scene::NativeRenderer;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D11::*;
pub struct Fence {
    context: ID3D11DeviceContext,
    query: ID3D11Query,
}
impl Fence {
    pub fn new(renderer: &NativeRenderer) -> windows::core::Result<Self> {
        unsafe {
            let device = renderer.gpu().current_texture().unwrap().GetDevice()?;
            let context = device.GetImmediateContext()?;
            let mut query = None;
            device.CreateQuery(
                &D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                },
                Some(&mut query),
            )?;
            Ok(Self {
                context,
                query: query.unwrap(),
            })
        }
    }
    pub fn wait(&self) -> windows::core::Result<()> {
        let start = Instant::now();
        // SAFETY: the fence is reused only after its preceding signal, on the
        // same immediate context. D3D11_QUERY_EVENT returns one Win32 BOOL.
        unsafe {
            self.context.End(&self.query);
            self.context.Flush();
            loop {
                let mut done = 0i32;
                self.context.GetData(
                    &self.query,
                    Some((&raw mut done).cast()),
                    4,
                    D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
                )?;
                if done != 0 {
                    return Ok(());
                }
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "GPU synchronization timeout"
                );
                std::thread::yield_now();
            }
        }
    }
}
