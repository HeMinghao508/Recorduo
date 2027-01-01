//! The indicator follows its own rail, so moving or resizing an inspector
//! never sends the selection flying across the preview.
use super::{Board, R, Tween};
use windows_numerics::Matrix3x2;

pub(super) fn anchor(area: R, cell: R, columns: usize) -> [f32; 2] {
    let (dx, dy) = if columns == 1 { (16., 0.) } else { (11.5, -8.) };
    [cell.x() - area.0 + dx, cell.y() - area.1 + dy]
}

#[derive(Default)]
pub(in crate::ui) struct RailDot {
    center: Option<[f32; 2]>,
    velocity: [f32; 2],
    stretch: [f32; 2],
    lag: [f32; 2],
    visibility: Tween,
}

impl RailDot {
    // The first overshoot is ~5%. Only the equilibrium changes on a new
    // selection. The spring and both shape responses keep their momentum.
    fn advance(&mut self, target: [f32; 2], dt: f32) -> bool {
        const DAMPING: f32 = 20.;
        const FREQUENCY: f32 = 21.;
        const STIFFNESS: f32 = DAMPING * DAMPING + FREQUENCY * FREQUENCY;
        let point = self.center.get_or_insert(target);
        if dt >= 1. {
            *point = target;
            self.velocity = [0.; 2];
            self.stretch = [0.; 2];
            self.lag = [0.; 2];
            return false;
        }
        if *point == target && self.velocity == [0.; 2]
            && self.lag == [0.; 2] && self.stretch == [0.; 2]
        {
            return false;
        }
        if dt <= 0. {
            return true;
        }
        let (s, c) = (FREQUENCY * dt).sin_cos();
        let decay = (-DAMPING * dt).exp();
        for i in 0..2 {
            let d = point[i] - target[i];
            let v = self.velocity[i];
            let next = decay * (d * c + (v + DAMPING * d) * s / FREQUENCY);
            let speed = decay * (v * c - (DAMPING * v + STIFFNESS * d) * s / FREQUENCY);
            if next.abs() < 0.025 && speed.abs() < 0.8 {
                point[i] = target[i];
                self.velocity[i] = 0.;
            } else {
                point[i] = target[i] + next;
                self.velocity[i] = speed;
            }
        }
        let moving = *point != target || self.velocity != [0.; 2];
        // Double-angle coordinates keep the long axis continuous when
        // reversing or crossing diagonally between two columns. The slower
        // response compresses the dot as its leading edge comes to rest.
        let [x, y] = self.velocity;
        let denom = x * x + y * y + 280. * 280.;
        let axis = [(x * x - y * y) / denom, 2. * x * y / denom];
        for (state, time) in [(&mut self.stretch, 0.014), (&mut self.lag, 0.057)] {
            let amount = 1. - (-dt / time).exp();
            for i in 0..2 {
                state[i] += (axis[i] - state[i]) * amount;
                if !moving && state[i].abs() < 0.003 {
                    state[i] = 0.;
                }
            }
        }
        moving || self.lag != [0.; 2] || self.stretch != [0.; 2]
    }

    fn shape(&self, x: f32, y: f32) -> Matrix3x2 {
        let strain = |i: usize| 0.94 * self.stretch[i] - 0.82 * self.lag[i];
        let (a, b) = (strain(0), strain(1));
        // Unit determinant keeps the area constant while the dot deforms.
        let scale = (1. + a * a + b * b).sqrt();
        Matrix3x2 {
            M11: scale + a, M12: b, M21: b, M22: scale - a, M31: x, M32: y,
        }
    }

