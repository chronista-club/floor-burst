//! Mac / Apple Vision Pro CoreAudio ハードウェア時計（`mHostTime + outputLatency`）変換・駆動層。
//!
//! CoreAudio の `AudioTimeStamp.mHostTime`（Mach absolute time ticks）を
//! `mach_timebase_info` で整数マイクロ秒に変換し、出力デバイスレイテンシを加算して
//! `AudioRenderer` を駆動する。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use crate::queue::RetainingQueue;
use crate::renderer::AudioRenderer;
use crate::timeline::TimeUs;

/// Mach timebase numerator / denominator (`nanoseconds = ticks * numer / denom`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MachTimebase {
    pub numer: u32,
    pub denom: u32,
}

impl MachTimebase {
    /// Convert CoreAudio `AudioTimeStamp.mHostTime` (ticks) to microseconds (`i64`).
    pub fn ticks_to_micros(&self, host_ticks: u64) -> i64 {
        let nanos = (host_ticks as u128) * (self.numer as u128) / (self.denom as u128);
        (nanos / 1_000) as i64
    }

    /// Query the current macOS / visionOS hardware `MachTimebase`.
    #[cfg(target_os = "macos")]
    pub fn system() -> Self {
        #[repr(C)]
        struct MachTimebaseInfoData {
            numer: u32,
            denom: u32,
        }
        unsafe extern "C" {
            fn mach_timebase_info(info: *mut MachTimebaseInfoData) -> i32;
        }
        let mut info = MachTimebaseInfoData { numer: 1, denom: 1 };
        unsafe {
            mach_timebase_info(&mut info);
        }
        Self {
            numer: info.numer.max(1),
            denom: info.denom.max(1),
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn system() -> Self {
        Self { numer: 1, denom: 1 }
    }
}

/// CoreAudio のレンダーコールバックと同一シグネチャで `mHostTime`（Mach ticks）と
/// デバイス固有 `output_latency_us` から 24-bit/48kHz 由来波形を出力するドライバ。
pub struct CoreAudioClockDriver {
    timebase: MachTimebase,
    output_latency_us: i64,
}

impl CoreAudioClockDriver {
    pub fn new(timebase: MachTimebase, output_latency_us: i64) -> Self {
        Self {
            timebase,
            output_latency_us,
        }
    }

    pub fn render_from_host_ticks(
        &self,
        renderer: &mut AudioRenderer,
        queue: &RetainingQueue,
        m_host_time_ticks: u64,
        out_interleaved_stereo: &mut [f32],
    ) -> (usize, TimeUs) {
        let m_host_time_us = self.timebase.ticks_to_micros(m_host_time_ticks);
        let frames = renderer.render_callback(
            queue,
            m_host_time_us,
            self.output_latency_us,
            out_interleaved_stereo,
        );
        (frames, renderer.playhead_time_us())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mach_timebase_converts_apple_silicon_ticks_to_microseconds() {
        // Apple Silicon typical mach_timebase_info: numer = 125, denom = 3 (24 MHz counter -> 41.666 ns/tick)
        let tb = MachTimebase {
            numer: 125,
            denom: 3,
        };
        // 24_000_000 ticks = 1.0 second = 1_000_000 us
        assert_eq!(tb.ticks_to_micros(24_000_000), 1_000_000);

        let sys_tb = MachTimebase::system();
        assert!(sys_tb.numer > 0 && sys_tb.denom > 0);
    }
}
