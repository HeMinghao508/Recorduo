//! Private source-frame cache for one decoder, format and source-time grid.
//! Only unchanged bytes are shared. Every delta points directly to a full
//! frame, so seeking backwards never has to replay a chain of differences.
use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
};
#[path = "decoder_packed.rs"]
mod packed;
use packed::Packed;

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_FRAMES: usize = 32;
const BLOCK: usize = 128;

struct Delta {
    offsets: Vec<u32>,
    bytes: Vec<u8>,
    live: Weak<Vec<u8>>,
}

impl Delta {
    fn between(base: &[u8], pixels: &Arc<Vec<u8>>) -> Option<Self> {
        if base.len() != pixels.len() || pixels.len() < 256 * 1024 {
            return None;
        }
        // Motion-heavy material falls back to ordinary raw entries. Stop
        // comparing early and do not allocate a second frame for the diff.
        let limit = pixels.len() / (4 * BLOCK);
        let mut offsets = Vec::new();
        for (i, (a, b)) in base.chunks(BLOCK).zip(pixels.chunks(BLOCK)).enumerate() {
            if a != b {
                if offsets.len() == limit {
                    return None;
                }
                offsets.push((i * BLOCK) as u32);
            }
        }
        let mut bytes = Vec::with_capacity(offsets.len() * BLOCK);
        for &offset in &offsets {
            let start = offset as usize;
            bytes.extend_from_slice(&pixels[start..(start + BLOCK).min(pixels.len())]);
        }
        Some(Self {
            offsets,
            bytes,
            live: Arc::downgrade(pixels),
        })
    }

    fn capacity(&self) -> usize {
        self.bytes.capacity() + self.offsets.capacity() * size_of::<u32>()
    }
}

struct Frame {
    base: Arc<Vec<u8>>,
    delta: Option<Delta>,
}

impl Frame {
    fn pixels(&mut self) -> Arc<Vec<u8>> {
        let Some(delta) = &mut self.delta else {
            return self.base.clone();
        };
        // The reader often still owns this frame when the playhead stops.
        // Preserve its identity without pinning another full image.
        if let Some(pixels) = delta.live.upgrade() {
            return pixels;
        }
        let mut pixels = self.base.as_ref().clone();
        for (&offset, block) in delta.offsets.iter().zip(delta.bytes.chunks(BLOCK)) {
            let start = offset as usize;
            pixels[start..start + block.len()].copy_from_slice(block);
        }
        let pixels = Arc::new(pixels);
        delta.live = Arc::downgrade(&pixels);
        pixels
    }
}

enum Entry {
    Shared(Frame),
    Packed(Packed),
}

#[derive(Default)]
pub(super) struct Recent {
    frames: VecDeque<(u64, Entry)>,
    last: Option<u64>,
    reverse_steps: u8,
    #[cfg(test)]
    pub(super) cached_bytes: usize,
}

impl Recent {
    pub(super) fn get(&mut self, key: u64) -> Option<Arc<Vec<u8>>> {
        let i = self.frames.iter().position(|(n, _)| *n == key)?;
        let mut item = self.frames.remove(i)?;
        let pixels = match &mut item.1 {
            Entry::Shared(frame) => frame.pixels(),
            Entry::Packed(frame) => frame.pixels()?,
        };
        self.frames.push_front(item);
        Some(pixels)
    }

    pub(super) fn observe(&mut self, key: u64, enabled: bool) -> bool {
        let backwards = enabled && self.last.is_some_and(|n| n > key && n - key <= 3);
        self.reverse_steps = if backwards {
            self.reverse_steps.saturating_add(1)
        } else {
            0
        };
        self.last = Some(key);
        self.reverse_steps >= 2
    }

    pub(super) fn rewind_tail(&self, frame_bytes: usize) -> u64 {
        // Only extend a rewind after the first six frames were actually
        // requested. Keep extra decoding bounded even for large source grids.
        if self.reverse_steps >= 8 && frame_bytes <= 4 * 1024 * 1024 {
            10
        } else {
            6
        }
    }

