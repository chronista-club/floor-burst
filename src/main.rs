//! floor-burst CLI — Feeder ──▶ Field Server ──▶ Mac / Vision Pro Native 3D Viewer (実機 CoreAudio + KDL ClubBlueprint 駆動 + 60fps MP4 録画)。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`, `mem_1ChYxxosvCqYLVQsM9dS2z`

use std::f64::consts::PI;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command as ProcessCommand, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand};
use floor_burst::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, S24_MAX, s24_to_f32};
use floor_burst::club::{CLUB_BLUEPRINT_SLOT, ClubBlueprint, evaluate_scene};
use floor_burst::macos_audio::MachTimebase;
use floor_burst::signals::{ENERGY_SLOT, EnergySignal};
use floor_burst::timeline::{Beats, MICROBEATS_PER_BEAT, TimeUs, Timeline};
use floor_burst::transport::{BurstFeeder, BurstServer, BurstViewer};
use floor_burst::wav::write_s24le_wav;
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
    /// 中継サーバーを Ctrl-C まで実行（--bpm 省略時は Free-Time 実時間 TimeUs モード）
    Server {
        #[arg(long, default_value = "127.0.0.1:7880")]
        listen: String,
        #[arg(long, value_parser = parse_bpm)]
        bpm: Option<f64>,
    },
    /// Club と WAV または内蔵シンセを実時間で送出
    Feed(FeedArgs),
    /// 演奏中の Club へ入室
    View(ViewArgs),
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
        /// C キー押下時と同じ自分追従カメラ（follow-self [C]）視点で開始・録画する
        #[arg(long, default_value_t = false)]
        follow_self: bool,
    },
}

#[derive(Args)]
struct FeedArgs {
    #[arg(long, default_value = "127.0.0.1:7880")]
    connect: SocketAddr,
    #[arg(long, default_value = "clubs/underground-floor.kdl")]
    club: PathBuf,
    #[arg(long)]
    swap_club: Option<PathBuf>,
    #[arg(long)]
    wav: Option<PathBuf>,
    /// テンポ（WAV 送出時は省略で Free-Time 実時間モード、シンセ送出時は省略時 128 BPM）
    #[arg(long, value_parser = parse_bpm)]
    bpm: Option<f64>,
    #[arg(long, default_value_t = 32, value_parser = clap::value_parser!(u32).range(1..))]
    beats: u32,
    #[arg(long = "loop")]
    repeat: bool,
}

#[derive(Args)]
struct ViewArgs {
    /// フロアに表示する Guest 名（省略時 guest-xxxx）
    #[arg(long)]
    name: Option<String>,
    #[arg(long, default_value = "127.0.0.1:7880")]
    connect: SocketAddr,
    #[arg(long, default_value = "clubs/underground-floor.kdl")]
    club: PathBuf,
    #[arg(long)]
    window: bool,
    #[arg(long)]
    mute: bool,
    #[arg(long, default_value_t = 40, value_parser = clap::value_parser!(u64).range(0..=1000))]
    latency_ms: u64,
    #[arg(long)]
    duration_secs: Option<u64>,
}

fn parse_bpm(value: &str) -> std::result::Result<f64, String> {
    let bpm = value.parse::<f64>().map_err(|e| e.to_string())?;
    if !bpm.is_finite() || !(1.0..=1000.0).contains(&bpm) {
        return Err("BPM must be finite and between 1 and 1000".into());
    }
    Ok(bpm)
}

