// Memory: mem_1Chabj6D7EXF5maDguFD2U
use floor_burst::timeline::{TimeUs, Timeline};
use floor_burst::transport::{BurstServer, CONTROL_CHANNEL, METHOD_JOIN};
use unison::network::ProtocolClient;

#[tokio::test]
async fn empty_join_creates_guest_with_private_token_and_roster() {
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(0)))
        .await
        .unwrap();
    let client = ProtocolClient::insecure_localhost().unwrap();
    client
        .connect(&server.local_addr().to_string())
        .await
        .unwrap();
    let control = client.open_channel(CONTROL_CHANNEL).await.unwrap();
    let reply: serde_json::Value = control
        .request(METHOD_JOIN, &serde_json::json!({}))
        .await
        .unwrap();
    assert!(
        reply["self_diver_id"].as_u64().is_some(),
        "Join must assign a Diver ID: {reply}"
    );
    assert_ne!(reply["presence_token"].as_u64().unwrap(), 0);
    let id = reply["self_diver_id"].as_u64().unwrap();
    assert_eq!(
        reply["divers"][0]["identity"]["display_name"],
        format!("guest-{id:04}")
    );
    assert_eq!(reply["divers"][0]["identity"]["kind"], "guest");
    assert!(reply["divers"][0].get("presence_token").is_none());
    control.close().await.unwrap();
    client.disconnect().await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn datagram_moves_are_broadcast_and_late_join_gets_latest_pose() {
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(0)))
        .await
        .unwrap();
    let client = ProtocolClient::insecure_localhost().unwrap();
    client
        .connect(&server.local_addr().to_string())
        .await
        .unwrap();
    let dg = client
        .open_datagram_channel("burst.presence.dg", 1)
        .await
        .unwrap();
    let control = client.open_channel(CONTROL_CHANNEL).await.unwrap();
    let reply: serde_json::Value = control
        .request(METHOD_JOIN, &serde_json::json!({"display_name":"mako"}))
        .await
        .unwrap();
    let pose = serde_json::json!({"diver_id":reply["self_diver_id"],"presence_token":reply["presence_token"],"seq":1,"pos":[1.,0.,4.],"yaw_deg":170.});
    dg.send_event(&pose).await.unwrap();
    let received = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        dg.recv_event::<serde_json::Value>(),
    )
    .await;
    assert!(
        received.is_ok(),
        "valid movement must be broadcast on the Datagram lane"
    );
    let bcast = received.unwrap().unwrap();
    assert_eq!(bcast["pos"], pose["pos"]);
    assert!(bcast.get("presence_token").is_none());
    let second = client.open_channel(CONTROL_CHANNEL).await.unwrap();
    let late: serde_json::Value = second
        .request(METHOD_JOIN, &serde_json::json!({}))
        .await
        .unwrap();
    assert_eq!(late["divers"][0]["pos"], pose["pos"]);
    second.close().await.unwrap();
    control.close().await.unwrap();
    client.disconnect().await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn viewer_scene_tracks_reliable_join_and_leave() {
    use floor_burst::{club::ClubBlueprint, transport::BurstViewer};
    let club = ClubBlueprint::parse_kdl(include_str!("../clubs/underground-floor.kdl")).unwrap();
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(0)))
        .await
        .unwrap();
    let first = BurstViewer::join(server.local_addr(), 0).await.unwrap();
    let second = BurstViewer::join(server.local_addr(), 0).await.unwrap();
    let joined = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            let frame = serde_json::to_value(first.evaluate_current_scene(&club)).unwrap();
            if frame["divers"].as_array().is_some_and(|v| v.len() == 2) {
                break frame;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(
        joined.is_ok(),
        "scene must include the reliable Diver roster"
    );
    let frame = joined.unwrap();
    assert_eq!(
        frame["divers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["is_self"] == true)
            .count(),
        1
    );
    second.close().await;
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            let frame = serde_json::to_value(first.evaluate_current_scene(&club)).unwrap();
            if frame["divers"].as_array().unwrap().len() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("disconnected Diver must be removed even with frozen audio playhead");
    first.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn forged_stale_and_out_of_bounds_moves_do_not_change_pose() {
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(0)))
        .await
        .unwrap();
    let client = ProtocolClient::insecure_localhost().unwrap();
    client
        .connect(&server.local_addr().to_string())
        .await
        .unwrap();
    let dg = client
        .open_datagram_channel("burst.presence.dg", 1)
        .await
        .unwrap();
    let control = client.open_channel(CONTROL_CHANNEL).await.unwrap();
    let reply: serde_json::Value = control
        .request(METHOD_JOIN, &serde_json::json!({}))
        .await
        .unwrap();
    let good = serde_json::json!({"diver_id":reply["self_diver_id"],"presence_token":reply["presence_token"],"seq":10,"pos":[1.,0.,4.],"yaw_deg":170.});
    for (key, value) in [
        ("presence_token", serde_json::json!(0)),
        ("diver_id", serde_json::json!(99999)),
        ("pos", serde_json::json!([1e30, 0., 4.])),
        ("pos", serde_json::json!([0., 1., 4.])),
        ("yaw_deg", serde_json::json!(1e30)),
    ] {
        let mut invalid = good.clone();
        invalid["seq"] = 100.into();
        invalid["pos"] = serde_json::json!([8., 0., 5.]);
        invalid[key] = value;
        dg.send_event(&invalid).await.unwrap();
    }
    // A malformed JSON payload must not kill the receiver.
    dg.send_event(&serde_json::json!({"pos":"broken"}))
        .await
        .unwrap();
    dg.send_event(&good).await.unwrap();
    let got = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        dg.recv_event::<serde_json::Value>(),
    )
    .await;
    assert!(
        got.is_ok(),
        "valid movement must survive malformed datagrams"
    );
    assert_eq!(got.unwrap().unwrap()["pos"], good["pos"]);
    let mut stale = good.clone();
    stale["pos"] = serde_json::json!([9., 0., 9.]);
    for seq in [10, 9, 0] {
        stale["seq"] = seq.into();
        dg.send_event(&stale).await.unwrap();
    }
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            dg.recv_event::<serde_json::Value>()
        )
        .await
        .is_err()
    );
    control.close().await.unwrap();
    client.disconnect().await.unwrap();
    server.shutdown().await;
}

