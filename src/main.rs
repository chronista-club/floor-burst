//! floor-burst CLI — Feeder ──▶ Field Server ──▶ Mac / Vision Pro Native 3D Viewer (実機 CoreAudio + KDL ClubBlueprint 駆動 + 60fps MP4 録画)。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`, `mem_1ChYxxosvCqYLVQsM9dS2z`

use std::f64::consts::PI;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as ProcessCommand, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use floor_burst::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, S24_MAX, pack_s24le};
use floor_burst::club::{CLUB_BLUEPRINT_SLOT, ClubBlueprint, evaluate_scene};
use floor_burst::macos_audio::MachTimebase;
use floor_burst::timeline::{Beats, MICROBEATS_PER_BEAT, Tempo, TimeUs, Timeline};
use floor_burst::transport::{BurstFeeder, BurstServer, BurstViewer};
use serde_json::json;

#[derive(Parser)]
#[command(
    name = "floor-burst",
    about = "Chronista Club 母艦 — 24/48 Audio & Pluggable Club 3D 同期配信"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// ローカル QUIC 上で Feeder ──▶ Field Server ──▶ Mac Viewer (実機 CoreAudio 出力＋KDL Club 3D 描画) を実行する
    Demo {
        #[arg(long, default_value_t = 128.0)]
        bpm: f64,
        /// 再生する拍数（既定: 8拍 = 2小節）
        #[arg(long, default_value_t = 8)]
        beats: u32,
        /// 読み込む Club Blueprint KDL ファイル
        #[arg(long, default_value = "clubs/underground-floor.kdl")]
        club: PathBuf,
        /// 後半（拍の折り返し地点）で動的に差し替える 2 つ目の Club Blueprint KDL ファイル
        #[arg(long)]
        swap_club: Option<PathBuf>,
        /// Mac ネイティブ 3D Viewer ウィンドウ（SceneKit + Metal Shader + 3D Model）を開く
        #[arg(long, default_value_t = false)]
        window: bool,
        /// 3D ウィンドウの描画スナップショットを PNG 保存するパス
        #[arg(long)]
        snapshot: Option<PathBuf>,
        /// 24-bit/48kHz 音声と 60fps 3D ウィンドウ映像を完全同期した MP4 動画として録画・書き出すパス
        #[arg(long)]
        record: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Demo {
        bpm: 128.0,
        beats: 8,
        club: PathBuf::from("clubs/underground-floor.kdl"),
        swap_club: None,
        window: false,
        snapshot: None,
        record: None,
    }) {
        Command::Demo {
            bpm,
            beats,
            club,
            swap_club,
            window,
            snapshot,
            record,
        } => run_demo(bpm, beats, club, swap_club, window, snapshot, record).await?,
    }
    Ok(())
}

