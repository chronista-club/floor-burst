//! macOS / visionOS マルチプラットフォーム `.app` バンドル向け C-FFI ブリッジ。
//!
//! - `FbAudioReader`: `AVAudioSourceNode` レンダーブロック専用の単一 Reader（ロックフリー・ゼロ確保）。
//! - `FbSession`: QUIC Live Dive (`BurstViewer`) または App Sandbox 内オフライン完結 `Built-in Club Demo` を駆動。
//!
//! Memory: `mem_1ChjK5XawJnDTwUYUY7sL2`, `mem_1Chjegd5HWXea5vRG2XbaW`

use std::ffi::{CStr, CString, c_char};
use std::net::ToSocketAddrs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::json;

use crate::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, s24_to_f32};
use crate::auth::FieldKey;
use crate::club::{CLUB_BLUEPRINT_SLOT, ClubBlueprint, EvaluatedSceneFrame, evaluate_scene};
use crate::demo_synth::{DemoDiverNaming, demo_divers_at, synthesize_club_frame_s24};
use crate::macos_audio::MachTimebase;
use crate::presence::valid_pose;
use crate::queue::RetainingQueue;
use crate::renderer::AudioRenderer;
use crate::signals::{CUE_SLOT, ENERGY_SLOT, EnergySignal};
use crate::state::{TimedSlotUpdate, TimedSlotValue, TimedStateBuffer};
use crate::timeline::{Beats, GhostXForm, MICROBEATS_PER_BEAT, TimeUs, Timeline};
use crate::transport::{BurstViewer, DEFAULT_AUDIO_QUEUE_CAPACITY};

const MAX_RENDER_FRAMES: usize = 8192;
const BUILTIN_UNDERGROUND_KDL: &str = include_str!("../clubs/underground-floor.kdl");
const BUILTIN_ARENA_KDL: &str = include_str!("../clubs/live-arena.kdl");

pub struct FbAudioReader {
    queue: RetainingQueue,
    renderer: AudioRenderer,
    timebase: MachTimebase,
    scratch_interleaved: Vec<f32>,
}

impl FbAudioReader {
    fn new(queue: RetainingQueue, renderer: AudioRenderer) -> Self {
        Self {
            queue,
            renderer,
            timebase: MachTimebase::system(),
            scratch_interleaved: vec![0.0_f32; MAX_RENDER_FRAMES * 2],
        }
    }
}

type SelfPoseOverride = Option<([f64; 3], f64)>;

struct DemoSession {
    timeline: Timeline,
    fallback_club: ClubBlueprint,
    arena_club: ClubBlueprint,
    preset_mode: Arc<AtomicU8>,
    playhead_time_us: Arc<AtomicI64>,
    latency_offset_us: i64,
    state_buffer: Arc<Mutex<TimedStateBuffer>>,
    self_pose: Arc<Mutex<SelfPoseOverride>>,
    follow_self: bool,
    stop: Arc<AtomicBool>,
    producer: Option<JoinHandle<()>>,
}

impl Drop for DemoSession {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.producer.take() {
            let _ = handle.join();
        }
    }
}

struct LiveSession {
    rt: tokio::runtime::Runtime,
    viewer: BurstViewer,
    fallback_club: ClubBlueprint,
    latency_offset_us: i64,
}

enum SessionKind {
    Demo(Box<DemoSession>),
    Live(Box<LiveSession>),
}

pub struct FbSession {
    kind: SessionKind,
    audio_reader: Option<FbAudioReader>,
    resources_dir: Option<PathBuf>,
}

