//! Draw the first real editor frame underneath a transient, sharp brand mark.
//! The preview cutout and the surrounding UI are committed together.
use super::*;

#[derive(Default)]
pub(in crate::ui) struct Arrival {
    shown: Option<Instant>,
    reveal: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Frame {
    cover: f32,
    mark: f32,
    diameter: f32,
    seconds: f32,
}

const MAX_WAIT: Duration = Duration::from_secs(3);
const ENTER: f32 = 0.28;
const EXIT: f32 = 0.42;
const REVEAL: f32 = 0.80;

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl Arrival {
    fn sample(&mut self, now: Instant, ready: bool) -> Option<Frame> {
        let shown = *self.shown.get_or_insert(now);
        let elapsed = now.saturating_duration_since(shown);
        // Do not delay a fast preview or replay the reveal on a later seek.
        if ready || elapsed >= MAX_WAIT {
            self.reveal.get_or_insert(now);
        }
        let clear = self.reveal.map_or(0., |at| now.saturating_duration_since(at).as_secs_f32());
        if clear >= REVEAL { return None }
        let seconds = elapsed.as_secs_f32();
        let enter = (seconds / ENTER).min(1.);
        // The background can clear immediately. Let the mark finish entering
        // even on a warm decoder, then fade it before the last blur is gone.
        let exit = smooth((clear - 0.12).min(seconds - ENTER) / EXIT);
        let scale = 1. - 0.22 * (1. - enter).powi(3) + 0.12 * exit;
        let breath = 0.5 - 0.5 * (std::f32::consts::TAU * seconds / loader::PERIOD).cos();
        Some(Frame {
            cover: 0.5 + 0.5 * (std::f32::consts::PI * clear / REVEAL).cos(),
            mark: (0.91 + 0.09 * breath) * smooth(enter) * (1. - exit),
            diameter: (72. + 3. * breath) * scale,
            // Start at frame 15 of the transparent 50 fps loop. Even a fast
            // first preview then shows motion before the fade finishes.
            seconds: seconds + 0.30,
        })
    }
}

impl Ui {
    pub(in crate::ui) fn paint_recording_arrival(
        &mut self, b: &mut Board, stage: R, has_video: bool, now: Instant,
    ) -> bool {
        let Some(state) = self.screen.recording_arrival.as_mut() else { return false };
        let status = &self.screen.status;
        let interrupted = !self.effects || status.error.is_some() || !self.pop.dialog.is_empty()
            || self.pop.feedback.is_some() || self.pop.until.is_some() || !self.pop.menu.is_empty()
            || self.screen.playing;
        let frame = if interrupted { None } else { state.sample(now, has_video && status.ready) };
        let Some(frame) = frame else {
            self.screen.recording_arrival = None;
            return false;
        };

        let bounds = R(0., 0., self.w, self.h);
        // Blend the first decoded image in from the same panel used before
        // decode, even when the first video frame is very bright.
        if has_video {
            b.k.rect(stage, b.t.panel, frame.cover, 8.);
        }
        b.k.gaussian_backdrop(8.5 * frame.cover);
        // Darken both themes and the decoded preview, leaving the logo clear.
        b.k.rect(bounds, 0x000000, 0.40 * frame.cover, 0.);
        if frame.mark > 0. {
            let opacity = b.opacity;
            b.opacity *= frame.mark;
            loader::inline(b, bounds.x(), bounds.y(), frame.diameter, frame.seconds, true);
            b.opacity = opacity;
        }
        // Keep window management available. Hidden edits must not accept clicks.
        b.hits.retain(|h| matches!(h.id.as_str(), "min" | "max" | "close"));
        b.more = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_enters_and_exits_while_the_background_clears_without_rewinding() {
        let mut a = Arrival::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let start = a.sample(now, false).unwrap();
        let entering = a.sample(at(140), false).unwrap();
        let shown = a.sample(at(280), false).unwrap();
        let pulse = a.sample(at(900), false).unwrap();
        assert_eq!(start.cover, 1.);
        assert_eq!(start.mark, 0.);
        assert!(start.diameter < entering.diameter && entering.diameter < shown.diameter);
        assert!(entering.mark > 0.4 && entering.mark < 0.5);
        assert!(pulse.mark > shown.mark && pulse.diameter > shown.diameter);
        assert!((pulse.seconds - start.seconds - 0.9).abs() < 0.001);
        let ready = a.sample(at(901), true).unwrap();
        assert_eq!(ready.cover, 1.);
        let exiting = a.sample(at(1231), false).unwrap();
        assert!(exiting.diameter > ready.diameter && (0.4..0.55).contains(&exiting.mark));
        let mid = a.sample(at(1301), false).unwrap();
        assert!((mid.cover - 0.5).abs() < 0.001 && mid.mark < exiting.mark);
        let tail = a.sample(at(1501), true).unwrap();
        assert_eq!(tail.mark, 0.);
        assert!(tail.cover > 0. && tail.cover < mid.cover);
        assert!(a.sample(at(1701), true).is_none());

        let mut fast = Arrival::default();
        assert_eq!(fast.sample(now, true).unwrap().mark, 0.);
        assert!(fast.sample(at(280), true).unwrap().mark > 0.9);
        assert_eq!(fast.sample(at(720), true).unwrap().mark, 0.);
        assert!(fast.sample(at(800), true).is_none());
        let mut stalled = Arrival::default();
        stalled.sample(now, false);
        assert!(stalled.sample(now + MAX_WAIT + Duration::from_secs(1), false).is_some());
        assert!(stalled.sample(now + MAX_WAIT + Duration::from_secs(2), false).is_none());
    }

    #[test]
    #[ignore = "Private HWND, simulated saving, bundled project and real preview"]
    fn private_recording_arrival_to_first_video_frame() {
        use crate::shell::native_tests::{isolated_window, private_desktop};
        private_desktop(|| isolated_window(|hwnd, ui| {
            let host = ui.host.clone();
            ui.resize(1100, 720, 1.);
            ui.effects = true;
            ui.prefs["theme"] = json!("dark");
            ui.proof_hud("finalizing");
            let mut gpu = crate::view::Painter::new(hwnd as isize).unwrap();
            crate::preview::Preview::start(host.clone(), hwnd as isize).unwrap();
            let session = crate::open_demo(&host).unwrap();
            ui.finish_capture_fixture(Ok(json!({"session": session})));
            assert!(ui.editing() && !ui.hud());
            let raster = Raster::new(1100, 720);
            let frames = std::env::var_os("MIO_ARRIVAL_FRAMES").map(std::path::PathBuf::from);
            let mut last_blur = 8.5;
            for ms in (0u64..2000).step_by(if frames.is_some() { 20 } else { 300 }) {
                // Sample an isolated entrance and exit, then test the real decoder below.
                let start = Instant::now() - Duration::from_millis(ms);
                ui.screen.recording_arrival = Some(Arrival {
                    shown: Some(start),
                    reveal: (ms >= 1200).then_some(start + Duration::from_millis(1200)),
                });
                let pixels = raster.ink_frame(1., |ink| {
                    let stage = ui.draw(ink, false);
                    assert!(stage.2 > 128. && stage.3 > 90.);
                    let blur = ink.take_modal_blur();
                    assert!(blur <= last_blur);
                    if ms < 1200 { assert!(blur >= 8.); }
                    if ms >= 1800 { assert!(blur < 1.5); }
                    last_blur = blur;
                });
                if (300..=1200).contains(&ms) {
                    // The center, gap and outer margin reveal the same dim preview.
                    for dx in [0., 27., 42.] {
                        pixels.near(550. + dx, 360., 0x101010, 255);
                    }
                }
                // Follow the gaps on both centerlines. Scaling or pulsing a
                // frozen logo alone cannot pass these angular checks.
                let blue = |dx: f32, dy: f32| {
                    let rgb = pixels.rgb(550. + dx, 360. + dy);
                    (rgb & 255) > 175 && (rgb >> 16) < 50
                };
                match ms {
                    0 | 1800 => assert_eq!(pixels.count(R(510.,320.,80.,80.), |c| c & 255 > 100), 0),
                    300 => assert!(!blue(0., 33.) && !blue(0., -21.) && blue(-33., 0.)),
                    600 => assert!(!blue(-33., 0.) && !blue(21., 0.) && blue(33., 0.) && blue(-21., 0.)),
                    _ => {}
                }
                assert!(ui.counter().is_none() && ui.stroke().is_none() && ui.animating());
                assert!(!ui.hits.iter().any(|h|h.id=="stage"));
                let data = unsafe {std::slice::from_raw_parts(pixels.data.as_ptr().cast(),pixels.data.len()*4)};
                if let Some(dir) = &frames {
                    let path = dir.join(format!("rings-{:02}.png", ms / 20));
                    crate::verify::observe::save(&path, data, 1100, 720, 4400).unwrap();
                }
                if ms == 600 && let Some(dir) = std::env::var_os("MIO_HUD_PROOF") {
                    crate::verify::observe::save(&std::path::PathBuf::from(dir).join("arrival.png"),
                        data,1100,720,4400).unwrap();
                }
            }
            // The synthetic snapshots above must not consume the real decoder's time.
            let start = Instant::now();
            ui.screen.recording_arrival = Some(Arrival::default());
            let mut first_video = None;
            loop {
                ui.tick();
                assert!(ui.status_error.is_empty(), "{}", ui.status_error);
                let layer = host.preview.layer.lock().unwrap().clone();
                let video = layer.is_some();
                gpu.render(1100,720,1.,|ink|ui.draw(ink,video),layer).unwrap();
                gpu.submit(ui.stroke(),ui.counter(),ui.guide()).unwrap();
                if ui.screen.recording_arrival.is_none() { break }
                if ui.screen.status.ready && video {
                    first_video.get_or_insert(start.elapsed());
                    assert!(!ui.hits.iter().any(|h|h.id=="stage"));
                }
                assert!(start.elapsed() < Duration::from_secs(6));
                std::thread::sleep(Duration::from_millis(12));
            }
            eprintln!("post-record preview={first_video:?} elapsed={:?}, ready={} video={} counter={} cover={:?} popup={} busy={} toast={}",
                start.elapsed(), ui.screen.status.ready, host.preview.layer.lock().unwrap().is_some(),
                ui.counter().is_some(), ui.entrance(), ui.popup(), ui.busy, ui.pop.until.is_some());
            assert!(first_video.is_some(), "preview never arrived during transition");
            assert!(ui.counter().is_some());
            assert!(ui.hits.iter().any(|h|h.id=="stage"));
            assert!(ui.entrance().is_none());
            assert!(ui.hits.iter().any(|h|h.id=="scrub"));
            host.preview.invalidate(true);
            host.preview.join();
        }));
    }
}