    #[cfg(test)]
    pub(super) fn shared_bytes(&self) -> usize {
        self.frames
            .iter()
            .filter_map(|(_, entry)| match entry {
                Entry::Packed(packed) => Some(packed.shared_bytes()),
                _ => None,
            })
            .sum()
    }

    #[cfg(test)]
    pub(super) fn remember(&mut self, key: u64, pixels: &Arc<Vec<u8>>) {
        self.remember_as(key, pixels, false)
    }

    pub(super) fn remember_as(&mut self, key: u64, pixels: &Arc<Vec<u8>>, pack: bool) {
        if pixels.capacity() > MAX_BYTES {
            return;
        }
        let previous = self.frames.front().and_then(|(_, entry)| match entry {
            Entry::Packed(packed) => Some(packed),
            _ => None,
        });
        let frame = if let Some((_, Entry::Shared(last))) = self.frames.front()
            && let Some(delta) = Delta::between(&last.base, pixels)
            && last.base.capacity() + delta.capacity() <= MAX_BYTES
        {
            Entry::Shared(Frame {
                base: last.base.clone(),
                delta: (!delta.offsets.is_empty()).then_some(delta),
            })
        } else if pack && let Some(packed) = Packed::encode(pixels, previous) {
            Entry::Packed(packed)
        } else {
            Entry::Shared(Frame {
                base: pixels.clone(),
                delta: None,
            })
        };
        self.frames.retain(|(id, _)| *id != key);
        self.frames.truncate(MAX_FRAMES - 1);
        self.frames.push_front((key, frame));

        // Charge every live backing allocation once, even if the original
        // key was evicted while another frame still references that base.
        let mut bases = [std::ptr::null(); MAX_FRAMES];
        let mut count = 0;
        let mut remaining = MAX_BYTES;
        self.frames.retain(|(_, entry)| {
            let frame = match entry {
                Entry::Shared(frame) => frame,
                Entry::Packed(packed) => {
                    if packed.capacity() > remaining {
                        return false;
                    }
                    remaining -= packed.capacity();
                    return true;
                }
            };
            let base = Arc::as_ptr(&frame.base);
            let new = !bases[..count].contains(&base);
            let bytes = frame.delta.as_ref().map_or(0, Delta::capacity)
                + if new { frame.base.capacity() } else { 0 };
            if bytes > remaining {
                return false;
            }
            if new {
                bases[count] = base;
                count += 1;
            }
            remaining -= bytes;
            true
        });
        #[cfg(test)]
        {
            self.cached_bytes = MAX_BYTES - remaining;
        }
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.frames.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_packed_frames_restore_all_channels_after_source_recycling() {
        let mut cache = Recent::default();
        for i in 0..=MAX_FRAMES as u64 {
            let mut raw = vec![13u8; 1_024_003];
            raw[9_073] = i as u8;
            raw[1_024_002] = 91;
            let original = Arc::new(raw);
            cache.remember_as(i, &original, true);
            assert!(matches!(cache.frames.front(), Some((_, Entry::Packed(_)))));
            assert!(Arc::ptr_eq(&original, &cache.get(i).unwrap()));
            let mut recovered = Arc::try_unwrap(original).unwrap();
            recovered.fill(0);
        }
        assert!(cache.get(0).is_none());
        assert!(cache.shared_bytes() > 0 && cache.shared_bytes() < cache.cached_bytes);
        for i in (1..=MAX_FRAMES as u64).rev() {
            let mut expected = vec![13u8; 1_024_003];
            expected[9_073] = i as u8;
            expected[1_024_002] = 91;
            let view = cache.get(i).unwrap();
            assert!(*view == expected);
            assert!(Arc::ptr_eq(&view, &cache.get(i).unwrap()));
        }
    }

    #[test]
    fn larger_reverse_tail_only_after_a_sustained_rewind_on_small_frames() {
        let mut cache = Recent::default();
        for i in 0..=12 {
            cache.observe(120 - i, true);
            assert_eq!(cache.rewind_tail(4_096_000), if i < 8 { 6 } else { 10 });
            assert_eq!(cache.rewind_tail(8_000_000), 6);
        }
        cache.observe(107, false);
        assert_eq!(cache.rewind_tail(4_096_000), 6);
    }

    #[test]
    fn reverse_history_resets_on_release_direction_change_and_large_jumps() {
        let mut cache = Recent::default();
        for (id, dragging, expected) in [
            (120, true, false),
            (119, true, false),
            (117, true, true),
            (116, false, false),
            (115, true, false),
            (114, true, true),
            (124, true, false),
            (123, true, false),
            (121, true, true),
            (86, true, false),
            (84, true, false),
            (82, true, true),
        ] {
            assert_eq!(cache.observe(id, dragging), expected);
        }
    }

    #[test]
    fn repeated_delta_reuses_only_live_pixels_and_survives_buffer_recycling() {
        let mut cache = Recent::default();
        let base = Arc::new(vec![0; 512 * 1024]);
        let mut fresh = base.as_ref().clone();
        fresh[763] = 19;
        let original = Arc::new(fresh);
        cache.remember(0, &base);
        cache.remember(1, &original);
        assert!(Arc::ptr_eq(&original, &cache.get(1).unwrap()));
        // Pool::rent may take the allocation back and fill it with new data.
        let mut recycled = Arc::try_unwrap(original).unwrap();
        recycled.fill(42);
        let recovered = cache.get(1).unwrap();
        assert_eq!(recovered[763], 19);
        assert_eq!(recovered[0], 0);
        assert!(Arc::ptr_eq(&recovered, &cache.get(1).unwrap()));
        let weak = Arc::downgrade(&recovered);
        drop(recovered);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn sparse_edits_survive_base_key_eviction_in_any_order() {
        let mut cache = Recent::default();
        let size = 4 * 1024 * 1024 + 7;
        let frame = |id: usize| {
            let mut v = vec![0; size];
            v[id * BLOCK + 3] = id as u8;
            v[size - 1] = (id * 3) as u8;
            Arc::new(v)
        };
        for i in 0..=MAX_FRAMES {
            cache.remember(i as u64, &frame(i));
        }
        assert!(cache.get(0).is_none());
        assert_eq!(cache.len(), MAX_FRAMES);
        for i in [1, MAX_FRAMES, 2, 11, 16, 8, 1] {
            assert!(cache.get(i as u64).unwrap() == frame(i));
        }
        // A different full frame needs its own budget. Old deltas continue
        // to charge their backing frame after the old base key was evicted.
        for i in 50..=52 {
            cache.remember(i, &Arc::new(vec![i as u8; size]));
        }
        assert_eq!(cache.len(), 3);
        assert!(cache.get(1).is_none());
        for i in 50..=52 {
            assert!(cache.get(i).unwrap().iter().all(|&p| p == i as u8));
        }
    }

    #[test]
    fn dense_duplicates_and_oversize_frames_respect_capacity() {
        let mut cache = Recent::default();
        let pixels = Arc::new(vec![13; MAX_BYTES]);
        cache.remember(0, &pixels);
        cache.remember(1, &Arc::new(pixels.as_ref().clone()));
        assert!(Arc::ptr_eq(&pixels, &cache.get(1).unwrap()));
        cache.remember(2, &Arc::new(Vec::with_capacity(MAX_BYTES + 1)));
        assert!(cache.get(2).is_none());
        let mut changed = pixels.as_ref().clone();
        changed[0] = 7;
        cache.remember(3, &Arc::new(changed));
        assert!(cache.get(3).is_some());
    }
}