fn to_cstring_ptr(s: String) -> *mut c_char {
    CString::new(s.replace('\0', ""))
        .ok()
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

fn write_error(error_out: *mut *mut c_char, msg: impl Into<String>) {
    if !error_out.is_null() {
        unsafe {
            *error_out = to_cstring_ptr(msg.into());
        }
    }
}

fn cstr_opt(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let s = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn path_opt(ptr: *const c_char) -> Option<PathBuf> {
    cstr_opt(ptr).map(PathBuf::from)
}

fn is_readable_file(path: &Path) -> bool {
    std::fs::File::open(path).is_ok()
}

fn resolve_single_resource_in_dirs(raw: &str, search_dirs: &[&Path]) -> String {
    let p = Path::new(raw);
    if p.is_absolute() && is_readable_file(p) {
        return raw.to_string();
    }
    for base in search_dirs {
        let direct = base.join(p);
        if is_readable_file(&direct) {
            return direct.to_string_lossy().into_owned();
        }
        if let Some(name) = p.file_name() {
            for candidate in [
                base.join(name),
                base.join("Assets").join(name),
                base.join("Shaders").join(name),
                base.join("assets").join(name),
                base.join("shaders").join(name),
            ] {
                if is_readable_file(&candidate) {
                    return candidate.to_string_lossy().into_owned();
                }
            }
        }
    }
    raw.to_string()
}

fn resolve_club_paths_in_dirs(club: &mut ClubBlueprint, search_dirs: &[&Path]) {
    for ent in &mut club.entities {
        if let Some(asset) = &ent.model.asset {
            ent.model.asset = Some(resolve_single_resource_in_dirs(asset, search_dirs));
        }
        if let Some(metal) = &ent.shader.metal_path {
            ent.shader.metal_path = Some(resolve_single_resource_in_dirs(metal, search_dirs));
        }
    }
}

pub fn resolve_club_bundle_paths(club: &mut ClubBlueprint, resources_dir: Option<&Path>) {
    let dirs: Vec<&Path> = resources_dir.into_iter().collect();
    resolve_club_paths_in_dirs(club, &dirs);
}

fn resolve_frame_bundle_paths(frame: &mut EvaluatedSceneFrame, resources_dir: Option<&Path>) {
    let dirs: Vec<&Path> = resources_dir.into_iter().collect();
    for ent in &mut frame.entities {
        if let Some(asset) = &ent.asset {
            ent.asset = Some(resolve_single_resource_in_dirs(asset, &dirs));
        }
        if let Some(metal) = &ent.metal_path {
            ent.metal_path = Some(resolve_single_resource_in_dirs(metal, &dirs));
        }
    }
}

fn load_fallback_club(
    custom_club_path: Option<&Path>,
    resources_dir: Option<&Path>,
) -> Result<ClubBlueprint, String> {
    if let Some(custom) = custom_club_path {
        let kdl = std::fs::read_to_string(custom)
            .map_err(|e| format!("failed to read club {}: {e}", custom.display()))?;
        let mut bp =
            ClubBlueprint::parse_kdl(&kdl).map_err(|e| format!("invalid club KDL: {e}"))?;
        let mut dirs: Vec<&Path> = Vec::new();
        if let Some(parent) = custom.parent() {
            dirs.push(parent);
        }
        if let Some(res) = resources_dir {
            dirs.push(res);
        }
        resolve_club_paths_in_dirs(&mut bp, &dirs);
        return Ok(bp);
    }
    if let Some(base) = resources_dir {
        for rel in [
            "clubs/underground-floor.kdl",
            "Clubs/underground-floor.kdl",
            "underground-floor.kdl",
        ] {
            let p = base.join(rel);
            if let Ok(kdl) = std::fs::read_to_string(&p)
                && let Ok(mut bp) = ClubBlueprint::parse_kdl(&kdl)
            {
                resolve_club_bundle_paths(&mut bp, Some(base));
                return Ok(bp);
            }
        }
    }
    let mut bp = ClubBlueprint::parse_kdl(BUILTIN_UNDERGROUND_KDL)
        .map_err(|e| format!("built-in club parse error: {e}"))?;
    resolve_club_bundle_paths(&mut bp, resources_dir);
    Ok(bp)
}

#[unsafe(no_mangle)]
pub extern "C" fn fb_avatar_mesh_json() -> *mut c_char {
    std::panic::catch_unwind(|| {
        let mesh = crate::avatar::rounded_tetrahedron();
        serde_json::to_string(&mesh)
            .ok()
            .map_or(std::ptr::null_mut(), to_cstring_ptr)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `ptr` must be null or a pointer previously returned by an `fb_*` string-returning function.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_string_free(ptr: *mut c_char) {
    if !ptr.is_null() {
        let _ = unsafe { CString::from_raw(ptr) };
    }
}

/// Evaluates a single socket-free, audio-free preview frame for the standalone Lobby background.
/// `preset_mode`: `0` / `1` = `mako-underground`, `2` = `starlight-arena`.
///
/// # Safety
/// `resources_dir_utf8` may be null or a valid NUL-terminated UTF-8 path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_preview_club_frame_json(
    resources_dir_utf8: *const c_char,
    preset_mode: u32,
) -> *mut c_char {
    std::panic::catch_unwind(|| {
        let resources_dir = path_opt(resources_dir_utf8);
        let kdl = if preset_mode == 2 {
            BUILTIN_ARENA_KDL
        } else {
            BUILTIN_UNDERGROUND_KDL
        };
        let Ok(mut club) = ClubBlueprint::parse_kdl(kdl) else {
            return std::ptr::null_mut();
        };
        resolve_club_bundle_paths(&mut club, resources_dir.as_deref());
        let timeline = Timeline::with_bpm(128.0, TimeUs(0));
        let mut state_buf = TimedStateBuffer::new();
        for (rev, (slot, val)) in [
            (
                "stage",
                json!({ "beat": 1, "color": "#00b4d8", "intensity": 2.0, "rot_y": 18.0, "pulse": 0.65 }),
            ),
            (
                "laser",
                json!({ "color": "#00f5d4", "intensity": 2.1, "pulse": 0.6 }),
            ),
            ("floor", json!({ "color": "#13293d", "intensity": 1.3 })),
            ("camera", json!({ "rig": "wide" })),
        ]
        .into_iter()
        .enumerate()
        {
            state_buf.schedule_update(TimedSlotUpdate {
                slot: slot.to_string(),
                entry: TimedSlotValue {
                    rev: (rev + 1) as u64,
                    at_time_us: TimeUs(0),
                    at_beats: Beats(0),
                    value: val,
                },
            });
        }
        let slots = state_buf.advance_to(TimeUs(0)).clone();
        let mut frame = evaluate_scene(&club, &timeline, TimeUs(0), &slots);
        frame.divers = demo_divers_at(0.5, None, DemoDiverNaming::BuiltInApp);
        resolve_frame_bundle_paths(&mut frame, resources_dir.as_deref());
        serde_json::to_string(&frame)
            .ok()
            .map_or(std::ptr::null_mut(), to_cstring_ptr)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// # Safety
/// `resources_dir_utf8` may be null or a valid NUL-terminated UTF-8 path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_start_demo(
    resources_dir_utf8: *const c_char,
    follow_self: bool,
) -> *mut FbSession {
    std::panic::catch_unwind(|| {
        let resources_dir = path_opt(resources_dir_utf8);
        let Ok(fallback_club) = load_fallback_club(None, resources_dir.as_deref()) else {
            return std::ptr::null_mut();
        };
        let Ok(mut arena_club) = ClubBlueprint::parse_kdl(BUILTIN_ARENA_KDL) else {
            return std::ptr::null_mut();
        };
        resolve_club_bundle_paths(&mut arena_club, resources_dir.as_deref());
        let preset_mode = Arc::new(AtomicU8::new(0));
        let preset_bg = preset_mode.clone();

        let tb = MachTimebase::system();
        let now_us = tb.now_micros();
        let origin_us = if now_us > 0 { now_us + 50_000 } else { 100_000 };
        let timeline = Timeline::with_bpm(128.0, TimeUs(origin_us));
        let micros_per_beat = timeline.tempo.expect("demo BPM").micros_per_beat;
        let latency_offset_us = 35_000_i64;
        let playhead_time_us = Arc::new(AtomicI64::new(origin_us));
        let state_buffer = Arc::new(Mutex::new(TimedStateBuffer::new()));

        let queue = RetainingQueue::new(DEFAULT_AUDIO_QUEUE_CAPACITY);
        let writer = queue.writer();
        let renderer = AudioRenderer::new(
            GhostXForm::default(),
            latency_offset_us,
            DEFAULT_SAMPLE_RATE,
            playhead_time_us.clone(),
        );
        let audio_reader = FbAudioReader::new(queue, renderer);

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let state_bg = state_buffer.clone();
        let playhead_bg = playhead_time_us.clone();

        let producer = std::thread::spawn(move || {
            let tb = MachTimebase::system();
            let mut seq = 0_u64;
            let mut next_beat = 0_i64;
            let mut rev = 1_u64;
            let beat_cues = [
                ("#00b4d8", "#00f5d4", "#0d1b2a", "wide", 1.8, 0.0),
                ("#3a86ff", "#72efdd", "#13293d", "orbit", 2.4, 25.0),
                ("#ffd166", "#ff4d8d", "#2b1954", "drop-closeup", 4.2, 60.0),
                ("#ffffff", "#00f5d4", "#1b263b", "orbit", 3.0, 90.0),
            ];

            while !stop_bg.load(Ordering::Acquire) {
                let chunk_begin_us = origin_us.saturating_add((seq as i64).saturating_mul(10_000));
                let reference_now = {
                    let hw = tb.now_micros();
                    if hw > 0 {
                        hw
                    } else {
                        playhead_bg.load(Ordering::Acquire)
                    }
                };
                if chunk_begin_us - reference_now > 300_000 {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }

                // Schedule beat-aligned club swaps & cues ahead of audio horizon
                while timeline
                    .from_beats(Beats(next_beat * MICROBEATS_PER_BEAT))
                    .0
                    <= chunk_begin_us + 20_000
                {
                    let beat_time = timeline.from_beats(Beats(next_beat * MICROBEATS_PER_BEAT));
                    let (stage_col, laser_col, floor_col, cam_rig, inten, rot_y) =
                        beat_cues[(next_beat as usize) % beat_cues.len()];
                    if let Ok(mut guard) = state_bg.lock() {
                        if next_beat % 8 == 0 {
                            let arena = (next_beat / 8) % 2 == 1;
                            let kdl = if arena {
                                BUILTIN_ARENA_KDL
                            } else {
                                BUILTIN_UNDERGROUND_KDL
                            };
                            guard.schedule_update(TimedSlotUpdate {
                                slot: CLUB_BLUEPRINT_SLOT.to_string(),
                                entry: TimedSlotValue {
                                    rev,
                                    at_time_us: beat_time,
                                    at_beats: Beats(next_beat * MICROBEATS_PER_BEAT),
                                    value: json!(kdl),
                                },
                            });
                            rev += 1;
                            guard.schedule_update(TimedSlotUpdate {
                                slot: CUE_SLOT.to_string(),
                                entry: TimedSlotValue {
                                    rev,
                                    at_time_us: beat_time,
                                    at_beats: Beats(next_beat * MICROBEATS_PER_BEAT),
                                    value: if arena {
                                        json!({ "kind": "drop", "label": "Arena Drop" })
                                    } else {
                                        json!({ "kind": "downbeat", "label": "Underground" })
                                    },
                                },
                            });
                            rev += 1;
                        }
                        for (slot, val) in [
                            (
                                "stage",
                                json!({
                                    "beat": next_beat + 1,
                                    "color": stage_col,
                                    "intensity": inten,
                                    "rot_y": rot_y + (next_beat as f64) * 15.0,
                                    "pulse": 1.0,
                                }),
                            ),
                            (
                                "laser",
                                json!({
                                    "color": laser_col,
                                    "intensity": inten * 1.1,
                                    "pulse": 0.8,
                                }),
                            ),
                            (
                                "floor",
                                json!({
                                    "color": floor_col,
                                    "intensity": inten * 0.7,
                                }),
                            ),
                            ("camera", json!({ "rig": cam_rig })),
                        ] {
                            guard.schedule_update(TimedSlotUpdate {
                                slot: slot.to_string(),
                                entry: TimedSlotValue {
                                    rev,
                                    at_time_us: beat_time,
                                    at_beats: Beats(next_beat * MICROBEATS_PER_BEAT),
                                    value: val,
                                },
                            });
                            rev += 1;
                        }
                    }
                    next_beat += 1;
                }

                let mut pcm_s24 = Vec::with_capacity(480 * 2);
                let mut sq_sum = 0.0_f64;
                let mut peak = 0.0_f64;
                for f in 0..480_i64 {
                    let sample_time_us =
                        chunk_begin_us + (f * 1_000_000) / (DEFAULT_SAMPLE_RATE as i64);
                    let beats = timeline.to_beats(TimeUs(sample_time_us));
                    let beat_pos = ((beats.0 as f64) / (MICROBEATS_PER_BEAT as f64)).max(0.0);
                    let beat_idx = beat_pos.floor() as u32;
                    let time_in_beat_sec =
                        (beat_pos.fract() * (micros_per_beat as f64)) / 1_000_000.0;
                    let arena_section = match preset_bg.load(Ordering::Acquire) {
                        1 => false,
                        2 => true,
                        _ => (beat_idx / 8) % 2 == 1,
                    };
                    let (l, r) = synthesize_club_frame_s24(
                        beat_pos,
                        time_in_beat_sec,
                        beat_idx,
                        arena_section,
                        1.0,
                    );
                    for s in [l, r] {
                        let v = f64::from(s24_to_f32(s).abs());
                        sq_sum += v * v;
                        peak = peak.max(v);
                    }
                    pcm_s24.push(l);
                    pcm_s24.push(r);
                }

                if seq.is_multiple_of(10)
                    && let Ok(mut guard) = state_bg.lock()
                {
                    let rms = (sq_sum / 960.0).sqrt();
                    let sig = EnergySignal {
                        rms,
                        peak,
                        selected_track: 1,
                        active_tracks: Vec::new(),
                    };
                    if let Ok(val) = serde_json::to_value(sig) {
                        guard.schedule_update(TimedSlotUpdate {
                            slot: ENERGY_SLOT.to_string(),
                            entry: TimedSlotValue {
                                rev,
                                at_time_us: TimeUs(chunk_begin_us),
                                at_beats: timeline.to_beats(TimeUs(chunk_begin_us)),
                                value: val,
                            },
                        });
                        rev += 1;
                    }
                }

                let chunk = AudioChunk::from_s24_frames(
                    seq,
                    TimeUs(chunk_begin_us),
                    timeline.to_beats(TimeUs(chunk_begin_us)),
                    DEFAULT_SAMPLE_RATE,
                    DEFAULT_CHANNELS,
                    &pcm_s24,
                );
                let mut pending = Some(chunk);
                while let Some(c) = pending.take() {
                    if stop_bg.load(Ordering::Acquire) {
                        return;
                    }
                    if !writer.push_chunk(c.clone()) {
                        pending = Some(c);
                        std::thread::sleep(Duration::from_millis(6));
                    }
                }
                seq += 1;
            }
        });

        let demo = DemoSession {
            timeline,
            fallback_club,
            arena_club,
            preset_mode,
            playhead_time_us,
            latency_offset_us,
            state_buffer,
            self_pose: Arc::new(Mutex::new(None)),
            follow_self,
            stop,
            producer: Some(producer),
        };
        Box::into_raw(Box::new(FbSession {
            kind: SessionKind::Demo(Box::new(demo)),
            audio_reader: Some(audio_reader),
            resources_dir,
        }))
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Validates and normalizes a Field address (`~<name>` / `@<owner>~<name>`, fullwidth tildes -> ASCII `~`).
/// Returns a newly allocated canonical UTF-8 string on success, or null (writing `error_out`) on failure.
///
/// # Safety
/// `raw_utf8` may be null or a valid NUL-terminated UTF-8 string; `error_out` may be null or writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_normalize_field_key(
    raw_utf8: *const c_char,
    error_out: *mut *mut c_char,
) -> *mut c_char {
    std::panic::catch_unwind(|| {
        let Some(raw) = cstr_opt(raw_utf8) else {
            write_error(error_out, "Field address is empty");
            return std::ptr::null_mut();
        };
        match FieldKey::parse(&raw) {
            Ok(key) => to_cstring_ptr(key.canonical()),
            Err(err) => {
                write_error(error_out, err.to_string());
                std::ptr::null_mut()
            }
        }
    })
    .unwrap_or_else(|_| {
        write_error(error_out, "Unexpected internal error validating field key");
        std::ptr::null_mut()
    })
}

/// # Safety
/// Pointer arguments must be null or valid NUL-terminated UTF-8 strings; `error_out` may be null or valid writable pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_connect_live(
    server_addr_utf8: *const c_char,
    display_name_utf8: *const c_char,
    resources_dir_utf8: *const c_char,
    custom_club_path_utf8: *const c_char,
    latency_ms: u64,
    error_out: *mut *mut c_char,
) -> *mut FbSession {
    unsafe {
        fb_session_connect_live_auth(
            server_addr_utf8,
            std::ptr::null(),
            std::ptr::null(),
            display_name_utf8,
            resources_dir_utf8,
            custom_club_path_utf8,
            latency_ms,
            error_out,
        )
    }
}

/// Connects to a Live Field Server with optional target `field` (`~<name>` / `@<owner>~<name>`)
/// and Chronista Hub EdDSA `join_token`.
///
/// # Safety
/// Pointer arguments must be null or valid NUL-terminated UTF-8 strings; `error_out` may be null or valid writable pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_connect_live_auth(
    server_addr_utf8: *const c_char,
    field_utf8: *const c_char,
    join_token_utf8: *const c_char,
    display_name_utf8: *const c_char,
    resources_dir_utf8: *const c_char,
    custom_club_path_utf8: *const c_char,
    latency_ms: u64,
    error_out: *mut *mut c_char,
) -> *mut FbSession {
    std::panic::catch_unwind(|| {
        let Some(raw_addr) = cstr_opt(server_addr_utf8) else {
            write_error(error_out, "Server address is empty");
            return std::ptr::null_mut();
        };
        let sock_addr = match raw_addr.to_socket_addrs().ok().and_then(|mut it| it.next()) {
            Some(a) => a,
            None => {
                write_error(error_out, format!("Invalid server address: {raw_addr}"));
                return std::ptr::null_mut();
            }
        };

        let parsed_field = match cstr_opt(field_utf8) {
            Some(raw_field) => match FieldKey::parse(&raw_field) {
                Ok(key) => Some(key),
                Err(err) => {
                    write_error(error_out, err.to_string());
                    return std::ptr::null_mut();
                }
            },
            None => None,
        };
        let join_token = cstr_opt(join_token_utf8);
        let display_name = cstr_opt(display_name_utf8);
        let resources_dir = path_opt(resources_dir_utf8);
        let custom_club_path = path_opt(custom_club_path_utf8);
        let fallback_club =
            match load_fallback_club(custom_club_path.as_deref(), resources_dir.as_deref()) {
                Ok(c) => c,
                Err(e) => {
                    write_error(error_out, e);
                    return std::ptr::null_mut();
                }
            };

        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                write_error(error_out, format!("Failed to start runtime: {e}"));
                return std::ptr::null_mut();
            }
        };

        let latency_offset_us = (latency_ms.min(1_000) as i64) * 1_000;
        let join_res = rt.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(5),
                BurstViewer::join_with_auth(
                    sock_addr,
                    latency_offset_us,
                    display_name,
                    parsed_field.as_ref(),
                    join_token,
                ),
            )
            .await
        });

        let mut viewer = match join_res {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                write_error(error_out, format!("Could not join {sock_addr}: {e}"));
                return std::ptr::null_mut();
            }
            Err(_) => {
                write_error(error_out, format!("Connection to {sock_addr} timed out"));
                return std::ptr::null_mut();
            }
        };

        let audio_reader = viewer
            .take_realtime_audio_reader()
            .map(|(q, r)| FbAudioReader::new(q, r));

        Box::into_raw(Box::new(FbSession {
            kind: SessionKind::Live(Box::new(LiveSession {
                rt,
                viewer,
                fallback_club,
                latency_offset_us,
            })),
            audio_reader,
            resources_dir,
        }))
    })
    .unwrap_or_else(|_| {
        write_error(error_out, "Unexpected internal error during connect");
        std::ptr::null_mut()
    })
}