#[tokio::test]
async fn named_viewers_send_pose_and_disconnect_without_a_leave_message() {
    use floor_burst::{club::ClubBlueprint, transport::BurstViewer};
    let club = ClubBlueprint::parse_kdl(include_str!("../clubs/underground-floor.kdl")).unwrap();
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(0)))
        .await
        .unwrap();
    let first = BurstViewer::join_as(server.local_addr(), 0, Some("mako".into()))
        .await
        .unwrap();
    let second = BurstViewer::join_as(server.local_addr(), 0, Some("guest friend".into()))
        .await
        .unwrap();
    first.send_pose([1., 0., 4.], -170.).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let frame = second.evaluate_current_scene(&club);
            let d = frame
                .divers
                .iter()
                .find(|d| d.diver_id == first.self_diver_id())
                .unwrap();
            assert_eq!(d.display_name, "mako");
            if (d.pos[0] - 1.).abs() < 0.01 && (d.yaw_deg + 170.).abs() < 0.1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("real Datagram reaches another viewer and converges");
    assert!(first.send_pose([f32::NAN, 0., 4.], 0.).await.is_err());
    let client = ProtocolClient::insecure_localhost().unwrap();
    client
        .connect(&server.local_addr().to_string())
        .await
        .unwrap();
    let control = client.open_channel(CONTROL_CHANNEL).await.unwrap();
    let _: serde_json::Value = control
        .request(METHOD_JOIN, &serde_json::json!({}))
        .await
        .unwrap();
    // Repeat Join must not leave extra identities behind.
    assert!(
        control
            .request::<_, serde_json::Value>(METHOD_JOIN, &serde_json::json!({}))
            .await
            .is_err()
    );
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            if second.evaluate_current_scene(&club).divers.len() == 3 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("third Diver is observed before disconnect");
    client.disconnect().await.unwrap(); // no graceful control.close / Leave request
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            if second.evaluate_current_scene(&club).divers.len() == 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    first.close().await;
    second.close().await;
    server.shutdown().await;
}

#[tokio::test]
async fn schema_discovery_accepts_presence_and_feeder_cannot_forge_roster() {
    use floor_burst::transport::{BurstFeeder, FLOOR_BURST_KDL, PRESENCE_SLOT};
    let protocol = unison::network::ProtocolServer::with_identity(
        "floor-burst",
        "0.1.0",
        "club.chronista.floor_burst",
    );
    protocol
        .enable_discovery(FLOOR_BURST_KDL)
        .await
        .expect("schema including datagram channel parses");
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(0)))
        .await
        .unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    assert!(
        feeder
            .feed_state(
                PRESENCE_SLOT,
                TimeUs(0),
                serde_json::json!({"rev":999,"divers":[]})
            )
            .await
            .is_err()
    );
    feeder.close().await;
    server.shutdown().await;
}