async fn run_server(listen: &str, bpm: Option<f64>) -> Result<()> {
    let now = TimeUs(MachTimebase::system().now_micros());
    let timeline = match bpm {
        Some(bpm) => Timeline::with_bpm(bpm, now),
        None => Timeline::real_time(now),
    };
    let server = BurstServer::start(listen, timeline).await?;
    // Register the signal handler before announcing readiness.
    let stop = tokio::signal::ctrl_c();
    tokio::pin!(stop);
    tokio::select! {
        biased;
        signal = &mut stop => { server.shutdown().await; return signal.map_err(Into::into); }
        _ = std::future::ready(()) => {}
    }
    match bpm {
        Some(bpm) => println!(
            "floor-burst Server listening on {} (BPM: {bpm})",
            server.local_addr()
        ),
        None => println!(
            "floor-burst Server listening on {} (TimeUs Free-Time)",
            server.local_addr()
        ),
    }
    let result = stop.await;
    server.shutdown().await;
    result.map_err(Into::into)
}

fn read_club(path: &Path) -> Result<String> {
    let kdl = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read club: {}", path.display()))?;
    ClubBlueprint::parse_kdl(&kdl)?;
    Ok(kdl)
}

const SEND_LEAD_US: i64 = 250_000;
const LIVE_CHUNK_FRAMES: u64 = 480;

fn frame_time(timeline: &Timeline, frame: u64) -> TimeUs {
    TimeUs(
        timeline.time_origin_us.0
            + ((frame as i128 * 1_000_000) / DEFAULT_SAMPLE_RATE as i128) as i64,
    )
}

async fn wait_until_host(target_us: i64) {
    let remaining = target_us - MachTimebase::system().now_micros();
    if remaining > 0 {
        tokio::time::sleep(Duration::from_micros(remaining as u64)).await;
    }
}