/// # Safety
/// `session` must be null or a valid pointer returned by `fb_session_start_demo` / `fb_session_connect_live`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_take_audio_reader(
    session: *mut FbSession,
) -> *mut FbAudioReader {
    if session.is_null() {
        return std::ptr::null_mut();
    }
    let s = unsafe { &mut *session };
    s.audio_reader
        .take()
        .map_or(std::ptr::null_mut(), |r| Box::into_raw(Box::new(r)))
}

/// Restores ownership of `reader` back to `session` when audio hardware startup fails,
/// so `fb_session_advance_muted_clock` continues draining the lock-free `RetainingQueue`.
///
/// # Safety
/// `session` must be null or a valid `FbSession` pointer; `reader` must be null or a pointer
/// returned by `fb_session_take_audio_reader` that is no longer referenced by any RT thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_restore_audio_reader(
    session: *mut FbSession,
    reader: *mut FbAudioReader,
) {
    if reader.is_null() {
        return;
    }
    let owned = unsafe { *Box::from_raw(reader) };
    if !session.is_null() {
        let s = unsafe { &mut *session };
        s.audio_reader = Some(owned);
    }
}

unsafe fn zero_f32_range(ptr: *mut f32, start: usize, end: usize) {
    if !ptr.is_null() && end > start {
        unsafe {
            std::slice::from_raw_parts_mut(ptr.add(start), end - start).fill(0.0);
        }
    }
}

