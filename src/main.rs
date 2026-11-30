//! floor-burst CLI — Feeder ──▶ Field Server ──▶ Mac / Vision Pro Native 3D Viewer (実機 CoreAudio + KDL ClubBlueprint 駆動)。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`, `mem_1ChYxxosvCqYLVQsM9dS2z`

use std::f64::consts::PI;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command as ProcessCommand, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use floor_burst::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, S24_MAX};
use floor_burst::club::{CLUB_BLUEPRINT_SLOT, ClubBlueprint};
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
    }) {
        Command::Demo {
            bpm,
            beats,
            club,
            swap_club,
            window,
            snapshot,
        } => run_demo(bpm, beats, club, swap_club, window, snapshot).await?,
    }
    Ok(())
}

/// 24-bit / 48kHz 4つ打ちクラブキック＋コードシンセ波形を生成する（1フレーム分の L/R サンプル）
fn synthesize_club_frame_s24(beat_pos: f64, time_in_beat_sec: f64, beat_index: u32) -> (i32, i32) {
    let kick_env = (-time_in_beat_sec * 14.0).exp();
    let kick_freq = 48.0 + 82.0 * (-time_in_beat_sec * 35.0).exp();
    let kick = (2.0 * PI * kick_freq * time_in_beat_sec).sin() * kick_env * 0.55;

    let chord_freqs: [f64; 3] = if (beat_index % 4) < 2 {
        [220.0, 261.63, 329.63] // Am triad
    } else {
        [293.66, 369.99, 440.0] // D major lift (Burst Drop!)
    };
    let stab_env = (1.0 - (beat_pos.fract() * 0.85)).max(0.15);
    let mut left_chord = 0.0;
    let mut right_chord = 0.0;
    for (i, &freq) in chord_freqs.iter().enumerate() {
        let detune = 1.0 + (i as f64 - 1.0) * 0.0015;
        left_chord += (2.0 * PI * freq * time_in_beat_sec).sin();
        right_chord += (2.0 * PI * (freq * detune) * time_in_beat_sec).sin();
    }
    left_chord = (left_chord / 3.0) * stab_env * 0.30;
    right_chord = (right_chord / 3.0) * stab_env * 0.30;

    let left = ((kick + left_chord).clamp(-0.95, 0.95) * (S24_MAX as f64)) as i32;
    let right = ((kick + right_chord).clamp(-0.95, 0.95) * (S24_MAX as f64)) as i32;
    (left, right)
}

fn spawn_macos_3d_viewer(snapshot: Option<&PathBuf>) -> Result<(Child, ChildStdin)> {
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
) -> Result<()> {
    let club_kdl = std::fs::read_to_string(&club_path)
        .with_context(|| format!("failed to read club KDL: {}", club_path.display()))?;
    let initial_club = ClubBlueprint::parse_kdl(&club_kdl)
        .with_context(|| format!("failed to parse club KDL: {}", club_path.display()))?;

    let mut viewer_proc = if open_window || snapshot.is_some() {
        Some(spawn_macos_3d_viewer(snapshot.as_ref())?)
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
    // Feed initial `.club` blueprint into the field so any Viewer entering receives the club structure!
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

    // Optional mid-performance club swap (proving field entities & clubs are dynamically replaceable!)
    if let Some(second_path) = &swap_club_path {
        let second_kdl = std::fs::read_to_string(second_path)
            .with_context(|| format!("failed to read swap club KDL: {}", second_path.display()))?;
        let _validated = ClubBlueprint::parse_kdl(&second_kdl)?;
        let swap_beat = (total_beats / 2).max(1);
        let swap_time_us = timeline.from_beats(Beats((swap_beat as i64) * MICROBEATS_PER_BEAT));
        feeder
            .feed_state(CLUB_BLUEPRINT_SLOT, swap_time_us, json!(second_kdl))
            .await?;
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
            let (l, r) = synthesize_club_frame_s24(beat_pos, time_in_beat_sec, beat_idx);
            pcm_s24.push(l);
            pcm_s24.push(r);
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

    // 60fps render & observation loop driven by CoreAudio playhead_time_us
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

    hw_output.stop();
    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
    Ok(())
}
