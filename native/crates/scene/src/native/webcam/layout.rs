//! A layout is sampled in edit time. It never depends on the last rendered
//! frame, so playing backwards, seeking and exporting see the same transition.
use super::{FrameSize, Model, Track};
use mio_core::model::webcam::{ClipWebcam, Mode};
use mio_gpu::WebcamPose as Pose;

fn target(
    style: Option<ClipWebcam>,
    track: &Track,
    w: f32,
    h: f32,
    source: f64,
    zoom: f32,
) -> Pose {
    let mut p = Pose {
        rect: [0., 0., w, h],
        opacity: 1.,
        ..Default::default()
    };
    match style {
        Some(s) => match s.layout {
            Mode::Fullscreen => {}
            Mode::Screen => p.opacity = 0.,
            Mode::Overlay | Mode::Split => {
                let l = s.overlay_layout(w, h);
                p.rect = l.bounds(s.overlay());
                p.radius = l.side * 0.5 * s.roundness;
                p.floating = 1.;
            }
        },
        None => {
            let at = track.at(source);
            let l = track.layout(w, h, at, zoom);
            p.rect = l.bounds(at);
            p.radius = l.side * 0.5 * track.roundness;
            p.floating = 1.;
        }
    }
    p
}

// The reference grows the floating camera slightly as it dissolves.
// Hold the outer corner inside the canvas and avoid crossing the screen.
fn hidden(mut p: Pose, w: f32, h: f32) -> Pose {
    p.opacity = 0.;
    p.reserve = [0.; 2];
    let [l, t, r, b] = p.rect;
    let dx = (r - l) * 0.16 * p.floating;
    let dy = (b - t) * 0.16 * p.floating;
    let x = (l - dx * 0.5).clamp(0., (w - (r - l + dx)).max(0.));
    let y = (t - dy * 0.5).clamp(0., (h - (b - t + dy)).max(0.));
    p.rect = [x, y, x + r - l + dx, y + b - t + dy];
    p.radius *= 1. + 0.16 * p.floating;
    p
}
fn mix(mut a: Pose, mut b: Pose, w: f32, h: f32, t: f32) -> Pose {
    let fade = a.opacity == 0. || b.opacity == 0.;
    if a.opacity == 0. {
        a = hidden(b, w, h)
    }
    if b.opacity == 0. {
        b = hidden(a, w, h)
    }
    let u = if fade {
        let k = (t * 2.).min(1.);
        k * k * (3. - 2. * k)
    } else {
        // A critically damped slide. The leading edge has covered about 80%
        // of its distance 250 ms into the 600 ms sweep.
        let k = 7. * t;
        (1. - (1. + k) * (-k).exp()) / (1. - 8. * (-7f32).exp())
    };
    let lerp = |l: f32, r: f32| l + (r - l) * u;
    let rect = std::array::from_fn(|i| lerp(a.rect[i], b.rect[i]));
    // Keep relative roundness until the last fifth of the expansion. A
    // fixed pixel radius already looks square when a small inset grows.
    // Use the same shape at a given size in both directions, independent of fps.
    let radius = if !fade && a.floating != b.floating {
        let inset = if a.floating > b.floating { a } else { b };
        let k = (lerp(a.floating, b.floating) / 0.2).clamp(0., 1.);
        let side = |r: [f32; 4]| (r[2] - r[0]).min(r[3] - r[1]).max(1.);
        inset.radius * (side(rect) / side(inset.rect)) * k * k * (3. - 2. * k)
    } else {
        lerp(a.radius, b.radius)
    };
    Pose {
        rect,
        reserve: [0.; 2],
        radius,
        opacity: lerp(a.opacity, b.opacity),
        floating: lerp(a.floating, b.floating),
    }
}
pub(super) fn sample(
    m: &Model,
    track: &Track,
    size: FrameSize,
    time: f64,
    still: bool,
    zoom: f32,
) -> Option<[Pose; 2]> {
    let line = &m.timeline;
    if !line.has_clip_webcam() {
        return None;
    }
    let (i, src) = line.locate(time);
    let now = m.clip_webcam(i);
    let (w, h) = (size.width() as f32, size.height() as f32);
    let clips = line.clips();
    for j in [i, i + 1] {
        if j == 0 || j >= clips.len() {
            continue;
        }
        let prev = m.clip_webcam(j - 1);
        let next = m.clip_webcam(j);
        if prev == next {
            continue;
        }
        let boundary = line.start_of(j as isize);
        // Adjacent sweeps never overlap, including very short clips.
        let before = (clips[j - 1].duration() / 3.).min(0.20);
        let after = (clips[j].duration() * 2. / 3.).min(0.40);
        let elapsed = time - boundary + before;
        let duration = before + after;
        if elapsed < 0. || elapsed >= duration {
            continue;
        }
        let a = target(
            prev,
            track,
            w,
            h,
            if j == i {
                clips[j - 1].out.next_down()
            } else {
                src
            },
            zoom,
        );
        let b = target(
            next,
            track,
            w,
            h,
            if j == i { src } else { clips[j].input },
            zoom,
        );
        let half = if still { 0. } else { 0.009 * track.blur as f64 };
        return Some(
            [-half, half]
                .map(|dt| mix(a, b, w, h, ((elapsed + dt) / duration).clamp(0., 1.) as f32)),
        );
    }
    Some([target(Some(now?), track, w, h, src, zoom); 2])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_layout_delays_corners_until_nearly_fullscreen() {
        let full = Pose {
            rect: [0., 0., 1920., 1080.],
            opacity: 1.,
            ..Default::default()
        };
        let pip = Pose {
            rect: [1458., 618., 1890., 1050.],
            opacity: 1.,
            floating: 1.,
            radius: 216.,
            ..Default::default()
        };
        let forward = |t| mix(pip, full, 1920., 1080., t);
        let reverse = |t| mix(full, pip, 1920., 1080., t);
        assert_eq!(forward(0.).radius, pip.radius);
        let still_round = forward(0.4);
        assert!((0.2..0.25).contains(&still_round.floating));
        let roundness = |p: Pose| 2. * p.radius / (p.rect[3] - p.rect[1]);
        assert!((roundness(still_round) - 1.).abs() < 1e-5);
        let late = forward(0.55);
        assert!((0.08..0.11).contains(&late.floating));
        assert!((0.4..0.6).contains(&roundness(late)));
        assert!(roundness(forward(0.95)) < 0.001);
        assert_eq!(forward(1.).radius, 0.);
        assert_eq!(reverse(0.).radius, 0.);
        assert!((roundness(reverse(0.2)) - 1.).abs() < 1e-5);
        assert_eq!(reverse(1.).radius, pip.radius);
        let mut previous = 1.;
        for i in 0..=60 {
            let p = forward(i as f32 / 60.);
            assert!((p.rect[0] - pip.rect[0] * p.floating).abs() < 0.001);
            assert!(roundness(p) <= previous + 1e-5);
            previous = roundness(p);
        }
    }

    #[test]
    fn camera_layout_reference_geometry_and_dissolve() {
        let pose = |layout| {
            target(
                Some(ClipWebcam {
                    layout,
                    ..Default::default()
                }),
                &Track::default(),
                1920.,
                1080.,
                0.,
                0.,
            )
        };
        let full = pose(Mode::Fullscreen);
        let split = pose(Mode::Split);
        let pip = pose(Mode::Overlay);
        assert_eq!(full.rect, [0., 0., 1920., 1080.]);
        assert_eq!(split.rect, pip.rect);
        assert_eq!(split.reserve, [0.; 2]);
        assert_eq!(pip.rect, [1458., 618., 1890., 1050.]);
        let mid = mix(full, pip, 1920., 1080., 0.25 / 0.6);
        assert!((1140.0..1180.0).contains(&mid.rect[0]));
        let gone = pose(Mode::Screen);
        let fade = mix(pip, gone, 1920., 1080., 0.25);
        assert_eq!(fade.opacity, 0.5);
        assert!(fade.rect[2] - fade.rect[0] > 432.);
        assert_eq!(mix(pip, gone, 1920., 1080., 0.5).opacity, 0.);
    }
}