/// Real-time lock-free render entry point for `AVAudioSourceNode`.
///
/// # Safety
/// `reader` may be null or valid, and `out_left` / `out_right` must be null or writable for `frame_count` `f32` elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_audio_reader_render_planar_f32(
    reader: *mut FbAudioReader,
    host_ticks: u64,
    output_latency_us: i64,
    out_left: *mut f32,
    out_right: *mut f32,
    frame_count: u32,
) -> u32 {
    let total = frame_count as usize;
    if total == 0 {
        return 0;
    }
    if reader.is_null() {
        unsafe {
            zero_f32_range(out_left, 0, total);
            zero_f32_range(out_right, 0, total);
        }
        return 0;
    }
    let r = unsafe { &mut *reader };
    let frames = total.min(MAX_RENDER_FRAMES);
    let m_host_time_us = if host_ticks == 0 {
        r.timebase.now_micros()
    } else {
        r.timebase.ticks_to_micros(host_ticks)
    };
    let scratch = &mut r.scratch_interleaved[..frames * 2];
    let rendered =
        r.renderer
            .render_callback(&mut r.queue, m_host_time_us, output_latency_us, scratch);
    if !out_left.is_null() && !out_right.is_null() {
        for i in 0..frames {
            unsafe {
                *out_left.add(i) = scratch[i * 2];
                *out_right.add(i) = scratch[i * 2 + 1];
            }
        }
        unsafe {
            zero_f32_range(out_left, frames, total);
            zero_f32_range(out_right, frames, total);
        }
    } else if !out_left.is_null() {
        for i in 0..frames {
            unsafe {
                *out_left.add(i) = 0.5 * (scratch[i * 2] + scratch[i * 2 + 1]);
            }
        }
        unsafe {
            zero_f32_range(out_left, frames, total);
        }
    } else if !out_right.is_null() {
        for i in 0..frames {
            unsafe {
                *out_right.add(i) = 0.5 * (scratch[i * 2] + scratch[i * 2 + 1]);
            }
        }
        unsafe {
            zero_f32_range(out_right, frames, total);
        }
    }
    rendered as u32
}

