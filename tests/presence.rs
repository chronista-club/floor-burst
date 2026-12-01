// Memory: mem_1Chabj6D7EXF5maDguFD2U
use floor_burst::timeline::{Beats, Tempo, TimeUs, Timeline};
use floor_burst::transport::{BurstServer, CONTROL_CHANNEL, METHOD_JOIN};
use unison::network::ProtocolClient;

#[tokio::test]
async fn empty_join_creates_guest_with_private_token_and_roster() {
    let server = BurstServer::start(
        "127.0.0.1:0",
        Timeline {
            tempo: Tempo::from_bpm(120.),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(0),
        },
    )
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
    let server = BurstServer::start(
        "127.0.0.1:0",
        Timeline {
            tempo: Tempo::from_bpm(120.),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(0),
        },
    )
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
    let server = BurstServer::start(
        "127.0.0.1:0",
        Timeline {
            tempo: Tempo::from_bpm(120.),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(0),
        },
    )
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
    let server = BurstServer::start(
        "127.0.0.1:0",
        Timeline {
            tempo: Tempo::from_bpm(120.),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(0),
        },
    )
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
    let server = BurstServer::start(
        "127.0.0.1:0",
        Timeline {
            tempo: Tempo::from_bpm(120.),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(0),
        },
    )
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
    let server = BurstServer::start(
        "127.0.0.1:0",
        Timeline {
            tempo: Tempo::from_bpm(120.),
            beat_origin: Beats(0),
            time_origin_us: TimeUs(0),
        },
    )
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
