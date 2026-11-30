//! CoreAudio 出力時刻（`mHostTime + outputLatency`）基準の再生区間算出と、
//! 4 点 Catmull-Rom キュービック補間によるドリフト吸収レンダラ。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use crate::queue::RetainingQueue;
use crate::timeline::{GhostXForm, TimeUs};

pub fn compute_target_window(
    m_host_time_us: i64,
    output_latency_us: i64,
    xform: &GhostXForm,
    latency_offset_us: i64,
    num_frames: usize,
    output_sample_rate: u32,
) -> (TimeUs, TimeUs) {
    let output_host_time_us = m_host_time_us + output_latency_us;
    let ghost_output_time = xform.host_to_ghost(output_host_time_us);
    let target_begin = TimeUs(ghost_output_time.0 - latency_offset_us);
    let duration_us = ((num_frames as i128 * 1_000_000) / (output_sample_rate as i128)) as i64;
    let target_end = TimeUs(target_begin.0 + duration_us);
    (target_begin, target_end)
}

pub fn catmull_rom_cubic(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let a0 = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
    let a1 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let a2 = -0.5 * y0 + 0.5 * y2;
    let a3 = y1;
    ((a0 * t + a1) * t + a2) * t + a3
}

pub struct AudioRenderer {
    xform: GhostXForm,
    latency_offset_us: i64,
    output_sample_rate: u32,
    playhead_time_us: Arc<AtomicI64>,
    read_frame_cursor: f64,
    cursor_locked: bool,
}

impl AudioRenderer {
    pub fn new(
        xform: GhostXForm,
        latency_offset_us: i64,
        output_sample_rate: u32,
        playhead_time_us: Arc<AtomicI64>,
    ) -> Self {
        Self {
            xform,
            latency_offset_us,
            output_sample_rate,
            playhead_time_us,
            read_frame_cursor: 0.0,
            cursor_locked: false,
        }
    }

    pub fn playhead_time_us(&self) -> TimeUs {
        TimeUs(self.playhead_time_us.load(Ordering::Acquire))
    }

