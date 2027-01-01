//! Draw DirectWrite layouts directly on the D3D11 backbuffer via Direct2D.
//! Stable grayscale rasterization, single rounding at device-pixel origins.
mod art;
mod backdrop;
pub use art::{ICONS, IconSet};
mod surface;
pub use surface::points as surface_points;
mod opacity;
pub use opacity::OpacityLayer;
mod menu;
pub use menu::PopupPaint;
mod lanes;
mod digits;
mod samples;
mod text;
use crate::layout::R;
use std::{cell::RefCell, collections::HashMap};
use windows::{
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
        Dxgi::{Common::*, IDXGISurface},
    },
    core::{Result, w},
};
use windows_numerics::Vector2;
type Key = (String, u32, u32, u32, bool, u8);
/// A target-specific renderer for premultiplied BGRA surfaces.
///
/// Keep one instance per DXGI back buffer. Set the target DPI for your window,
/// draw within the target's BeginDraw / EndDraw pair, and release the instance
/// before resizing the swap chain. All coordinates are device-independent.
pub struct Ink {
    backdrop: backdrop::Backdrop,
    digits: RefCell<digits::Atlases>,
    contours: RefCell<surface::Contours>,
    layers: [RefCell<Option<ID2D1Layer>>; 2],
    edge_fade: std::cell::OnceCell<Option<ID2D1LinearGradientBrush>>,
    menu: RefCell<Option<menu::Backdrop>>,
    slider: Option<ID2D1LinearGradientBrush>,
    meter: Option<ID2D1LinearGradientBrush>,
    factory: ID2D1Factory,
    lanes: RefCell<lanes::Brushes>,
    pub serial: u64,
    icons: Option<&'static IconSet>,
    art: RefCell<art::Artwork>,
    pub rt: ID2D1RenderTarget,
    brush: ID2D1SolidColorBrush,
    write: IDWriteFactory,
    formats: RefCell<HashMap<(u32, bool), IDWriteTextFormat>>,
    texts: RefCell<HashMap<Key, IDWriteTextLayout>>,
}
fn rgba(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((c >> 16) & 255) as f32 / 255.,
        g: ((c >> 8) & 255) as f32 / 255.,
        b: (c & 255) as f32 / 255.,
        a,
    }
}
fn rect(r: R) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.0,
        top: r.1,
        right: r.right(),
        bottom: r.bottom(),
    }
}
fn round(r: R, a: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect(r),
        radiusX: a,
        radiusY: a,
    }
}
impl Ink {
    /// The D3D11 device must have BGRA support enabled.
    pub fn new(surface: IDXGISurface) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED)?;
            let rt = factory.CreateDxgiSurfaceRenderTarget(
                &surface,
                &D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                },
            )?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = rt.CreateSolidColorBrush(&rgba(0xffffff, 1.), None)?;
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.,
                    color: rgba(0xffffff, 1.),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.,
                    color: rgba(0xfafafc, 1.),
                },
            ];
            let slider = rt
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .and_then(|colors| {
                    rt.CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: Vector2::default(),
                            endPoint: Vector2 { X: 0., Y: 1. },
                        },
                        None,
                        &colors,
                    )
                })
                .ok();
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            Ok(Self {
                backdrop: Default::default(),
                digits: RefCell::default(),
                contours: RefCell::default(),
                layers: Default::default(),
                edge_fade: Default::default(),
                menu: RefCell::default(),
                slider,
                meter: Self::monitor_brush(&rt).ok(),
                factory,
                lanes: RefCell::default(),
                icons: None,
                art: RefCell::default(),
                serial: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                rt,
                brush,
                write,
                formats: RefCell::default(),
                texts: RefCell::default(),
            })
        }
    }
    pub fn clip(&self, r: R) {
        unsafe {
            self.rt
                .PushAxisAlignedClip(&rect(r), D2D1_ANTIALIAS_MODE_ALIASED)
        }
    }
    pub fn pop(&self) {
        unsafe { self.rt.PopAxisAlignedClip() }
    }
    fn pen(&self, c: u32, a: f32) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&rgba(c, a)) }
        &self.brush
    }
    pub fn rect(&self, r: R, c: u32, a: f32, radius: f32) {
        if r.2 <= 0. || r.3 <= 0. {
            return;
        }
        unsafe {
            let b = self.pen(c, a);
            if radius > 0. {
                self.rt.FillRoundedRectangle(&round(r, radius), b)
            } else {
                self.rt.FillRectangle(&rect(r), b)
            }
        }
    }
    pub fn slider_face(&self, r: R, alpha: f32, hover: bool, radius: f32) {
        if hover {
            return self.rect(r, 0xffffff, alpha, radius);
        }
        let Some(fill) = &self.slider else {
            return self.rect(r, 0xfcfcfe, alpha, radius);
        };
        unsafe {
            fill.SetStartPoint(Vector2 { X: r.0, Y: r.1 });
            fill.SetEndPoint(Vector2 {
                X: r.0,
                Y: r.bottom(),
            });
            fill.SetOpacity(alpha);
            self.rt.FillRoundedRectangle(&round(r, radius), fill);
        }
    }
    pub fn edge(&self, r: R, c: u32, a: f32, radius: f32, w: f32) {
        unsafe {
            self.rt
                .DrawRoundedRectangle(&round(r, radius), self.pen(c, a), w, None)
        }
    }
    pub fn circle(&self, x: f32, y: f32, r: f32, c: u32, a: f32) {
        unsafe {
            self.rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: x, Y: y },
                    radiusX: r,
                    radiusY: r,
                },
                self.pen(c, a),
            )
        }
    }
    pub fn line(&self, x: f32, y: f32, xx: f32, yy: f32, w: f32, c: u32, a: f32) {
        unsafe {
            self.rt.DrawLine(
                Vector2 { X: x, Y: y },
                Vector2 { X: xx, Y: yy },
                self.pen(c, a),
                w,
                None,
            )
        }
    }
    pub fn text(
        &self,
        s: &str,
        r: R,
        size: f32,
        bold: bool,
        align: u8,
        c: u32,
        a: f32,
    ) -> Result<()> {
        if s.is_empty() || r.2 <= 0. || r.3 <= 0. || a <= 0. {
            return Ok(());
        }
        let (mut dx, mut dy) = (0., 0.);
        unsafe { self.rt.GetDpi(&mut dx, &mut dy) }
        let r = text::snap(r, dx, dy);
        if r.2 < 2. || r.3 < 2. {
            return Ok(());
        }
        let px = (size * 4.).round() as u32;
        let draw = |layout: &IDWriteTextLayout| unsafe {
            self.rt.DrawTextLayout(
                Vector2 { X: r.0, Y: r.1 },
                layout,
                self.pen(c, a),
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            )
        };
        // Keep the full input for shaping and trimming, without pinning
        // arbitrarily large document strings in the chrome cache.
        if s.len() > 8192 {
            draw(&text::layout(self, s, r, px, bold, align)?);
            return Ok(());
        }
        let key = (s.to_owned(), px, r.2.to_bits(), r.3.to_bits(), bold, align);
        let mut cache = self.texts.borrow_mut();
        if let Some(layout) = cache.get(&key) {
            draw(layout);
            return Ok(());
        }
        let layout = text::layout(self, s, r, px, bold, align)?;
        draw(&layout);
        if cache.len() >= 384 {
            cache.retain(|k, _| !k.0.chars().any(|c| c.is_ascii_digit()));
            if cache.len() >= 320 {
                cache.clear()
            }
        }
        cache.insert(key, layout);
        Ok(())
    }
}

#[cfg(test)]
fn test_skia() {
    macstyle_skia::set_home(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Program"))
        .unwrap();
}
