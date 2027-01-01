//! Lossless per-decoder storage. Only blocks created here are expanded.
//! A static portion of a recording can point at the previous immutable block
//! without pinning its full-size output or creating a chain of dependencies.
use std::{
    ptr::{null, null_mut},
    sync::{Arc, Weak},
};
use windows_sys::Win32::Storage::Compression::*;

const BLOCK: usize = 64 * 1024;
pub(super) struct Packed {
    blocks: Box<[Arc<[u8]>]>,
    len: usize,
    charge: usize,
    live: Weak<Vec<u8>>,
}

impl Packed {
    // Charge the full payload to each entry, even if its peers are evicted.
    pub(super) fn capacity(&self) -> usize {
        self.charge
    }

    #[cfg(test)]
    pub(super) fn shared_bytes(&self) -> usize {
        self.blocks
            .iter()
            .map(|block| block.len() - block.len().div_ceil(Arc::strong_count(block)))
            .sum()
    }

    pub(super) fn encode(pixels: &Arc<Vec<u8>>, previous: Option<&Self>) -> Option<Self> {
        let len = pixels.len();
        if !(256 * 1024..=8 * 1024 * 1024).contains(&len) {
            return None;
        }
        // A sample selects storage only. Every source byte is preserved.
        if pixels
            .chunks_exact(4096)
            .filter(|chunk| chunk[..8] == chunk[8..16])
            .take(16)
            .count()
            < 16
        {
            return None;
        }
        let prior = previous.filter(|p| p.len == len);
        let view = prior.and_then(|p| p.live.upgrade());
        let mut scratch = vec![0u8; BLOCK + 1024];
        let mut blocks = Vec::with_capacity(len.div_ceil(BLOCK));
        let mut charge = blocks.capacity() * (size_of::<Arc<[u8]>>() + 2 * size_of::<usize>());
        let mut h = null_mut();
        // SAFETY: the source and scratch slices do not overlap. All calls
        // complete synchronously, and only initialized bytes are copied.
        unsafe {
            if CreateCompressor(COMPRESS_ALGORITHM_XPRESS, null(), &mut h) == 0 {
                return None;
            }
            for (i, block) in pixels.chunks(BLOCK).enumerate() {
                let same = prior.map(|p| &p.blocks[i]);
                let at = i * BLOCK;
                let bytes = if let Some(stored) = same
                    && view
                        .as_ref()
                        .is_some_and(|v| &v[at..at + block.len()] == block)
                {
                    stored.clone()
                } else {
                    let mut size = 0;
                    if Compress(
                        h,
                        block.as_ptr().cast(),
                        block.len(),
                        scratch.as_mut_ptr().cast(),
                        scratch.len(),
                        &mut size,
                    ) == 0
                        || size == 0
                        || size > scratch.len()
                    {
                        break;
                    }
                    let data = &scratch[..size];
                    match same {
                        Some(stored) if stored.as_ref() == data => stored.clone(),
                        _ => Arc::from(data),
                    }
                };
                charge += bytes.len();
                if charge > len / 3 {
                    break;
                }
                blocks.push(bytes);
            }
            CloseCompressor(h);
        }
        if blocks.len() != len.div_ceil(BLOCK) {
            return None;
        }
        Some(Self {
            blocks: blocks.into_boxed_slice(),
            len,
            charge,
            live: Arc::downgrade(pixels),
        })
    }

    pub(super) fn pixels(&mut self) -> Option<Arc<Vec<u8>>> {
        if let Some(view) = self.live.upgrade() {
            return Some(view);
        }
        let mut result = vec![0u8; self.len];
        let mut h = null_mut();
        // SAFETY: each destination is a distinct bounded output slice. The
        // source block remains owned by this entry through the entire call.
        unsafe {
            if CreateDecompressor(COMPRESS_ALGORITHM_XPRESS, null(), &mut h) == 0 {
                return None;
            }
            let ok = result
                .chunks_mut(BLOCK)
                .zip(self.blocks.iter())
                .all(|(dest, block)| {
                    let mut size = 0;
                    Decompress(
                        h,
                        block.as_ptr().cast(),
                        block.len(),
                        dest.as_mut_ptr().cast(),
                        dest.len(),
                        &mut size,
                    ) != 0
                        && size == dest.len()
                });
            CloseDecompressor(h);
            if !ok {
                return None;
            }
        }
        let result = Arc::new(result);
        self.live = Arc::downgrade(&result);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_blocks_are_shared_while_changes_and_partial_tail_roundtrip() {
        let base = Arc::new(vec![0x45; 5 * BLOCK + 1]);
        let prior = Packed::encode(&base, None).unwrap();
        for keep_view in [true, false] {
            let mut data = base.as_ref().clone();
            data[BLOCK + 22] = 5;
            data[5 * BLOCK] = 7;
            let fresh = Arc::new(data);
            let independent;
            let previous = if keep_view {
                &prior
            } else {
                independent = Packed::encode(&Arc::new(base.as_ref().clone()), None).unwrap();
                assert!(independent.live.upgrade().is_none());
                &independent
            };
            let mut entry = Packed::encode(&fresh, Some(previous)).unwrap();
            for (i, pair) in entry.blocks.iter().zip(&previous.blocks).enumerate() {
                assert_eq!(Arc::ptr_eq(pair.0, pair.1), i != 1 && i != 5);
            }
            let expected = Arc::try_unwrap(fresh).unwrap();
            assert_eq!(*entry.pixels().unwrap(), expected);
            entry.blocks[2] = Arc::from([0u8; 2]);
            assert!(entry.pixels().is_none());
        }
    }
}
