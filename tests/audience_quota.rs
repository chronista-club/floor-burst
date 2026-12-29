//! F-05: 観客の `presence.<sub>.<rest>` が会場の入場（`JoinReply`）を塞げないことの回帰テスト。
//! Memory: `mem_1CiUUH3V3y6MJd9i8LvJd7`

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use floor_burst::auth::{AuthPolicy, FieldKey, JwksStore};
use floor_burst::timeline::{TimeUs, Timeline};
use floor_burst::transport::{
    BurstFeeder, BurstServer, CONTROL_CHANNEL, FeedStateRequest, JoinReply, METHOD_FEED_STATE,
    METHOD_JOIN,
};
use unison::network::{ProtocolClient, UnisonChannel};

const FIELD: &str = "@chronista~party20270707";

struct Venue {
    server: BurstServer,
    key: Ed25519KeyPair,
}

impl Venue {
    async fn open() -> Self {
        let key = Ed25519KeyPair::generate().unwrap();
        let jwks = serde_json::json!({ "keys": [{
            "kty": "OKP", "crv": "Ed25519", "use": "sig", "alg": "EdDSA", "kid": "k1",
            "x": URL_SAFE_NO_PAD.encode(key.public_key().as_ref()),
        }]});
        let store = Arc::new(JwksStore::from_json(&jwks.to_string()).unwrap());
        let server = BurstServer::start_with_auth(
            "127.0.0.1:0",
            Timeline::real_time(TimeUs(0)),
            FieldKey::parse(FIELD).unwrap(),
            AuthPolicy::Jwks(store),
        )
        .await
        .unwrap();
        Self { server, key }
    }

    fn addr(&self) -> SocketAddr {
        self.server.local_addr()
    }

    fn token(&self, sub: &str, role: &str) -> String {
        let exp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 300;
        let part = |v: serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let signed = format!(
            "{}.{}",
            part(serde_json::json!({ "alg": "EdDSA", "kid": "k1" })),
            part(serde_json::json!({
                "aud": "club-field", "sub": sub, "field": FIELD, "role": role, "exp": exp,
            })),
        );
        let sig = URL_SAFE_NO_PAD.encode(self.key.sign(signed.as_bytes()).as_ref());
        format!("{signed}.{sig}")
    }

    async fn enter(&self, sub: &str) -> Visitor {
        let client = ProtocolClient::insecure_localhost().unwrap();
        client.connect(&self.addr().to_string()).await.unwrap();
        let control = client.open_channel(CONTROL_CHANNEL).await.unwrap();
        let reply = join(&control, &self.token(sub, "audience")).await;
        Visitor {
            client,
            control,
            reply,
        }
    }

    /// 名簿が（`observer` を含めて）`expected` 人に落ち着いた時点の `JoinReply`。
    async fn snapshot_with_divers(&self, expected: usize) -> JoinReply {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let observer = self.enter("observer").await;
                let reply = observer.reply.clone();
                observer.leave().await;
                if reply.divers.len() == expected {
                    break reply;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("floor must settle")
    }
}

struct Visitor {
    client: ProtocolClient,
    control: UnisonChannel,
    reply: JoinReply,
}

impl Visitor {
    async fn leave(self) {
        let _ = self.control.close().await;
        let _ = self.client.disconnect().await;
    }
}

async fn join(control: &UnisonChannel, token: &str) -> JoinReply {
    control
        .request(METHOD_JOIN, &serde_json::json!({ "join_token": token }))
        .await
        .expect("Join must succeed")
}

async fn feed(control: &UnisonChannel, slot: &str, value: serde_json::Value) -> Result<(), String> {
    control
        .request::<_, serde_json::Value>(
            METHOD_FEED_STATE,
            &FeedStateRequest {
                slot: slot.into(),
                at_time_us: TimeUs(0),
                value,
            },
        )
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn assert_refused(result: Result<(), String>, reason: &str) {
    let err = result.expect_err("FeedState must be refused");
    assert!(err.contains(reason), "expected `{reason}`, got `{err}`");
}

/// 約 4.5 MiB の、zstd で縮みにくい ASCII 文字列（club-unison は payload を圧縮して送る）。
fn noise(mut seed: u64) -> String {
    (0..4_500 * 1024)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            char::from(b'!' + ((seed >> 32) % 94) as u8)
        })
        .collect()
}

fn presence_slots(reply: &JoinReply) -> Vec<&str> {
    reply
        .slots
        .keys()
        .map(String::as_str)
        .filter(|slot| slot.starts_with("presence."))
        .collect()
}

#[tokio::test]
async fn oversized_audience_value_is_refused_and_late_join_still_succeeds() {
    let venue = Venue::open().await;
    let visitor = venue.enter("usr_a").await;

    // 別々の値を 2 回。無制限なら slots 1 + history 2 で圧縮後も 8 MiB を超え、Join が失敗する。
    let first = feed(&visitor.control, "presence.usr_a.pad", noise(1).into()).await;
    let second = feed(&visitor.control, "presence.usr_a.pad", noise(2).into()).await;
    let late = venue.enter("usr_b").await;
    assert_refused(first, "payload_too_large");
    assert_refused(second, "payload_too_large");
    assert!(presence_slots(&late.reply).is_empty());

    // 上限は引用符込みの JSON 長で 1024 bytes ちょうどまで
    feed(
        &visitor.control,
        "presence.usr_a.wave",
        "x".repeat(1022).into(),
    )
    .await
    .expect("1024 bytes is within the limit");
    assert_refused(
        feed(
            &visitor.control,
            "presence.usr_a.wave",
            "x".repeat(1023).into(),
        )
        .await,
        "payload_too_large",
    );

    late.leave().await;
    visitor.leave().await;
    venue.server.shutdown().await;
}

