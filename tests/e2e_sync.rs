//! End-to-End 同期テスト:
//! Feeder ──(QUIC)──▶ BurstServer ──(QUIC Reliable State Lane + Reliable Audio Lane)──▶ BurstViewer
//! CoreAudio 出力時刻（`mHostTime + outputLatency`）基準で 24-bit / 48kHz Audio と空間状態が完全同期することを検証する。
//! Memory: `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::time::Duration;

use floor_burst::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE, s24_to_f32};
use floor_burst::timeline::{Beats, MICROBEATS_PER_BEAT, Tempo, TimeUs, Timeline};
use floor_burst::transport::{BurstFeeder, BurstServer, BurstViewer};
use serde_json::json;

#[tokio::test]
async fn e2e_feeder_server_viewer_synchronizes_24_48_audio_and_timed_field_state() {
    let initial_timeline = Timeline {
        tempo: Tempo::from_bpm(128.0),
        beat_origin: Beats(0),
        time_origin_us: TimeUs(1_000_000),
    };

    // 1. Start Field Server (BurstServer) on localhost ephemeral UDP port
    let server = BurstServer::start("127.0.0.1:0", initial_timeline)
        .await
        .expect("server should start");
    let addr = server.local_addr();

    // 2. Connect Feeder and push initial spatial state ("light" = "intro-blue" at t = 1_000_000)
    let feeder = BurstFeeder::connect(addr)
        .await
        .expect("feeder should connect");
    feeder
        .feed_state("light", TimeUs(1_000_000), json!("intro-blue"))
        .await
        .expect("initial state feed should succeed");

    // 3. Viewer joins (Late Joiner receives current Timeline + snapshot {"light": "intro-blue"})
    let mut viewer = BurstViewer::join(addr, 50_000)
        .await
        .expect("viewer should join");
    assert_eq!(viewer.timeline(), initial_timeline);
    assert_eq!(
        viewer
            .current_state()
            .get("light")
            .map(|v| v.value.clone()),
        Some(json!("intro-blue"))
    );

    // 4. Feeder sends a timed state transition ("light" = "drop-gold-burst" scheduled at t = 1_010_000)
    //    and two 10ms (480 frames @ 48kHz) 24-bit PCM AudioChunks:
    //    - chunk 0: [1_000_000 .. 1_010_000) amplitude +200_000 / -200_000
    //    - chunk 1: [1_010_000 .. 1_020_000) amplitude +700_000 / -700_000 (the beat drop!)
    feeder
        .feed_state("light", TimeUs(1_010_000), json!("drop-gold-burst"))
        .await
        .expect("scheduled drop state should succeed");

    let mut samples_0 = Vec::with_capacity(480 * 2);
    let mut samples_1 = Vec::with_capacity(480 * 2);
    for _ in 0..480 {
        samples_0.push(200_000);
        samples_0.push(-200_000);
        samples_1.push(700_000);
        samples_1.push(-700_000);
    }

    let chunk0 = AudioChunk::from_s24_frames(
        0,
        TimeUs(1_000_000),
        initial_timeline.to_beats(TimeUs(1_000_000)),
        DEFAULT_SAMPLE_RATE,
        DEFAULT_CHANNELS,
        &samples_0,
    );
    let chunk1 = AudioChunk::from_s24_frames(
        1,
        TimeUs(1_010_000),
        initial_timeline.to_beats(TimeUs(1_010_000)),
        DEFAULT_SAMPLE_RATE,
        DEFAULT_CHANNELS,
        &samples_1,
    );

    feeder
        .feed_audio(&chunk0)
        .await
        .expect("chunk0 feed should succeed");
    feeder
        .feed_audio(&chunk1)
        .await
        .expect("chunk1 feed should succeed");

    // Wait until Viewer has received both audio chunks and the scheduled state over QUIC
    viewer
        .wait_for_audio_chunks(2, Duration::from_secs(3))
        .await
        .expect("viewer should receive 2 audio chunks");
    viewer
        .wait_for_pending_state(Duration::from_secs(3))
        .await
        .expect("viewer should receive scheduled state update");

    // 5. Simulate CoreAudio callback #1 at target_begin = 1_000_000 us
    //    (m_host_time_us = 1_040_000, output_latency_us = 10_000, jitter_offset = 50_000 -> 1_000_000)
    let mut out_buf = vec![0.0_f32; 480 * 2];
    let frames_1 = viewer.render_coreaudio_frame(1_040_000, 10_000, &mut out_buf);
    assert_eq!(frames_1, 480);
    assert!((out_buf[0] - s24_to_f32(200_000)).abs() < 1e-6);
    // At t = 1_000_000 us, spatial state must still be "intro-blue"!
    let state_1 = viewer.sync_spatial_state();
    assert_eq!(state_1.get("light").unwrap().value, json!("intro-blue"));

    // 6. Simulate CoreAudio callback #2 at target_begin = 1_010_000 us (10ms later -> the beat drop!)
    let frames_2 = viewer.render_coreaudio_frame(1_050_000, 10_000, &mut out_buf);
    assert_eq!(frames_2, 480);
    assert!((out_buf[0] - s24_to_f32(700_000)).abs() < 1e-6);
    // At t = 1_010_000 us, spatial state switches in lockstep with the audio drop to "drop-gold-burst"!
    let state_2 = viewer.sync_spatial_state();
    assert_eq!(
        state_2.get("light").unwrap().value,
        json!("drop-gold-burst")
    );
    assert!(state_2.get("light").unwrap().at_beats.0 > 0 * MICROBEATS_PER_BEAT);

    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
}
