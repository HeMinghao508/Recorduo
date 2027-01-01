use super::strips::{Key, Piece};
use super::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows_numerics::Vector2;

pub(super) const RECORDED_OPACITY: f32 = 0.65;

#[derive(Clone, Copy, Default)]
struct Wave<'a> {
    id: u64,
    samples: &'a [f32],
    gain: f32,
}
#[derive(Clone, Copy)]
enum WaveStyle {
    Recorded,
    Music,
}
impl WaveStyle {
    fn color(self) -> u32 {
        match self {
            Self::Recorded => 0xffffff,
            Self::Music => 0xc1ffe5,
        }
    }
}
fn peak(samples: &[f32], from: f64, to: f64) -> f32 {
    let n = samples.len();
    if n == 0 {
        return 0.;
    }
    let lo = ((from.clamp(0., 1.) * n as f64).floor() as usize).min(n - 1);
    let end = ((to.clamp(0., 1.) * n as f64).ceil() as usize)
        .max(lo + 1)
        .min(n);
    samples[lo..end].iter().copied().fold(0., f32::max)
}
fn bars(
    r: R,
    waves: &[Wave],
    range: [f64; 2],
    style: WaveStyle,
    times: [f64; 2],
    duck: Option<&mio_audio::Envelope>,
) -> Vec<Piece> {
    let [a, z] = range;
    let count = (r.2 / 2.).ceil() as usize;
    let mut output = Vec::with_capacity(count);
    for i in 0..count {
        let x = i as f32 * 2.;
        let u = (x / r.2) as f64;
        let v = ((x + 2.) / r.2).min(1.) as f64;
        let amp = waves
            .iter()
            .map(|w| peak(w.samples, a + u * (z - a), a + v * (z - a)) * w.gain)
            .fold(0., f32::max);
        let gain = duck.map_or(1., |env| {
            let t = times[0] + (times[1] - times[0]) * ((u + v) * 0.5);
            env.gain_at(mio_audio::frame(t))
        });
        if amp * gain <= 0. && matches!(style, WaveStyle::Music) {
            continue;
        }
        let height = (amp * gain).sqrt().min(1.) * r.3;
        let column = match style {
            WaveStyle::Music => R(r.0 + x + 0.4, r.y() - height * 0.5, 1.2, height),
            // Keep zeroes as anchors so the curve cannot bridge a quiet gap.
            WaveStyle::Recorded => R(r.0 + x, r.bottom() - height, (r.2 - x).min(2.), height),
        };
        output.push(Piece::Bar(column, style.color()));
    }
    output
}