async fn run_feed(args: FeedArgs) -> Result<()> {
    let club = read_club(&args.club)?;
    let swap = args.swap_club.as_deref().map(read_club).transpose()?;
    let wav = args
        .wav
        .as_deref()
        .map(floor_burst::wav::read_wav_file)
        .transpose()?;
    if let Some(audio) = &wav {
        anyhow::ensure!(
            audio.sample_rate == DEFAULT_SAMPLE_RATE,
            "live feed requires a 48000 Hz WAV; got {} Hz",
            audio.sample_rate
        );
    }
    let feeder = BurstFeeder::connect(args.connect).await?;
    let origin = TimeUs(MachTimebase::system().now_micros() + 120_000);
    let effective_bpm = if wav.is_some() {
        args.bpm
    } else {
        Some(args.bpm.unwrap_or(128.0))
    };
    let timeline = match effective_bpm {
        Some(bpm) => Timeline::with_bpm(bpm, origin),
        None => Timeline::real_time(origin),
    };
    let total_frames = wav.as_ref().map_or_else(
        || {
            let micros_per_beat = timeline.tempo.expect("synth has BPM").micros_per_beat as u128;
            ((u128::from(args.beats) * micros_per_beat * u128::from(DEFAULT_SAMPLE_RATE))
                / 1_000_000) as u64
        },
        |audio| (audio.samples.len() / 2) as u64,
    );
    let result = async {
        feeder.set_timeline(timeline).await?;
        let tempo_desc =
            effective_bpm.map_or_else(|| "Free-Time".to_string(), |b| format!("{b} BPM"));
        println!(
            "Perform: {} ({tempo_desc}), {} frames{}",
            args.wav
                .as_ref()
                .map_or("synth".into(), |p| p.display().to_string()),
            total_frames,
            if args.repeat { " (loop)" } else { "" }
        );
        let mut seq = 0;
        let mut cycle_start = 0;
        let mut next_beat = 0_i64;
        loop {
            wait_until_host(frame_time(&timeline, cycle_start).0 - SEND_LEAD_US).await;
            feeder
                .feed_state(
                    CLUB_BLUEPRINT_SLOT,
                    frame_time(&timeline, cycle_start),
                    json!(club),
                )
                .await?;
            let swap_time = frame_time(&timeline, cycle_start + total_frames / 2);
            let mut swapped = false;
            let mut offset = 0;
            while offset < total_frames {
                let begin = frame_time(&timeline, cycle_start + offset);
                wait_until_host(begin.0 - SEND_LEAD_US).await;
                // Cues are sent only alongside the audio horizon, never the entire performance.
                if timeline.tempo.is_some() {
                    while timeline.from_beats(Beats(next_beat * MICROBEATS_PER_BEAT)) <= begin {
                        send_beat_cue(&feeder, &timeline, next_beat).await?;
                        next_beat += 1;
                    }
                }
                if !swapped && begin >= swap_time {
                    if let Some(kdl) = &swap {
                        feeder
                            .feed_state(CLUB_BLUEPRINT_SLOT, swap_time, json!(kdl))
                            .await?;
                    }
                    swapped = true;
                }
                let frames = LIVE_CHUNK_FRAMES.min(total_frames - offset);
                let samples = if let Some(audio) = &wav {
                    audio.samples[(offset * 2) as usize..((offset + frames) * 2) as usize].to_vec()
                } else {
                    let micros_per_beat =
                        timeline.tempo.expect("synth has BPM").micros_per_beat as f64;
                    let mut samples = Vec::with_capacity(frames as usize * 2);
                    for frame in offset..offset + frames {
                        let relative_us =
                            frame as f64 * 1_000_000.0 / f64::from(DEFAULT_SAMPLE_RATE);
                        let beat_pos = relative_us / micros_per_beat;
                        let (l, r) = synthesize_club_frame_s24(
                            beat_pos,
                            beat_pos.fract() * micros_per_beat / 1_000_000.0,
                            beat_pos.floor() as u32,
                            args.beats,
                        );
                        samples.extend([l, r]);
                    }
                    samples
                };
                if seq % 10 == 0 && !samples.is_empty() {
                    let mut sq_sum = 0.0_f64;
                    let mut peak = 0.0_f64;
                    for &s in &samples {
                        let v = f64::from(s24_to_f32(s).abs());
                        sq_sum += v * v;
                        peak = peak.max(v);
                    }
                    let rms = (sq_sum / (samples.len() as f64)).sqrt();
                    let sig = EnergySignal {
                        rms,
                        peak,
                        selected_track: 0,
                        active_tracks: Vec::new(),
                    };
                    feeder
                        .feed_state(ENERGY_SLOT, begin, serde_json::to_value(sig)?)
                        .await?;
                }
                let chunk = AudioChunk::from_s24_frames(
                    seq,
                    begin,
                    timeline.to_beats(begin),
                    DEFAULT_SAMPLE_RATE,
                    2,
                    &samples,
                );
                feeder.feed_audio(&chunk).await?;
                seq += 1;
                offset += frames;
            }
            let end = frame_time(&timeline, cycle_start + total_frames);
            // A very short WAV may have its swap/cue inside the last partial chunk.
            wait_until_host(end.0 - SEND_LEAD_US).await;
            if timeline.tempo.is_some() {
                while timeline.from_beats(Beats(next_beat * MICROBEATS_PER_BEAT)) < end {
                    send_beat_cue(&feeder, &timeline, next_beat).await?;
                    next_beat += 1;
                }
            }
            if !swapped && let Some(kdl) = &swap {
                feeder
                    .feed_state(CLUB_BLUEPRINT_SLOT, swap_time, json!(kdl))
                    .await?;
            }
            if !args.repeat {
                wait_until_host(end.0 + 100_000).await;
                println!("Performance finished: {seq} audio chunks");
                break;
            }
            cycle_start += total_frames;
        }
        Ok::<_, anyhow::Error>(())
    };
    let result = tokio::select! {
        result = result => result,
        signal = tokio::signal::ctrl_c() => signal.map_err(Into::into),
    };
    feeder.close().await;
    result
}

