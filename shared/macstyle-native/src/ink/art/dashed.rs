//! Kit.ToolIcon's rounded rectangle with a [2,2] dash array (stroke units).
//! Build paths on bitmap misses. Interpolate length on each short corner,
//! then retain quadratic curves and flat dash ends in the rasterizer.
use std::fmt::Write;

type Point = [f32; 2];
fn mix(a: Point, b: Point, t: f32) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

pub(super) fn outline(step: f32) -> String {
    let mut svg = String::new();
    let mut left = step;
    let mut on = true;
    let mut start = [4., 2.];
    for (corner, end) in [
        (None, [13., 2.]),
        (Some([15., 2.]), [15., 4.]),
        (None, [15., 12.]),
        (Some([15., 14.]), [13., 14.]),
        (None, [4., 14.]),
        (Some([2., 14.]), [2., 12.]),
        (None, [2., 4.]),
        (Some([2., 2.]), [4., 2.]),
    ] {
        let control = corner.unwrap_or_else(|| mix(start, end, 0.5));
        let split = |u, v| mix(mix(start, control, u), mix(control, end, u), v);
        let mut from = 0.;
        let mut prev = start;
        let samples = if corner.is_some() { 32 } else { 1 };
        for i in 1..=samples {
            let t = i as f32 / samples as f32;
            let pt = split(t, t);
            let mut len = (prev[0] - pt[0]).hypot(prev[1] - pt[1]);
            while len >= left {
                len -= left;
                let to = t - len / (prev[0] - pt[0]).hypot(prev[1] - pt[1]) / samples as f32;
                if on {
                    add(&mut svg, split(from, from), split(from, to), split(to, to));
                }
                from = to;
                on = !on;
                left = step;
            }
            left -= len;
            prev = pt;
        }
        if on && from < 1. {
            add(&mut svg, split(from, from), split(from, 1.), end);
        }
        start = end;
    }
    svg
}
fn add(svg: &mut String, [x, y]: Point, [a, b]: Point, [u, v]: Point) {
    write!(svg, "M{x} {y} Q{a} {b} {u} {v} ").unwrap();
}
