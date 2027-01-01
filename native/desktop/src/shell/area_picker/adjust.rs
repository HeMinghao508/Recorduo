use super::Bounds;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Handle {
    Move,
    Resize(i32, i32),
}

pub(super) fn hit(rect: Bounds, pos: (i32, i32), margin: i32) -> Option<Handle> {
    let margin = margin.max(0);
    let side = |p: i32, lo: i32, hi: i32| {
        if p < lo.saturating_sub(margin) || p > hi.saturating_add(margin) {
            return None;
        }
        // Keep the outer grip generous, but leave the center draggable even at 2 px.
        let inset = margin.min((hi - lo) / 4);
        Some(if p <= lo + inset {
            -1
        } else if p >= hi - inset {
            1
        } else {
            0
        })
    };
    let x = side(pos.0, rect.left, rect.right)?;
    let y = side(pos.1, rect.top, rect.bottom)?;
    Some(match (x, y) {
        (0, 0) => Handle::Move,
        _ => Handle::Resize(x, y),
    })
}

/// Fit complete, even aspect steps around the original center. Only grow a
/// selection that cannot hold a single step, sliding it in from screen edges.
pub(super) fn fit_aspect(screen: Bounds, rect: Bounds, step: Option<(i32, i32)>) -> Bounds {
    let Some((sw, sh)) = step else { return rect };
    if sw <= 0 || sh <= 0 || sw > screen.width() || sh > screen.height() {
        return rect;
    }
    let (w, h) = (rect.width(), rect.height());
    let count = (w / sw).min(h / sh).max(1);
    let (width, height) = (count * sw, count * sh);
    let left = rect
        .left
        .saturating_add((w - width) / 2)
        .clamp(screen.left, screen.right - width);
    let top = rect
        .top
        .saturating_add((h - height) / 2)
        .clamp(screen.top, screen.bottom - height);
    Bounds {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Both the rectangle and the delta refer to pointer-down, so rounding and
/// clipping at a display edge never accumulate across successive moves.
pub(super) fn adjust(
    screen: Bounds,
    rect: Bounds,
    handle: Handle,
    delta: (i32, i32),
    step: Option<(i32, i32)>,
) -> Bounds {
    let (w, h) = (rect.width(), rect.height());
    let Handle::Resize(x, y) = handle else {
        let left = rect
            .left
            .saturating_add(delta.0)
            .clamp(screen.left, screen.right - w);
        let top = rect
            .top
            .saturating_add(delta.1)
            .clamp(screen.top, screen.bottom - h);
        return Bounds {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
    };
    if (x, y) == (0, 0) {
        return rect;
    }
    let limit = |a: i32, b: i32, lo: i32, hi: i32, side| {
        let before = i64::from(a) - i64::from(lo);
        let after = i64::from(hi) - i64::from(b);
        let room = match side {
            -1 => before,
            1 => after,
            _ => 2 * before.min(after),
        };
        (i64::from(b - a) + room).min(16_384) as i32 & !1
    };
    let max_w = limit(rect.left, rect.right, screen.left, screen.right, x);
    let max_h = limit(rect.top, rect.bottom, screen.top, screen.bottom, y);
    let (width, height) = if let Some((sw, sh)) = step {
        // Project onto the dragged axes only. A side grip ignores movement
        // parallel to its edge, with the other dimension growing symmetrically.
        let (vx, vy) = (i64::from(sw * x), i64::from(sh * y));
        let norm = vx * vx + vy * vy;
        let dot = vx * i64::from(delta.0) + vy * i64::from(delta.1);
        let units = i64::from(w / sw) + (dot + dot.signum() * (norm / 2)) / norm;
        let count = units.clamp(1, i64::from((max_w / sw).min(max_h / sh))) as i32;
        (sw * count, sh * count)
    } else {
        let resize = |size: i32, side: i32, movement: i32, max: i32| {
            let change = i64::from(side) * i64::from(movement / 2) * 2;
            (i64::from(size) + change).clamp(2, i64::from(max)) as i32
        };
        (resize(w, x, delta.0, max_w), resize(h, y, delta.1, max_h))
    };
    let start = |a: i32, b: i32, size: i32, side| match side {
        -1 => b - size,
        1 => a,
        _ => a + (b - a - size) / 2,
    };
    let left = start(rect.left, rect.right, width, x);
    let top = start(rect.top, rect.bottom, height, y);
    Bounds {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

#[cfg(test)]
mod tests {
    use super::super::aspect_step;
    use super::{Bounds, Handle::*, adjust, fit_aspect, hit};

    const fn bounds(left: i32, top: i32, right: i32, bottom: i32) -> Bounds {
        Bounds {
            left,
            top,
            right,
            bottom,
        }
    }
    const SCREEN: Bounds = bounds(-400, -270, 0, 30);
    const RECT: Bounds = bounds(-180, -120, -20, -30);

    #[test]
    fn aspect_switch_keeps_center_and_fits_whole_encoder_steps() {
        assert_eq!(fit_aspect(SCREEN, RECT, None), RECT);
        for ratio in [(16, 9), (9, 16), (4, 3), (3, 4), (1, 1)] {
            let step = aspect_step(ratio);
            let (sw, sh) = step.unwrap();
            let r = fit_aspect(SCREEN, RECT, step);
            assert!(SCREEN.contains_region(r));
            assert_eq!(r.width() * sh, r.height() * sw);
            assert_eq!(r.left + r.right, RECT.left + RECT.right);
            assert_eq!(r.top + r.bottom, RECT.top + RECT.bottom);
            assert!(r.width() <= RECT.width() && r.height() <= RECT.height());
            assert!(r.width() + sw > RECT.width() || r.height() + sh > RECT.height());
            assert_eq!(fit_aspect(SCREEN, r, step), r);
        }
    }

    #[test]
    fn tiny_corner_selection_expands_inward_when_locking_ratio() {
        let step = aspect_step((16, 9));
        let tiny = bounds(-2, 28, 0, 30);
        let fitted = fit_aspect(SCREEN, tiny, step);
        assert_eq!(fitted, bounds(-32, 12, 0, 30));
        assert_eq!(
            adjust(SCREEN, fitted, Resize(-1, -1), (-32, -18), step),
            bounds(-64, -6, 0, 30)
        );
    }

    #[test]
    fn grips_leave_room_to_move_tiny_rectangles() {
        for size in [2, 4, 80] {
            let r = bounds(0, 0, size, size);
            for (i, x) in [0, size / 2, size].into_iter().enumerate() {
                for (j, y) in [0, size / 2, size].into_iter().enumerate() {
                    let handle = if (i, j) == (1, 1) {
                        Move
                    } else {
                        Resize(i as i32 - 1, j as i32 - 1)
                    };
                    assert_eq!(hit(r, (x, y), 8), Some(handle));
                }
            }
            assert_eq!(hit(r, (-8, size + 8), 8), Some(Resize(-1, 1)));
            assert_eq!(hit(r, (-9, size / 2), 8), None);
        }
    }

    #[test]
    fn move_and_free_resize_clamp_without_flipping() {
        assert_eq!(
            adjust(SCREEN, RECT, Move, (-800, 400), None),
            bounds(-400, -60, -240, 30)
        );
        let corner = Resize(-1, 1);
        assert_eq!(adjust(SCREEN, RECT, corner, (-1, 1), None), RECT);
        assert_eq!(
            adjust(SCREEN, RECT, corner, (900, -900), None),
            bounds(-22, -120, -20, -118)
        );
        assert_eq!(
            adjust(SCREEN, RECT, corner, (-900, 900), None),
            bounds(-400, -120, -20, 30)
        );
        let huge = bounds(-30000, -30000, 30000, 30000);
        let r = adjust(huge, RECT, corner, (i32::MIN, i32::MAX), None);
        assert_eq!((r.width(), r.height()), (16384, 16384));
    }

    #[test]
    fn locked_sides_keep_center_and_corners_keep_opposite_anchor() {
        let step = aspect_step((16, 9));
        let resize = |x, y, d| adjust(SCREEN, RECT, Resize(x, y), d, step);
        assert_eq!(resize(-1, 0, (-64, 500)), bounds(-244, -138, -20, -12));
        assert_eq!(resize(0, -1, (500, -18)), bounds(-196, -138, -4, -30));
        assert_eq!(resize(-1, -1, (-32, -18)), bounds(-212, -138, -20, -30));
        assert_eq!(resize(1, 1, (-900, -900)), bounds(-180, -120, -148, -102));
        for x in -1..=1 {
            for y in -1..=1 {
                assert_eq!(resize(x, y, (0, 0)), RECT);
                let r = resize(x, y, (x * 3000, y * 3000));
                assert!(SCREEN.contains_region(r));
                assert_eq!(r.width() * 9, r.height() * 16);
            }
        }
    }
}
