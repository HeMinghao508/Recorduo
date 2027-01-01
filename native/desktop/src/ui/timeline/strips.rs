//! Static film and peak geometry only. Selection, grips, the range and playhead
//! stay outside these lists. All device objects belong to this editor and Ink.
use super::*;
use windows::{
    Win32::Graphics::Direct2D::{Common::*, *},
    core::{Interface, Result},
};

const MAX_STRIPS: usize = 128;
const MAX_PIECES: usize = 16_384;

#[derive(PartialEq)]
pub(super) enum Key {
    Film {
        rect: R,
        visible: R,
        height: f32,
        width: f32,
        source: [f64; 3],
        id: u64,
        len: usize,
    },
    Wave {
        rect: R,
        range: [f64; 2],
        times: [f64; 2],
        tracks: [(u64, usize, f32); 2],
        color: u32,
    },
}
pub(super) enum Piece {
    Tile(R, usize),
    Bar(R, u32),
    Contour {
        path: ID2D1PathGeometry,
        fill: ID2D1SolidColorBrush,
        edge: ID2D1SolidColorBrush,
        samples: usize,
    },
}
struct Stored {
    key: Key,
    parts: Box<[Piece]>,
    cost: usize,
    list: Option<ID2D1CommandList>,
}

#[derive(Default)]
pub(in crate::ui) struct Strips {
    epoch: (u64, u64, [f32; 2]),
    items: Vec<Stored>,
    count: usize,
    cost: usize,
    recorder: Option<ID2D1DeviceContext>,
    direct: bool,
    #[cfg(test)]
    pub(super) builds: usize,
}

fn record(
    ink: &Ink,
    dc: &ID2D1DeviceContext,
    atlas: &[Picture],
    parts: &[Piece],
) -> Result<Option<ID2D1CommandList>> {
    unsafe {
        let list = dc.CreateCommandList()?;
        dc.SetTarget(&list);
        dc.BeginDraw();
        let mut ok = true;
        for part in parts {
            if let Piece::Tile(r, i) = *part {
                ok &= atlas[i].show_on(ink, dc, r);
            }
        }
        let end = dc.EndDraw(None, None);
        dc.SetTarget(None::<&ID2D1Image>);
        end?;
        list.Close()?;
        Ok(ok.then_some(list))
    }
}

fn immediate(ink: &Ink, atlas: &[Picture], parts: &[Piece]) {
    for p in parts {
        match *p {
            Piece::Tile(r, i) => atlas[i].show(ink, r),
            Piece::Bar(r, c) => {
                let alpha = if c == 0xc1ffe5 { 112. / 255. } else { super::wave::RECORDED_OPACITY };
                ink.rect(r, c, alpha, 0.);
            }
            Piece::Contour { ref path, ref fill, ref edge, .. } => unsafe {
                // Leave a faint outer edge against white thumbnails.
                ink.rt.DrawGeometry(path, edge, 1.5, None);
                ink.rt.FillGeometry(path, fill, None);
            },
        }
    }
}

impl Strips {
    pub(super) fn begin(&mut self, ink: &Ink, revision: u64) {
        let (mut x, mut y) = (0., 0.);
        unsafe { ink.rt.GetDpi(&mut x, &mut y) }
        let epoch = (ink.serial, revision, [x, y]);
        if self.epoch != epoch {
            self.items.clear();
            if self.epoch.0 != ink.serial {
                self.recorder = None;
                self.direct = false;
            }
            self.epoch = epoch;
        }
        self.count = 0;
        self.cost = 0;
    }
    pub(super) fn finish(&mut self) {
        self.items.truncate(self.count);
        if self.items.is_empty() {
            self.recorder = None
        }
    }