    pub(in crate::ui) fn paint(&mut self, b: &mut Board, area: R, target: Option<[f32; 2]>) {
        let (alpha, fading) = self.visibility.update(target.is_some(), b.dt, 0.13, 3);
        b.more |= fading;
        if let Some(target) = target.or(self.center.filter(|_| fading)) {
            b.more |= self.advance(target, b.dt);
        } else {
            *self = Self::default();
        }
        if let Some([x, y]) = self.center {
            let (x, y) = (area.0 + x, area.1 + y);
            let opacity = b.opacity * alpha;
            if self.stretch == [0.; 2] && self.lag == [0.; 2] {
                b.k.circle(x, y, 2.15, b.t.blue, opacity);
            } else {
                let _transform = b.k.popup_layer(area, self.shape(x, y), 1.);
                b.k.circle(0., 0., 2.15, b.t.blue, opacity);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Raster, tests::raster::isolated};

    #[test]
    fn selection_dot_keeps_velocity_and_settles_without_drift() {
        let mut dot = RailDot::default();
        let a = [46., 26.];
        let b = [46., 236.];
        assert!(!dot.advance(a, 1.));
        assert!(dot.advance(b, 0.040));
        let before = dot.center.unwrap();
        let velocity = dot.velocity;
        assert!(dot.advance(a, 0.));
        assert_eq!(dot.center.unwrap(), before);
        assert_eq!(dot.velocity, velocity);
        assert!(dot.advance(a, 0.001));
        assert!(dot.center.unwrap()[1] > before[1]);
        assert!(!dot.advance(a, 1.));
        for hz in [30, 60, 144] {
            let mut peak = 0f32;
            for _ in 0..hz {
                dot.advance(b, 1. / hz as f32);
                peak = peak.max(dot.center.unwrap()[1] - b[1]);
            }
            assert!((9.5..11.).contains(&peak), "{hz} Hz: {peak}");
            assert_eq!(dot.center, Some(b));
            assert!(!dot.advance(a, 1.));
        }
    }

    #[test]
    fn adjacent_switch_stretches_then_squashes_and_interruptions_preserve_shape() {
        for hz in [30, 60, 144] {
            let mut dot = RailDot::default();
            let dt = 1. / hz as f32;
            dot.advance([46., 26.], 1.);
            let (mut longest, mut shortest) = (1f32, 1f32);
            for _ in 0..hz / 4 {
                dot.advance([46., 68.], dt);
                let m = dot.shape(0., 0.);
                assert!((m.M11 * m.M22 - m.M12 * m.M21 - 1.).abs() < 1e-5);
                longest = longest.max(m.M22);
                shortest = shortest.min(m.M22);
            }
            assert!((1.3..1.7).contains(&longest) && (0.72..0.9).contains(&shortest));
            for target in [[32., 155.], [58., 26.], [32., 45.], [58., 106.]] {
                let before = (dot.center, dot.velocity, dot.stretch, dot.lag);
                dot.advance(target, 0.);
                assert_eq!(before, (dot.center, dot.velocity, dot.stretch, dot.lag));
                dot.advance(target, 0.032);
            }
            for _ in 0..hz / 2 {
                dot.advance([58., 106.], dt);
            }
            assert_eq!(dot.center, Some([58., 106.]));
            assert!(!dot.advance([58., 106.], dt));
            assert_eq!(dot.shape(0., 0.).M11, 1.);
        }
    }

    #[test]
    fn rail_indicator_renders_one_dot_per_selection_without_a_tile() {
        let mut ui = isolated("rail-dot");
        let surface = Raster::new(240, 820);
        ui.dpi = 1.5;
        ui.screen.left.page = "caption".into();
        ui.screen.right.page = "cursor".into();
        ui.screen.marks_open = true;
        let draw = |ui: &mut crate::ui::Ui, height, dt| {
            surface.draw(ui, |ui, b| {
                b.dt = dt;
                b.k.rect(R(0., 0., 160., 547.), b.t.base, 1., 0.);
                ui.rail(b, true, 10., height, 10.);
                ui.rail(b, false, 10., height, 90.);
            });
            surface.pixels()
        };
        let theme = crate::ui::Theme::new(ui.light());
        let blue = |c| c == theme.blue;
        let pixels = draw(&mut ui, 490., 1.);
        let cell = |ui: &crate::ui::Ui, id: &str| ui.hits.iter().find(|h| h.id == id).unwrap().r;
        for id in ["panel:cursor", "panel:caption"] {
            let r = cell(&ui, id);
            assert!(pixels.count(R(r.x() + 13., r.y() - 3., 6., 6.), blue) > 4);
            assert_eq!(pixels.count(r, |c| c == theme.tint), 0);
        }
        if let Some(dir) = std::env::var_os("MIO_HUD_PROOF") {
            let data: Vec<_> = pixels.data.iter().flat_map(|v| v.to_le_bytes()).collect();
            crate::verify::observe::save(
                &std::path::PathBuf::from(dir).join("toolbar-dots.png"),
                &data,
                pixels.width,
                pixels.data.len() / pixels.width,
                pixels.width * 4,
            )
            .unwrap();
        }
        ui.screen.right.page = "mix".into();
        let start = ui.screen.rail_dots[1].center.unwrap();
        let moving = draw(&mut ui, 490., 0.04);
        let mid = ui.screen.rail_dots[1].center.unwrap();
        assert!(moving.count(R(mid[0]+87., mid[1]+6., 6., 8.), blue) > 4);
        assert!(mid[1] > start[1] && mid[1] < cell(&ui, "panel:mix").y() - 10.);
        ui.screen.tool = "rect".into();
        let short = draw(&mut ui, 210., 1.);
        for id in ["panel:mix", "rail_tool:rect"] {
            let r = cell(&ui, id);
            assert!(short.count(R(r.x() + 9., r.y() - 11., 6., 6.), blue) > 4);
        }
        if let Some(path) = std::env::var_os("MIO_RAIL_PROOF") {
            use std::io::Write;
            let mut file = std::fs::File::create(path).unwrap();
            let preview = Raster::new(240, 720);
            ui.dpi = 2.;
            let mut motion = Default::default();
            let mut dt = 1.;
            for (page, frames) in [
                ("scene", 21), ("cursor", 29), ("inset", 32), ("motion", 30),
                ("scene", 4), ("mix", 5), ("input", 6), ("mark", 32), ("scene", 33),
            ] {
                ui.screen.right.page = page.into();
                for _ in 0..frames {
                    preview.draw(&mut ui, |ui, b| {
                        b.dt = dt;
                        std::mem::swap(b.motion, &mut motion);
                        for animation in b.motion.values_mut() {
                            animation.used = false;
                        }
                        b.k.rect(R(0., 0., 120., 360.), b.t.base, 1., 0.);
                        ui.rail(b, false, 24., 312., 30.);
                        std::mem::swap(b.motion, &mut motion);
                    });
                    dt = 1. / 60.;
                    let bytes: Vec<_> = preview.pixels().data.iter().flat_map(|v| v.to_le_bytes()).collect();
                    file.write_all(&bytes).unwrap();
                }
            }
        }
        ui.shutdown();
    }
}
