//! floor-burst CLI — Feeder ──▶ Field Server ──▶ Mac / Vision Pro Native Viewer 最小ループ実行。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::f64::consts::PI;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};
use floor_burst::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, S24_MAX};
use floor_burst::timeline::{Beats, Tempo, TimeUs, Timeline};
use floor_burst::transport::{BurstFeeder, BurstServer, BurstViewer};
use serde_json::json;

#[derive(Parser)]
#[command(name = "floor-burst", about = "Chronista Club 母艦 — 24/48 Audio & Field State 同期配信")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// ローカル QUIC 上で Feeder ──▶ Field Server ──▶ Mac Viewer (CoreAudio 時計駆動) の最小同期ループを実行する
    Demo {
        #[arg(long, default_value_t = 128.0)]
        bpm: f64,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Demo { bpm: 128.0 }) {
        Command::Demo { bpm } => run_demo(bpm).await?,
    }
    Ok(())
}

async fn run_demo(bpm: f64) -> Result<()> {
    let timeline = Timeline {
        tempo: Tempo::from_bpm(bpm),
        beat_origin: Beats(0),
        time_origin_us: TimeUs(1_000_000),
    };

    let server = BurstServer::start("127.0.0.1:0", timeline).await?;
    let addr = server.local_addr();
    println!("floor-burst Field Server listening on {addr} (BPM: {bpm})");

    let feeder = BurstFeeder::connect(addr).await?;
    feeder
        .feed_state("stage", TimeUs(1_000_000), json!({ "light": "intro-blue", "scene": "club-floor" }))
        .await?;

    let mut viewer = BurstViewer::join(addr, 50_000).await?;
    println!(
        "Viewer joined field -> initial state: {:?}",
        viewer.current_state().get("stage").map(|s| &s.value)
    );

    // Schedule a beat-drop lighting cue at t = 1_020_000 us and stream 4 chunks (40ms) of 24-bit/48kHz 440Hz sine wave
    feeder
        .feed_state("stage", TimeUs(1_020_000), json!({ "light": "burst-gold", "scene": "drop-climax" }))
        .await?;

    let frames_per_chunk = 480_usize; // 10ms @ 48kHz
    for seq in 0..4_u64 {
        let begin_us = 1_000_000 + (seq as i64) * 10_000;
        let mut pcm_s24 = Vec::with_capacity(frames_per_chunk * 2);
        for f in 0..frames_per_chunk {
            let global_frame = (seq as usize) * frames_per_chunk + f;
            let t = (global_frame as f64) / (DEFAULT_SAMPLE_RATE as f64);
            let s = ((2.0 * PI * 440.0 * t).sin() * 0.5 * (S24_MAX as f64)) as i32;
            pcm_s24.push(s);
            pcm_s24.push(s);
        }
        let chunk = AudioChunk::from_s24_frames(
            seq,
            TimeUs(begin_us),
            timeline.to_beats(TimeUs(begin_us)),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &pcm_s24,
        );
        feeder.feed_audio(&chunk).await?;
    }

    viewer
        .wait_for_audio_chunks(4, Duration::from_secs(3))
        .await?;
    viewer
        .wait_for_pending_state(Duration::from_secs(3))
        .await?;

    let mut out = vec![0.0_f32; frames_per_chunk * 2];
    for step in 0..4_i64 {
        let host_time_us = 1_040_000 + step * 10_000;
        let output_latency_us = 10_000;
        let rendered = viewer.render_coreaudio_frame(host_time_us, output_latency_us, &mut out);
        let state = viewer.sync_spatial_state();
        println!(
            "[CoreAudio tick #{step}] playhead={}us ({:.3} beats) | rendered={} frames (24/48) | stage={}",
            viewer.playhead_time_us().0,
            (timeline.to_beats(viewer.playhead_time_us()).0 as f64) / 1_000_000.0,
            rendered,
            state.get("stage").unwrap().value
        );
    }

    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
    Ok(())
}