async fn send_beat_cue(feeder: &BurstFeeder, timeline: &Timeline, beat: i64) -> Result<()> {
    let at = timeline.from_beats(Beats(beat * MICROBEATS_PER_BEAT));
    let (color, camera, intensity) = match beat % 4 {
        0 => ("#00b4d8", "wide", 1.8),
        1 => ("#3a86ff", "orbit", 2.4),
        2 => ("#ffd166", "drop-closeup", 4.2),
        _ => ("#ffffff", "orbit", 3.0),
    };
    for (slot, value) in [
        (
            "stage",
            json!({"beat": beat + 1, "color": color, "intensity": intensity, "rot_y": beat as f64 * 15., "pulse": 1.}),
        ),
        (
            "laser",
            json!({"color": color, "intensity": intensity * 1.1, "pulse": 0.8}),
        ),
        (
            "floor",
            json!({"color": "#13293d", "intensity": intensity * 0.7}),
        ),
        ("camera", json!({"rig": camera})),
    ] {
        feeder.feed_state(slot, at, value).await?;
    }
    Ok(())
}

fn send_viewer_line(output: &mut impl Write, line: &str) -> std::io::Result<bool> {
    match writeln!(output, "{line}").and_then(|()| output.flush()) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(false),
        Err(error) => Err(error),
    }
}

