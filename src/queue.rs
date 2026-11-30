//! 4 atomic インデックスによる Lock-Free Multi-Slot Retaining Queue。
//! Ableton `link_audio::Queue` 方式:
//! - Writer は `push_chunk` で空いているスロットに書き込み、`writer_begin` を進める。
//! - Reader（CoreAudio スレッド）は `retain_slot` で複数の到着済みチャンクを保持窓に取り込み、
//!   チャンク境界を跨いで直接サンプルを参照し、消費した先頭チャンクから `release_slot` で解放する。
//!
//! 不変条件:
//! `reader_end <= reader_begin <= writer_begin <= writer_end == reader_end + capacity`
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::audio::AudioChunk;

pub struct RetainingQueue {
    capacity: usize,
    slots: Box<[UnsafeCell<Option<AudioChunk>>]>,
    writer_begin: AtomicUsize,
    writer_end: AtomicUsize,
    reader_begin: AtomicUsize,
    reader_end: AtomicUsize,
}

// SAFETY: RetainingQueue is a bounded SPSC queue where Writer only touches slots in
// `[writer_begin, writer_end)` and Reader only touches slots in `[reader_end, reader_begin)`.
// The 4 atomic indices with Acquire/Release ordering guarantee disjoint slot access.
unsafe impl Sync for RetainingQueue {}
unsafe impl Send for RetainingQueue {}