/// # Safety
/// `reader` must be null or a pointer previously returned by `fb_session_take_audio_reader`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_audio_reader_free(reader: *mut FbAudioReader) {
    if !reader.is_null() {
        let _ = unsafe { Box::from_raw(reader) };
    }
}

/// Advance the session's playhead from `MachTimebase::now_micros()` when audio output is muted.
///
/// # Safety
/// `session` must be null or a valid `FbSession` pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_advance_muted_clock(session: *mut FbSession) {
    if session.is_null() {
        return;
    }
    let s = unsafe { &mut *session };
    let now_us = MachTimebase::system().now_micros();
    if let Some(reader) = s.audio_reader.as_mut() {
        let _ = reader
            .renderer
            .render_callback(&mut reader.queue, now_us, 0, &mut []);
    } else {
        match &mut s.kind {
            SessionKind::Demo(demo) => {
                demo.playhead_time_us
                    .store(now_us - demo.latency_offset_us, Ordering::Release);
            }
            SessionKind::Live(live) => {
                live.viewer
                    .set_fallback_playhead(TimeUs(now_us - live.latency_offset_us));
            }
        }
    }
}

/// # Safety
/// `session` must be null or a valid `FbSession` pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_poll_frame_json(session: *mut FbSession) -> *mut c_char {
    if session.is_null() {
        return std::ptr::null_mut();
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let s = unsafe { &mut *session };
        let mut frame = match &s.kind {
            SessionKind::Demo(demo) => {
                let playhead = TimeUs(demo.playhead_time_us.load(Ordering::Acquire));
                let slots = demo
                    .state_buffer
                    .lock()
                    .map(|mut g| g.advance_to(playhead).clone())
                    .unwrap_or_default();
                let preset = demo.preset_mode.load(Ordering::Acquire);
                let dynamic_club = if preset == 0 {
                    slots
                        .get(CLUB_BLUEPRINT_SLOT)
                        .and_then(|e| e.value.as_str())
                        .and_then(|kdl| ClubBlueprint::parse_kdl(kdl).ok())
                } else {
                    None
                };
                let club_ref = match preset {
                    1 => &demo.fallback_club,
                    2 => &demo.arena_club,
                    _ => dynamic_club.as_ref().unwrap_or(&demo.fallback_club),
                };
                let mut f = evaluate_scene(club_ref, &demo.timeline, playhead, &slots);
                if preset != 0 {
                    f.cue = None;
                }
                let override_pose = demo.self_pose.lock().ok().and_then(|g| *g);
                f.divers =
                    demo_divers_at(f.beat.max(0.0), override_pose, DemoDiverNaming::BuiltInApp);
                if demo.follow_self {
                    f.follow_self = Some(true);
                }
                f
            }
            SessionKind::Live(live) => live.viewer.evaluate_current_scene(&live.fallback_club),
        };
        resolve_frame_bundle_paths(&mut frame, s.resources_dir.as_deref());
        serde_json::to_string(&frame)
            .ok()
            .map_or(std::ptr::null_mut(), to_cstring_ptr)
    }))
    .unwrap_or(std::ptr::null_mut())
}