    /// CoreAudio リアルタイムコールバックから呼ばれるロックフリー・ゼロアロケーション描画関数。
    /// `out_interleaved_stereo` (L, R, L, R...) にサンプルを書き込み、描画したフレーム数を返す。
    pub fn render_callback(
        &mut self,
        queue: &mut RetainingQueue,
        m_host_time_us: i64,
        output_latency_us: i64,
        out_interleaved_stereo: &mut [f32],
    ) -> usize {
        let out_frames = out_interleaved_stereo.len() / 2;
        let (target_begin, target_end) = compute_target_window(
            m_host_time_us,
            output_latency_us,
            &self.xform,
            self.latency_offset_us,
            out_frames,
            self.output_sample_rate,
        );
        self.playhead_time_us
            .store(target_begin.0, Ordering::Release);

        // 1. Retain all arrived chunks into the reader window
        while queue.retain_slot() {}

        // 2. Release any chunks that completely precede target_begin
        while let Some(first) = queue.retained_chunk(0) {
            if first.end_time_us() <= target_begin {
                let removed_frames = first.num_frames as f64;
                let was_locked = self.cursor_locked;
                queue.release_slot();
                if was_locked {
                    self.read_frame_cursor = (self.read_frame_cursor - removed_frames).max(0.0);
                }
            } else {
                break;
            }
        }

        // Check the earliest retained chunk for pre-roll or mid-chunk alignment
        let Some(first) = queue.retained_chunk(0) else {
            self.cursor_locked = false;
            self.read_frame_cursor = 0.0;
            out_interleaved_stereo.fill(0.0);
            return 0;
        };

        if first.begin_time_us >= target_end {
            self.cursor_locked = false;
            self.read_frame_cursor = 0.0;
            out_interleaved_stereo.fill(0.0);
            return 0;
        }

        let source_rate = first.sample_rate;
        let first_begin_us = first.begin_time_us.0;

        // Determine leading silence frames if `target_begin < first.begin_time_us < target_end`
        let lead_silence_frames = if first_begin_us > target_begin.0 {
            let lead_us = (first_begin_us - target_begin.0) as i128;
            let frames = ((lead_us * (self.output_sample_rate as i128)) / 1_000_000) as usize;
            self.read_frame_cursor = 0.0;
            self.cursor_locked = true;
            frames.min(out_frames)
        } else {
            if !self.cursor_locked {
                let offset_us = (target_begin.0 - first_begin_us).max(0) as f64;
                self.read_frame_cursor = (offset_us * (source_rate as f64)) / 1_000_000.0;
                self.cursor_locked = true;
            }
            0
        };

        for frame_i in 0..lead_silence_frames {
            out_interleaved_stereo[frame_i * 2] = 0.0;
            out_interleaved_stereo[frame_i * 2 + 1] = 0.0;
        }

        let total_available = queue.total_retained_frames();
        let frame_increment =
            ((source_rate as f64) / (self.output_sample_rate as f64)) * self.xform.slope;

        let mut rendered = 0;
        for frame_i in lead_silence_frames..out_frames {
            let pos = self.read_frame_cursor;
            let base_idx = pos.floor() as usize;
            if base_idx >= total_available {
                out_interleaved_stereo[frame_i * 2] = 0.0;
                out_interleaved_stereo[frame_i * 2 + 1] = 0.0;
                self.cursor_locked = false;
                continue;
            }

            let frac = (pos - (base_idx as f64)) as f32;
            for ch in 0..2 {
                let sample = if frac.abs() < 1e-6 {
                    queue.sample_at_retained_frame(base_idx, ch).unwrap_or(0.0)
                } else {
                    let i0 = base_idx.saturating_sub(1);
                    let i1 = base_idx;
                    let i2 = (base_idx + 1).min(total_available - 1);
                    let i3 = (base_idx + 2).min(total_available - 1);
                    let y0 = queue.sample_at_retained_frame(i0, ch).unwrap_or(0.0);
                    let y1 = queue.sample_at_retained_frame(i1, ch).unwrap_or(0.0);
                    let y2 = queue.sample_at_retained_frame(i2, ch).unwrap_or(0.0);
                    let y3 = queue.sample_at_retained_frame(i3, ch).unwrap_or(0.0);
                    catmull_rom_cubic(y0, y1, y2, y3, frac)
                };
                out_interleaved_stereo[frame_i * 2 + ch] = sample;
            }

            self.read_frame_cursor += frame_increment;
            rendered += 1;
        }

        // 3. Release consumed prefix slots from the retained window
        while let Some(first) = queue.retained_chunk(0) {
            let first_frames = first.num_frames as f64;
            if self.read_frame_cursor >= first_frames {
                queue.release_slot();
                self.read_frame_cursor -= first_frames;
            } else {
                break;
            }
        }

        rendered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, s24_to_f32};
    use crate::timeline::Beats;

    #[test]
    fn target_window_accounts_for_host_time_output_latency_and_jitter_offset() {
        let xform = GhostXForm {
            slope: 1.0,
            intercept_us: 0,
        };
        let (begin, end) = compute_target_window(2_000_000, 15_000, &xform, 50_000, 480, 48_000);
        assert_eq!(begin, TimeUs(1_965_000));
        assert_eq!(end, TimeUs(1_975_000));
    }

    #[test]
    fn catmull_rom_returns_exact_endpoints_and_smooth_midpoint() {
        assert!((catmull_rom_cubic(0.0, 1.0, 2.0, 3.0, 0.0) - 1.0).abs() < 1e-6);
        assert!((catmull_rom_cubic(0.0, 1.0, 2.0, 3.0, 1.0) - 2.0).abs() < 1e-6);
        assert!((catmull_rom_cubic(0.0, 1.0, 2.0, 3.0, 0.5) - 1.5).abs() < 1e-6);
    }

