//! floor-burst CLI — Feeder ──▶ Field Server ──▶ Mac / Vision Pro Native Viewer (実機 CoreAudio 駆動) 最小ループ。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::f64::consts::PI;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use floor_burst::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, S24_MAX};
use floor_burst::macos_audio::MachTimebase;
use floor_burst::timeline::{Beats, MICROBEATS_PER_BEAT, Tempo, TimeUs, Timeline};
use floor_burst::transport::{BurstFeeder, BurstServer, BurstViewer};
use serde_json::json;

#[derive(Parser)]
#[command(
    name = "floor-burst",
    about = "Chronista Club 母艦 — 24/48 Audio & Field State 同期配信"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// ローカル QUIC 上で Feeder ──▶ Field Server ──▶ Mac Viewer (実機 CoreAudio スピーカー出力＋空間状態同期) を実行する
    Demo {
        #[arg(long, default_value_t = 128.0)]
        bpm: f64,
        /// 再生する拍数（既定: 4拍 = 1小節）
        #[arg(long, default_value_t = 4)]
        beats: u32,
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
        beats: 4,
    }) {
        Command::Demo { bpm, beats } => run_demo(bpm, beats).await?,
    }
    Ok(())
}

/// 24-bit / 48kHz 4つ打ちクラブキック＋コードシンセ波形を生成する（1フレーム分の L/R サンプル）
fn synthesize_club_frame_s24(
    beat_pos: f64,
    time_in_beat_sec: f64,
    beat_index: u32,
) -> (i32, i32) {
    // 1. 4-on-the-floor Kick drum: pitch envelope 130Hz -> 48Hz over 120ms
    let kick_env = (-time_in_beat_sec * 14.0).exp();
    let kick_freq = 48.0 + 82.0 * (-time_in_beat_sec * 35.0).exp();
    let kick = (2.0 * PI * kick_freq * time_in_beat_sec).sin() * kick_env * 0.55;

    // 2. Warm stereo chord pad / stab (brightens on beat 2 & 3 drop!)
    let chord_freqs: [f64; 3] = if beat_index < 2 {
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

async fn run_demo(bpm: f64, total_beats: u32) -> Result<()> {
    let tb = MachTimebase::system();
    // Anchor time_origin_us 80ms in the future on the Mac's hardware clock so Viewer pre-rolls cleanly
    let origin_us = tb.now_micros() + 80_000;
    let timeline = Timeline {
        tempo: Tempo::from_bpm(bpm),
        beat_origin: Beats(0),
        time_origin_us: TimeUs(origin_us),
    };

    let server = BurstServer::start("127.0.0.1:0", timeline).await?;
    let addr = server.local_addr();
    println!("floor-burst Field Server listening on {addr} (BPM: {bpm}, 24-bit / 48kHz PCM)");

    let feeder = BurstFeeder::connect(addr).await?;
    feeder
        .feed_state(
            "stage",
            TimeUs(origin_us - 80_000),
            json!({ "beat": 0, "light": "standby-dim", "scene": "entering-floor" }),
        )
        .await?;

    let viewer = BurstViewer::join(addr, 40_000).await?;
    let hw_output = viewer.start_coreaudio_output()?;
    println!(
        "Viewer joined field & started Mac CoreAudio DefaultOutput (hardware outputLatency={}us)",
        hw_output.output_latency_us()
    );

    // Schedule per-beat spatial lighting cues on the common Timeline
    let scenes = [
        ("beat-1-deep-blue", "floor-pulse"),
        ("beat-2-neon-cyan", "laser-sweep"),
        ("beat-3-burst-gold", "DROP-CLIMAX"),
        ("beat-4-starlight-white", "encore-glow"),
    ];
    for beat_i in 0..total_beats {
        let beat_mark = Beats((beat_i as i64) * MICROBEATS_PER_BEAT);
        let beat_time_us = timeline.from_beats(beat_mark);
        let (light, scene) = scenes[(beat_i as usize) % scenes.len()];
        feeder
            .feed_state(
                "stage",
                beat_time_us,
                json!({
                    "beat": beat_i + 1,
                    "light": light,
                    "scene": scene,
                }),
            )
            .await?;
    }

    // Stream 24-bit / 48kHz AudioChunks (10ms = 480 stereo frames each) over QUIC Reliable Audio Lane
    let total_duration_us =
        (total_beats as i64) * timeline.tempo.micros_per_beat;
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

    // Observe real CoreAudio playhead_time_us and print spatial state changes the exact moment they fire
    let mut last_printed_rev = 0_u64;
    let end_target_us = origin_us + total_duration_us;
    let deadline =
        std::time::Instant::now() + Duration::from_micros((total_duration_us as u64) + 800_000);

    while std::time::Instant::now() < deadline {
        let playhead = viewer.playhead_time_us();
        let state = viewer.sync_spatial_state();
        if let Some(stage) = state.get("stage") {
            if stage.rev != last_printed_rev {
                last_printed_rev = stage.rev;
                let current_beat = (timeline.to_beats(playhead).0 as f64) / 1_000_000.0;
                println!(
                    "🔊 [CoreAudio Output Sync] playhead={}us (beat {:.2}) | rendered_frames={} | stage={}",
                    playhead.0,
                    current_beat,
                    hw_output.rendered_frames_total(),
                    stage.value
                );
            }
        }
        if playhead.0 >= end_target_us {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    hw_output.stop();
    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
    Ok(())
}