/// 24-bit / 48kHz 4つ打ちクラブキック＋オフビートハイハット＋アシッドアルペジオ＋ステレオコードシンセを生成する
fn synthesize_club_frame_s24(
    beat_pos: f64,
    time_in_beat_sec: f64,
    beat_index: u32,
    total_beats: u32,
) -> (i32, i32) {
    // 1. 4-on-the-floor Kick drum: punchy pitch envelope 145Hz -> 46Hz
    let kick_env = (-time_in_beat_sec * 13.5).exp();
    let kick_freq = 46.0 + 99.0 * (-time_in_beat_sec * 38.0).exp();
    let kick = (2.0 * PI * kick_freq * time_in_beat_sec).sin() * kick_env * 0.52;

    // 2. Crisp off-beat hi-hat on the "&" of each beat (beat_fract in 0.5..1.0)
    let fract = beat_pos.fract();
    let hat = if fract >= 0.5 {
        let hat_t = (fract - 0.5) * 0.46875;
        let hat_env = (-hat_t * 45.0).exp();
        // Metallic multi-inharmonic FM shimmer
        let m1 = (2.0 * PI * 3410.0 * time_in_beat_sec).sin();
        let m2 = (2.0 * PI * 5870.0 * time_in_beat_sec + m1 * 2.3).sin();
        let m3 = (2.0 * PI * 8190.0 * time_in_beat_sec + m2 * 1.9).sin();
        m3 * hat_env * 0.14
    } else {
        0.0
    };

    // 3. 16th-note rolling bass / arpeggio
    let step_16th = ((fract * 4.0).floor() as usize) % 4;
    let step_fract = (fract * 4.0).fract();
    let arp_env = (1.0 - step_fract * 0.75).max(0.1);
    let second_half = beat_index >= (total_beats / 2).max(1);
    let arp_notes = if !second_half {
        [110.0, 130.81, 164.81, 220.0] // Am arp
    } else {
        [146.83, 185.00, 220.0, 293.66] // D major Arena burst arp!
    };
    let arp_freq = arp_notes[step_16th];
    let arp = ((2.0 * PI * arp_freq * time_in_beat_sec).sin() * 1.6).tanh() * arp_env * 0.18;

    // 4. Stereo detuned chord progression
    let chord_freqs: [f64; 3] = match (second_half, beat_index % 4) {
        (false, 0 | 1) => [220.0, 261.63, 329.63], // Am
        (false, _) => [174.61, 220.0, 261.63],     // Fmaj
        (true, 0 | 1) => [293.66, 369.99, 440.0],  // Dmaj (Arena Drop!)
        (true, _) => [329.63, 415.30, 493.88],     // Emaj lift
    };
    let stab_env = (1.0 - (fract * 0.80)).max(0.20);
    let mut left_chord = 0.0;
    let mut right_chord = 0.0;
    for (i, &freq) in chord_freqs.iter().enumerate() {
        let detune = 1.0 + (i as f64 - 1.0) * 0.002;
        left_chord += (2.0 * PI * freq * time_in_beat_sec).sin();
        right_chord += (2.0 * PI * (freq * detune) * time_in_beat_sec).sin();
    }
    left_chord = (left_chord / 3.0) * stab_env * 0.25;
    right_chord = (right_chord / 3.0) * stab_env * 0.25;

    // Smooth fade-out at the very end of the final beat
    let remaining_beats = (total_beats as f64) - beat_pos;
    let master_fade = if remaining_beats < 0.25 {
        (remaining_beats / 0.25).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let left = (((kick + arp + hat * 0.8 + left_chord) * master_fade).clamp(-0.95, 0.95)
        * (S24_MAX as f64)) as i32;
    let right = (((kick + arp + hat * 1.2 + right_chord) * master_fade).clamp(-0.95, 0.95)
        * (S24_MAX as f64)) as i32;
    (left, right)
}

/// 24-bit / 48kHz signed little-endian stereo WAV ファイルを書き出す
fn write_s24le_wav(
    path: &Path,
    interleaved_s24: &[i32],
    sample_rate: u32,
    channels: u8,
) -> Result<()> {
    let bytes_per_sample = 3_u32;
    let data_bytes = (interleaved_s24.len() as u32) * bytes_per_sample;
    let byte_rate = sample_rate * (channels as u32) * bytes_per_sample;
    let block_align = (channels as u16) * (bytes_per_sample as u16);

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16_u32.to_le_bytes()); // PCM fmt chunk size
    buf.extend_from_slice(&1_u16.to_le_bytes()); // AudioFormat = 1 (PCM)
    buf.extend_from_slice(&(channels as u16).to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&24_u16.to_le_bytes()); // 24-bit
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());

    for &sample in interleaved_s24 {
        buf.extend_from_slice(&pack_s24le(sample));
    }

    std::fs::write(path, buf).with_context(|| format!("failed to write WAV: {}", path.display()))
}

fn spawn_macos_3d_viewer(
    snapshot: Option<&PathBuf>,
    record_frames_dir: Option<&Path>,
) -> Result<(Child, ChildStdin)> {
    let swift_src = PathBuf::from("viewer-macos/FloorBurstViewer.swift");
    let bin_path = PathBuf::from("target/FloorBurstViewer");

    let needs_compile = if !bin_path.exists() {
        true
    } else {
        let src_mtime = std::fs::metadata(&swift_src)
            .and_then(|m| m.modified())
            .ok();
        let bin_mtime = std::fs::metadata(&bin_path).and_then(|m| m.modified()).ok();
        match (src_mtime, bin_mtime) {
            (Some(s), Some(b)) => s > b,
            _ => true,
        }
    };

    if needs_compile {
        println!("Compiling Mac Native 3D Viewer (viewer-macos/FloorBurstViewer.swift)...");
        let status = ProcessCommand::new("swiftc")
            .args([
                "-O",
                swift_src.to_str().unwrap(),
                "-o",
                bin_path.to_str().unwrap(),
            ])
            .status()
            .context("failed to invoke swiftc")?;
        if !status.success() {
            bail!("swiftc failed to compile FloorBurstViewer.swift");
        }
    }

    let mut cmd = ProcessCommand::new(&bin_path);
    if let Some(snap) = snapshot {
        cmd.arg("--snapshot").arg(snap);
    }
    if let Some(dir) = record_frames_dir {
        cmd.arg("--record-frames-dir").arg(dir);
    }
    cmd.stdin(Stdio::piped());
    let mut child = cmd.spawn().context("failed to spawn FloorBurstViewer")?;
    let stdin = child.stdin.take().context("failed to open viewer stdin")?;
    Ok((child, stdin))
}

