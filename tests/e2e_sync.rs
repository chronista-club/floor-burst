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
    let initial_timeline = Timeline::with_bpm(128.0, TimeUs(1_000_000));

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
    let initial_origin_us = tb.now_micros();
    let initial_timeline = Timeline::with_bpm(128.0, TimeUs(initial_origin_us));

    let server = BurstServer::start("127.0.0.1:0", initial_timeline)
        .await
        .expect("server should start");
    let addr = server.local_addr();

    let feeder = BurstFeeder::connect(addr)
        .await
        .expect("feeder should connect");
    let mut viewer = BurstViewer::join(addr, 20_000)
        .await
        .expect("viewer should join");
    // Device creation may take longer than the entire old 150ms fixture.
    // Establish the performance origin only after the output unit is running.
    let hw_out = viewer
        .start_coreaudio_output()
        .expect("start real CoreAudio output");
    let origin_us = tb.now_micros() + 150_000;
    let timeline = Timeline {
        time_origin_us: TimeUs(origin_us),
        ..initial_timeline
    };
    feeder.set_timeline(timeline).await.unwrap();
    feeder
        .feed_state("stage", TimeUs(origin_us - 30_000), json!("pre-drop"))
        .await
        .unwrap();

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
            timeline.to_beats(t_us),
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

    // Wait up to 2s for real CoreAudio hardware thread to play past drop_time_us
    let start = std::time::Instant::now();
    let mut synced_drop = false;
    while start.elapsed() < Duration::from_secs(2) {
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

    let timeline = Timeline::with_bpm(120.0, TimeUs(1_000_000));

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

// Memory: mem_1ChaRYA6npD2rGb3zUmGsi
#[tokio::test]
async fn e2e_timeline_update_reaches_existing_and_late_viewers() {
    let initial = Timeline::with_bpm(128., TimeUs(1_000_000));
    let updated = Timeline {
        tempo: Some(Tempo::from_bpm(100.)),
        beat_origin: Beats(2_000_000),
        time_origin_us: TimeUs(2_000_000),
    };
    let server = BurstServer::start("127.0.0.1:0", initial).await.unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    let viewer = BurstViewer::join(server.local_addr(), 40_000)
        .await
        .unwrap();
    feeder.set_timeline(updated).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while viewer.timeline() != updated {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("existing viewer receives new timeline");
    let late = BurstViewer::join(server.local_addr(), 40_000)
        .await
        .unwrap();
    assert_eq!(late.timeline(), updated);
    let invalid = Timeline {
        tempo: Some(Tempo { micros_per_beat: 0 }),
        ..updated
    };
    assert!(feeder.set_timeline(invalid).await.is_err());
    assert_eq!(late.timeline(), updated);
    late.close().await;
    viewer.close().await;
    feeder.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn e2e_late_join_wav_replays_cache_then_live_with_identical_audio_and_scene() {
    use floor_burst::club::{CLUB_BLUEPRINT_SLOT, ClubBlueprint};
    use floor_burst::wav::{read_wav_file, write_s24le_wav};
    let initial = Timeline::with_bpm(128., TimeUs(0));
    let timeline = Timeline::with_bpm(120., TimeUs(1_000_000));
    let server = BurstServer::start("127.0.0.1:0", initial).await.unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    let mut first = BurstViewer::join(server.local_addr(), 40_000)
        .await
        .unwrap();
    feeder.set_timeline(timeline).await.unwrap();
    let club = include_str!("../clubs/live-arena.kdl");
    let fallback =
        ClubBlueprint::parse_kdl(include_str!("../clubs/underground-floor.kdl")).unwrap();
    feeder
        .feed_state(CLUB_BLUEPRINT_SLOT, TimeUs(1_000_000), json!(club))
        .await
        .unwrap();
    feeder
        .feed_state(
            "stage",
            TimeUs(1_000_000),
            json!({"intensity": 1., "color":"#112233"}),
        )
        .await
        .unwrap();
    // A future cue is already in flight when the second viewer joins.
    let last = feeder
        .feed_state(
            "stage",
            TimeUs(1_030_000),
            json!({"intensity": 4., "color":"#ffffff"}),
        )
        .await
        .unwrap();
    let samples: Vec<i32> = (0..480 * 2 * 5)
        .map(|i| ((i * 313) % 1_000_000) - 500_000)
        .collect();
    let path = std::env::temp_dir().join(format!("floor-burst-late-{}.wav", std::process::id()));
    write_s24le_wav(&path, &samples, 48_000, 2).unwrap();
    let chunks = read_wav_file(&path)
        .unwrap()
        .chunks(&timeline, 480)
        .unwrap();
    std::fs::remove_file(path).unwrap();
    for c in &chunks[..3] {
        feeder.feed_audio(c).await.unwrap();
    }
    first
        .wait_for_audio_chunks(3, Duration::from_secs(2))
        .await
        .unwrap();
    let mut late = BurstViewer::join(server.local_addr(), 40_000)
        .await
        .unwrap();
    assert_eq!(late.timeline(), timeline);
    // Cache alone, without additional ingest, must be available.
    late.wait_for_audio_chunks(3, Duration::from_secs(2))
        .await
        .expect("late viewer gets cached audio");
    for c in &chunks[3..] {
        feeder.feed_audio(c).await.unwrap();
    }
    first
        .wait_for_audio_chunks(5, Duration::from_secs(2))
        .await
        .unwrap();
    late.wait_for_audio_chunks(5, Duration::from_secs(2))
        .await
        .unwrap();
    // Ensure the state lane is caught up independently of the audio lane.
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            first.render_coreaudio_frame(1_040_000, 0, &mut []);
            if first.timeline() == timeline
                && first.current_state().contains_key(CLUB_BLUEPRINT_SLOT)
                && first.evaluate_current_scene(&fallback).divers.len() == 2
            {
                break;
            }
            first.sync_spatial_state();
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    for (i, c) in chunks.iter().enumerate() {
        let mut a = vec![0.; 960];
        let mut b = vec![0.; 960];
        assert_eq!(
            first.render_coreaudio_frame(c.begin_time_us.0 + 40_000, 0, &mut a),
            480
        );
        assert_eq!(
            late.render_coreaudio_frame(c.begin_time_us.0 + 40_000, 0, &mut b),
            480
        );
        assert_eq!(a, b, "waveform mismatch at chunk {i}");
        let expected: Vec<_> = samples[i * 960..(i + 1) * 960]
            .iter()
            .map(|&s| s24_to_f32(s))
            .collect();
        assert_eq!(a, expected);
        let mut scene = first.evaluate_current_scene(&fallback);
        let mut late_scene = late.evaluate_current_scene(&fallback);
        // Viewer-local identity is deliberately different; the shared scene and
        // every Diver's identity/pose/color must still agree.
        assert_eq!(
            scene
                .divers
                .iter()
                .filter(|d| d.is_self)
                .map(|d| d.diver_id)
                .collect::<Vec<_>>(),
            vec![first.self_diver_id()]
        );
        assert_eq!(
            late_scene
                .divers
                .iter()
                .filter(|d| d.is_self)
                .map(|d| d.diver_id)
                .collect::<Vec<_>>(),
            vec![late.self_diver_id()]
        );
        for diver in scene.divers.iter_mut().chain(late_scene.divers.iter_mut()) {
            diver.is_self = false;
        }
        assert_eq!(scene, late_scene, "shared scene mismatch at chunk {i}");
        assert_eq!(scene.club_name, "starlight-arena");
        let intensity = first.current_state()["stage"].value["intensity"]
            .as_f64()
            .unwrap();
        assert_eq!(intensity, if i < 3 { 1. } else { 4. });
    }
    assert_eq!(late.current_state()["stage"].rev, last.rev);
    first.close().await;
    late.close().await;
    feeder.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn e2e_audio_cache_is_bounded_and_accepts_sequence_restart() {
    use floor_burst::transport::RECENT_AUDIO_CHUNKS;
    let initial = Timeline::with_bpm(128., TimeUs(1_000_000));
    let server = BurstServer::start("127.0.0.1:0", initial).await.unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    for seq in 0..70 {
        let t = TimeUs(1_000_000 + seq as i64 * 10_000);
        feeder
            .feed_audio(&AudioChunk::from_s24_frames(
                seq,
                t,
                initial.to_beats(t),
                48_000,
                2,
                &vec![seq as i32; 960],
            ))
            .await
            .unwrap();
    }
    let mut viewer = BurstViewer::join(server.local_addr(), 0).await.unwrap();
    viewer
        .wait_for_audio_chunks(RECENT_AUDIO_CHUNKS, Duration::from_secs(2))
        .await
        .unwrap();
    assert!(
        viewer
            .wait_for_audio_chunks(RECENT_AUDIO_CHUNKS + 1, Duration::from_millis(30))
            .await
            .is_err()
    );
    let mut out = vec![0.; 960];
    assert_eq!(viewer.render_coreaudio_frame(1_060_000, 0, &mut out), 480);
    assert_eq!(out[0], s24_to_f32(6));
    let next = Timeline {
        time_origin_us: TimeUs(2_000_000),
        ..initial
    };
    feeder.set_timeline(next).await.unwrap();
    feeder
        .feed_audio(&AudioChunk::from_s24_frames(
            0,
            TimeUs(2_000_000),
            Beats(0),
            48_000,
            2,
            &vec![555; 960],
        ))
        .await
        .unwrap();
    viewer
        .wait_for_audio_chunks(RECENT_AUDIO_CHUNKS + 1, Duration::from_secs(2))
        .await
        .unwrap();
    let mut late = BurstViewer::join(server.local_addr(), 0).await.unwrap();
    late.wait_for_audio_chunks(1, Duration::from_secs(2))
        .await
        .unwrap();
    assert!(
        late.wait_for_audio_chunks(2, Duration::from_millis(30))
            .await
            .is_err()
    );
    assert_eq!(late.render_coreaudio_frame(2_000_000, 0, &mut out), 480);
    assert_eq!(out[0], s24_to_f32(555));
    late.close().await;
    viewer.close().await;
    feeder.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn e2e_join_during_ingest_has_no_gap_or_duplicate_at_snapshot_boundary() {
    let timeline = Timeline::with_bpm(120., TimeUs(1_000_000));
    let server = BurstServer::start("127.0.0.1:0", timeline).await.unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    let send = async {
        for seq in 0..60 {
            let at = TimeUs(1_000_000 + seq as i64 * 10_000);
            feeder
                .feed_audio(&AudioChunk::from_s24_frames(
                    seq,
                    at,
                    timeline.to_beats(at),
                    48_000,
                    2,
                    &vec![seq as i32 + 1; 960],
                ))
                .await
                .unwrap();
        }
    };
    let (_, viewer) = tokio::join!(send, BurstViewer::join(server.local_addr(), 0));
    let mut viewer = viewer.unwrap();
    viewer
        .wait_for_audio_chunks(60, Duration::from_secs(2))
        .await
        .unwrap();
    assert!(
        viewer
            .wait_for_audio_chunks(61, Duration::from_millis(30))
            .await
            .is_err()
    );
    let mut out = vec![0.; 960];
    for seq in 0..60 {
        assert_eq!(
            viewer.render_coreaudio_frame(1_000_000 + seq * 10_000, 0, &mut out),
            480
        );
        assert!(out.iter().all(|&v| v == s24_to_f32(seq as i32 + 1)));
    }
    viewer.close().await;
    feeder.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn e2e_mute_playhead_reclaims_audio_beyond_queue_capacity() {
    use floor_burst::transport::DEFAULT_AUDIO_QUEUE_CAPACITY;
    let timeline = Timeline::with_bpm(120., TimeUs(1_000_000));
    let server = BurstServer::start("127.0.0.1:0", timeline).await.unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    let mut viewer = BurstViewer::join(server.local_addr(), 40_000)
        .await
        .unwrap();
    for seq in 0..DEFAULT_AUDIO_QUEUE_CAPACITY + 64 {
        let at = TimeUs(1_000_000 + seq as i64 * 10_000);
        feeder
            .feed_audio(&AudioChunk::from_s24_frames(
                seq as u64,
                at,
                timeline.to_beats(at),
                48_000,
                2,
                &[1; 960],
            ))
            .await
            .unwrap();
        if seq % 32 == 31 {
            viewer
                .wait_for_audio_chunks(seq + 1, Duration::from_secs(2))
                .await
                .unwrap();
            viewer.render_coreaudio_frame(at.0 + 50_000, 0, &mut []);
            assert_eq!(viewer.playhead_time_us(), TimeUs(at.0 + 10_000));
        }
    }
    viewer
        .wait_for_audio_chunks(DEFAULT_AUDIO_QUEUE_CAPACITY + 64, Duration::from_secs(2))
        .await
        .unwrap();
    viewer.close().await;
    feeder.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn e2e_wait_helpers_do_not_report_receipt_after_server_disconnect() {
    let timeline = Timeline::with_bpm(120., TimeUs(0));
    let server = BurstServer::start("127.0.0.1:0", timeline).await.unwrap();
    let viewer = BurstViewer::join(server.local_addr(), 0).await.unwrap();
    server.shutdown().await;
    assert!(
        viewer
            .wait_for_audio_chunks(1, Duration::from_secs(1))
            .await
            .is_err()
    );
    assert!(
        viewer
            .wait_for_pending_state(Duration::from_secs(1))
            .await
            .is_err()
    );
    viewer.close().await;
}

// Memory: mem_1Chc6NFZiiBVWEyFavb9Eg
#[tokio::test]
async fn e2e_free_time_ladyland_signals_and_live_set_timeline_keep_audio_and_scene_in_sync() {
    use floor_burst::club::ClubBlueprint;
    use floor_burst::signals::{CUE_SLOT, ENERGY_SLOT, PULSE_SLOT};

    let club = ClubBlueprint::parse_kdl(include_str!("../clubs/underground-floor.kdl")).unwrap();
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(1_000_000)))
        .await
        .unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    let mut first = BurstViewer::join(server.local_addr(), 0).await.unwrap();
    assert_eq!(first.timeline(), Timeline::real_time(TimeUs(1_000_000)));

    // Ladyland streams 3 contiguous 10ms chunks in pure Free-Time + .energy / .pulse (bpm: null) / .cue
    for seq in 0..3_u64 {
        let begin = TimeUs(1_000_000 + seq as i64 * 10_000);
        let samples = vec![250_000_i32 + seq as i32 * 50_000; 960];
        let chunk = AudioChunk::from_s24_frames(seq, begin, Beats(0), 48_000, 2, &samples);
        feeder.feed_audio(&chunk).await.unwrap();
    }
    feeder
        .feed_state(
            PULSE_SLOT,
            TimeUs(1_000_000),
            json!({ "bpm": null, "playing": true, "story_beat": null }),
        )
        .await
        .unwrap();
    feeder
        .feed_state(
            ENERGY_SLOT,
            TimeUs(1_020_000),
            json!({
                "rms": 0.42,
                "peak": 0.88,
                "selected_track": 1,
                "active_tracks": [
                    { "track": 1, "name": "Keys", "level": 0.6, "color": "#36d6ff" }
                ]
            }),
        )
        .await
        .unwrap();
    feeder
        .feed_state(
            CUE_SLOT,
            TimeUs(1_020_000),
            json!({ "kind": "drop", "label": "Drop" }),
        )
        .await
        .unwrap();

    // Live SetTimeline re-anchors Free-Time origin at the contiguous audio horizon (1_030_000 us)
    feeder
        .set_timeline(Timeline::real_time(TimeUs(1_030_000)))
        .await
        .unwrap();

    // Late Joiner arrives right after SetTimeline and must still receive the 3 cached contiguous chunks!
    let mut late = BurstViewer::join(server.local_addr(), 0).await.unwrap();
    let chunk3 =
        AudioChunk::from_s24_frames(3, TimeUs(1_030_000), Beats(0), 48_000, 2, &[400_000; 960]);
    feeder.feed_audio(&chunk3).await.unwrap();
    feeder
        .feed_state(
            ENERGY_SLOT,
            TimeUs(1_030_000),
            json!({
                "rms": 0.48,
                "peak": 0.92,
                "selected_track": 1,
                "active_tracks": [
                    { "track": 1, "name": "Keys", "level": 0.65, "color": "#36d6ff" }
                ]
            }),
        )
        .await
        .unwrap();

    first
        .wait_for_audio_chunks(4, Duration::from_secs(2))
        .await
        .unwrap();
    late.wait_for_audio_chunks(4, Duration::from_secs(2))
        .await
        .unwrap();
    first
        .wait_for_pending_state(Duration::from_secs(2))
        .await
        .unwrap();
    late.wait_for_pending_state(Duration::from_secs(2))
        .await
        .unwrap();

    let mut out_a = vec![0.0_f32; 960];
    let mut out_b = vec![0.0_f32; 960];
    for i in 0..4_i64 {
        let t = 1_000_000 + i * 10_000;
        assert_eq!(first.render_coreaudio_frame(t, 0, &mut out_a), 480);
        assert_eq!(late.render_coreaudio_frame(t, 0, &mut out_b), 480);
        assert_eq!(out_a, out_b, "seamless audio match at chunk {i}");
    }

    let mut scene_a = first.evaluate_current_scene(&club);
    let mut scene_b = late.evaluate_current_scene(&club);
    for d in scene_a.divers.iter_mut().chain(scene_b.divers.iter_mut()) {
        d.is_self = false;
    }
    assert_eq!(scene_a, scene_b);
    assert_eq!(scene_a.tempo_bpm, None);
    assert_eq!(scene_a.cue.as_ref().map(|c| c.kind.as_str()), Some("drop"));
    assert!(scene_a.energy.as_ref().unwrap().rms > 0.4);

    first.close().await;
    late.close().await;
    feeder.close().await;
    server.shutdown().await;
}