// Memory: mem_1CiPkjSqK3g1rKMcNpmMw1, mem_1CiSKxy3htMnh6eZWZsawu
#[tokio::test]
async fn jwks_auth_enforces_performer_and_audience_roles_and_renders_creo_persona() {
    use std::sync::Arc;

    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use floor_burst::audio::{AudioChunk, DEFAULT_CHANNELS, DEFAULT_SAMPLE_RATE};
    use floor_burst::auth::{AuthPolicy, FieldKey, JwksStore};
    use floor_burst::club::ClubBlueprint;
    use floor_burst::timeline::Beats;
    use floor_burst::transport::{
        AUDIO_INGEST_CHANNEL, BurstFeeder, BurstViewer, FeedStateRequest, ListReply,
        METHOD_FEED_STATE, METHOD_LIST, METHOD_SET_TIMELINE,
    };

    // Non-loopback bind without JWKS must be refused (D45)
    assert!(
        BurstServer::start("0.0.0.0:0", Timeline::real_time(TimeUs(0)))
            .await
            .is_err(),
        "non-loopback listen without JWKS must be rejected"
    );

    let kp = Ed25519KeyPair::generate().unwrap();
    let jwks_json = serde_json::json!({
        "keys": [{
            "kty": "OKP",
            "crv": "Ed25519",
            "use": "sig",
            "alg": "EdDSA",
            "kid": "hub-ed25519-1",
            "x": URL_SAFE_NO_PAD.encode(kp.public_key().as_ref()),
        }]
    })
    .to_string();
    let store = Arc::new(JwksStore::from_json(&jwks_json).unwrap());
    let field_key = FieldKey::parse("@chronista~party20270707").unwrap();

    let sign_token = |claims: serde_json::Value| -> String {
        let h = URL_SAFE_NO_PAD.encode(
            serde_json::to_vec(&serde_json::json!({ "alg": "EdDSA", "kid": "hub-ed25519-1" }))
                .unwrap(),
        );
        let p = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let msg = format!("{h}.{p}");
        let sig = URL_SAFE_NO_PAD.encode(kp.sign(msg.as_bytes()).as_ref());
        format!("{msg}.{sig}")
    };

    let now_unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    let server = BurstServer::start_with_auth(
        "127.0.0.1:0",
        Timeline::real_time(TimeUs(0)),
        field_key.clone(),
        AuthPolicy::Jwks(store),
    )
    .await
    .unwrap();
    let addr = server.local_addr();

    // 1. Unauthenticated `List` works, while unauthenticated `Join` and `Feeder` are rejected
    let raw_client = ProtocolClient::insecure_localhost().unwrap();
    raw_client.connect(&addr.to_string()).await.unwrap();
    let raw_ctrl = raw_client.open_channel(CONTROL_CHANNEL).await.unwrap();
    let listed: ListReply = raw_ctrl
        .request(METHOD_LIST, &serde_json::json!({}))
        .await
        .unwrap();
    assert_eq!(listed.fields, vec![field_key.clone()]);
    assert!(
        raw_ctrl
            .request::<_, serde_json::Value>(METHOD_JOIN, &serde_json::json!({}))
            .await
            .is_err()
    );
    raw_ctrl.close().await.unwrap();
    raw_client.disconnect().await.unwrap();

    // 2. Audience token CANNOT authorize as a Performer feeder
    let mako_audience_token = sign_token(serde_json::json!({
        "aud": "club-field",
        "sub": "usr_mako",
        "field": "@chronista~party20270707",
        "role": "audience",
        "handle": "mako",
        "persona": { "display_name": "Mako", "color": "#f98f3a" },
        "exp": now_unix + 300,
    }));
    assert!(
        BurstFeeder::connect_with_auth(addr, Some(&field_key), Some(&mako_audience_token))
            .await
            .is_err(),
        "audience token must not authorize as performer feeder"
    );

    // 3. Two concurrent Performers (`Ladyland` + `DarkNight`) connect and stream simultaneously
    let ladyland_token = sign_token(serde_json::json!({
        "aud": "club-field",
        "sub": "usr_ladyland",
        "field": "@chronista~party20270707",
        "role": "performer",
        "exp": now_unix + 300,
    }));
    let darknight_token = sign_token(serde_json::json!({
        "aud": "club-field",
        "sub": "usr_darknight",
        "field": "@chronista~party20270707",
        "role": "performer",
        "exp": now_unix + 300,
    }));
    let ladyland = BurstFeeder::connect_with_auth(addr, Some(&field_key), Some(&ladyland_token))
        .await
        .unwrap();
    let darknight = BurstFeeder::connect_with_auth(addr, Some(&field_key), Some(&darknight_token))
        .await
        .unwrap();

    ladyland
        .set_timeline(Timeline::real_time(TimeUs(100_000)))
        .await
        .unwrap();
    darknight
        .feed_state(
            "stage",
            TimeUs(100_000),
            serde_json::json!({ "color": "#509a8f", "intensity": 2.5 }),
        )
        .await
        .unwrap();
    let chunk = AudioChunk::from_s24_frames(
        0,
        TimeUs(100_000),
        Beats(0),
        DEFAULT_SAMPLE_RATE,
        DEFAULT_CHANNELS,
        &vec![12_000_i32; 480 * 2],
    );
    ladyland.feed_audio(&chunk).await.unwrap();

    // 4. Audience joins with CreoId + Persona color (#f98f3a) AND a public Guest (handle: null) joins too
    let viewer = BurstViewer::join_with_auth(
        addr,
        0,
        None,
        Some(&field_key),
        Some(mako_audience_token.clone()),
    )
    .await
    .unwrap();
    assert_eq!(viewer.field_canonical(), "@chronista~party20270707");

    let guest_token = sign_token(serde_json::json!({
        "aud": "club-field",
        "sub": "guest_01",
        "field": "@chronista~party20270707",
        "role": "audience",
        "handle": null,
        "persona": { "display_name": "Visitor" },
        "exp": now_unix + 300,
    }));
    let guest_viewer =
        BurstViewer::join_with_auth(addr, 0, None, Some(&field_key), Some(guest_token))
            .await
            .unwrap();

    let club = ClubBlueprint::parse_kdl(include_str!("../clubs/underground-floor.kdl")).unwrap();
    let scene = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            let f = viewer.evaluate_current_scene(&club);
            if f.divers.len() == 2 {
                break f;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(scene.field.as_deref(), Some("@chronista~party20270707"));
    let self_diver = scene.divers.iter().find(|d| d.is_self).unwrap();
    assert_eq!(self_diver.display_name, "@mako");
    assert_eq!(self_diver.identity_kind, "creo_id");
    assert_eq!(self_diver.color, "#f98f3a");
    let other_diver = scene.divers.iter().find(|d| !d.is_self).unwrap();
    assert_eq!(other_diver.display_name, "Visitor");
    assert_eq!(other_diver.identity_kind, "guest");

    // 5. Audience role boundary on raw control/audio channels:
    //    - Own `presence.usr_mako.wave` is ALLOWED
    //    - Other user's `presence.other.wave`, `stage`, `SetTimeline`, and `burst.audio.ingest` are FORBIDDEN
    let aud_client = ProtocolClient::insecure_localhost().unwrap();
    aud_client.connect(&addr.to_string()).await.unwrap();
    let aud_ctrl = aud_client.open_channel(CONTROL_CHANNEL).await.unwrap();
    let _: serde_json::Value = aud_ctrl
        .request(
            METHOD_JOIN,
            &serde_json::json!({
                "owner": "chronista",
                "name": "party20270707",
                "join_token": mako_audience_token,
            }),
        )
        .await
        .unwrap();

    let own_ok: serde_json::Value = aud_ctrl
        .request(
            METHOD_FEED_STATE,
            &FeedStateRequest {
                slot: "presence.usr_mako.wave".into(),
                at_time_us: TimeUs(100_000),
                value: serde_json::json!({"emoji": "sparkles"}),
            },
        )
        .await
        .unwrap();
    assert!(own_ok["entry"]["rev"].as_u64().is_some());

    assert!(
        aud_ctrl
            .request::<_, serde_json::Value>(
                METHOD_FEED_STATE,
                &FeedStateRequest {
                    slot: "presence.usr_other.wave".into(),
                    at_time_us: TimeUs(100_000),
                    value: serde_json::json!(1),
                },
            )
            .await
            .is_err()
    );
    assert!(
        aud_ctrl
            .request::<_, serde_json::Value>(
                METHOD_FEED_STATE,
                &FeedStateRequest {
                    slot: "stage".into(),
                    at_time_us: TimeUs(100_000),
                    value: serde_json::json!({"color": "#000000"}),
                },
            )
            .await
            .is_err()
    );
    assert!(
        aud_ctrl
            .request::<_, serde_json::Value>(
                METHOD_SET_TIMELINE,
                &Timeline::real_time(TimeUs(999_000)),
            )
            .await
            .is_err()
    );

    let aud_audio = aud_client.open_channel(AUDIO_INGEST_CHANNEL).await.unwrap();
    let _ = aud_audio.send_raw(&chunk.encode_bytes()).await;
    assert!(
        aud_audio.recv_raw().await.is_err(),
        "audience connection must be barred from burst.audio.ingest"
    );

    aud_ctrl.close().await.unwrap();
    aud_client.disconnect().await.unwrap();
    guest_viewer.close().await;
    viewer.close().await;
    darknight.close().await;
    ladyland.close().await;
    server.shutdown().await;
}
