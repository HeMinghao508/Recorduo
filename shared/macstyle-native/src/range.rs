//! ValueControl arithmetic is shared by the track, draggable readout, native
//! EDIT and keyboard. All coordinates are DIPs in the actual hit rectangle.
use crate::{R, Value};
#[cfg(test)]
use serde_json::json;
fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or(0.)
}

pub fn snap(raw: f64, lo: f64, hi: f64, step: f64) -> Option<f64> {
    if ![raw, lo, hi, step].into_iter().all(f64::is_finite) || hi < lo {
        return None;
    }
    let value = if step > 0. {
        lo + ((raw - lo) / step).round_ties_even() * step
    } else {
        raw
    };
    value.is_finite().then(|| value.clamp(lo, hi))
}
fn percent(meta: &Value) -> bool {
    meta[4] == true && num(&meta[1]) <= 4.
}
pub fn formatted(meta: &Value) -> String {
    let n = num(&meta[3]) * if percent(meta) { 100. } else { 1. };
    format!("{n:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}
pub fn parse(meta: &Value, text: &str) -> Option<f64> {
    let s = text
        .trim()
        .trim_end_matches(['%', '×', '°'])
        .trim()
        .replace(',', ".");
    let v = s.parse::<f64>().ok()? / if percent(meta) { 100. } else { 1. };
    snap(v, num(&meta[0]), num(&meta[1]), num(&meta[2]))
}
pub fn dragged(dx: f32) -> bool {
    dx.abs() >= 2.
}
pub fn numeric_drag(val: f64, dx: f32, width: f32, lo: f64, hi: f64, shift: bool) -> f64 {
    val + dx as f64 * (hi - lo) / width.max(150.) as f64 * if shift { 0.1 } else { 1. }
}
pub fn thumb(r: R, at: f32) -> R {
    let width = 38f32.min(r.2);
    R(
        r.0 + (r.2 - width) * at.clamp(0., 1.),
        r.y() - 16.,
        width,
        32.,
    )
}
pub fn slider_drag(r: R, at: f32, press: f32, x: f32) -> f64 {
    let face = thumb(r, at);
    let offset = if (press - face.x()).abs() <= face.2 * 0.5 {
        press - face.x()
    } else {
        0.
    };
    ((x - offset - r.0 - face.2 * 0.5) / (r.2 - face.2).max(1.)).clamp(0., 1.) as f64
}
pub fn slider_value(r: R, [lo, hi, step, val]: [f64; 4], press: f32, x: f32) -> Option<f64> {
    if hi <= lo || !val.is_finite() {
        return None;
    }
    let at = ((val - lo) / (hi - lo)) as f32;
    // A 6.7% input lies, between two 0.5% ticks. Merely
    // grabbing the thumb must not move it to a different authored value.
    let face = thumb(r, at);
    if x == press && (press - face.x()).abs() <= face.2 * 0.5 {
        return Some(val);
    }
    snap(lo + slider_drag(r, at, press, x) * (hi - lo), lo, hi, step)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn localized_values_snap_relative_to_min_and_reject_invalid_edits() {
        let a = json!([0., 4., 0.01, 0.67, true]);
        assert_eq!(formatted(&a), "67");
        for s in ["67", " 67 %", "67,00%"] {
            assert_eq!(parse(&a, s), Some(0.67))
        }
        assert_eq!(parse(&a, "400"), Some(4.));
        assert_eq!(parse(&a, "401 %"), Some(4.));
        for s in ["-inf", "NaN", "1e999", "1,0.2", "--1", "%", ""] {
            assert_eq!(parse(&a, s), None)
        }
        let b = json!([1., 361., 2., 15., false]);
        assert_eq!(parse(&b, "4°"), Some(5.));
        assert_eq!(parse(&b, "2×"), Some(1.));
        assert_eq!(parse(&json!([0., 10., 0.1, 1., true]), "5,5"), Some(5.5));
    }
    #[test]
    fn readout_threshold_is_inclusive_in_both_directions() {
        for direction in [-1., 1.] {
            assert!(!dragged(direction * 1.999));
            assert!(dragged(direction * 2.));
            for (w, denominator) in [(80., 150.), (150., 150.), (360., 360.)] {
                for (fine, gain) in [(false, 1.), (true, 0.1)] {
                    let raw = numeric_drag(4., direction * 20., w, -2., 10., fine);
                    assert!(
                        (raw - (4. + direction as f64 * 20. * 12. * gain / denominator)).abs()
                            < 1e-10
                    );
                }
            }
        }
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(snap(bad, 1., 9., 2.), None);
        }
    }
    #[test]
    fn thumb_grab_does_not_jump_and_track_press_does() {
        let r = R(100., 10., 238., 32.);
        let p = thumb(r, 0.067 / 0.28).x() + 13.;
        assert_eq!(slider_value(r, [0., 0.28, 0.005, 0.067], p, p), Some(0.067));
        assert_eq!(thumb(r, 0.5).2, 38.);
        for x in [200., 213., 219., 224., 237.] {
            assert_eq!(slider_drag(r, 0.5, x, x), 0.5);
            assert!((slider_drag(r, 0.5, x, x + 20.) - 0.6).abs() < 1e-6);
        }
        assert_eq!(slider_drag(r, 0.5, 105., 105.), 0.);
        assert_eq!(slider_drag(r, 0.5, 105., 319.), 1.);
        assert_eq!(slider_drag(r, 0.5, 290., -50.), 0.);
        assert_eq!(numeric_drag(10., 30., 300., 0., 100., false), 20.);
        assert_eq!(numeric_drag(10., 30., 300., 0., 100., true), 11.);
        assert_eq!(numeric_drag(10., 30., 60., 0., 100., true), 12.);
    }
}