#[tokio::test]
async fn audience_slot_count_and_name_length_are_bounded() {
    let venue = Venue::open().await;
    let visitor = venue.enter("usr_a").await;
    // 件数は接続ではなく sub 単位で数える
    let second = venue.enter("usr_a").await;

    for i in 0..8 {
        let control = if i % 2 == 0 { &visitor } else { &second };
        feed(&control.control, &format!("presence.usr_a.k{i}"), i.into())
            .await
            .expect("8 slots are allowed");
    }
    for v in [&visitor, &second] {
        assert_refused(
            feed(&v.control, "presence.usr_a.k8", 8.into()).await,
            "too_many_slots",
        );
    }
    feed(&visitor.control, "presence.usr_a.k0", 100.into())
        .await
        .expect("updating an existing slot stays allowed at the limit");

    let other = venue.enter("usr_b").await;
    let name = |len: usize| format!("{:x<len$}", "presence.usr_b.");
    feed(&other.control, &name(128), 1.into())
        .await
        .expect("another sub has its own quota; 128 bytes is allowed");
    assert_refused(
        feed(&other.control, &name(129), 1.into()).await,
        "forbidden",
    );

    let late = venue.enter("usr_c").await;
    assert_eq!(presence_slots(&late.reply).len(), 9);
    assert!(
        late.reply
            .history
            .iter()
            .all(|u| !u.slot.starts_with("presence.")),
        "audience slots must not accumulate history"
    );

    for v in [visitor, second, other, late] {
        v.leave().await;
    }
    venue.server.shutdown().await;
}

#[tokio::test]
async fn presence_slots_are_reclaimed_only_when_last_session_of_sub_leaves() {
    let venue = Venue::open().await;
    let first = venue.enter("usr_a").await;
    let second = venue.enter("usr_a").await;
    // `usr_a` の接頭辞を持つ別人が巻き添えにならないこと
    let neighbour = venue.enter("usr_ab").await;
    feed(&first.control, "presence.usr_a.wave", 1.into())
        .await
        .unwrap();
    feed(&neighbour.control, "presence.usr_ab.wave", 1.into())
        .await
        .unwrap();

    first.leave().await;
    let reply = venue.snapshot_with_divers(3).await;
    assert_eq!(
        presence_slots(&reply),
        ["presence.usr_a.wave", "presence.usr_ab.wave"],
        "the remaining session keeps the slot"
    );

    second.leave().await;
    let reply = venue.snapshot_with_divers(2).await;
    assert_eq!(presence_slots(&reply), ["presence.usr_ab.wave"]);

    neighbour.leave().await;
    venue.server.shutdown().await;
}

#[tokio::test]
async fn channel_outliving_its_joined_session_cannot_leave_orphan_slots() {
    let venue = Venue::open().await;
    let visitor = venue.enter("usr_a").await;
    // 同じ QUIC 接続の 2 本目の control。Role は接続に残るが、入室はしていない。
    let side = visitor.client.open_channel(CONTROL_CHANNEL).await.unwrap();
    feed(&side, "presence.usr_a.wave", 1.into())
        .await
        .expect("the sub is on the floor");

    visitor.control.close().await.unwrap();
    let reply = venue.snapshot_with_divers(1).await;
    assert!(presence_slots(&reply).is_empty());
    assert_refused(
        feed(&side, "presence.usr_a.wave", 1.into()).await,
        "not_joined",
    );

    visitor.client.disconnect().await.unwrap();
    venue.server.shutdown().await;
}

#[tokio::test]
async fn performer_keeps_stage_slots_and_history_with_bounded_names() {
    let venue = Venue::open().await;
    let performer = BurstFeeder::connect_with_auth(
        venue.addr(),
        Some(&FieldKey::parse(FIELD).unwrap()),
        Some(&venue.token("usr_dj", "performer")),
    )
    .await
    .unwrap();

    // ステージ側には観客の件数・サイズ上限を掛けない
    let kdl = "x".repeat(64 * 1024);
    for slot in [".energy", ".pulse", ".cue", ".club", "stage", "laser"] {
        for _ in 0..2 {
            performer
                .feed_state(slot, TimeUs(0), kdl.as_str().into())
                .await
                .unwrap();
        }
    }
    for i in 0..10 {
        performer
            .feed_state(format!("rig.{i}"), TimeUs(0), i.into())
            .await
            .unwrap();
    }
    performer
        .feed_state("s".repeat(128), TimeUs(0), 1.into())
        .await
        .unwrap();
    assert!(
        performer
            .feed_state("s".repeat(129), TimeUs(0), 1.into())
            .await
            .is_err()
    );

    let late = venue.enter("usr_a").await;
    let cues = late.reply.history.iter().filter(|u| u.slot == ".cue");
    assert_eq!(cues.count(), 2, "stage history is retained");

    late.leave().await;
    performer.close().await;
    venue.server.shutdown().await;
}

#[tokio::test]
async fn open_local_only_gains_the_slot_name_length_limit() {
    let server = BurstServer::start("127.0.0.1:0", Timeline::real_time(TimeUs(0)))
        .await
        .unwrap();
    let feeder = BurstFeeder::connect(server.local_addr()).await.unwrap();
    for slot in [String::new(), "s".repeat(128)] {
        feeder
            .feed_state(slot, TimeUs(0), "x".repeat(4096).into())
            .await
            .expect("loopback development mode keeps accepting what it accepted");
    }
    assert!(
        feeder
            .feed_state("s".repeat(129), TimeUs(0), 1.into())
            .await
            .is_err()
    );
    feeder.close().await;
    server.shutdown().await;
}