    // New scroll/zoom positions render directly. Only promote stable strips on
    // reuse, with no intermediate raster scaling or per-clip bitmap allocation.
    pub(super) fn draw(
        &mut self,
        ink: &Ink,
        atlas: &[Picture],
        key: Key,
        build: impl FnOnce() -> Vec<Piece>,
    ) {
        let i = self.count;
        if i == MAX_STRIPS {
            return immediate(ink, atlas, &build());
        }
        let hit = self.items.get(i).is_some_and(|item| item.key == key);
        if !hit {
            #[cfg(test)]
            {
                self.builds += 1;
            }
            let parts = build();
            // Count the original peak samples even though a filled waveform
            // only needs one draw and retains no per-sample rectangles.
            let cost = match parts.as_slice() {
                [Piece::Contour { samples, .. }] => *samples,
                _ => parts.len(),
            };
            if cost + self.cost > MAX_PIECES {
                return immediate(ink, atlas, &parts);
            }
            let item = Stored {
                key,
                parts: parts.into_boxed_slice(),
                cost,
                list: None,
            };
            if i == self.items.len() {
                self.items.push(item)
            } else {
                self.items[i] = item
            }
        }
        let item = &mut self.items[i];
        if self.cost + item.cost > MAX_PIECES {
            return immediate(ink, atlas, &item.parts);
        }
        self.cost += item.cost;
        self.count += 1;
        // A D2D command list converts rounded peak bars to generic geometry,
        // changing edge coverage on WARP. Retain the exact direct primitive
        // and only reuse its cached positions/heights. Film tiles replay 1:1.
        if hit && !self.direct && matches!(item.key, Key::Film { .. }) && item.parts.len() >= 3 {
            if let Ok(target) = ink.rt.cast::<ID2D1DeviceContext>() {
                if item.list.is_none() {
                    if self.recorder.is_none() {
                        self.recorder = unsafe {
                            target.GetDevice().and_then(|d| {
                                d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                            })
                        }
                        .ok()
                    }
                    if let Some(dc) = &self.recorder {
                        let [x, y] = self.epoch.2;
                        unsafe { dc.SetDpi(x, y) }
                        item.list = record(ink, dc, atlas, &item.parts).ok().flatten();
                    }
                }
                if let Some(list) = &item.list {
                    unsafe {
                        target.DrawImage(
                            list,
                            None,
                            None,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            D2D1_COMPOSITE_MODE_SOURCE_OVER,
                        )
                    }
                    return;
                }
            }
            // Legacy render targets still reuse geometry and the original atlas.
            self.direct = true;
        }
        immediate(ink, atlas, &item.parts);
    }
}

fn tiles(rect: R, visible: R, height: f32, width: f32, source: [f64; 3], n: usize) -> Vec<Piece> {
    let [input, seconds_per_dip, duration] = source;
    // Subtract before casting back to DIPs. At high zoom a long source can
    // start billions of DIPs off-screen, beyond single-pixel f32 precision.
    let origin = rect.0 as f64;
    let step = width as f64;
    let first = ((visible.0 as f64 - origin) / step).floor();
    let mut pieces = Vec::with_capacity((visible.2 / width).ceil() as usize + 1);
    for k in 0..=(visible.2 / width).ceil() as usize {
        let offset = (first + k as f64) * step;
        let x = (origin + offset) as f32;
        if x >= visible.right() {
            break;
        }
        let at = input + offset * seconds_per_dip;
        let idx = ((at / duration.max(0.01) * n as f64) as usize).min(n - 1);
        pieces.push(Piece::Tile(R(x, rect.1 + 2., width + 0.25, height), idx));
    }
    pieces
}

pub(super) fn film_bounds(rect: R) -> R {
    let inset = 8f32.min(rect.2 * 0.25);
    R(rect.0 + inset, rect.1 + 2., rect.2 - 2. * inset, rect.3 - 4.)
}

impl LaneState {
    pub(super) fn film(
        &mut self,
        ink: &Ink,
        rect: R,
        r: R,
        c: &Value,
        duration: f64,
    ) {
        let frame = film_bounds(rect);
        let visible = frame.intersect(r);
        if visible.2 <= 0. || visible.3 <= 0. {
            return;
        }
        ink.clip(visible);
        let height = frame.3;
        let n = self.atlas.len();
        let width = (height * self.atlas[0].aspect()).max(16.);
        let source = [num(&c["inPoint"]), num(&c["speed"]) / self.pps, duration];
        let key = Key::Film {
            rect,
            visible: r,
            height,
            width,
            source,
            id: self.index["film"].as_u64().unwrap_or(0),
            len: n,
        };
        self.strips.draw(ink, &self.atlas, key, || {
            tiles(rect, r, height, width, source, n)
        });
        ink.pop();
    }
}

#[cfg(test)]
mod tests;
