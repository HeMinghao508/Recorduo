//! Native panel tests. A private generated project, WARP and a local queue let
//! us inspect requests before any file picker, device or network entry point.
use super::*;
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0},
            Direct3D11::*,
            Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
        },
    },
    core::Interface,
};

const W: usize = 880;
const H: usize = 1120;
struct Panel {
    ui: Ui,
    rx: Receiver<Request>,
    ink: Ink,
    context: ID3D11DeviceContext,
    target: ID3D11Texture2D,
    copy: ID3D11Texture2D,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.ui.shutdown()
    }
}
impl Panel {
    fn new(modify: impl FnOnce(&mut crate::Editor)) -> Self {
        let home = PathBuf::from(std::env::var_os("MIO_FFMPEG_DIR").unwrap());
        mio_scene::configure_native_assets(home.parent().unwrap()).unwrap();
        let (host, _) = crate::captions::test_files::generated_project();
        let doc = {
            let mut lock = host.editor.lock().unwrap();
            let e = lock.as_mut().unwrap();
            modify(e);
            e.session()
        };
        let mut ui = Ui::new(host).unwrap();
        ui.jobs.close();
        let (work, rx) = sync_channel(16);
        ui.jobs = Queue {
            scene: ScenePlan::default(),
            model: Some(work.clone()),
            work: Some(work),
            media: None,
            rx: sync_channel(1).1,
            workers: vec![],
        };
        ui.screen.caption_list = crate::captions::CaptionList::new(&doc);
        ui.screen.doc = doc;
        ui.effects = false;
        ui.w = W as f32;
        ui.h = H as f32;
        ui.screen.timeline.zoom = 1.;
        ui.screen.timeline.rail = R(0., ui.h, ui.w, 28.);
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
            let (device, context) = (device.unwrap(), context.unwrap());
            let desc = D3D11_TEXTURE2D_DESC {
                Width: W as u32,
                Height: H as u32,
                ArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as _,
                ..Default::default()
            };
            let (mut target, mut copy) = (None, None);
            device
                .CreateTexture2D(&desc, None, Some(&mut target))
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
                    Some(&mut copy),
                )
                .unwrap();
            let target = target.unwrap();
            Self {
                ui,
                rx,
                ink: crate::ui::icons::ink(target.cast().unwrap()).unwrap(),
                context,
                target,
                copy: copy.unwrap(),
            }
        }
    }
    fn drain(&mut self) {
        for _ in 0..32 {
            let Ok(job) = self.rx.try_recv() else { return };
            assert!(
                matches!(
                    job.op.as_str(),
                    "inspect_look"
                        | "speech_options"
                        | "speech_review"
                        | "caption"
                        | "remove_caption"
                        | "transform_caption"
                        | "edit"
                        | "inspect_camera"
                        | "preview_options"
                ),
                "unexpected {}",
                job.op
            );
            assert!(
                !matches!(job.args["op"].as_str(), Some("Import" | "Image" | "Video"))
                    && job.args["value"] != "Local"
            );
            let result = commands::invoke(&self.ui.host, &job.op, job.args.clone());
            assert!(result.is_ok(), "{} {:?} {:?}", job.op, job.args, result);
            self.ui.finish(Answer {
                job,
                result,
                bytes: vec![],
            });
        }
        panic!("unbounded job loop");
    }
    fn show(&mut self, page: &str) {
        self.ui.show_panel(page, false);
        self.drain();
        self.paint();
    }
    fn paint(&mut self) {
        self.draw(false)
    }
    fn draw(&mut self, timeline: bool) {
        self.surface(|ui, b| {
            for left in [false, true] {
                let dock = if left {
                    &mut ui.screen.left
                } else {
                    &mut ui.screen.right
                };
                if dock.page.is_empty() {
                    continue;
                }
                dock.width = 320.;
                dock.advance(1.);
                dock.area = R(if left { 0. } else { 554. }, 5., 320., ui.h - 10.);
                ui.panel(b, left);
            }
            if timeline {
                ui.timeline(b, R(0., 780., W as f32, 320.));
            }
        });
    }
    fn surface(&mut self, paint: impl FnOnce(&mut Ui, &mut Board)) {
        let ui = &mut self.ui;
        let mut motion = HashMap::new();
        let mut b = Board {
            k: &self.ink,
            pointer: [0., 0.],
            t: Theme::new(false),
            dt: 1.,
            lang: ui.locale(),
            focus: "",
            hot: "",
            pressed: "",
            hits: vec![],
            motion: &mut motion,
            more: false,
            clip: None,
            opacity: 1.,
        };
        unsafe {
            self.ink.rt.BeginDraw();
            self.ink.rt.Clear(Some(&Default::default()))
        }
        paint(ui, &mut b);
        ui.overlays(&mut b);
        unsafe { self.ink.rt.EndDraw(None, None) }.unwrap();
        ui.hits = b.hits;
    }
    fn has(&self, id: &str) -> bool {
        self.ui.hits.iter().any(|h| h.id == id)
    }
    fn hit(&self, id: &str) -> &Hit {
        self.ui.hits.iter().find(|h| h.id == id).unwrap_or_else(|| {
            panic!(
                "missing {id}: {:?}",
                self.ui.hits.iter().map(|h| &h.id).collect::<Vec<_>>()
            )
        })
    }
    fn click(&mut self, id: &str) {
        let r = self.hit(id).r;
        assert_eq!(self.ui.hit(r.x(), r.y()).unwrap().id, id);
        self.ui.down(r.x(), r.y(), id.starts_with("reset:"), false);
        self.ui.up(r.x(), r.y());
    }
    fn apply(&mut self, id: &str) {
        self.click(id);
        self.drain();
        self.paint();
    }
    fn pixels(&self) -> Vec<u8> {
        unsafe {
            self.context.CopyResource(&self.copy, &self.target);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.copy, 0, D3D11_MAP_READ, 0, Some(&mut m))
                .unwrap();
            let mut pixels = Vec::with_capacity(W * H * 4);
            for y in 0..H {
                pixels.extend_from_slice(std::slice::from_raw_parts(
                    m.pData.cast::<u8>().add(y * m.RowPitch as usize),
                    W * 4,
                ));
            }
            self.context.Unmap(&self.copy, 0);
            pixels
        }
    }
    fn rgb(data: &[u8], x: f32, y: f32) -> u32 {
        let at = (y as usize * W + x as usize) * 4;
        u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) & 0xffffff
    }
    fn response(&mut self, op: &str, args: Value, result: Result<Value, String>) {
        let job = Request {
            op: op.into(),
            args,
            block: true,
        };
        self.ui.finish(Answer {
            job,
            result,
            bytes: vec![],
        })
    }
}
fn revise(e: &mut crate::Editor, f: impl FnOnce(&mut Value)) {
    let mut source = e.history.current().to_document();
    f(&mut source);
    e.commit(mio_core::model::Model::parse(source).unwrap());
}

use mio_transcription::{activity::PauseResult, native::Analysis};
impl Panel {
    fn expect_job(&mut self, op: &str) -> Request {
        let job = self.rx.try_recv().expect("expected a queued task");
        assert_eq!(job.op, op);
        job
    }
    fn analysis(&mut self, op: &str, outcome: Analysis) {
        self.ui.start_speech(op);
        let request = self.rx.try_recv().unwrap();
        assert_eq!(request.op, "speech_run");
        let result = crate::speech::generated_analysis(&self.ui.host, &request.args, outcome);
        assert!(result.is_ok(), "{result:?}");
        self.ui.finish(Answer {
            job: request,
            result,
            bytes: vec![],
        });
        self.drain();
        self.paint();
    }
}
mod output;
mod recognition;
mod subtitles;

mod controls;
mod narration;
mod transfers;
