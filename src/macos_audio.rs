//! Mac / Apple Vision Pro CoreAudio ハードウェア時計（`mHostTime + outputLatency`）変換・実機 AudioUnit 出力層。
//!
//! CoreAudio の `AudioTimeStamp.mHostTime`（Mach absolute time ticks）を
//! `mach_timebase_info` で整数マイクロ秒に変換し、出力デバイスレイテンシを加算して
//! `AudioRenderer` をリアルタイムスレッドからロックフリーで駆動する。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Result, bail};

use crate::audio::{DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE};
use crate::queue::RetainingQueue;
use crate::renderer::AudioRenderer;
use crate::timeline::TimeUs;

/// Mach timebase numerator / denominator (`nanoseconds = ticks * numer / denom`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MachTimebase {
    pub numer: u32,
    pub denom: u32,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn mach_absolute_time() -> u64;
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

    /// Return current host time in microseconds from `mach_absolute_time()`.
    #[cfg(target_os = "macos")]
    pub fn now_micros(&self) -> i64 {
        let ticks = unsafe { mach_absolute_time() };
        self.ticks_to_micros(ticks)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn now_micros(&self) -> i64 {
        0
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

#[cfg(target_os = "macos")]
mod coreaudio_ffi {
    use std::ffi::c_void;

    pub const AUDIO_UNIT_TYPE_OUTPUT: u32 = u32::from_be_bytes(*b"auou");
    pub const AUDIO_UNIT_SUBTYPE_DEFAULT_OUTPUT: u32 = u32::from_be_bytes(*b"def ");
    pub const AUDIO_UNIT_MANUFACTURER_APPLE: u32 = u32::from_be_bytes(*b"appl");

    pub const AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
    pub const AUDIO_UNIT_SCOPE_INPUT: u32 = 1;

    pub const AUDIO_UNIT_PROPERTY_STREAM_FORMAT: u32 = 8;
    pub const AUDIO_UNIT_PROPERTY_LATENCY: u32 = 12;
    pub const AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK: u32 = 23;

    pub const AUDIO_FORMAT_LINEAR_PCM: u32 = u32::from_be_bytes(*b"lpcm");
    pub const AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
    pub const AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;

    pub const AUDIO_TIMESTAMP_HOST_TIME_VALID: u32 = 1 << 1;

    #[repr(C)]
    pub struct AudioComponentDescription {
        pub component_type: u32,
        pub component_sub_type: u32,
        pub component_manufacturer: u32,
        pub component_flags: u32,
        pub component_flags_mask: u32,
    }

    #[repr(C)]
    pub struct AudioStreamBasicDescription {
        pub m_sample_rate: f64,
        pub m_format_id: u32,
        pub m_format_flags: u32,
        pub m_bytes_per_packet: u32,
        pub m_frames_per_packet: u32,
        pub m_bytes_per_frame: u32,
        pub m_channels_per_frame: u32,
        pub m_bits_per_channel: u32,
        pub m_reserved: u32,
    }

    #[repr(C)]
    pub struct SMPTETime {
        pub m_subframes: i16,
        pub m_subframe_divisor: i16,
        pub m_counter: u32,
        pub m_type: u32,
        pub m_flags: u32,
        pub m_hours: i16,
        pub m_minutes: i16,
        pub m_seconds: i16,
        pub m_frames: i16,
    }

    #[repr(C)]
    pub struct AudioTimeStamp {
        pub m_sample_time: f64,
        pub m_host_time: u64,
        pub m_rate_scalar: f64,
        pub m_word_clock_time: u64,
        pub m_smpte_time: SMPTETime,
        pub m_flags: u32,
        pub m_reserved: u32,
    }

    #[repr(C)]
    pub struct AudioBuffer {
        pub m_number_channels: u32,
        pub m_data_byte_size: u32,
        pub m_data: *mut c_void,
    }

    #[repr(C)]
    pub struct AudioBufferList {
        pub m_number_buffers: u32,
        pub m_buffers: [AudioBuffer; 1],
    }

    pub type AURenderCallback = unsafe extern "C" fn(
        in_ref_con: *mut c_void,
        io_action_flags: *mut u32,
        in_time_stamp: *const AudioTimeStamp,
        in_bus_number: u32,
        in_number_frames: u32,
        io_data: *mut AudioBufferList,
    ) -> i32;

    #[repr(C)]
    pub struct AURenderCallbackStruct {
        pub input_proc: AURenderCallback,
        pub input_proc_ref_con: *mut c_void,
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        pub fn AudioComponentFindNext(
            in_component: *mut c_void,
            in_desc: *const AudioComponentDescription,
        ) -> *mut c_void;
        pub fn AudioComponentInstanceNew(
            in_component: *mut c_void,
            out_instance: *mut *mut c_void,
        ) -> i32;
        pub fn AudioComponentInstanceDispose(in_instance: *mut c_void) -> i32;
        pub fn AudioUnitSetProperty(
            in_unit: *mut c_void,
            in_id: u32,
            in_scope: u32,
            in_element: u32,
            in_data: *const c_void,
            in_data_size: u32,
        ) -> i32;
        pub fn AudioUnitGetProperty(
            in_unit: *mut c_void,
            in_id: u32,
            in_scope: u32,
            in_element: u32,
            out_data: *mut c_void,
            io_data_size: *mut u32,
        ) -> i32;
        pub fn AudioUnitInitialize(in_unit: *mut c_void) -> i32;
        pub fn AudioUnitUninitialize(in_unit: *mut c_void) -> i32;
        pub fn AudioOutputUnitStart(ci: *mut c_void) -> i32;
        pub fn AudioOutputUnitStop(ci: *mut c_void) -> i32;
    }
}

struct RenderCallbackContext {
    queue: Arc<RetainingQueue>,
    renderer: AudioRenderer,
    timebase: MachTimebase,
    output_latency_us: i64,
    callback_count: Arc<AtomicUsize>,
    rendered_frames_total: Arc<AtomicUsize>,
}

/// Mac 実機の CoreAudio DefaultOutput AudioUnit を起動し、
/// ハードウェア出力時刻（`AudioTimeStamp.mHostTime + outputLatency`）で `AudioRenderer` を駆動する。
pub struct MacCoreAudioOutput {
    unit: *mut c_void,
    ctx_ptr: *mut RenderCallbackContext,
    output_latency_us: i64,
    callback_count: Arc<AtomicUsize>,
    rendered_frames_total: Arc<AtomicUsize>,
}

unsafe impl Send for MacCoreAudioOutput {}

#[cfg(target_os = "macos")]
unsafe extern "C" fn coreaudio_render_proc(
    in_ref_con: *mut c_void,
    _io_action_flags: *mut u32,
    in_time_stamp: *const coreaudio_ffi::AudioTimeStamp,
    _in_bus_number: u32,
    in_number_frames: u32,
    io_data: *mut coreaudio_ffi::AudioBufferList,
) -> i32 {
    if in_ref_con.is_null() || io_data.is_null() {
        return 0;
    }
    let ctx = unsafe { &mut *(in_ref_con as *mut RenderCallbackContext) };
    let host_ticks = if !in_time_stamp.is_null()
        && (unsafe { (*in_time_stamp).m_flags } & coreaudio_ffi::AUDIO_TIMESTAMP_HOST_TIME_VALID)
            != 0
    {
        unsafe { (*in_time_stamp).m_host_time }
    } else {
        unsafe { mach_absolute_time() }
    };

    let m_host_time_us = ctx.timebase.ticks_to_micros(host_ticks);
    let buffer_list = unsafe { &mut *io_data };
    if buffer_list.m_number_buffers >= 1 {
        let buf = &mut buffer_list.m_buffers[0];
        let total_samples = (in_number_frames as usize) * (DEFAULT_CHANNELS as usize);
        if !buf.m_data.is_null()
            && (buf.m_data_byte_size as usize) >= total_samples * std::mem::size_of::<f32>()
        {
            let out_slice =
                unsafe { std::slice::from_raw_parts_mut(buf.m_data as *mut f32, total_samples) };
            let frames = ctx.renderer.render_callback(
                &ctx.queue,
                m_host_time_us,
                ctx.output_latency_us,
                out_slice,
            );
            ctx.rendered_frames_total
                .fetch_add(frames, Ordering::Relaxed);
        }
    }
    ctx.callback_count.fetch_add(1, Ordering::Release);
    0
}

impl MacCoreAudioOutput {
    #[cfg(target_os = "macos")]
    pub fn start(queue: Arc<RetainingQueue>, renderer: AudioRenderer) -> Result<Self> {
        use coreaudio_ffi::*;

        let desc = AudioComponentDescription {
            component_type: AUDIO_UNIT_TYPE_OUTPUT,
            component_sub_type: AUDIO_UNIT_SUBTYPE_DEFAULT_OUTPUT,
            component_manufacturer: AUDIO_UNIT_MANUFACTURER_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };

        let component = unsafe { AudioComponentFindNext(std::ptr::null_mut(), &desc) };
        if component.is_null() {
            bail!("CoreAudio DefaultOutput component not found");
        }

        let mut unit: *mut c_void = std::ptr::null_mut();
        let status = unsafe { AudioComponentInstanceNew(component, &mut unit) };
        if status != 0 || unit.is_null() {
            bail!("AudioComponentInstanceNew failed with OSStatus {status}");
        }

        let stream_format = AudioStreamBasicDescription {
            m_sample_rate: DEFAULT_SAMPLE_RATE as f64,
            m_format_id: AUDIO_FORMAT_LINEAR_PCM,
            m_format_flags: AUDIO_FORMAT_FLAG_IS_FLOAT | AUDIO_FORMAT_FLAG_IS_PACKED,
            m_bytes_per_packet: 8,
            m_frames_per_packet: 1,
            m_bytes_per_frame: 8,
            m_channels_per_frame: DEFAULT_CHANNELS as u32,
            m_bits_per_channel: 32,
            m_reserved: 0,
        };

        let status = unsafe {
            AudioUnitSetProperty(
                unit,
                AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                AUDIO_UNIT_SCOPE_INPUT,
                0,
                &stream_format as *const _ as *const c_void,
                std::mem::size_of::<AudioStreamBasicDescription>() as u32,
            )
        };
        if status != 0 {
            unsafe {
                AudioComponentInstanceDispose(unit);
            }
            bail!("AudioUnitSetProperty(StreamFormat) failed with OSStatus {status}");
        }

        // Query AudioUnit latency in seconds (fallback to 10ms if property is 0)
        let mut latency_sec: f64 = 0.0;
        let mut latency_size = std::mem::size_of::<f64>() as u32;
        let _ = unsafe {
            AudioUnitGetProperty(
                unit,
                AUDIO_UNIT_PROPERTY_LATENCY,
                AUDIO_UNIT_SCOPE_GLOBAL,
                0,
                &mut latency_sec as *mut _ as *mut c_void,
                &mut latency_size,
            )
        };
        let output_latency_us = if latency_sec > 0.0 {
            (latency_sec * 1_000_000.0).round() as i64
        } else {
            10_000
        };

        let callback_count = Arc::new(AtomicUsize::new(0));
        let rendered_frames_total = Arc::new(AtomicUsize::new(0));
        let ctx_box = Box::new(RenderCallbackContext {
            queue,
            renderer,
            timebase: MachTimebase::system(),
            output_latency_us,
            callback_count: callback_count.clone(),
            rendered_frames_total: rendered_frames_total.clone(),
        });
        let ctx_ptr = Box::into_raw(ctx_box);

        let cb_struct = AURenderCallbackStruct {
            input_proc: coreaudio_render_proc,
            input_proc_ref_con: ctx_ptr as *mut c_void,
        };

        let status = unsafe {
            AudioUnitSetProperty(
                unit,
                AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK,
                AUDIO_UNIT_SCOPE_INPUT,
                0,
                &cb_struct as *const _ as *const c_void,
                std::mem::size_of::<AURenderCallbackStruct>() as u32,
            )
        };
        if status != 0 {
            unsafe {
                let _ = Box::from_raw(ctx_ptr);
                AudioComponentInstanceDispose(unit);
            }
            bail!("AudioUnitSetProperty(SetRenderCallback) failed with OSStatus {status}");
        }

        let status = unsafe { AudioUnitInitialize(unit) };
        if status != 0 {
            unsafe {
                let _ = Box::from_raw(ctx_ptr);
                AudioComponentInstanceDispose(unit);
            }
            bail!("AudioUnitInitialize failed with OSStatus {status}");
        }

        let status = unsafe { AudioOutputUnitStart(unit) };
        if status != 0 {
            unsafe {
                AudioUnitUninitialize(unit);
                let _ = Box::from_raw(ctx_ptr);
                AudioComponentInstanceDispose(unit);
            }
            bail!("AudioOutputUnitStart failed with OSStatus {status}");
        }

        Ok(Self {
            unit,
            ctx_ptr,
            output_latency_us,
            callback_count,
            rendered_frames_total,
        })
    }

    #[cfg(not(target_os = "macos"))]
    pub fn start(_queue: Arc<RetainingQueue>, _renderer: AudioRenderer) -> Result<Self> {
        bail!("MacCoreAudioOutput is only supported on macOS")
    }

    pub fn output_latency_us(&self) -> i64 {
        self.output_latency_us
    }

    pub fn callback_count(&self) -> usize {
        self.callback_count.load(Ordering::Acquire)
    }

    pub fn rendered_frames_total(&self) -> usize {
        self.rendered_frames_total.load(Ordering::Relaxed)
    }

    pub fn stop(self) {
        drop(self);
    }
}

impl Drop for MacCoreAudioOutput {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            if !self.unit.is_null() {
                coreaudio_ffi::AudioOutputUnitStop(self.unit);
                coreaudio_ffi::AudioUnitUninitialize(self.unit);
                coreaudio_ffi::AudioComponentInstanceDispose(self.unit);
                self.unit = std::ptr::null_mut();
            }
            if !self.ctx_ptr.is_null() {
                let _ = Box::from_raw(self.ctx_ptr);
                self.ctx_ptr = std::ptr::null_mut();
            }
        }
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

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_coreaudio_output_unit_starts_and_fires_real_host_time_callbacks() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicI64, Ordering};
        use std::time::Duration;
        use crate::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE};
        use crate::timeline::{Beats, GhostXForm};

        let tb = MachTimebase::system();
        let now_us = tb.now_micros();
        assert!(now_us > 0);

        let queue = Arc::new(RetainingQueue::new(64));
        // Push 10 chunks (100ms) of low-amplitude 24/48 test tone starting at now_us
        for seq in 0..10_u64 {
            let begin_us = now_us + (seq as i64) * 10_000;
            let samples = vec![50_000_i32; 480 * 2];
            let chunk = AudioChunk::from_s24_frames(
                seq,
                TimeUs(begin_us),
                Beats(seq as i64 * 20_000),
                DEFAULT_SAMPLE_RATE,
                DEFAULT_CHANNELS,
                &samples,
            );
            assert!(queue.push_chunk(chunk));
        }

        let playhead = Arc::new(AtomicI64::new(0));
        let renderer = AudioRenderer::new(
            GhostXForm::default(),
            20_000,
            DEFAULT_SAMPLE_RATE,
            playhead.clone(),
        );

        let output = MacCoreAudioOutput::start(queue.clone(), renderer)
            .expect("CoreAudio DefaultOutput AudioUnit should initialize and start");
        assert!(output.output_latency_us() >= 0);

        // Wait up to 500ms for real CoreAudio hardware thread to invoke our render callback
        let start = std::time::Instant::now();
        while output.callback_count() < 2 && start.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(10));
        }

        assert!(
            output.callback_count() >= 2,
            "expected real CoreAudio render callbacks to fire, got {}",
            output.callback_count()
        );
        assert!(
            playhead.load(Ordering::Acquire) > 0,
            "expected playhead_time_us to be updated from real AudioTimeStamp.mHostTime"
        );
        output.stop();
    }
}
