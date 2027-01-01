//! Exercise controls through their native Draw/Hit/Ui routes on WARP. No
//! external HWND, input injection, real device, clipboard or user project.
use super::*;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct2D::Common::D2D1_COLOR_F,
            Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
    core::Interface,
};
mod appearance;
mod crop;
mod marks;
mod motion;
mod pointer;
mod presets;
mod stage;
mod webcam;
mod workspace;
mod transport;
mod shortcuts;

struct Surface {
    ink: Ink,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    staging: ID3D11Texture2D,
}
impl Surface {
    fn new(w: u32, h: u32) -> Self {
        unsafe {
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .unwrap();
            let device = device.unwrap();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as _,
                ..Default::default()
            };
            let (mut texture, mut staging) = (None, None);
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .unwrap();
            device
                .CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Usage: D3D11_USAGE_STAGING,
                        BindFlags: 0,
                        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as _,
                        ..desc
                    },
                    None,
                    Some(&mut staging),
                )
                .unwrap();
            let texture = texture.unwrap();
            let ink = crate::ui::icons::ink(texture.cast().unwrap()).unwrap();
            Self {
                ink,
                context: context.unwrap(),
                texture,
                staging: staging.unwrap(),
            }
        }
    }
    fn pixels(&self, area: R, dpi: f32) -> Vec<u32> {
        unsafe {
            self.context.CopyResource(&self.staging, &self.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))
                .unwrap();
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            self.staging.GetDesc(&mut desc);
            let mut region = Vec::new();
            for y in
                (area.1 * dpi) as usize..((area.bottom() * dpi) as usize).min(desc.Height as usize)
            {
                for x in (area.0 * dpi) as usize
                    ..((area.right() * dpi) as usize).min(desc.Width as usize)
                {
                    let ptr = map
                        .pData
                        .cast::<u8>()
                        .add(y * map.RowPitch as usize + x * 4);
                    region.push(ptr.cast::<u32>().read_unaligned() & 0xFFFFFF);
                }
            }
            self.context.Unmap(&self.staging, 0);
            region
        }
    }
    fn draw(&self, ui: &mut Ui, dt: f32) {
        self.draw_surface(ui, dt, false);
    }
    fn draw_surface(&self, ui: &mut Ui, dt: f32, full: bool) {
        let mut motion = std::mem::take(&mut ui.motion);
        let (focus, hot, pressed) = (
            ui.pt.focus.clone(),
            ui.pt.hover.clone(),
            ui.drag().to_owned(),
        );
        let mut board = Board {
            k: &self.ink,
            t: Theme::new(ui.light()),
            pointer: [ui.pt.x, ui.pt.y],
            dt,
            lang: ui.locale(),
            focus: &focus,
            hot: &hot,
            pressed: &pressed,
            hits: vec![],
            motion: &mut motion,
            more: false,
            clip: None,
            opacity: 1.,
        };
        unsafe {
            self.ink.rt.SetDpi(96. * ui.dpi, 96. * ui.dpi);
            self.ink.rt.BeginDraw();
            self.ink.rt.Clear(Some(&D2D1_COLOR_F::default()));
        }
        if full || ui.screen.right.page == "presets" {
            ui.editor(&mut board, false);
        } else if !ui.screen.right.page.is_empty() {
            ui.screen.right.advance(dt);
            ui.panel(&mut board, false);
        }
        ui.overlays(&mut board);
        unsafe { self.ink.rt.EndDraw(None, None).unwrap() }
        ui.hits = board.hits;
        ui.motion = motion;
    }
}
fn fixture(name: &str) -> Ui {
    let dir = |v: &str| PathBuf::from(std::env::var_os(v).unwrap());
    let home = dir("MIO_FFMPEG_DIR").parent().unwrap().to_owned();
    mio_skia::set_home(&home).unwrap();
    let data = dir("MIO_ORACLE_DIR").join(format!("inspect-{name}-{}", std::process::id()));
    let host = Arc::new(crate::Host {
        home,
        data: Some(data),
        smoke: true,
        ..Default::default()
    });
    host.install(dir("MIO_TOUR_DIR").join("示例工程.recorduo"))
        .unwrap();
    let doc = host.editor.lock().unwrap().as_ref().unwrap().session();
    let mut ui = Ui::new(host).unwrap();
    ui.effects = false;
    ui.w = 1120.;
    ui.h = 960.;
    ui.screen.doc = doc;
    ui.screen.timeline.zoom = 1.;
    ui.screen.divider = 0.25;
    ui.screen.scene = R(400., 120., 640., 400.);
    ui.screen.timeline.rail.1 = 1024.;
    ui.screen.right.width = 328.;
    ui.screen.right.area = R(18., 16., 328., 926.);
    ui
}
fn edit(ui: &mut Ui, f: impl FnOnce(&mut crate::editor::Editor)) {
    let mut lock = ui.host.editor.lock().unwrap();
    let e = lock.as_mut().unwrap();
    f(e);
    ui.screen.doc = e.session();
}
fn spin(ui: &mut Ui, done: impl Fn(&Ui) -> bool) {
    let start = Instant::now();
    while !done(ui) {
        assert!(
            start.elapsed() < Duration::from_secs(12),
            "worker timeout: {}, {}",
            ui.popup(),
            ui.status_error
        );
        ui.tick();
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn settle(ui: &mut Ui) {
    spin(ui, |ui| !ui.busy);
    ui.screen.autosave = None;
    assert!(ui.status_error.is_empty(), "{}", ui.status_error);
}
// Rust gives each test its own thread. Set only this thread's input queue
// and restore on unwind. No system input injection, no key log.
struct Keyboard([u8; 256]);
impl Keyboard {
    fn isolated() -> Self {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyboardState;
        let mut keys = [0u8; 256];
        assert_ne!(unsafe { GetKeyboardState(keys.as_mut_ptr()) }, 0);
        let mut state = Self(keys);
        state.shift(false);
        state
    }
    fn shift(&mut self, down: bool) {
        self.modifiers(if down { &[16] } else { &[] })
    }
    fn modifiers(&mut self, held: &[usize]) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState;
        let mut keys = [0u8; 256];
        for &id in held { keys[id] = 0x80; }
        assert_ne!(unsafe { SetKeyboardState(keys.as_mut_ptr()) }, 0);
    }
}
impl Drop for Keyboard {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::UI::Input::KeyboardAndMouse::SetKeyboardState(self.0.as_mut_ptr());
        }
    }
}
fn has(ui: &Ui, id: &str) -> bool {
    ui.hits.iter().any(|h| h.id == id)
}
fn hit(ui: &Ui, id: &str) -> Hit {
    ui.hits
        .iter()
        .find(|h| h.id == id)
        .unwrap_or_else(|| {
            panic!(
                "Missing {id}, hits {:?}",
                ui.hits.iter().map(|h| &h.id).collect::<Vec<_>>()
            )
        })
        .clone()
}
fn press(ui: &mut Ui, id: &str, double: bool, right: bool) {
    let r = hit(ui, id).r;
    ui.down(r.x(), r.y(), double, right);
    ui.up(r.x(), r.y());
}
fn click(ui: &mut Ui, id: &str) {
    press(ui, id, false, false);
    settle(ui);
}
fn check(ui: &Ui, id: &str, bounds: [f64; 3]) {
    let h = hit(ui, id);
    for (i, expected) in bounds.into_iter().enumerate() {
        near(num(&h.meta[i]), expected)
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 0.00001, "{a} != {b}")
}