// The two horizontal Bézier handles keep peaks rounded, pass through each
// measured height and never overshoot either the peak or the lower edge.
fn recorded_contour(ink: &Ink, r: R, peaks: &[Piece]) -> windows::core::Result<Piece> {
    let point = |x, y| Vector2 { X: x, Y: y };
    unsafe {
        let path = ink.rt.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(point(r.0, r.bottom()), D2D1_FIGURE_BEGIN_FILLED);
        let mut previous: Option<Vector2> = None;
        for peak in peaks {
            let Piece::Bar(column, _) = peak else { continue };
            let p = point(column.x(), column.1);
            if let Some(last) = previous {
                if p.Y == last.Y {
                    sink.AddLine(p);
                } else {
                    let x = (last.X + p.X) * 0.5;
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                        point1: point(x, last.Y), point2: point(x, p.Y), point3: p,
                    });
                }
            } else {
                sink.AddLine(point(r.0, p.Y));
                sink.AddLine(p);
            }
            previous = Some(p);
        }
        if let Some(last) = previous {
            sink.AddLine(point(r.right(), last.Y));
        }
        sink.AddLine(point(r.right(), r.bottom()));
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        let fill = ink.rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1., g: 1., b: 1., a: RECORDED_OPACITY }, None)?;
        let edge = ink.rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0., g: 0., b: 0., a: 0.32 * RECORDED_OPACITY }, None)?;
        Ok(Piece::Contour { path, fill, edge, samples: peaks.len() })
    }
}
fn draw(
    cache: &mut Strips,
    b: &Board,
    r: R,
    waves: &[Wave],
    range: [f64; 2],
    style: WaveStyle,
    times: [f64; 2],
    duck: Option<&mio_audio::Envelope>,
) {
    if waves.is_empty() || r.2 <= 0. {
        return;
    }
    let mut tracks = [(0, 0, 0.); 2];
    for (dest, w) in tracks.iter_mut().zip(waves) {
        *dest = (w.id, w.samples.len(), w.gain);
    }
    let key = Key::Wave {
        rect: r,
        range,
        times,
        tracks,
        color: style.color(),
    };
    cache.draw(b.k, &[], key, || {
        let peaks = bars(r, waves, range, style, times, duck);
        if matches!(style, WaveStyle::Recorded) {
            if !peaks.iter().any(|p| matches!(p, Piece::Bar(column, _) if column.3 > 0.)) {
                return Vec::new();
            }
            if let Ok(contour) = recorded_contour(b.k, r, &peaks) {
                return vec![contour];
            }
        }
        peaks
    });
}
fn sample_range(
    rect: R,
    visible: R,
    input: f64,
    duration: f64,
    rate: f64,
    seconds: f64,
) -> [f64; 2] {
    [visible.0, visible.right()].map(|x| {
        let fraction = ((x as f64 - rect.0 as f64) / rect.2 as f64).clamp(0., 1.);
        (input + fraction * seconds * rate) / duration.max(1e-9)
    })
}
impl LaneState {
    pub(super) fn recorded_wave(&mut self, b: &Board, rect: R, r: R, c: &Value, source: f64) -> f32 {
        let channels = array(&self.index["recorded"]);
        if channels.is_empty() {
            return 0.;
        }
        let mut stored = [Wave::default(); 2];
        let tracks = &mut stored[..channels.len().min(2)];
        for (track, channel) in tracks.iter_mut().zip(channels) {
            let id = channel["id"].as_u64().unwrap_or(0);
            *track = Wave {
                id,
                samples: self.waves.get(&id).map_or(&[][..], Vec::as_slice),
                gain: num(&channel["gain"]) as f32,
            };
        }
        let groups = tracks.chunks(if self.expanded { 1 } else { tracks.len() });
        // Grow into the film, keeping the same row height and trim targets.
        let space = if self.expanded {
            (32. * groups.len() as f32).min(rect.3 - 21.)
        } else {
            28f32.min(rect.3 * 0.46)
        };
        let pitch = space / groups.len() as f32;
        let frame = strips::film_bounds(rect);
        for (i, group) in groups.enumerate() {
            let top = rect.bottom() - space + i as f32 * pitch;
            let columns = R(frame.0, top, frame.2, pitch - 4.).intersect(r);
            if columns.2 < 2. || columns.3 <= 0. {
                continue;
            }
            if group.iter().all(|w| w.gain == 0.) {
                if columns.2 >= 18. {
                    let badge = R(columns.0 + 2., columns.y() - 6., 14., 12.);
                    b.k.rect(badge, 0x0b0d12, 0.64, 4.);
                    b.k.icon("mute", badge, 11., 0xffffff, 0.95);
                }
                continue;
            }
            let range = sample_range(
                rect,
                columns,
                num(&c["inPoint"]),
                source,
                1.,
                num(&c["outPoint"]) - num(&c["inPoint"]),
            );
            draw(
                &mut self.strips,
                b,
                columns,
                group,
                range,
                WaveStyle::Recorded,
                [0.; 2],
                None,
            );
        }
        space
    }
    pub(super) fn music_wave(&mut self, b: &Board, i: usize, rect: R, r: R, c: &Value, shift: [f64; 2]) {
        let start = num(&c["start"]) + shift[0];
        let end = num(&c["end"]) + shift[1];
        // Moving preserves the source. Left trim advances the audible in-point.
        let trim = if shift[1] == 0. { shift[0] } else { 0. };
        let m = &self.index["music"][i];
        let Some(id) = m["id"].as_u64() else { return };
        self.reads.want(id);
        let Some(p) = self.waves.get(&id) else { return };
        let range = sample_range(
            rect,
            r,
            num(&m["input"]) + trim * num(&m["speed"]),
            num(&m["duration"]),
            num(&m["speed"]),
            end - start,
        );
        let times = sample_range(rect, r, start, 1., 1., end - start);
        let wave = Wave {
            id,
            samples: p,
            gain: num(&m["gain"]) as f32,
        };
        draw(
            &mut self.strips,
            b,
            R(r.0, rect.1 + 1., r.2, rect.3 - 2.),
            &[wave],
            range,
            WaveStyle::Music,
            times,
            self.duck.as_ref(),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn heights(
        waves: &[Wave],
        width: f32,
        times: [f64; 2],
        duck: Option<&mio_audio::Envelope>,
    ) -> Vec<f32> {
        bars(R(0., 0., width, 100.), waves, [0., 1.], WaveStyle::Music, times, duck)
            .into_iter()
            .map(|p| match p {
                Piece::Bar(r, _) => r.3,
                _ => panic!(),
            })
            .collect()
    }
    #[test]
    fn recorded_peaks_share_the_bottom_edge_while_music_stays_centered() {
        let r = R(8., 30., 8., 24.);
        let wave = Wave { samples: &[0.04, 0.25, 1., 0.], gain: 1., ..Wave::default() };
        for style in [WaveStyle::Recorded, WaveStyle::Music] {
            let peaks = bars(r, &[wave], [0., 1.], style, [0.; 2], None);
            assert_eq!(peaks.len(), if matches!(style, WaveStyle::Music) { 3 } else { 4 });
            for (piece, h) in peaks.iter().zip([4.8, 12., 24.]) {
                let Piece::Bar(bar, color) = piece else { panic!() };
                assert!((bar.3 - h).abs() < 0.001);
                if matches!(style, WaveStyle::Music) {
                    assert_eq!(*color, 0xc1ffe5);
                    assert_eq!(bar.2, 1.2);
                    assert_eq!(bar.y(), r.y());
                } else {
                    assert_eq!(*color, 0xffffff);
                    assert_eq!(bar.2, 2.);
                    assert_eq!(bar.bottom(), r.bottom());
                }
            }
            if let WaveStyle::Recorded = style {
                let Piece::Bar(silence, _) = peaks[3] else { panic!() };
                assert_eq!(silence.3, 0.);
                assert_eq!(silence.right(), r.right());
            }
        }
    }
    #[test]
    fn merged_tracks_use_louder_gain_and_independent_mutes() {
        let system = Wave {
            id: 1,
            samples: &[0.36, 0.04],
            gain: 1.,
        };
        let mic = Wave {
            id: 2,
            samples: &[0.04, 0.16],
            gain: 4.,
        };
        let muted = Wave { gain: 0., ..mic };
        let volumes = |a, b| {
            heights(&[a, b], 4., [0.; 2], None)
                .iter()
                .map(|x| x.round() as i32)
                .collect::<Vec<_>>()
        };
        assert_eq!(volumes(system, mic), [60, 80]);
        assert_eq!(volumes(system, muted), [60, 20]);
        assert_eq!(volumes(Wave { gain: 0., ..system }, mic), [40, 80]);
        assert_eq!(volumes(system, Wave { gain: 1., ..mic }), [60, 40]);
    }
    #[test]
    fn ducked_columns_match_the_mixer_at_absolute_samples() {
        use mio_audio::{Ducking, VoiceRegion, frame};
        use mio_core::clock::{Clip, Timeline};
        let timeline = Timeline::new(
            vec![Clip {
                input: 1.,
                out: 9.,
                speed: 2.,
            }],
            10.,
        )
        .unwrap();
        let env = Ducking {
            enabled: true,
            microphone: true,
            reduction_db: 12,
            regions: vec![VoiceRegion { start: 2., end: 4. }],
        }
        .envelope(&timeline, 10., 1., Some(1.), true)
        .unwrap()
        .unwrap();
        let wave = Wave {
            id: 3,
            samples: &[0.25; 2600],
            gain: 1.,
        };
        let start = 0.25;
        let out = heights(&[wave], 400., [start, start + 2.], Some(&env));
        let mut pcm = vec![[1.; 2]; frame(2.) as usize];
        env.apply(&mut pcm, frame(start));
        for (i, h) in out.into_iter().enumerate() {
            let gain = pcm[frame((i as f64 + 0.5) * 0.01) as usize][0];
            assert!((h - 50. * gain.sqrt()).abs() < 0.0001, "column {i}");
        }
    }
    #[test]
    fn clipped_music_tracks_source_and_resolves_short_transients() {
        let rect = R(-2_000_000_000., 0., 4_000_000_000., 60.);
        let visible = R(0., 0., 250., 60.);
        let range = sample_range(rect, visible, 0., 600_000., 1., 600_000.);
        assert!((range[1] - range[0] - 250. / 4e9).abs() < 1e-12);
        assert_eq!(
            sample_range(
                R(-100., 0., 400., 30.),
                R(0., 0., 100., 30.),
                2.,
                20.,
                2.,
                8.
            ),
            [0.3, 0.5]
        );
        let mut p = [0.; 2600];
        p[1299] = 0.83;
        assert_eq!(peak(&p, 0.3, 0.5), 0.83);
        assert_eq!(peak(&p, 0.5, 0.8), 0.);
        assert_eq!(peak(&p, 0.4999, 0.49991), 0.83);
        assert_eq!(peak(&[], 0., 1.), 0.);
        assert_eq!(peak(&[0.7], 1., 1.), 0.7);
    }
}