async fn run_view(args: ViewArgs) -> Result<()> {
    let fallback = ClubBlueprint::parse_kdl(&read_club(&args.club)?)?;
    let mut viewer =
        BurstViewer::join_as(args.connect, args.latency_ms as i64 * 1000, args.name).await?;
    let result = async {
        let hw = if args.mute {
            None
        } else {
            Some(viewer.start_coreaudio_output()?)
        };
        let mut window = if args.window {
            Some(LiveWindow::spawn()?)
        } else {
            None
        };
        println!(
            "Viewer joined {} ({})",
            args.connect,
            if args.mute { "mute" } else { "CoreAudio" }
        );
        let start = std::time::Instant::now();
        let mut last_beat = None;
        let mut tick = tokio::time::interval(Duration::from_millis(16));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let run = async {
            loop {
                tick.tick().await;
                if args
                    .duration_secs
                    .is_some_and(|secs| start.elapsed() >= Duration::from_secs(secs))
                {
                    break;
                }
                if args.mute {
                    // Zero-length output still reclaims expired chunks and publishes host - latency.
                    viewer.render_coreaudio_frame(MachTimebase::system().now_micros(), 0, &mut []);
                }
                let frame = viewer.evaluate_current_scene(&fallback);
                if let Some(window) = window.as_mut() {
                    if window.child.try_wait()?.is_some() {
                        break;
                    }
                    let pose = if window.pose_rx.has_changed().unwrap_or(false) {
                        window.pose_rx.borrow_and_update().clone()
                    } else {
                        None
                    };
                    if let Some(WindowInput::Move { pos, yaw_deg }) = pose {
                        viewer.send_pose(pos, yaw_deg).await?;
                    }
                    if !send_viewer_line(&mut window.stdin, &serde_json::to_string(&frame)?)? {
                        break;
                    }
                }
                if frame.tempo_bpm.is_some() {
                    let beat = frame.beat.floor() as i64;
                    if last_beat != Some(beat) {
                        println!(
                            "club='{}' beat={:.2} camera='{}' playhead={}us",
                            frame.club_name,
                            frame.beat,
                            frame.active_camera.id,
                            frame.playhead_time_us
                        );
                        last_beat = Some(beat);
                    }
                } else {
                    let sec = frame.elapsed_sec.floor() as i64;
                    if last_beat != Some(sec) {
                        println!(
                            "club='{}' time={:.2}s(free) camera='{}' playhead={}us",
                            frame.club_name,
                            frame.elapsed_sec,
                            frame.active_camera.id,
                            frame.playhead_time_us
                        );
                        last_beat = Some(sec);
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        let result = tokio::select! {
            result = run => result,
            signal = tokio::signal::ctrl_c() => signal.map_err(Into::into),
        };
        drop(window);
        if let Some(hw) = hw {
            hw.stop();
        }
        result
    }
    .await;
    viewer.close().await;
    result
}

#[derive(Clone, Debug, serde::Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WindowInput {
    Move { pos: [f32; 3], yaw_deg: f32 },
}

fn read_window_poses(
    reader: impl std::io::BufRead,
    tx: tokio::sync::watch::Sender<Option<WindowInput>>,
) {
    for line in reader.lines() {
        let Ok(line) = line else {
            break;
        };
        if let Ok(input @ WindowInput::Move { pos, yaw_deg }) =
            serde_json::from_str::<WindowInput>(&line)
            && floor_burst::presence::valid_pose(pos, yaw_deg)
        {
            tx.send_replace(Some(input));
        }
    }
}

struct LiveWindow {
    child: Child,
    stdin: ChildStdin,
    pose_rx: tokio::sync::watch::Receiver<Option<WindowInput>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl LiveWindow {
    fn spawn() -> Result<Self> {
        let (mut child, stdin) = spawn_macos_3d_viewer(None, None, true)?;
        let stdout = child.stdout.take().context("viewer stdout pipe missing")?;
        let (tx, pose_rx) = tokio::sync::watch::channel(None);
        let reader =
            std::thread::spawn(move || read_window_poses(std::io::BufReader::new(stdout), tx));
        Ok(Self {
            child,
            stdin,
            pose_rx,
            reader: Some(reader),
        })
    }
}

impl Drop for LiveWindow {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "QUIT");
        let _ = self.stdin.flush();
        // Bound cleanup even if the native renderer is no longer reading stdin.
        for _ in 0..20 {
            if self.child.try_wait().ok().flatten().is_some() {
                if let Some(reader) = self.reader.take() {
                    let _ = reader.join();
                }
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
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
        follow_self: false,
    }) {
        Command::Server { listen, bpm } => run_server(&listen, bpm).await?,
        Command::Feed(args) => run_feed(args).await?,
        Command::View(args) => run_view(args).await?,
        Command::Demo {
            bpm,
            beats,
            club,
            swap_club,
            window,
            snapshot,
            record,
            follow_self,
        } => {
            run_demo(
                bpm,
                beats,
                club,
                swap_club,
                window,
                snapshot,
                record,
                follow_self,
            )
            .await?
        }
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

fn spawn_macos_3d_viewer(
    snapshot: Option<&PathBuf>,
    record_frames_dir: Option<&Path>,
    live_input: bool,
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
    cmd.stdout(if live_input {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    let mut child = cmd.spawn().context("failed to spawn FloorBurstViewer")?;
    let mut stdin = child.stdin.take().context("failed to open viewer stdin")?;
    let mesh = json!({"kind":"avatar_mesh", "mesh":floor_burst::avatar::rounded_tetrahedron()});
    if let Err(error) = writeln!(stdin, "{mesh}").and_then(|()| stdin.flush()) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error.into());
    }
    Ok((child, stdin))
}

// Explicit demo fixtures, not network participants. Recording and live demo
// use the same evaluated avatars as the interactive viewer.
#[cfg(test)]
fn demo_divers() -> Vec<floor_burst::presence::EvaluatedDiver> {
    demo_divers_at(0.0)
}

fn demo_divers_at(beat: f64) -> Vec<floor_burst::presence::EvaluatedDiver> {
    let t = beat * PI / 8.0;
    let stage_focus = [0.25 * t.sin(), -2.2];
    [
        (-1.5 * t.cos(), 3.0 - 0.55 * t.sin(), "#36d6ff"),
        (-0.9 * t.sin(), 3.5 + 0.75 * (1.0 - t.cos()), "#ff73c6"),
        (1.5 * t.cos(), 3.0 + 0.55 * t.sin(), "#a4ff83"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (x, z, color))| {
        let dx = stage_focus[0] - x;
        let dz = stage_focus[1] - z;
        let yaw_deg = (-dx).atan2(-dz).to_degrees();
        floor_burst::presence::EvaluatedDiver {
            diver_id: i as u64 + 1,
            display_name: format!("demo-{:04}", i + 1),
            identity_kind: "guest".into(),
            pos: [x, 0., z],
            yaw_deg,
            color: color.into(),
            is_self: i == 0,
        }
    })
    .collect()
}

#[allow(clippy::too_many_arguments)]
async fn run_demo(
    bpm: f64,
    total_beats: u32,
    club_path: PathBuf,
    swap_club_path: Option<PathBuf>,
    open_window: bool,
    snapshot: Option<PathBuf>,
    record_mp4: Option<PathBuf>,
    follow_self: bool,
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
            false,
        )?)
    } else {
        None
    };

    let tb = MachTimebase::system();
    let origin_us = tb.now_micros() + 100_000;
    let timeline = Timeline::with_bpm(bpm, TimeUs(origin_us));
    let micros_per_beat = timeline.tempo.expect("demo uses BPM").micros_per_beat;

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
    let total_duration_us = (total_beats as i64) * micros_per_beat;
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
            let time_in_beat_sec = (beat_pos.fract() * (micros_per_beat as f64)) / 1_000_000.0;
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

            let mut scene_frame =
                evaluate_scene(active_club, &timeline, frame_time_us, &frame_slots);
            scene_frame.divers = demo_divers_at(scene_frame.beat.max(0.0));
            scene_frame.follow_self = follow_self.then_some(true);
            if let Some((_, ref mut stdin)) = viewer_proc
                && let Ok(line) = serde_json::to_string(&scene_frame)
            {
                let _ = writeln!(stdin, "{line}");
                let _ = stdin.flush();
            }

            if beat_idx != last_logged_beat {
                last_logged_beat = beat_idx;
                let cam_label = if follow_self {
                    "follow-self [C]"
                } else {
                    scene_frame.active_camera.id.as_str()
                };
                println!(
                    "🔊 [CoreAudio + 3D Recording] club='{}' (@{}) | beat {:.2} | cam='{}' | entities={}",
                    scene_frame.club_name,
                    scene_frame.owner,
                    scene_frame.beat + 1.0,
                    cam_label,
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
            let mut scene_frame = viewer.evaluate_current_scene(&initial_club);
            scene_frame.divers = demo_divers_at(scene_frame.beat.max(0.0));
            scene_frame.follow_self = follow_self.then_some(true);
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::BufWriter;

    #[test]
    fn recorded_demo_has_a_small_floor_crowd_and_one_follow_target() {
        let divers = demo_divers();
        assert_eq!(divers.len(), 3);
        assert_eq!(divers.iter().filter(|d| d.is_self).count(), 1);
        for (i, d) in divers.iter().enumerate() {
            assert!(!d.display_name.is_empty());
            assert!(floor_burst::presence::valid_pose(
                d.pos.map(|v| v as f32),
                d.yaw_deg as f32
            ));
            for other in &divers[i + 1..] {
                assert_ne!(d.diver_id, other.diver_id);
                assert_ne!(d.pos, other.pos);
            }
        }
    }

    // Memory: mem_1ChaorEGt2HqhwC65GagKc
    #[test]
    fn demo_cli_accepts_follow_self_and_animates_floor_divers_safely() {
        let cli = Cli::try_parse_from(["floor-burst", "demo", "--follow-self", "--beats", "16"])
            .expect("demo --follow-self should parse");
        match cli.command {
            Some(Command::Demo {
                follow_self, beats, ..
            }) => {
                assert!(follow_self);
                assert_eq!(beats, 16);
            }
            _ => panic!("expected Demo command"),
        }

        let start_self = demo_divers_at(0.0)
            .into_iter()
            .find(|d| d.is_self)
            .expect("self diver at beat 0");
        let mid_self = demo_divers_at(4.0)
            .into_iter()
            .find(|d| d.is_self)
            .expect("self diver at beat 4");
        assert_ne!(
            start_self.pos, mid_self.pos,
            "self diver should glide across the floor as beats advance"
        );

        for step in 0..=64 {
            let beat = (step as f64) * 0.25;
            let divers = demo_divers_at(beat);
            assert_eq!(divers.len(), 3);
            assert_eq!(divers.iter().filter(|d| d.is_self).count(), 1);
            for (i, d) in divers.iter().enumerate() {
                assert!(floor_burst::presence::valid_pose(
                    d.pos.map(|v| v as f32),
                    d.yaw_deg as f32
                ));
                assert!(
                    d.pos[2] >= 2.2,
                    "diver {} z={} must stay clear of starlight-arena center-stage (z <= 1.1)",
                    d.display_name,
                    d.pos[2]
                );
                for other in &divers[i + 1..] {
                    let dx = d.pos[0] - other.pos[0];
                    let dz = d.pos[2] - other.pos[2];
                    let dist = (dx * dx + dz * dz).sqrt();
                    assert!(
                        dist >= 1.0,
                        "divers collided at beat {beat}: {} vs {} dist={dist}",
                        d.display_name,
                        other.display_name
                    );
                }
            }
        }
    }

    // Memory: mem_1Chabj6D7EXF5maDguFD2U
    #[test]
    fn native_stdout_keeps_latest_valid_pose_and_ignores_noise() {
        let (tx, rx) = tokio::sync::watch::channel(None);
        let input = concat!(
            "renderer diagnostic\n",
            "{\"kind\":\"move\",\"pos\":[0,0,3],\"yaw_deg\":0}\n",
            "{\"kind\":\"move\",\"pos\":[2,0,4],\"yaw_deg\":90}\n",
            "{\"kind\":\"move\",\"pos\":[200,0,4],\"yaw_deg\":90}\n",
            "{\"kind\":\"other\",\"pos\":[9,0,4],\"yaw_deg\":90}\n",
        );
        read_window_poses(std::io::Cursor::new(input), tx);
        assert_eq!(
            *rx.borrow(),
            Some(WindowInput::Move {
                pos: [2., 0., 4.],
                yaw_deg: 90.
            })
        );
    }

    // Memory: mem_1ChaRYA6npD2rGb3zUmGsi
    #[test]
    fn closed_viewer_pipe_is_normal_exit_for_write_and_flush() {
        let mut child = ProcessCommand::new("/usr/bin/true")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        assert!(child.wait().unwrap().success());
        assert!(!send_viewer_line(&mut stdin, "{}").expect("write BrokenPipe is normal shutdown"));
        let mut buffered = BufWriter::new(stdin);
        assert!(
            !send_viewer_line(&mut buffered, "{}").expect("flush BrokenPipe is normal shutdown")
        );
    }

    #[test]
    fn viewer_line_is_flushed_and_other_io_errors_are_not_hidden() {
        let mut output = Vec::new();
        assert!(send_viewer_line(&mut output, "{}").unwrap());
        assert_eq!(output, b"{}\n");
        let mut read_only = std::fs::File::open("/dev/null").unwrap();
        assert!(send_viewer_line(&mut read_only, "{}").is_err());
    }

    // Memory: mem_1Chc6NFZiiBVWEyFavb9Eg
    #[test]
    fn server_and_wav_feed_default_to_free_time_when_bpm_is_omitted() {
        let server_cli = Cli::try_parse_from(["floor-burst", "server"]).unwrap();
        match server_cli.command {
            Some(Command::Server { bpm, .. }) => assert_eq!(bpm, None),
            _ => panic!("expected Server command"),
        }
        let feed_cli = Cli::try_parse_from(["floor-burst", "feed", "--wav", "live.wav"]).unwrap();
        match feed_cli.command {
            Some(Command::Feed(args)) => assert_eq!(args.bpm, None),
            _ => panic!("expected Feed command"),
        }
    }
}
