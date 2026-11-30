//! 4 atomic インデックスによる Lock-Free Multi-Slot Retaining Queue。
//! Ableton `link_audio::Queue` 方式:
//! - Writer は `push_chunk` で空いているスロットに書き込み、`writer_begin` を進める。
//!   古い `AudioChunk` (`Bytes`) の破棄は必ず Writer スレッド側のスロット再利用時に行い、
//!   CoreAudio リアルタイムスレッド側の `release_slot` では `reader_end` インデックスを進めるだけで
//!   ヒープ解放 (`free` / `dealloc`) を一切発生させない。
//! - Reader（CoreAudio スレッド）は `&mut RetainingQueue` を通じて排他的に `retain_slot` / `release_slot` を行い、
//!   借用チェッカによって複数 Reader の競合や `retained_chunk(&self)` 参照保持中の `release_slot(&mut self)` を
//!   コンパイル時に防止する。
//!
//! 不変条件:
//! `reader_end <= reader_begin <= writer_begin <= writer_end == reader_end + capacity`
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::audio::AudioChunk;

struct QueueCore {
    capacity: usize,
    slots: Box<[UnsafeCell<Option<AudioChunk>>]>,
    writer_begin: AtomicUsize,
    writer_end: AtomicUsize,
    reader_begin: AtomicUsize,
    reader_end: AtomicUsize,
    writer_active: AtomicBool,
}

// SAFETY: `QueueCore` enforces single-writer access via `writer_active` atomic guard
// and single-reader access via `&mut RetainingQueue` (which is `!Clone`).
// Writer only accesses `[writer_begin, writer_end)` and Reader only accesses `[reader_end, reader_begin)`.
unsafe impl Sync for QueueCore {}
unsafe impl Send for QueueCore {}

impl QueueCore {
    fn try_push(&self, chunk: AudioChunk) -> Result<(), AudioChunk> {
        if self
            .writer_active
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(chunk);
        }

        let wb = self.writer_begin.load(Ordering::Relaxed);
        let mut we = self.writer_end.load(Ordering::Relaxed);
        if wb >= we {
            let re = self.reader_end.load(Ordering::Acquire);
            we = re + self.capacity;
            self.writer_end.store(we, Ordering::Relaxed);
            if wb >= we {
                self.writer_active.store(false, Ordering::Release);
                return Err(chunk);
            }
        }

        let slot_idx = wb % self.capacity;
        // SAFETY: `wb < we == reader_end + capacity` and `wb >= reader_begin >= reader_end`,
        // so `slot_idx` is outside `[reader_end, reader_begin)`.
        // Dropping the previous `Option<AudioChunk>` here happens on the Writer thread,
        // keeping the CoreAudio Reader thread 100% free of heap deallocation!
        let old = unsafe { (*self.slots[slot_idx].get()).replace(chunk) };
        drop(old);

        self.writer_begin.store(wb + 1, Ordering::Release);
        self.writer_active.store(false, Ordering::Release);
        Ok(())
    }
}

/// 非同期受信スレッド（Writer）側ハンドル。
#[derive(Clone)]
pub struct QueueWriter {
    core: Arc<QueueCore>,
}

impl QueueWriter {
    pub fn try_push_chunk(&self, chunk: AudioChunk) -> Result<(), AudioChunk> {
        self.core.try_push(chunk)
    }

    pub fn push_chunk(&self, chunk: AudioChunk) -> bool {
        self.core.try_push(chunk).is_ok()
    }
}

/// CoreAudio リアルタイムスレッド（Reader）が排他所有する RetainingQueue。
pub struct RetainingQueue {
    core: Arc<QueueCore>,
}

impl RetainingQueue {
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "capacity must be > 0");
        let mut slots = Vec::with_capacity(capacity);
        for _ in 0..capacity {
            slots.push(UnsafeCell::new(None));
        }
        Self {
            core: Arc::new(QueueCore {
                capacity,
                slots: slots.into_boxed_slice(),
                writer_begin: AtomicUsize::new(0),
                writer_end: AtomicUsize::new(capacity),
                reader_begin: AtomicUsize::new(0),
                reader_end: AtomicUsize::new(0),
                writer_active: AtomicBool::new(false),
            }),
        }
    }

    /// Writer 側のハンドルを取り出す。
    pub fn writer(&self) -> QueueWriter {
        QueueWriter {
            core: self.core.clone(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.core.capacity
    }

    /// Writer: 空いているスロットに `AudioChunk` を書き込む。
    pub fn push_chunk(&self, chunk: AudioChunk) -> bool {
        self.core.try_push(chunk).is_ok()
    }

    /// Reader: 到着済みの次スロットを保持窓 `[reader_end, reader_begin)` に取り込む。
    pub fn retain_slot(&mut self) -> bool {
        let rb = self.core.reader_begin.load(Ordering::Relaxed);
        let wb = self.core.writer_begin.load(Ordering::Acquire);
        if rb >= wb {
            return false;
        }
        self.core.reader_begin.store(rb + 1, Ordering::Relaxed);
        true
    }

    /// Reader: 保持窓の先頭スロット `reader_end` を解放し、Writer が再利用できるようにする。
    /// CoreAudio リアルタイムスレッド上で `free` を呼ばないよう、ここでは atomic インデックスのみを進める。
    pub fn release_slot(&mut self) -> bool {
        let re = self.core.reader_end.load(Ordering::Relaxed);
        let rb = self.core.reader_begin.load(Ordering::Relaxed);
        if re >= rb {
            return false;
        }
        self.core.reader_end.store(re + 1, Ordering::Release);
        true
    }

    /// Reader: 現在保持窓 `[reader_end, reader_begin)` にあるチャンク数。
    pub fn retained_count(&self) -> usize {
        let re = self.core.reader_end.load(Ordering::Relaxed);
        let rb = self.core.reader_begin.load(Ordering::Relaxed);
        rb.saturating_sub(re)
    }

    /// Reader: 保持窓内の `idx` 番目のチャンクをゼロコピー参照する。
    /// `release_slot(&mut self)` が `&mut self` を要求するため、参照生存中の解放はコンパイル時に禁止される。
    pub fn retained_chunk(&self, idx: usize) -> Option<&AudioChunk> {
        let re = self.core.reader_end.load(Ordering::Relaxed);
        let rb = self.core.reader_begin.load(Ordering::Relaxed);
        if re + idx >= rb {
            return None;
        }
        let slot_idx = (re + idx) % self.core.capacity;
        // SAFETY: `re + idx` is within `[reader_end, reader_begin)`, exclusively owned by `&self` (Reader),
        // and cannot be released while `&self` is borrowed because `release_slot` requires `&mut self`.
        unsafe { (*self.core.slots[slot_idx].get()).as_ref() }
    }

    /// Reader: 保持窓内の全チャンクの合計サンプルフレーム数。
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

    /// Reader: 保持窓内の複数チャンク境界を跨いで `global_frame_idx` のサンプルをゼロコピー参照する。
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
        let mut q = RetainingQueue::new(4);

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
        let mut q = RetainingQueue::new(2);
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