impl RetainingQueue {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "capacity must be > 0");
        let mut slots = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            slots.push(UnsafeCell::new(None));
        }
        Self {
            capacity,
            slots: slots.into_boxed_slice(),
            writer_begin: AtomicUsize::new(0),
            writer_end: AtomicUsize::new(capacity),
            reader_begin: AtomicUsize::new(0),
            reader_end: AtomicUsize::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Writer: Push a new `AudioChunk` into the next writable slot if available.
    pub fn push_chunk(&self, chunk: AudioChunk) -> bool {
        let wb = self.writer_begin.load(Ordering::Relaxed);
        let re = self.reader_end.load(Ordering::Acquire);
        let we = re + self.capacity;
        self.writer_end.store(we, Ordering::Relaxed);

        if wb >= we {
            return false;
        }

        let slot_idx = wb % self.capacity;
        // SAFETY: `wb < we == reader_end + capacity` and `wb >= reader_begin >= reader_end`,
        // so `slot_idx` is not currently retained by Reader.
        unsafe {
            *self.slots[slot_idx].get() = Some(chunk);
        }
        self.writer_begin.store(wb + 1, Ordering::Release);
        true
    }

    /// Reader: Retain the next available written slot into the reader's retained window.
    pub fn retain_slot(&self) -> bool {
        let rb = self.reader_begin.load(Ordering::Relaxed);
        let wb = self.writer_begin.load(Ordering::Acquire);
        if rb >= wb {
            return false;
        }
        self.reader_begin.store(rb + 1, Ordering::Release);
        true
    }

    /// Reader: Release the oldest retained slot at `reader_end`, returning it to Writer.
    pub fn release_slot(&self) -> bool {
        let re = self.reader_end.load(Ordering::Relaxed);
        let rb = self.reader_begin.load(Ordering::Relaxed);
        if re >= rb {
            return false;
        }
        let slot_idx = re % self.capacity;
        // SAFETY: `re < rb`, so this slot is owned by Reader's retained window until `reader_end` advances.
        unsafe {
            *self.slots[slot_idx].get() = None;
        }
        self.reader_end.store(re + 1, Ordering::Release);
        true
    }

    /// Reader: Number of slots currently retained in `[reader_end, reader_begin)`.
    pub fn retained_count(&self) -> usize {
        let re = self.reader_end.load(Ordering::Relaxed);
        let rb = self.reader_begin.load(Ordering::Relaxed);
        rb.saturating_sub(re)
    }

    /// Reader: Access the `idx`-th retained chunk (`0 <= idx < retained_count()`) without copying.
    pub fn retained_chunk(&self, idx: usize) -> Option<&AudioChunk> {
        let re = self.reader_end.load(Ordering::Relaxed);
        let rb = self.reader_begin.load(Ordering::Relaxed);
        if re + idx >= rb {
            return None;
        }
        let slot_idx = (re + idx) % self.capacity;
        // SAFETY: `re + idx` is within `[reader_end, reader_begin)`, exclusively retained by Reader.
        unsafe { (*self.slots[slot_idx].get()).as_ref() }
    }

    /// Reader: Total audio frames across all currently retained chunks.
    pub fn total_retained_frames(&self) -> usize {
        let count = self.retained_count();
        let mut total = 0;
        for i in 0..count {
            if let Some(chunk) = self.retained_chunk(i) {
                total += chunk.num_frames as usize;
            }
        }
        total
    }

    /// Reader: Zero-copy sample read across retained chunk boundaries.
    pub fn sample_at_retained_frame(&self, global_frame_idx: usize, channel: usize) -> Option<f32> {
        let count = self.retained_count();
        let mut offset = 0;
        for i in 0..count {
            let chunk = self.retained_chunk(i)?;
            let frames = chunk.num_frames as usize;
            if global_frame_idx < offset + frames {
                let local_frame = global_frame_idx - offset;
                if channel >= chunk.channels as usize {
                    return None;
                }
                return Some(chunk.read_sample_f32(local_frame, channel));
            }
            offset += frames;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE};
    use crate::timeline::{Beats, TimeUs};

    fn make_chunk(seq: u64, begin_us: i64, frames: &[i32]) -> AudioChunk {
        AudioChunk::from_s24_frames(
            seq,
            TimeUs(begin_us),
            Beats(begin_us * 2),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            frames,
        )
    }

    #[test]
    fn retaining_queue_retains_multiple_slots_and_reads_across_chunk_boundaries() {
        let q = RetainingQueue::new(4);

        // 2 chunks of 2 stereo frames each (4 samples per chunk)
        let c0 = make_chunk(0, 0, &[100_000, -100_000, 200_000, -200_000]);
        let c1 = make_chunk(1, 42, &[300_000, -300_000, 400_000, -400_000]);

        assert!(q.push_chunk(c0));
        assert!(q.push_chunk(c1));

        // Reader retains both slots into the window simultaneously
        assert!(q.retain_slot());
        assert!(q.retain_slot());
        assert!(!q.retain_slot()); // No 3rd chunk yet
        assert_eq!(q.retained_count(), 2);
        assert_eq!(q.total_retained_frames(), 4);

        // Cross-chunk zero-copy indexing: frame 0..2 from c0, frame 2..4 from c1
        let f0_l = q.sample_at_retained_frame(0, 0).unwrap();
        let f2_l = q.sample_at_retained_frame(2, 0).unwrap();
        let f3_r = q.sample_at_retained_frame(3, 1).unwrap();
        assert!(f2_l > f0_l);
        assert!(f3_r < 0.0);

        // Release first slot -> c1 becomes retained_chunk(0)
        assert!(q.release_slot());
        assert_eq!(q.retained_count(), 1);
        assert_eq!(q.retained_chunk(0).unwrap().seq, 1);
    }

    #[test]
    fn retaining_queue_respects_capacity_until_released() {
        let q = RetainingQueue::new(2);
        assert!(q.push_chunk(make_chunk(0, 0, &[1, 1])));
        assert!(q.push_chunk(make_chunk(1, 20, &[2, 2])));
        // Queue is full (capacity = 2)
        assert!(!q.push_chunk(make_chunk(2, 40, &[3, 3])));

        // Retaining alone does not free the slot for writer; releasing does!
        assert!(q.retain_slot());
        assert!(!q.push_chunk(make_chunk(2, 40, &[3, 3])));
        assert!(q.release_slot());
        assert!(q.push_chunk(make_chunk(2, 40, &[3, 3])));
    }
}