/// Switches the Built-in Club Demo venue preset on the fly (`0` = Auto-Swap, `1` = Underground, `2` = Starlight Arena).
///
/// # Safety
/// `session` must be null or a valid `FbSession` pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_set_demo_club_preset(
    session: *mut FbSession,
    preset_mode: u32,
) {
    if session.is_null() {
        return;
    }
    let s = unsafe { &mut *session };
    if let SessionKind::Demo(demo) = &s.kind {
        let clamped = (preset_mode.min(2)) as u8;
        demo.preset_mode.store(clamped, Ordering::Release);
    }
}

/// # Safety
/// `session` must be null or a valid `FbSession` pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_send_pose(
    session: *mut FbSession,
    x: f32,
    y: f32,
    z: f32,
    yaw_deg: f32,
) {
    if session.is_null() || !valid_pose([x, y, z], yaw_deg) {
        return;
    }
    let s = unsafe { &mut *session };
    match &s.kind {
        SessionKind::Demo(demo) => {
            if let Ok(mut guard) = demo.self_pose.lock() {
                *guard = Some(([f64::from(x), 0.0, f64::from(z)], f64::from(yaw_deg)));
            }
        }
        SessionKind::Live(live) => {
            let _ = live
                .rt
                .block_on(live.viewer.send_pose([x, 0.0, z], yaw_deg));
        }
    }
}