async fn run_demo(
    bpm: f64,
    total_beats: u32,
    club_path: PathBuf,
    swap_club_path: Option<PathBuf>,
    open_window: bool,
    snapshot: Option<PathBuf>,
    record_mp4: Option<PathBuf>,
) -> Result<()> {
    let club_kdl = std::fs::read_to_string(&club_path)
        .with_context(|| format!("failed to read club KDL: {}", club_path.display()))?;
    let initial_club = ClubBlueprint::parse_kdl(&club_kdl)
        .with_context(|| format!("failed to parse club KDL: {}", club_path.display()))?;

    let record_dir = if record_mp4.is_some() {
        let dir = std::env::temp_dir().join(format!("floor-burst-rec-{}", std::process::id()));
        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir)?;
        Some(dir)
    } else {
        None
    };

    let mut viewer_proc = if open_window || snapshot.is_some() || record_mp4.is_some() {
        Some(spawn_macos_3d_viewer(
            snapshot.as_ref(),
            record_dir.as_deref(),
        )?)
    } else {
        None
    };

    let tb = MachTimebase::system();
    let origin_us = tb.now_micros() + 100_000;
    let timeline = Timeline {
        tempo: Tempo::from_bpm(bpm),
        beat_origin: Beats(0),
        time_origin_us: TimeUs(origin_us),
    };

    let server = BurstServer::start("127.0.0.1:0", timeline).await?;
    let addr = server.local_addr();
    println!(
        "floor-burst Field Server listening on {addr} (BPM: {bpm}, Club: '{}' by @{})",
        initial_club.name, initial_club.owner
    );

    let feeder = BurstFeeder::connect(addr).await?;
    feeder
        .feed_state(
            CLUB_BLUEPRINT_SLOT,
            TimeUs(origin_us - 100_000),
            json!(club_kdl),
        )
        .await?;
    feeder
        .feed_state(
            "stage",
            TimeUs(origin_us - 100_000),
            json!({ "beat": 0, "color": "#00b4d8", "intensity": 1.5, "pulse": 0.4 }),
        )
        .await?;
    feeder
        .feed_state(
            "camera",
            TimeUs(origin_us - 100_000),
            json!({ "rig": "wide" }),
        )
        .await?;

    let mut viewer = BurstViewer::join(addr, 40_000).await?;
    let hw_output = viewer.start_coreaudio_output()?;
    println!(
        "Viewer joined field & started Mac CoreAudio DefaultOutput (hardware outputLatency={}us)",
        hw_output.output_latency_us()
    );

    // Optional mid-performance club swap
    let mut swapped_club_opt: Option<(TimeUs, ClubBlueprint)> = None;
    if let Some(second_path) = &swap_club_path {
        let second_kdl = std::fs::read_to_string(second_path)
            .with_context(|| format!("failed to read swap club KDL: {}", second_path.display()))?;
        let second_club = ClubBlueprint::parse_kdl(&second_kdl)?;
        let swap_beat = (total_beats / 2).max(1);
        let swap_time_us = timeline.from_beats(Beats((swap_beat as i64) * MICROBEATS_PER_BEAT));
        feeder
            .feed_state(CLUB_BLUEPRINT_SLOT, swap_time_us, json!(second_kdl))
            .await?;
        swapped_club_opt = Some((swap_time_us, second_club));
    }

    // Schedule per-beat lighting, laser, floor, and camera cues on the common Timeline
    let beat_cues = [
        ("#00b4d8", "#00f5d4", "#0d1b2a", "wide", 1.8, 0.0),
        ("#3a86ff", "#72efdd", "#13293d", "orbit", 2.4, 25.0),
        ("#ffd166", "#ff4d8d", "#2b1954", "drop-closeup", 4.2, 60.0),
        ("#ffffff", "#00f5d4", "#1b263b", "orbit", 3.0, 90.0),
    ];
    for beat_i in 0..total_beats {
        let beat_mark = Beats((beat_i as i64) * MICROBEATS_PER_BEAT);
        let beat_time_us = timeline.from_beats(beat_mark);
        let (stage_col, laser_col, floor_col, cam_rig, inten, rot_y) =
            beat_cues[(beat_i as usize) % beat_cues.len()];

        feeder
            .feed_state(
                "stage",
                beat_time_us,
                json!({
                    "beat": beat_i + 1,
                    "color": stage_col,
                    "intensity": inten,
                    "rot_y": rot_y + (beat_i as f64) * 15.0,
                    "pulse": 1.0,
                }),
            )
            .await?;
        feeder
            .feed_state(
                "laser",
                beat_time_us,
                json!({
                    "color": laser_col,
                    "intensity": inten * 1.1,
                    "pulse": 0.8,
                }),
            )
            .await?;
        feeder
            .feed_state(
                "floor",
                beat_time_us,
                json!({
                    "color": floor_col,
                    "intensity": inten * 0.7,
                }),
            )
            .await?;
        feeder
            .feed_state("camera", beat_time_us, json!({ "rig": cam_rig }))
            .await?;
    }

    // Stream 24-bit / 48kHz AudioChunks (10ms = 480 stereo frames each) over QUIC Reliable Audio Lane
    let total_duration_us = (total_beats as i64) * timeline.tempo.micros_per_beat;
    let num_chunks = ((total_duration_us / 10_000) as u64).max(1);
    let frames_per_chunk = 480_usize;
    let mut all_recorded_s24: Vec<i32> = if record_mp4.is_some() {
        Vec::with_capacity((num_chunks as usize) * frames_per_chunk * 2)
    } else {
        Vec::new()
    };

    for seq in 0..num_chunks {
        let chunk_begin_us = origin_us + (seq as i64) * 10_000;
        let mut pcm_s24 = Vec::with_capacity(frames_per_chunk * 2);
        for f in 0..frames_per_chunk {
            let sample_time_us =
                chunk_begin_us + ((f as i64) * 1_000_000) / (DEFAULT_SAMPLE_RATE as i64);
            let beats = timeline.to_beats(TimeUs(sample_time_us));
            let beat_pos = ((beats.0 as f64) / (MICROBEATS_PER_BEAT as f64)).max(0.0);
            let beat_idx = beat_pos.floor() as u32;
            let time_in_beat_sec =
                (beat_pos.fract() * (timeline.tempo.micros_per_beat as f64)) / 1_000_000.0;
            let (l, r) =
                synthesize_club_frame_s24(beat_pos, time_in_beat_sec, beat_idx, total_beats);
            pcm_s24.push(l);
            pcm_s24.push(r);
        }
        if record_mp4.is_some() {
            all_recorded_s24.extend_from_slice(&pcm_s24);
        }
        let chunk = AudioChunk::from_s24_frames(
            seq,
            TimeUs(chunk_begin_us),
            timeline.to_beats(TimeUs(chunk_begin_us)),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &pcm_s24,
        );
        feeder.feed_audio(&chunk).await?;
    }

    // If `--record` is enabled, we feed deterministic 60.0 fps scene frames to the 3D window while
    // CoreAudio plays the live sound, so the recorded MP4 has zero dropped frames and exact audio sync!
    if let (Some(mp4_path), Some(rec_dir)) = (&record_mp4, &record_dir) {
        let wav_path = rec_dir.join("audio_24_48.wav");
        write_s24le_wav(
            &wav_path,
            &all_recorded_s24,
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
        )?;

        let total_video_frames = ((total_duration_us as f64 / 1_000_000.0) * 60.0).round() as usize;
        println!(
            "🎥 Recording {total_video_frames} frames @ 60fps + 24-bit/48kHz audio -> {}",
            mp4_path.display()
        );

        // Wait until Viewer has received all scheduled state updates
        viewer
            .wait_for_pending_state(Duration::from_secs(3))
            .await?;

        let mut last_logged_beat = u32::MAX;
        for vf in 0..total_video_frames {
            let frame_time_us = TimeUs(origin_us + ((vf as i64) * 1_000_000) / 60);
            let beats = timeline.to_beats(frame_time_us);
            let beat_idx =
                ((beats.0 / MICROBEATS_PER_BEAT).max(0) as u32).min(total_beats.saturating_sub(1));
            let (stage_col, laser_col, floor_col, cam_rig, inten, rot_y) =
                beat_cues[(beat_idx as usize) % beat_cues.len()];

            let active_club = match &swapped_club_opt {
                Some((swap_t, club2)) if frame_time_us >= *swap_t => club2,
                _ => &initial_club,
            };

            let mut frame_slots = std::collections::BTreeMap::new();
            frame_slots.insert(
                "stage".to_string(),
                floor_burst::state::TimedSlotValue {
                    rev: (beat_idx + 1) as u64,
                    at_time_us: frame_time_us,
                    at_beats: beats,
                    value: json!({
                        "beat": beat_idx + 1,
                        "color": stage_col,
                        "intensity": inten,
                        "rot_y": rot_y + (beat_idx as f64) * 15.0,
                        "pulse": 1.0,
                    }),
                },
            );
            frame_slots.insert(
                "laser".to_string(),
                floor_burst::state::TimedSlotValue {
                    rev: (beat_idx + 1) as u64,
                    at_time_us: frame_time_us,
                    at_beats: beats,
                    value: json!({
                        "color": laser_col,
                        "intensity": inten * 1.1,
                        "pulse": 0.8,
                    }),
                },
            );
            frame_slots.insert(
                "floor".to_string(),
                floor_burst::state::TimedSlotValue {
                    rev: (beat_idx + 1) as u64,
                    at_time_us: frame_time_us,
                    at_beats: beats,
                    value: json!({
                        "color": floor_col,
                        "intensity": inten * 0.7,
                    }),
                },
            );
            frame_slots.insert(
                "camera".to_string(),
                floor_burst::state::TimedSlotValue {
                    rev: (beat_idx + 1) as u64,
                    at_time_us: frame_time_us,
                    at_beats: beats,
                    value: json!({ "rig": cam_rig }),
                },
            );

            let scene_frame = evaluate_scene(active_club, &timeline, frame_time_us, &frame_slots);
            if let Some((_, ref mut stdin)) = viewer_proc
                && let Ok(line) = serde_json::to_string(&scene_frame)
            {
                let _ = writeln!(stdin, "{line}");
                let _ = stdin.flush();
            }

            if beat_idx != last_logged_beat {
                last_logged_beat = beat_idx;
                println!(
                    "🔊 [CoreAudio + 3D Recording] club='{}' (@{}) | beat {:.2} | cam='{}' | entities={}",
                    scene_frame.club_name,
                    scene_frame.owner,
                    scene_frame.beat + 1.0,
                    scene_frame.active_camera.id,
                    scene_frame.entities.len()
                );
            }
            tokio::time::sleep(Duration::from_millis(16)).await;
        }

        if let Some((mut child, mut stdin)) = viewer_proc.take() {
            let _ = writeln!(stdin, "QUIT");
            let _ = stdin.flush();
            drop(stdin);
            let _ = child.wait();
        }

        // Encode 60fps H.264 MP4 + 320kbps AAC stereo audio from 24-bit/48kHz WAV via ffmpeg
        let frame_pattern = rec_dir.join("frame_%05d.png");
        let status = ProcessCommand::new("ffmpeg")
            .args([
                "-y",
                "-framerate",
                "60",
                "-i",
                frame_pattern.to_str().unwrap(),
                "-i",
                wav_path.to_str().unwrap(),
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-crf",
                "16",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "320k",
                "-ar",
                "48000",
                "-shortest",
                "-movflags",
                "+faststart",
                mp4_path.to_str().unwrap(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("failed to run ffmpeg to encode MP4")?;

        let _ = std::fs::remove_dir_all(rec_dir);
        if !status.success() {
            bail!("ffmpeg failed to encode {}", mp4_path.display());
        }
        println!(
            "✅ Recorded synchronized 60fps MP4 video: {}",
            mp4_path.display()
        );
    } else {
        // Real-time 60fps render & observation loop driven by CoreAudio playhead_time_us
        let mut last_printed_rev = 0_u64;
        let end_target_us = origin_us + total_duration_us;
        let deadline =
            std::time::Instant::now() + Duration::from_micros((total_duration_us as u64) + 900_000);

        while std::time::Instant::now() < deadline {
            let scene_frame = viewer.evaluate_current_scene(&initial_club);
            if let Some((_, ref mut stdin)) = viewer_proc
                && let Ok(line) = serde_json::to_string(&scene_frame)
            {
                let _ = writeln!(stdin, "{line}");
                let _ = stdin.flush();
            }

            let state = viewer.sync_spatial_state();
            if let Some(stage) = state.get("stage")
                && stage.rev != last_printed_rev
            {
                last_printed_rev = stage.rev;
                println!(
                    "🔊 [CoreAudio + 3D Club Sync] club='{}' (@{}) | beat {:.2} | cam='{}' | entities={} | stage={}",
                    scene_frame.club_name,
                    scene_frame.owner,
                    scene_frame.beat,
                    scene_frame.active_camera.id,
                    scene_frame.entities.len(),
                    stage.value
                );
            }
            if scene_frame.playhead_time_us >= end_target_us {
                break;
            }
            tokio::time::sleep(Duration::from_millis(16)).await;
        }

        if let Some((mut child, mut stdin)) = viewer_proc {
            let _ = writeln!(stdin, "QUIT");
            let _ = stdin.flush();
            drop(stdin);
            let _ = child.wait();
        }
    }

    hw_output.stop();
    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
    Ok(())
}
