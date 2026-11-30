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
        viewer.current_state().get("light").map(|v| v.value.clone()),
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
    assert!(state_2.get("light").unwrap().at_beats.0 > MICROBEATS_PER_BEAT / 100);

    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn e2e_quic_to_real_macos_coreaudio_hardware_callback_synchronizes_state() {
    use floor_burst::macos_audio::MachTimebase;

    let tb = MachTimebase::system();
    let origin_us = tb.now_micros() + 30_000;
    let initial_timeline = Timeline {
        tempo: Tempo::from_bpm(128.0),
        beat_origin: Beats(0),
        time_origin_us: TimeUs(origin_us),
    };

    let server = BurstServer::start("127.0.0.1:0", initial_timeline)
        .await
        .expect("server should start");
    let addr = server.local_addr();

    let feeder = BurstFeeder::connect(addr)
        .await
        .expect("feeder should connect");
    feeder
        .feed_state("stage", TimeUs(origin_us - 30_000), json!("pre-drop"))
        .await
        .expect("initial state");

    let mut viewer = BurstViewer::join(addr, 20_000)
        .await
        .expect("viewer should join");

    // Schedule state change at origin_us + 20ms and feed 15 chunks (150ms) of 24/48 audio
    let drop_time_us = TimeUs(origin_us + 20_000);
    feeder
        .feed_state("stage", drop_time_us, json!("live-drop-active"))
        .await
        .expect("drop state");

    let quiet_frame = vec![40_000_i32; 480 * 2];
    for seq in 0..15_u64 {
        let t_us = TimeUs(origin_us + (seq as i64) * 10_000);
        let chunk = AudioChunk::from_s24_frames(
            seq,
            t_us,
            initial_timeline.to_beats(t_us),
            DEFAULT_SAMPLE_RATE,
            DEFAULT_CHANNELS,
            &quiet_frame,
        );
        feeder.feed_audio(&chunk).await.expect("feed audio");
    }

    viewer
        .wait_for_audio_chunks(15, Duration::from_secs(3))
        .await
        .expect("receive audio chunks");
    viewer
        .wait_for_pending_state(Duration::from_secs(3))
        .await
        .expect("receive pending state");

    // Start real macOS CoreAudio output unit on Viewer
    let hw_out = viewer
        .start_coreaudio_output()
        .expect("start real CoreAudio output");

    // Wait up to 500ms for real CoreAudio hardware thread to play past drop_time_us
    let start = std::time::Instant::now();
    let mut synced_drop = false;
    while start.elapsed() < Duration::from_millis(500) {
        let state = viewer.sync_spatial_state();
        if state.get("stage").map(|v| &v.value) == Some(&json!("live-drop-active"))
            && hw_out.rendered_frames_total() > 0
        {
            synced_drop = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    assert!(
        synced_drop,
        "expected real CoreAudio callback to render frames (got {}) and advance playhead ({:?}) past drop_time_us ({:?})",
        hw_out.rendered_frames_total(),
        viewer.playhead_time_us(),
        drop_time_us
    );

    hw_out.stop();
    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn e2e_replaceable_club_blueprint_swaps_entities_and_cameras_on_beat_drop() {
    use floor_burst::club::{CLUB_BLUEPRINT_SLOT, ClubBlueprint};

    let underground_kdl = include_str!("../clubs/underground-floor.kdl");
    let arena_kdl = include_str!("../clubs/live-arena.kdl");
    let fallback_club = ClubBlueprint::parse_kdl(underground_kdl).unwrap();

    let timeline = Timeline {
        tempo: Tempo::from_bpm(120.0), // 500_000 us per beat
        beat_origin: Beats(0),
        time_origin_us: TimeUs(1_000_000),
    };

    let server = BurstServer::start("127.0.0.1:0", timeline)
        .await
        .expect("server start");
    let addr = server.local_addr();

    let feeder = BurstFeeder::connect(addr).await.expect("feeder connect");
    // Initial club is mako-underground
    feeder
        .feed_state(
            CLUB_BLUEPRINT_SLOT,
            TimeUs(1_000_000),
            json!(underground_kdl),
        )
        .await
        .expect("feed initial club");
    feeder
        .feed_state("camera", TimeUs(1_000_000), json!({ "rig": "wide" }))
        .await
        .expect("feed initial camera");

    let mut viewer = BurstViewer::join(addr, 50_000).await.expect("viewer join");

    // At t = 1_500_000 us (Beat 1.0), hot-swap the field's club to starlight-arena and camera to drop-closeup!
    feeder
        .feed_state(CLUB_BLUEPRINT_SLOT, TimeUs(1_500_000), json!(arena_kdl))
        .await
        .expect("feed swap club");
    feeder
        .feed_state(
            "camera",
            TimeUs(1_500_000),
            json!({ "rig": "drop-closeup" }),
        )
        .await
        .expect("feed drop camera");

    let samples = vec![300_000_i32; 480 * 2];
    let c0 = AudioChunk::from_s24_frames(
        0,
        TimeUs(1_000_000),
        Beats(0),
        DEFAULT_SAMPLE_RATE,
        DEFAULT_CHANNELS,
        &samples,
    );
    let c1 = AudioChunk::from_s24_frames(
        1,
        TimeUs(1_500_000),
        Beats(MICROBEATS_PER_BEAT),
        DEFAULT_SAMPLE_RATE,
        DEFAULT_CHANNELS,
        &samples,
    );
    feeder.feed_audio(&c0).await.unwrap();
    feeder.feed_audio(&c1).await.unwrap();

    viewer
        .wait_for_audio_chunks(2, Duration::from_secs(3))
        .await
        .unwrap();
    viewer
        .wait_for_pending_state(Duration::from_secs(3))
        .await
        .unwrap();

    let mut out = vec![0.0_f32; 480 * 2];

    // 1. At playhead = 1_000_000 us, Viewer renders mako-underground with dj-monolith and wide camera
    viewer.render_coreaudio_frame(1_040_000, 10_000, &mut out);
    let scene_1 = viewer.evaluate_current_scene(&fallback_club);
    assert_eq!(scene_1.club_name, "mako-underground");
    assert_eq!(scene_1.owner, "mako");
    assert_eq!(scene_1.active_camera.id, "wide");
    assert!(scene_1.entities.iter().any(|e| e.id == "dj-monolith"));

    // 2. At playhead = 1_500_000 us, Viewer seamlessly switches to starlight-arena with star-crest and drop-closeup camera!
    viewer.render_coreaudio_frame(1_540_000, 10_000, &mut out);
    let scene_2 = viewer.evaluate_current_scene(&fallback_club);
    assert_eq!(scene_2.club_name, "starlight-arena");
    assert_eq!(scene_2.owner, "knight-order");
    assert_eq!(scene_2.active_camera.id, "drop-closeup");
    assert!(scene_2.entities.iter().any(|e| e.id == "star-crest"));

    feeder.close().await;
    viewer.close().await;
    server.shutdown().await;
}