/// # Safety
/// `session` must be null or a pointer previously returned by `fb_session_*`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fb_session_free(session: *mut FbSession) {
    if !session.is_null() {
        let s = unsafe { Box::from_raw(session) };
        if let SessionKind::Live(live) = s.kind {
            let LiveSession { rt, viewer, .. } = *live;
            rt.block_on(viewer.close());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::BurstServer;

    fn take_rust_string(ptr: *mut c_char) -> String {
        assert!(!ptr.is_null(), "expected non-null FFI C string");
        let s = unsafe { CStr::from_ptr(ptr) }.to_str().unwrap().to_owned();
        unsafe { fb_string_free(ptr) };
        s
    }

    // Memory: mem_1Chjegd5HWXea5vRG2XbaW
    #[test]
    fn ffi_avatar_mesh_json_is_valid_watertight_tetrahedron() {
        let json = take_rust_string(fb_avatar_mesh_json());
        let val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(val["vertices"].as_array().unwrap().len(), 258);
        assert_eq!(val["normals"].as_array().unwrap().len(), 258);
        assert_eq!(val["indices"].as_array().unwrap().len(), 512 * 3);
    }

    // Memory: mem_1Chjegd5HWXea5vRG2XbaW
    #[test]
    fn ffi_builtin_demo_produces_lockfree_audio_and_resolves_bundled_resources() {
        let repo_root = CString::new(env!("CARGO_MANIFEST_DIR")).unwrap();
        let session = unsafe { fb_session_start_demo(repo_root.as_ptr(), true) };
        assert!(
            !session.is_null(),
            "built-in demo session should start without sockets"
        );

        let reader = unsafe { fb_session_take_audio_reader(session) };
        assert!(
            !reader.is_null(),
            "demo session should provide single-reader audio handle"
        );
        assert!(
            unsafe { fb_session_take_audio_reader(session) }.is_null(),
            "audio reader ownership can only be taken once"
        );

        // Wait briefly for producer thread to enqueue initial chunks, then render planar stereo frames
        std::thread::sleep(Duration::from_millis(60));
        let mut left = vec![0.0_f32; 480];
        let mut right = vec![0.0_f32; 480];
        #[cfg(target_vendor = "apple")]
        let host_ticks = {
            unsafe extern "C" {
                fn mach_absolute_time() -> u64;
            }
            unsafe { mach_absolute_time() + 4_000_000 }
        };
        #[cfg(not(target_vendor = "apple"))]
        let host_ticks = 200_000_000_u64;

        let mut non_zero = false;
        for step in 0..8_u64 {
            let rendered = unsafe {
                fb_audio_reader_render_planar_f32(
                    reader,
                    host_ticks + step * 500_000,
                    10_000,
                    left.as_mut_ptr(),
                    right.as_mut_ptr(),
                    480,
                )
            };
            assert_eq!(rendered, 480);
            if left.iter().chain(right.iter()).any(|&v| v.abs() > 1e-5) {
                non_zero = true;
                break;
            }
        }
        assert!(
            non_zero,
            "built-in demo must synthesize non-silent 24/48 club audio"
        );

        unsafe { fb_session_send_pose(session, 2.5, 0.0, 4.0, -30.0) };
        let frame_json = take_rust_string(unsafe { fb_session_poll_frame_json(session) });
        let frame: EvaluatedSceneFrame = serde_json::from_str(&frame_json).unwrap();
        assert_eq!(frame.divers.len(), 3);
        let own = frame.divers.iter().find(|d| d.is_self).unwrap();
        assert!((own.pos[0] - 2.5).abs() < 1e-4);
        assert!((own.pos[2] - 4.0).abs() < 1e-4);

        let mono = frame
            .entities
            .iter()
            .find(|e| e.id == "dj-monolith" || e.id == "star-crest")
            .unwrap();
        let asset_path = PathBuf::from(mono.asset.as_deref().unwrap());
        assert!(asset_path.is_absolute() && asset_path.exists());
        let shader_path = PathBuf::from(mono.metal_path.as_deref().unwrap());
        assert!(shader_path.is_absolute() && shader_path.exists());

        unsafe { fb_audio_reader_free(reader) };
        unsafe { fb_session_free(session) };
    }

    // Memory: mem_1Chjegd5HWXea5vRG2XbaW
    #[test]
    fn ffi_live_connect_reports_clean_error_and_connects_to_real_server() {
        let bad_addr = CString::new("127.0.0.1:1").unwrap();
        let name = CString::new("mako").unwrap();
        let repo_root = CString::new(env!("CARGO_MANIFEST_DIR")).unwrap();
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        let failed = unsafe {
            fb_session_connect_live(
                bad_addr.as_ptr(),
                name.as_ptr(),
                repo_root.as_ptr(),
                std::ptr::null(),
                40,
                &mut err_ptr,
            )
        };
        assert!(failed.is_null());
        let err_msg = take_rust_string(err_ptr);
        assert!(!err_msg.is_empty());

        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt
            .block_on(BurstServer::start(
                "127.0.0.1:0",
                Timeline::real_time(TimeUs(1_000_000)),
            ))
            .unwrap();
        let live_addr = CString::new(server.local_addr().to_string()).unwrap();
        let mut ok_err: *mut c_char = std::ptr::null_mut();
        let session = unsafe {
            fb_session_connect_live(
                live_addr.as_ptr(),
                name.as_ptr(),
                repo_root.as_ptr(),
                std::ptr::null(),
                40,
                &mut ok_err,
            )
        };
        assert!(ok_err.is_null());
        assert!(!session.is_null());

        unsafe { fb_session_advance_muted_clock(session) };
        let frame_json = take_rust_string(unsafe { fb_session_poll_frame_json(session) });
        let frame: EvaluatedSceneFrame = serde_json::from_str(&frame_json).unwrap();
        assert_eq!(frame.club_name, "mako-underground");
        assert!(
            frame
                .divers
                .iter()
                .any(|d| d.is_self && d.display_name == "mako")
        );

        unsafe { fb_session_free(session) };
        rt.block_on(server.shutdown());
    }

    // Memory: mem_1Chjegd5HWXea5vRG2XbaW
    #[test]
    fn ffi_render_zero_fills_oversized_or_null_buffers_and_restored_reader_drains_muted_clock() {
        let mut left = vec![1.0_f32; MAX_RENDER_FRAMES + 64];
        let mut right = vec![-1.0_f32; MAX_RENDER_FRAMES + 64];

        // Null reader must zero-fill the entire caller buffer
        let rendered_null = unsafe {
            fb_audio_reader_render_planar_f32(
                std::ptr::null_mut(),
                0,
                10_000,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                left.len() as u32,
            )
        };
        assert_eq!(rendered_null, 0);
        assert!(left.iter().all(|&v| v == 0.0));
        assert!(right.iter().all(|&v| v == 0.0));

        let repo_root = CString::new(env!("CARGO_MANIFEST_DIR")).unwrap();
        let session = unsafe { fb_session_start_demo(repo_root.as_ptr(), false) };
        assert!(!session.is_null());
        let reader = unsafe { fb_session_take_audio_reader(session) };
        assert!(!reader.is_null());

        // 1) During preroll, oversized frame_count (> MAX_RENDER_FRAMES) zeroes the entire buffer
        left.fill(42.0);
        right.fill(-42.0);
        let _ = unsafe {
            fb_audio_reader_render_planar_f32(
                reader,
                0,
                10_000,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                left.len() as u32,
            )
        };
        assert!(left.iter().all(|&v| v == 0.0));
        assert!(right.iter().all(|&v| v == 0.0));

        // 2) After preroll (120ms), host_ticks == 0 fallback renders audio AND zeroes tail [MAX_RENDER_FRAMES..]
        std::thread::sleep(Duration::from_millis(120));
        left.fill(42.0);
        right.fill(-42.0);
        let rendered = unsafe {
            fb_audio_reader_render_planar_f32(
                reader,
                0,
                10_000,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
                left.len() as u32,
            )
        };
        assert!(
            rendered > 0,
            "host_ticks == 0 must fall back to MachTimebase::now_micros()"
        );
        assert!(left[MAX_RENDER_FRAMES..].iter().all(|&v| v == 0.0));
        assert!(right[MAX_RENDER_FRAMES..].iter().all(|&v| v == 0.0));

        // Returning the reader on simulated AVAudioEngine.start() failure lets muted clock drain it
        unsafe { fb_session_restore_audio_reader(session, reader) };
        unsafe { fb_session_advance_muted_clock(session) };
        let frame_json = take_rust_string(unsafe { fb_session_poll_frame_json(session) });
        assert!(frame_json.contains("mako-underground") || frame_json.contains("starlight-arena"));

        // Custom KDL in an isolated temp dir falls back to bundled assets/shaders in resources_dir
        let tmp_dir =
            std::env::temp_dir().join(format!("fb_ffi_custom_kdl_{}", std::process::id()));
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let isolated_kdl = tmp_dir.join("custom.kdl");
        std::fs::write(&isolated_kdl, BUILTIN_UNDERGROUND_KDL).unwrap();
        let bp = load_fallback_club(
            Some(&isolated_kdl),
            Some(Path::new(env!("CARGO_MANIFEST_DIR"))),
        )
        .expect("custom KDL should parse and resolve bundled assets");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let mono = bp.entities.iter().find(|e| e.id == "dj-monolith").unwrap();
        assert!(Path::new(mono.model.asset.as_deref().unwrap()).is_absolute());

        unsafe { fb_session_free(session) };
    }

    // Memory: mem_1Chm3iF2iSpTkDCF1KBjW3
    #[test]
    fn ffi_preview_and_demo_club_preset_switch_venues_immediately() {
        let repo_root = CString::new(env!("CARGO_MANIFEST_DIR")).unwrap();
        let preview_ug =
            take_rust_string(unsafe { fb_preview_club_frame_json(repo_root.as_ptr(), 1) });
        let f_ug: EvaluatedSceneFrame = serde_json::from_str(&preview_ug).unwrap();
        assert_eq!(f_ug.club_name, "mako-underground");
        assert_eq!(f_ug.divers.len(), 3);

        let preview_arena =
            take_rust_string(unsafe { fb_preview_club_frame_json(repo_root.as_ptr(), 2) });
        let f_ar: EvaluatedSceneFrame = serde_json::from_str(&preview_arena).unwrap();
        assert_eq!(f_ar.club_name, "starlight-arena");

        let session = unsafe { fb_session_start_demo(repo_root.as_ptr(), false) };
        assert!(!session.is_null());

        unsafe { fb_session_set_demo_club_preset(session, 2) };
        let live_ar: EvaluatedSceneFrame = serde_json::from_str(&take_rust_string(unsafe {
            fb_session_poll_frame_json(session)
        }))
        .unwrap();
        assert_eq!(live_ar.club_name, "starlight-arena");

        unsafe { fb_session_set_demo_club_preset(session, 1) };
        let live_ug: EvaluatedSceneFrame = serde_json::from_str(&take_rust_string(unsafe {
            fb_session_poll_frame_json(session)
        }))
        .unwrap();
        assert_eq!(live_ug.club_name, "mako-underground");

        unsafe { fb_session_free(session) };
    }
}