    #[test]
    fn renderer_outputs_exact_24_48_frames_and_advances_shared_playhead() {
        let mut q = RetainingQueue::new(8);
        let chunk0 = AudioChunk::from_s24_frames(
            0,
            TimeUs(1_000_000),
            Beats(2_000_000),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &[
                100_000, -100_000, 200_000, -200_000, 300_000, -300_000, 400_000, -400_000,
            ],
        );
        let chunk1 = AudioChunk::from_s24_frames(
            1,
            TimeUs(1_000_083),
            Beats(2_000_166),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &[
                500_000, -500_000, 600_000, -600_000, 700_000, -700_000, 800_000, -800_000,
            ],
        );
        assert!(q.push_chunk(chunk0));
        assert!(q.push_chunk(chunk1));

        let playhead = Arc::new(AtomicI64::new(0));
        let mut renderer = AudioRenderer::new(
            GhostXForm {
                slope: 1.0,
                intercept_us: 0,
            },
            50_000,
            DEFAULT_SAMPLE_RATE,
            playhead.clone(),
        );

        let mut out = [0.0_f32; 8];
        let frames_rendered = renderer.render_callback(&mut q, 1_040_000, 10_000, &mut out);
        assert_eq!(frames_rendered, 4);
        assert_eq!(renderer.playhead_time_us(), TimeUs(1_000_000));
        assert!((out[0] - s24_to_f32(100_000)).abs() < 1e-6);
        assert!((out[1] - s24_to_f32(-100_000)).abs() < 1e-6);
        assert!((out[6] - s24_to_f32(400_000)).abs() < 1e-6);
        assert_eq!(q.retained_count(), 1);
        assert_eq!(q.retained_chunk(0).unwrap().seq, 1);
    }

    #[test]
    fn renderer_outputs_preroll_silence_before_chunk_begin_time_then_starts_on_time() {
        let mut q = RetainingQueue::new(8);
        let chunk0 = AudioChunk::from_s24_frames(
            0,
            TimeUs(1_000_000),
            Beats(2_000_000),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &[
                400_000, -400_000, 400_000, -400_000, 400_000, -400_000, 400_000, -400_000,
            ],
        );
        assert!(q.push_chunk(chunk0));

        let playhead = Arc::new(AtomicI64::new(0));
        let mut renderer =
            AudioRenderer::new(GhostXForm::default(), 50_000, DEFAULT_SAMPLE_RATE, playhead);

        let mut out = [1.0_f32; 8];
        let rendered_early = renderer.render_callback(&mut q, 1_020_000, 10_000, &mut out);
        assert_eq!(rendered_early, 0);
        assert_eq!(renderer.playhead_time_us(), TimeUs(980_000));
        assert!(out.iter().all(|&s| s == 0.0));
        assert_eq!(q.retained_count(), 1);

        let rendered_on_time = renderer.render_callback(&mut q, 1_040_000, 10_000, &mut out);
        assert_eq!(rendered_on_time, 4);
        assert_eq!(renderer.playhead_time_us(), TimeUs(1_000_000));
        assert!((out[0] - s24_to_f32(400_000)).abs() < 1e-6);
    }

    #[test]
    fn renderer_inserts_partial_preroll_silence_when_chunk_starts_mid_callback() {
        let mut q = RetainingQueue::new(8);
        // 4 frames @ 48kHz starting at 1_000_000 us
        let chunk0 = AudioChunk::from_s24_frames(
            0,
            TimeUs(1_000_000),
            Beats(2_000_000),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &[
                700_000, -700_000, 700_000, -700_000, 700_000, -700_000, 700_000, -700_000,
            ],
        );
        assert!(q.push_chunk(chunk0));

        let playhead = Arc::new(AtomicI64::new(0));
        let mut renderer =
            AudioRenderer::new(GhostXForm::default(), 50_000, DEFAULT_SAMPLE_RATE, playhead);

        // 4 frames @ 48kHz = 83 us window.
        // Start target_begin at 999_958 us (42 us = 2 frames before 1_000_000 us):
        // frames 0..2 must be silence (0.0), frames 2..4 must play chunk0 frames 0..2!
        let mut out = [0.0_f32; 8];
        let rendered = renderer.render_callback(&mut q, 1_039_958, 10_000, &mut out);
        assert_eq!(rendered, 2);
        assert_eq!(out[0], 0.0);
        assert_eq!(out[1], 0.0);
        assert_eq!(out[2], 0.0);
        assert_eq!(out[3], 0.0);
        assert!((out[4] - s24_to_f32(700_000)).abs() < 1e-6);
        assert!((out[5] - s24_to_f32(-700_000)).abs() < 1e-6);
    }
}
