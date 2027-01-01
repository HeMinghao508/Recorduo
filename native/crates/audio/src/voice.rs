use super::{RATE, Stereo, lerp};

struct Filter {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}
enum Type {
    HighPass,
    Peak(f64),
    BandPass,
}
impl Filter {
    fn new(kind: Type, hz: f64, q: f64) -> Self {
        let w = std::f64::consts::TAU * hz / RATE as f64;
        let c = w.cos();
        let alpha = w.sin() / (2. * q);
        let (b, a) = match kind {
            Type::HighPass => (
                [(1. + c) * 0.5, -(1. + c), (1. + c) * 0.5],
                [1. + alpha, -2. * c, 1. - alpha],
            ),
            Type::BandPass => ([alpha, 0., -alpha], [1. + alpha, -2. * c, 1. - alpha]),
            Type::Peak(db) => {
                let amp = 10f64.powf(db / 40.);
                (
                    [1. + alpha * amp, -2. * c, 1. - alpha * amp],
                    [1. + alpha / amp, -2. * c, 1. - alpha / amp],
                )
            }
        };
        let norm = |value: f64| value as f32 / a[0] as f32;
        Self {
            b: b.map(norm),
            a: [norm(a[1]), norm(a[2])],
            x: [0.; 2],
            y: [0.; 2],
        }
    }
    fn update(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
    fn reset(&mut self) {
        self.x = [0.; 2];
        self.y = [0.; 2];
    }
}
struct Detector {
    attack: f32,
    release: f32,
    value: f32,
}
impl Detector {
    fn new(attack: f32, release: f32) -> Self {
        let factor = |t: f32| (-1. / (t * RATE as f32) as f64).exp() as f32;
        Self {
            attack: factor(attack),
            release: factor(release),
            value: 0.,
        }
    }
    fn update(&mut self, sample: f32) -> f32 {
        let a = if sample > self.value {
            self.attack
        } else {
            self.release
        };
        self.value = self.value * a + (1. - a) * sample;
        self.value
    }
}

struct Channel {
    filters: [Filter; 4],
    quiet: u8,
}
impl Channel {
    fn new(amount: f32) -> Self {
        let s = amount as f64;
        Self {
            quiet: 32,
            filters: [
                Filter::new(Type::HighPass, 76. * s.sqrt(), 0.707),
                Filter::new(Type::Peak(-2.4 * s), 310., 0.85),
                Filter::new(Type::Peak(2.8 * s), 3200., 0.95),
                Filter::new(Type::BandPass, 6700., 1.35),
            ],
        }
    }
    fn update(&mut self, sample: f32) -> (f32, f32) {
        if sample == 0. && self.quiet == 32 {
            return (0., 0.);
        }
        let mut signal = sample;
        for filter in &mut self.filters[..3] {
            signal = filter.update(signal);
        }
        let high = self.filters[3].update(signal);
        if sample != 0. || signal.abs().max(high.abs()) > 1e-12 {
            self.quiet = 0;
        } else {
            self.quiet += 1;
            if self.quiet == 32 {
                for filter in &mut self.filters {
                    filter.reset()
                }
            }
        }
        (signal, high)
    }
}

pub struct VoiceProcessor {
    channels: [Channel; 2],
    level: Detector,
    hiss: Detector,
    strength: f32,
}
impl VoiceProcessor {
    pub fn new(strength: f32) -> Result<Self, String> {
        if !(0.0..=1.).contains(&strength) {
            return Err("人声强度无效".into());
        }
        Ok(Self {
            channels: [Channel::new(strength), Channel::new(strength)],
            level: Detector::new(0.003, 0.075),
            hiss: Detector::new(0.0015, 0.028),
            strength,
        })
    }
    pub fn process(&mut self, block: &mut [Stereo]) {
        if self.strength == 0. {
            return;
        }
        for pair in block {
            let (mut l, hl) = self.channels[0].update(pair[0]);
            let (mut r, hr) = self.channels[1].update(pair[1]);
            let level = self.level.update(l.abs().max(r.abs()).max(1e-12));
            let hiss = self.hiss.update(hl.abs().max(hr.abs()).max(1e-12));
            let ess = ((hiss - 0.42 * level) / (0.5 * level).max(0.005)).clamp(0., 1.);
            let amount = 0.44 * self.strength * ess;
            l -= hl * amount;
            r -= hr * amount;
            let u = ((level - 0.0015) / 0.009).clamp(0., 1.);
            let mut gain = lerp(0.18, 1.38, u * u * (3. - 2. * u));
            gain *= (0.18 / level.max(0.18)).sqrt();
            gain = lerp(1., gain, self.strength);
            let peak = l.abs().max(r.abs()) * gain;
            if peak > 0.9 {
                gain *= (0.9 + 0.1 * (peak - 0.9) / (peak - 0.8)) / peak;
            }
            *pair = [l * gain, r * gain];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reference_biquad() {
        let mut f = Filter::new(Type::HighPass, 76., 0.707);
        let x = [0.123, 0.5, 0.5, 0.4, 0., 0.045, 0.052];
        assert_eq!(
            x.map(|s| f.update(s)),
            [
                0.122137666,
                0.49477595,
                0.4878019,
                0.38157845,
                -0.021095067,
                0.023740113,
                0.030212907
            ]
        );
    }
    #[test]
    fn reference_detector() {
        let mut f = Detector::new(0.003, 0.075);
        let x = [0.123, 0.5, 0.5, 0.4, 0., 0.045, 0.052];
        assert_eq!(
            x.map(|s| f.update(s)),
            [
                0.00085120887,
                0.004305517,
                0.0077359197,
                0.010450543,
                0.01044764,
                0.010686756,
                0.01097266
            ]
        );
    }
}
