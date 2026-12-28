//! QUIC transport: reliable State/Audio streams and unreliable Presence datagrams.
//!
//! - **State Lane (`burst.state.feed`)**: Reliable QUIC Stream。途中入場（Late Join）時に最新スナップショットを即渡し、
//!   その後の空間状態変動を `TimedSlotUpdate (rev, at_time_us, at_beats, value)` で確実に届ける。
//! - **Audio Lane (`burst.audio.feed`)**: Reliable QUIC Stream。24-bit / 48kHz PCM の `AudioChunk` を
//!   JSON 等を介さず `UnisonStream::send_raw_frame` で生バイナリ転送し、Viewer の `RetainingQueue` に直結する。
//!
//! Memory: `mem_1ChYqo1fz7JKpBGeEDTpRk`, `mem_1ChYqoEqzifLSKCqyQU1UG`

use std::collections::{BTreeMap, VecDeque};
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock as SyncRwLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use unison::codec::JsonCodec;
use unison::network::DatagramChannel;
use unison::network::context::ConnectionContext;
use unison::network::server::ServerHandle;
use unison::network::stream::TypedFrame;
use unison::network::{
    MessageType, NetworkError, ProtocolClient, ProtocolServer, UnisonChannel, UnisonStream,
};
use unison::sync::{FEED_PATIENCE, FeedAcceptor};

use crate::audio::{AudioChunk, DEFAULT_SAMPLE_RATE};
use crate::auth::{
    AuthError, AuthPolicy, FieldKey, MAX_AUDIENCE_SLOTS, MAX_AUDIENCE_VALUE_BYTES,
    MAX_SLOT_NAME_BYTES, OWN_PRESENCE_PREFIX, Role, VerifiedIdentity,
};
use crate::club::{CLUB_BLUEPRINT_SLOT, ClubBlueprint, EvaluatedSceneFrame, evaluate_scene};
#[cfg(target_os = "macos")]
use crate::macos_audio::MacCoreAudioOutput;
use crate::presence::{
    DiverSnapshot, JoinRequest, PresenceBroadcast, PresenceMoveDatagram, PresenceRegistry,
    PresenceRoster, ViewerPresence, valid_pose,
};
use crate::queue::RetainingQueue;
use crate::renderer::AudioRenderer;
use crate::state::{TimedSlotUpdate, TimedSlotValue, TimedStateBuffer};
use crate::timeline::{GhostXForm, TimeUs, Timeline};

pub const FLOOR_BURST_KDL: &str = include_str!("../schemas/floor_burst.kdl");
pub const PROTOCOL_NAME: &str = "floor-burst";
pub const NAMESPACE: &str = "club.chronista.floor_burst";

pub const PRESENCE_DATAGRAM_CHANNEL: &str = "burst.presence.dg";
pub const PRESENCE_CHANNEL_ID: u64 = 1;
pub const CONTROL_CHANNEL: &str = "burst.control";
pub const AUDIO_INGEST_CHANNEL: &str = "burst.audio.ingest";
pub const STATE_FEED_CHANNEL: &str = "burst.state.feed";
pub const AUDIO_FEED_CHANNEL: &str = "burst.audio.feed";

pub const METHOD_LIST: &str = "List";
pub const METHOD_AUTHORIZE: &str = "Authorize";
pub const METHOD_JOIN: &str = "Join";
pub const METHOD_FEED_STATE: &str = "FeedState";
pub const METHOD_SET_TIMELINE: &str = "SetTimeline";
pub const PRESENCE_SLOT: &str = ".presence";
pub const TIMELINE_SLOT: &str = ".timeline";

/// 512 slots * 10ms = 5.12 seconds of lock-free retained audio window capacity.
pub const DEFAULT_AUDIO_QUEUE_CAPACITY: usize = 512;
pub const RECENT_AUDIO_CHUNKS: usize = 64;
const RECENT_AUDIO_WINDOW_US: i128 = (RECENT_AUDIO_CHUNKS as i128) * 10_000;
const RECENT_STATE_PER_SLOT: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListReply {
    pub fields: Vec<FieldKey>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct AuthorizeRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_token: Option<String>,
}

impl std::fmt::Debug for AuthorizeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuthorizeRequest")
            .field("owner", &self.owner)
            .field("name", &self.name)
            .field("join_token", &self.join_token.as_ref().map(|_| "…"))
            .finish()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthorizeReply {
    pub ok: bool,
    pub field: String,
    pub role: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinReply {
    #[serde(default)]
    pub field: String,
    pub self_diver_id: u64,
    pub presence_token: u64,
    pub divers: Vec<DiverSnapshot>,
    pub presence_rev: u64,
    pub timeline: Timeline,
    pub slots: BTreeMap<String, TimedSlotValue>,
    #[serde(default)]
    pub history: Vec<TimedSlotUpdate>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeedStateRequest {
    pub slot: String,
    pub at_time_us: TimeUs,
    pub value: serde_json::Value,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeedStateReply {
    pub entry: TimedSlotValue,
}

struct HubState {
    timeline: Timeline,
    next_rev: u64,
    slots: BTreeMap<String, TimedSlotValue>,
    history: BTreeMap<String, VecDeque<TimedSlotValue>>,
    /// 入室中の観客セッション数（`sub` ごと）。0 になった `sub` の `presence.<sub>.*` は回収する。
    audience_sessions: BTreeMap<String, usize>,
}

#[derive(Default)]
struct AudioCache {
    next_delivery: u64,
    recent: VecDeque<(u64, Bytes)>,
}

struct BurstHub {
    field_key: FieldKey,
    auth: AuthPolicy,
    last_auth_warn: Mutex<Option<Instant>>,
    presence: Mutex<PresenceRegistry>,
    presence_tx: watch::Sender<PresenceRoster>,
    // await をまたいで保持しない。DiverSession::drop から同期的に回収するため std の lock を使う。
    state: SyncRwLock<HubState>,
    state_tx: broadcast::Sender<TimedSlotUpdate>,
    audio_tx: broadcast::Sender<(u64, Bytes)>,
    audio_cache: Mutex<AudioCache>,
}

impl BurstHub {
    #[cfg(test)]
    fn new(timeline: Timeline) -> Self {
        Self::with_auth(timeline, FieldKey::local_default(), AuthPolicy::OpenLocal)
    }

    fn with_auth(timeline: Timeline, field_key: FieldKey, auth: AuthPolicy) -> Self {
        let (state_tx, _) = broadcast::channel(512);
        let (audio_tx, _) = broadcast::channel(1024);
        Self {
            field_key,
            auth,
            last_auth_warn: Mutex::new(None),
            presence: Mutex::new(PresenceRegistry::default()),
            presence_tx: watch::channel(PresenceRoster::default()).0,
            state: SyncRwLock::new(HubState {
                timeline,
                next_rev: 1,
                slots: BTreeMap::new(),
                history: BTreeMap::new(),
                audience_sessions: BTreeMap::new(),
            }),
            state_tx,
            audio_tx,
            audio_cache: Mutex::new(AudioCache::default()),
        }
    }

    fn matches_target(&self, owner: Option<&str>, name: Option<&str>) -> bool {
        match (owner, name) {
            (None, None) => true,
            (owner_opt, Some(name)) => {
                owner_opt.unwrap_or("") == self.field_key.owner && name == self.field_key.name
            }
            (Some(_), None) => false,
        }
    }

    fn admit(
        &self,
        join_token: Option<&str>,
    ) -> std::result::Result<Option<VerifiedIdentity>, AuthError> {
        let res = self.auth.admit(&self.field_key, join_token);
        if let Err(err) = &res {
            let mut guard = self
                .last_auth_warn
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if guard.is_none_or(|prev| now.duration_since(prev) >= Duration::from_secs(1)) {
                *guard = Some(now);
                tracing::warn!(field = %self.field_key, reason = %err, "rejected unauthorized field request");
            }
        }
        res
    }

    async fn snapshot(&self) -> (JoinReply, VecDeque<(u64, Bytes)>, Option<u64>) {
        let guard = self.state.read().expect("state lock");
        let cache = self.audio_cache.lock().expect("audio cache lock");
        let audio = cache.recent.clone();
        let watermark = cache.next_delivery.checked_sub(1);
        (
            JoinReply {
                field: self.field_key.canonical(),
                self_diver_id: 0,
                presence_token: 0,
                divers: vec![],
                presence_rev: 0,
                timeline: guard.timeline,
                slots: guard.slots.clone(),
                history: guard
                    .history
                    .iter()
                    .flat_map(|(slot, entries)| {
                        entries.iter().map(|entry| TimedSlotUpdate {
                            slot: slot.clone(),
                            entry: entry.clone(),
                        })
                    })
                    .collect(),
            },
            audio,
            watermark,
        )
    }

    async fn apply_state(&self, req: FeedStateRequest) -> TimedSlotValue {
        let mut guard = self.state.write().expect("state lock");
        self.commit_state(&mut guard, req)
    }

    /// `role` の権限と観客クォータの内側でだけ状態を反映する。`Err` は wire に返すエラーコード。
    async fn apply_state_as(
        &self,
        role: &Role,
        req: FeedStateRequest,
    ) -> std::result::Result<TimedSlotValue, &'static str> {
        if !role.can_set_slot(&req.slot) {
            return Err("forbidden");
        }
        let Role::Audience { sub } = role else {
            return Ok(self.apply_state(req).await);
        };
        if serde_json::to_vec(&req.value).map_or(usize::MAX, |json| json.len())
            > MAX_AUDIENCE_VALUE_BYTES
        {
            return Err("payload_too_large");
        }
        // 入室確認・件数確認・反映を同じ lock の中で行い、並行する更新や退場とすれ違わせない。
        let mut guard = self.state.write().expect("state lock");
        if !guard.audience_sessions.contains_key(sub) {
            return Err("not_joined");
        }
        if !guard.slots.contains_key(&req.slot) {
            let own = own_presence_prefix(sub);
            let held = guard
                .slots
                .range(own.clone()..)
                .take_while(|(slot, _)| slot.starts_with(&own))
                .count();
            if held >= MAX_AUDIENCE_SLOTS {
                return Err("too_many_slots");
            }
        }
        Ok(self.commit_state(&mut guard, req))
    }

    fn commit_state(&self, state: &mut HubState, req: FeedStateRequest) -> TimedSlotValue {
        let rev = state.next_rev;
        state.next_rev += 1;
        let at_beats = state.timeline.to_beats(req.at_time_us);
        let entry = TimedSlotValue {
            rev,
            at_time_us: req.at_time_us,
            at_beats,
            value: req.value,
        };
        state.slots.insert(req.slot.clone(), entry.clone());
        // 観客スロットは最新値だけを持つ。履歴に積むと JoinReply が人数 × 128 世代で膨らむ。
        if !req.slot.starts_with(OWN_PRESENCE_PREFIX) {
            let history = state.history.entry(req.slot.clone()).or_default();
            history.push_back(entry.clone());
            if history.len() > RECENT_STATE_PER_SLOT {
                history.pop_front();
            }
        }

        let _ = self.state_tx.send(TimedSlotUpdate {
            slot: req.slot,
            entry: entry.clone(),
        });
        entry
    }

    fn enter_audience(&self, sub: &str) {
        let mut guard = self.state.write().expect("state lock");
        *guard.audience_sessions.entry(sub.to_owned()).or_default() += 1;
    }

    /// 同じ `sub` の最後のセッションが閉じたら `presence.<sub>.*` を消す。
    fn leave_audience(&self, sub: &str) {
        // Drop から呼ばれるので、poison されていても panic させない。
        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        if let Some(sessions) = guard.audience_sessions.get_mut(sub) {
            *sessions -= 1;
            if *sessions > 0 {
                return;
            }
        }
        guard.audience_sessions.remove(sub);
        let own = own_presence_prefix(sub);
        guard.slots.retain(|slot, _| !slot.starts_with(&own));
        guard.history.retain(|slot, _| !slot.starts_with(&own));
    }

    async fn set_timeline(&self, timeline: Timeline) {
        let mut guard = self.state.write().expect("state lock");
        let prev_origin = guard.timeline.time_origin_us;
        guard.timeline = timeline;
        {
            let mut cache = self.audio_cache.lock().expect("audio cache lock");
            let contiguous_live = cache
                .recent
                .back()
                .and_then(|(_, raw)| AudioChunk::decode_bytes(raw.as_ref()).ok())
                .is_some_and(|last| {
                    if timeline.time_origin_us == prev_origin {
                        true
                    } else {
                        let gap_us = i128::from(timeline.time_origin_us.0)
                            - i128::from(last.end_time_us().0);
                        (-RECENT_AUDIO_WINDOW_US..=RECENT_AUDIO_WINDOW_US).contains(&gap_us)
                    }
                });
            if !contiguous_live {
                cache.recent.clear();
            }
        }
        let entry = TimedSlotValue {
            rev: guard.next_rev,
            at_time_us: timeline.time_origin_us,
            at_beats: timeline.beat_origin,
            value: serde_json::to_value(timeline).expect("serializable timeline"),
        };
        guard.next_rev += 1;
        guard.slots.insert(TIMELINE_SLOT.into(), entry.clone());
        let _ = self.state_tx.send(TimedSlotUpdate {
            slot: TIMELINE_SLOT.into(),
            entry,
        });
    }

    fn broadcast_audio(&self, raw_chunk: Bytes) {
        let mut cache = self.audio_cache.lock().expect("audio cache lock");
        if let Ok(incoming) = AudioChunk::decode_bytes(raw_chunk.as_ref())
            && let Some((_, prev_raw)) = cache.recent.back()
        {
            let contiguous = AudioChunk::decode_bytes(prev_raw.as_ref()).is_ok_and(|prev| {
                incoming.seq > prev.seq
                    && (i128::from(incoming.begin_time_us.0) - i128::from(prev.end_time_us().0))
                        .abs()
                        <= 100_000
            });
            if !contiguous {
                cache.recent.clear();
            }
        }
        let delivery = cache.next_delivery;
        cache.next_delivery += 1;
        cache.recent.push_back((delivery, raw_chunk.clone()));
        if cache.recent.len() > RECENT_AUDIO_CHUNKS {
            cache.recent.pop_front();
        }
        // Publish under the same lock: a snapshot cannot observe an unpublished prefix.
        let _ = self.audio_tx.send((delivery, raw_chunk));
    }
}

fn own_presence_prefix(sub: &str) -> String {
    format!("{OWN_PRESENCE_PREFIX}{sub}.")
}

/// Field Server: QUIC 上で Reliable State Lane と Reliable Audio Lane を中継・配信する。
pub struct BurstServer {
    handle: ServerHandle,
    hub: Arc<BurstHub>,
}

impl BurstServer {
    pub async fn start(listen: &str, initial_timeline: Timeline) -> Result<Self> {
        Self::start_with_auth(
            listen,
            initial_timeline,
            FieldKey::local_default(),
            AuthPolicy::OpenLocal,
        )
        .await
    }

    pub async fn start_with_auth(
        listen: &str,
        initial_timeline: Timeline,
        field_key: FieldKey,
        auth: AuthPolicy,
    ) -> Result<Self> {
        field_key
            .check()
            .map_err(|e| anyhow!("invalid field key: {e}"))?;
        if !auth.requires_token() {
            let mut addrs = listen
                .to_socket_addrs()
                .with_context(|| format!("invalid listen address: {listen}"))?;
            let first = addrs
                .next()
                .ok_or_else(|| anyhow!("listen address resolved to empty set: {listen}"))?;
            if !first.ip().is_loopback() {
                bail!(
                    "non-loopback --listen ({listen}) requires --jwks join_token verification (D45)"
                );
            }
        }

        let hub = Arc::new(BurstHub::with_auth(initial_timeline, field_key, auth));
        let server =
            ProtocolServer::with_identity(PROTOCOL_NAME, env!("CARGO_PKG_VERSION"), NAMESPACE);
        server.enable_discovery(FLOOR_BURST_KDL).await?;

        let hub_ctrl = hub.clone();
        server
            .register_channel(CONTROL_CHANNEL, move |ctx, stream| {
                let hub = hub_ctrl.clone();
                async move { serve_control(hub, ctx, Arc::new(UnisonChannel::new(stream))).await }
            })
            .await;

        let hub_audio = hub.clone();
        server
            .register_channel(AUDIO_INGEST_CHANNEL, move |ctx, stream| {
                let hub = hub_audio.clone();
                async move { serve_audio_ingest(hub, ctx, stream).await }
            })
            .await;

        let server = Arc::new(server);
        let weak_server = Arc::downgrade(&server);
        let presence_hub = hub.clone();
        server
            .register_channel_datagram(
                PRESENCE_DATAGRAM_CHANNEL,
                PRESENCE_CHANNEL_ID,
                move |chan: DatagramChannel<JsonCodec>| {
                    let hub = presence_hub.clone();
                    let server = weak_server.clone();
                    async move {
                        loop {
                            let pose = match chan.recv_event::<PresenceMoveDatagram>().await {
                                Ok(pose) => pose,
                                Err(NetworkError::Codec(_)) => continue,
                                Err(_) => break,
                            };
                            let update =
                                hub.presence.lock().expect("presence lock").apply_move(pose);
                            if let Some(update) = update {
                                let Some(server) = server.upgrade() else {
                                    break;
                                };
                                let _ = server
                                    .broadcast::<PresenceBroadcast, JsonCodec>(
                                        PRESENCE_DATAGRAM_CHANNEL,
                                        &update,
                                    )
                                    .await;
                            }
                        }
                    }
                },
            )
            .await;
        let handle = server.listener(listen).spawn().await?;
        Ok(Self { handle, hub })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.handle.local_addr()
    }

    pub fn field_key(&self) -> &FieldKey {
        &self.hub.field_key
    }

    pub async fn shutdown(self) {
        let _ = self.handle.shutdown().await;
    }

    /// サーバーに直接空間状態を投入するヘルパー
    pub async fn feed_state(
        &self,
        slot: impl Into<String>,
        at_time_us: TimeUs,
        value: serde_json::Value,
    ) -> TimedSlotValue {
        self.hub
            .apply_state(FeedStateRequest {
                slot: slot.into(),
                at_time_us,
                value,
            })
            .await
    }

    /// サーバーに直接 24/48 AudioChunk を投入するヘルパー
    pub fn feed_audio(&self, chunk: &AudioChunk) {
        self.hub.broadcast_audio(chunk.encode_bytes());
    }
}

// Drop runs on all exits, including ? and task cancellation.
struct DiverSession {
    hub: Arc<BurstHub>,
    id: u64,
    /// 観客として入室したセッションの `sub`（演者は `None`）。
    audience_sub: Option<String>,
}
impl DiverSession {
    fn new(hub: Arc<BurstHub>, id: u64, role: &Role) -> Self {
        let audience_sub = match role {
            Role::Audience { sub } => Some(sub.clone()),
            Role::Performer => None,
        };
        if let Some(sub) = &audience_sub {
            hub.enter_audience(sub);
        }
        Self {
            hub,
            id,
            audience_sub,
        }
    }
}
impl Drop for DiverSession {
    fn drop(&mut self) {
        // 名簿から消える時点でスロットも消えているよう、回収を先に行う。
        if let Some(sub) = &self.audience_sub {
            self.hub.leave_audience(sub);
        }
        let mut registry = self.hub.presence.lock().expect("presence lock");
        registry.remove(self.id);
        self.hub.presence_tx.send_replace(registry.roster());
    }
}

// JoinHandle alone detaches on Drop. Own cancellation explicitly so even a
// handler cancelled during stream setup cannot leave a forwarding task alive.
struct ControlForwarders(Vec<JoinHandle<()>>);
impl Drop for ControlForwarders {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

async fn serve_control(
    hub: Arc<BurstHub>,
    ctx: Arc<ConnectionContext>,
    channel: Arc<UnisonChannel>,
) -> std::result::Result<(), NetworkError> {
    let mut forwarders = ControlForwarders(Vec::new());
    let mut session: Option<DiverSession> = None;
    loop {
        let message = match channel.recv().await {
            Ok(msg) if msg.msg_type == MessageType::Request => msg,
            Ok(_) => continue,
            Err(err) if err.is_normal_close() => break Ok(()),
            Err(err) => break Err(err),
        };

        match message.method.as_str() {
            METHOD_LIST => {
                let reply = ListReply {
                    fields: vec![hub.field_key.clone()],
                };
                channel
                    .send_response(message.id, &message.method, &reply)
                    .await?;
            }
            METHOD_AUTHORIZE => {
                let req: AuthorizeRequest = message
                    .payload_as_value()
                    .and_then(|v| serde_json::from_value(v).map_err(Into::into))?;
                if !hub.matches_target(req.owner.as_deref(), req.name.as_deref()) {
                    channel
                        .send_error(
                            message.id,
                            &message.method,
                            &serde_json::json!({"error": "no_such_field"}),
                        )
                        .await?;
                    continue;
                }
                let verified = match hub.admit(req.join_token.as_deref()) {
                    Ok(v) => v,
                    Err(_) => {
                        channel
                            .send_error(
                                message.id,
                                &message.method,
                                &serde_json::json!({"error": "unauthorized"}),
                            )
                            .await?;
                        continue;
                    }
                };
                let role = verified
                    .as_ref()
                    .map(|v| v.role.clone())
                    .unwrap_or(Role::Performer);
                if !role.is_performer() {
                    channel
                        .send_error(
                            message.id,
                            &message.method,
                            &serde_json::json!({"error": "forbidden"}),
                        )
                        .await?;
                    continue;
                }
                ctx.set_principal(Arc::new(role)).await;
                channel
                    .send_response(
                        message.id,
                        &message.method,
                        &AuthorizeReply {
                            ok: true,
                            field: hub.field_key.canonical(),
                            role: "performer".into(),
                        },
                    )
                    .await?;
            }
            METHOD_JOIN => {
                if session.is_some() {
                    channel
                        .send_error(
                            message.id,
                            &message.method,
                            &serde_json::json!({"error":"already joined"}),
                        )
                        .await?;
                    continue;
                }
                let req: JoinRequest = message
                    .payload_as_value()
                    .and_then(|v| serde_json::from_value(v).map_err(Into::into))?;
                if !hub.matches_target(req.owner.as_deref(), req.name.as_deref()) {
                    channel
                        .send_error(
                            message.id,
                            &message.method,
                            &serde_json::json!({"error":"no_such_field"}),
                        )
                        .await?;
                    continue;
                }
                let verified = match hub.admit(req.join_token.as_deref()) {
                    Ok(v) => v,
                    Err(_) => {
                        channel
                            .send_error(
                                message.id,
                                &message.method,
                                &serde_json::json!({"error":"unauthorized"}),
                            )
                            .await?;
                        continue;
                    }
                };
                let role = verified
                    .as_ref()
                    .map(|v| v.role.clone())
                    .unwrap_or(Role::Performer);
                ctx.set_principal(Arc::new(role.clone())).await;

                let mut presence_rx = hub.presence_tx.subscribe();
                let (id, token, roster) = {
                    let mut registry = hub.presence.lock().expect("presence lock");
                    let (id, token) = registry
                        .join_verified(req.display_name, verified.as_ref())
                        .map_err(|e| NetworkError::Protocol(e.to_string()))?;
                    let roster = registry.roster();
                    hub.presence_tx.send_replace(roster.clone());
                    (id, token, roster)
                };
                session = Some(DiverSession::new(hub.clone(), id, &role));
                // Subscribe to state & audio broadcasts BEFORE taking snapshot so no update is missed
                let mut state_rx = hub.state_tx.subscribe();
                let mut audio_rx = hub.audio_tx.subscribe();
                let (mut snapshot, recent, watermark) = hub.snapshot().await;
                snapshot.self_diver_id = id;
                snapshot.presence_token = token;
                snapshot.divers = roster.divers;
                snapshot.presence_rev = roster.rev;

                let state_stream = ctx.open_server_stream(STATE_FEED_CHANNEL).await?;
                let audio_stream = ctx.open_server_stream(AUDIO_FEED_CHANNEL).await?;

                let state_task = tokio::spawn(async move {
                    loop {
                        let update = tokio::select! {
                            changed = presence_rx.changed() => {
                                if changed.is_err() { break; }
                                let roster = presence_rx.borrow_and_update().clone();
                                TimedSlotUpdate { slot: PRESENCE_SLOT.into(), entry: TimedSlotValue {
                                    rev: roster.rev, at_time_us: TimeUs(0), at_beats: crate::timeline::Beats(0),
                                    value: serde_json::to_value(roster).expect("roster JSON"),
                                }}
                            }
                            update = state_rx.recv() => match update {
                                Ok(update) => update,
                                Err(_) => break,
                            }
                        };
                        let Ok(bytes) = serde_json::to_vec(&update) else {
                            continue;
                        };
                        if state_stream.send_raw_frame(&bytes).await.is_err() {
                            break;
                        }
                    }
                    let _ = state_stream.close_stream().await;
                });

                let audio_task = tokio::spawn(async move {
                    let mut last_delivery = watermark;
                    for (delivery, raw_chunk) in recent {
                        if audio_stream.send_raw_frame(&raw_chunk).await.is_err() {
                            return;
                        }
                        last_delivery = Some(delivery);
                    }
                    while let Ok((delivery, raw_chunk)) = audio_rx.recv().await {
                        if last_delivery.is_some_and(|last| delivery <= last) {
                            continue;
                        }
                        if audio_stream.send_raw_frame(&raw_chunk).await.is_err() {
                            break;
                        }
                        last_delivery = Some(delivery);
                    }
                    let _ = audio_stream.close_stream().await;
                });

                forwarders.0.push(state_task);
                forwarders.0.push(audio_task);

                channel
                    .send_response(message.id, &message.method, &snapshot)
                    .await?;
            }
            METHOD_SET_TIMELINE => {
                if hub.auth.requires_token() {
                    let role = ctx
                        .principal()
                        .await
                        .and_then(|p| p.downcast_ref::<Role>().cloned());
                    match role {
                        None => {
                            channel
                                .send_error(
                                    message.id,
                                    &message.method,
                                    &serde_json::json!({"error": "unauthorized"}),
                                )
                                .await?;
                            continue;
                        }
                        Some(r) if !r.is_performer() => {
                            channel
                                .send_error(
                                    message.id,
                                    &message.method,
                                    &serde_json::json!({"error": "forbidden"}),
                                )
                                .await?;
                            continue;
                        }
                        Some(_) => {}
                    }
                }
                let timeline: Timeline = message
                    .payload_as_value()
                    .and_then(|v| serde_json::from_value(v).map_err(Into::into))?;
                if !timeline.is_valid() {
                    channel
                        .send_error(
                            message.id,
                            &message.method,
                            &serde_json::json!({"error": "invalid tempo"}),
                        )
                        .await?;
                    continue;
                }
                hub.set_timeline(timeline).await;
                channel
                    .send_response(
                        message.id,
                        &message.method,
                        &serde_json::json!({"ok": true}),
                    )
                    .await?;
            }
            METHOD_FEED_STATE => {
                let req: FeedStateRequest = message
                    .payload_as_value()
                    .and_then(|v| serde_json::from_value(v).map_err(Into::into))?;
                if req.slot == TIMELINE_SLOT || req.slot == PRESENCE_SLOT {
                    channel.send_error(message.id, &message.method, &serde_json::json!({"error": "reserved slot: use SetTimeline for .timeline; .presence is server-owned"})).await?;
                    continue;
                }
                let applied = if hub.auth.requires_token() {
                    let role = ctx
                        .principal()
                        .await
                        .and_then(|p| p.downcast_ref::<Role>().cloned());
                    match role {
                        Some(role) => hub.apply_state_as(&role, req).await,
                        None => Err("unauthorized"),
                    }
                } else if req.slot.len() > MAX_SLOT_NAME_BYTES {
                    // OpenLocal（loopback 限定）はロール認可を行わず、名前長だけを制限する
                    Err("forbidden")
                } else {
                    Ok(hub.apply_state(req).await)
                };
                match applied {
                    Ok(entry) => {
                        channel
                            .send_response(message.id, &message.method, &FeedStateReply { entry })
                            .await?;
                    }
                    Err(code) => {
                        channel
                            .send_error(
                                message.id,
                                &message.method,
                                &serde_json::json!({ "error": code }),
                            )
                            .await?;
                    }
                }
            }
            other => {
                channel
                    .send_error(
                        message.id,
                        other,
                        &serde_json::json!({ "error": "unknown_method" }),
                    )
                    .await?;
            }
        }
    }
}

async fn serve_audio_ingest(
    hub: Arc<BurstHub>,
    ctx: Arc<ConnectionContext>,
    stream: UnisonStream,
) -> std::result::Result<(), NetworkError> {
    let mut authorized = !hub.auth.requires_token();
    loop {
        match stream.recv_typed_frame().await {
            Ok(TypedFrame::Raw(bytes)) => {
                if !authorized {
                    let is_performer = ctx
                        .principal()
                        .await
                        .and_then(|p| p.downcast_ref::<Role>().cloned())
                        .is_some_and(|r| r.is_performer());
                    if !is_performer {
                        let _ = stream.close_stream().await;
                        break Err(NetworkError::Protocol("forbidden".into()));
                    }
                    authorized = true;
                }
                hub.broadcast_audio(Bytes::from(bytes));
                // Send 1-byte raw ack so Feeder knows the chunk is ingested
                stream.send_raw_frame(&[1]).await?;
            }
            Ok(TypedFrame::Protocol(_)) => continue,
            Err(err) if err.is_normal_close() => break Ok(()),
            Err(NetworkError::Quic(msg)) if msg.contains("Failed to read frame length") => {
                break Ok(());
            }
            Err(err) => break Err(err),
        }
    }
}

/// Feeder（送り手）: 空間状態（パラメータ）と 24-bit / 48kHz AudioChunk を共通 Timeline で Field Server へ送出する。
pub struct BurstFeeder {
    client: ProtocolClient,
    control: UnisonChannel,
    audio_ingest: UnisonChannel,
}

impl BurstFeeder {
    pub async fn connect(addr: SocketAddr) -> Result<Self> {
        Self::connect_with_auth(addr, None, None).await
    }

    pub async fn connect_with_auth(
        addr: SocketAddr,
        field: Option<&FieldKey>,
        join_token: Option<&str>,
    ) -> Result<Self> {
        let client = ProtocolClient::insecure_localhost()?;
        client
            .connect(&addr.to_string())
            .await
            .context("Feeder failed to connect to BurstServer")?;
        let control = client.open_channel(CONTROL_CHANNEL).await?;
        if field.is_some() || join_token.is_some() {
            let req = AuthorizeRequest {
                owner: field.map(|f| f.owner.clone()),
                name: field.map(|f| f.name.clone()),
                join_token: join_token.map(ToOwned::to_owned),
            };
            let _reply: AuthorizeReply = control
                .request(METHOD_AUTHORIZE, &req)
                .await
                .context("Feeder performer authorization refused")?;
        }
        let audio_ingest = client.open_channel(AUDIO_INGEST_CHANNEL).await?;
        Ok(Self {
            client,
            control,
            audio_ingest,
        })
    }

    pub async fn set_timeline(&self, timeline: Timeline) -> Result<()> {
        let _: serde_json::Value = self.control.request(METHOD_SET_TIMELINE, &timeline).await?;
        Ok(())
    }

    pub async fn feed_state(
        &self,
        slot: impl Into<String>,
        at_time_us: TimeUs,
        value: serde_json::Value,
    ) -> Result<TimedSlotValue> {
        let req = FeedStateRequest {
            slot: slot.into(),
            at_time_us,
            value,
        };
        let reply: FeedStateReply = self.control.request(METHOD_FEED_STATE, &req).await?;
        Ok(reply.entry)
    }

    pub async fn feed_audio(&self, chunk: &AudioChunk) -> Result<()> {
        let wire = chunk.encode_bytes();
        self.audio_ingest.send_raw(&wire).await?;
        let _ack = self.audio_ingest.recv_raw().await?;
        Ok(())
    }

    pub async fn close(self) {
        let _ = self.audio_ingest.close().await;
        let _ = self.control.close().await;
        let _ = self.client.disconnect().await;
    }
}

/// Viewer（受け手: Mac / Vision Pro ネイティブ）:
/// Reliable State Stream と Reliable Audio Stream を受け取り、
/// CoreAudio の出力時刻（`mHostTime + outputLatency`）で 24/48 Audio と空間状態を同期させる。
pub struct BurstViewer {
    field: String,
    presence: Arc<Mutex<ViewerPresence>>,
    datagram: Arc<DatagramChannel<JsonCodec>>,
    self_diver_id: u64,
    presence_token: u64,
    pose_seq: AtomicU64,
    client: ProtocolClient,
    control: UnisonChannel,
    timeline: Arc<SyncRwLock<Timeline>>,
    audio_queue: Option<RetainingQueue>,
    audio_count_rx: watch::Receiver<usize>,
    state_buffer: Arc<Mutex<TimedStateBuffer>>,
    state_count_rx: watch::Receiver<usize>,
    playhead_time_us: Arc<AtomicI64>,
    latency_offset_us: i64,
    renderer: AudioRenderer,
    tasks: Vec<JoinHandle<()>>,
}

impl BurstViewer {
    pub async fn join(addr: SocketAddr, latency_offset_us: i64) -> Result<Self> {
        Self::join_as(addr, latency_offset_us, None).await
    }

    pub async fn join_as(
        addr: SocketAddr,
        latency_offset_us: i64,
        display_name: Option<String>,
    ) -> Result<Self> {
        Self::join_with_auth(addr, latency_offset_us, display_name, None, None).await
    }

    pub async fn join_with_auth(
        addr: SocketAddr,
        latency_offset_us: i64,
        display_name: Option<String>,
        field: Option<&FieldKey>,
        join_token: Option<String>,
    ) -> Result<Self> {
        let client = ProtocolClient::insecure_localhost()?;
        let state_acceptor = FeedAcceptor::register(&client, STATE_FEED_CHANNEL).await;
        let audio_acceptor = FeedAcceptor::register(&client, AUDIO_FEED_CHANNEL).await;

        client
            .connect(&addr.to_string())
            .await
            .context("Viewer failed to connect to BurstServer")?;
        let control = client.open_channel(CONTROL_CHANNEL).await?;
        let datagram = Arc::new(
            client
                .open_datagram_channel(PRESENCE_DATAGRAM_CHANNEL, PRESENCE_CHANNEL_ID)
                .await?,
        );
        let reply: JoinReply = control
            .request(
                METHOD_JOIN,
                &JoinRequest {
                    owner: field.map(|f| f.owner.clone()),
                    name: field.map(|f| f.name.clone()),
                    display_name,
                    join_token,
                },
            )
            .await?;
        let presence = Arc::new(Mutex::new(ViewerPresence::new(
            reply.self_diver_id,
            PresenceRoster {
                rev: reply.presence_rev,
                divers: reply.divers,
            },
        )));

        let state_stream = state_acceptor
            .wait(FEED_PATIENCE)
            .await
            .map_err(|e| anyhow!("failed to accept state feed: {e}"))?;
        let audio_stream = audio_acceptor
            .wait(FEED_PATIENCE)
            .await
            .map_err(|e| anyhow!("failed to accept audio feed: {e}"))?;

        let audio_queue = RetainingQueue::new(DEFAULT_AUDIO_QUEUE_CAPACITY);
        let audio_writer = audio_queue.writer();
        let (audio_count_tx, audio_count_rx) = watch::channel(0_usize);

        let timeline = Arc::new(SyncRwLock::new(reply.timeline));
        let mut timeline_rev = reply.slots.get(TIMELINE_SLOT).map_or(0, |v| v.rev);
        let mut initial_state_buf = TimedStateBuffer::new();
        // Reconstruct state at the playhead, not at the latest scheduled (future) cue.
        for (slot, entry) in reply.slots {
            initial_state_buf.schedule_update(TimedSlotUpdate { slot, entry });
        }
        for update in reply.history {
            initial_state_buf.schedule_update(update);
        }
        initial_state_buf.advance_to(reply.timeline.time_origin_us);
        let state_buffer = Arc::new(Mutex::new(initial_state_buf));
        let (state_count_tx, state_count_rx) = watch::channel(0_usize);

        let playhead_time_us = Arc::new(AtomicI64::new(reply.timeline.time_origin_us.0));
        let renderer = AudioRenderer::new(
            GhostXForm::default(),
            latency_offset_us,
            DEFAULT_SAMPLE_RATE,
            playhead_time_us.clone(),
        );

        // Spawn Reliable State Lane receiver task
        let state_buf_clone = state_buffer.clone();
        let timeline_clone = timeline.clone();
        let presence_clone = presence.clone();
        let state_task = tokio::spawn(async move {
            let mut count = 0_usize;
            while let Ok(TypedFrame::Raw(bytes)) = state_stream.recv_typed_frame().await {
                if let Ok(update) = serde_json::from_slice::<TimedSlotUpdate>(&bytes) {
                    if update.slot == PRESENCE_SLOT {
                        if let Ok(roster) =
                            serde_json::from_value::<PresenceRoster>(update.entry.value)
                        {
                            presence_clone
                                .lock()
                                .expect("presence lock")
                                .reconcile(roster);
                        }
                        continue;
                    }
                    if update.slot == TIMELINE_SLOT
                        && update.entry.rev > timeline_rev
                        && let Ok(value) =
                            serde_json::from_value::<Timeline>(update.entry.value.clone())
                    {
                        *timeline_clone.write().expect("timeline lock") = value;
                        timeline_rev = update.entry.rev;
                    }
                    if let Ok(mut guard) = state_buf_clone.lock() {
                        guard.schedule_update(update);
                    }
                    count += 1;
                    let _ = state_count_tx.send(count);
                }
            }
        });

        // Spawn Reliable Audio Lane receiver task -> pushes into Lock-Free RetainingQueue with backpressure
        let audio_task = tokio::spawn(async move {
            let mut count = 0_usize;
            while let Ok(TypedFrame::Raw(bytes)) = audio_stream.recv_typed_frame().await {
                if let Ok(mut chunk) = AudioChunk::decode_bytes(&bytes) {
                    loop {
                        match audio_writer.try_push_chunk(chunk) {
                            Ok(()) => {
                                count += 1;
                                let _ = audio_count_tx.send(count);
                                break;
                            }
                            Err(returned) => {
                                chunk = returned;
                                tokio::time::sleep(Duration::from_millis(2)).await;
                            }
                        }
                    }
                }
            }
        });

        let dg = datagram.clone();
        let presence_recv = presence.clone();
        let presence_task = tokio::spawn(async move {
            loop {
                match dg.recv_event::<PresenceBroadcast>().await {
                    Ok(pose) => presence_recv.lock().expect("presence lock").receive(pose),
                    Err(NetworkError::Codec(_)) => continue,
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            field: reply.field,
            presence,
            datagram,
            self_diver_id: reply.self_diver_id,
            presence_token: reply.presence_token,
            pose_seq: AtomicU64::new(0),
            client,
            control,
            timeline,
            audio_queue: Some(audio_queue),
            audio_count_rx,
            state_buffer,
            state_count_rx,
            playhead_time_us,
            latency_offset_us,
            renderer,
            tasks: vec![state_task, audio_task, presence_task],
        })
    }

    pub fn self_diver_id(&self) -> u64 {
        self.self_diver_id
    }

    pub fn field_canonical(&self) -> &str {
        &self.field
    }

    pub async fn send_pose(&self, pos: [f32; 3], yaw_deg: f32) -> Result<()> {
        if !valid_pose(pos, yaw_deg) {
            bail!("invalid floor pose");
        }
        let seq = self.pose_seq.fetch_add(1, Ordering::Relaxed) + 1;
        self.datagram
            .send_event(&PresenceMoveDatagram {
                diver_id: self.self_diver_id,
                presence_token: self.presence_token,
                seq,
                pos,
                yaw_deg,
            })
            .await?;
        Ok(())
    }

    pub fn timeline(&self) -> Timeline {
        *self.timeline.read().expect("timeline lock")
    }

    pub fn playhead_time_us(&self) -> TimeUs {
        TimeUs(self.playhead_time_us.load(Ordering::Acquire))
    }

    pub fn set_fallback_playhead(&self, time_us: TimeUs) {
        self.playhead_time_us.store(time_us.0, Ordering::Release);
    }

    pub fn current_state(&self) -> BTreeMap<String, TimedSlotValue> {
        self.state_buffer
            .lock()
            .expect("state_buffer lock")
            .current_state()
            .clone()
    }

    /// CoreAudio レンダーコールバック相当の 1 サイクルを実行し、
    /// `m_host_time_us + output_latency_us` に基づくオーディオ波形を描画して `playhead_time_us` を更新する。
    pub fn render_coreaudio_frame(
        &mut self,
        m_host_time_us: i64,
        output_latency_us: i64,
        out_interleaved_stereo: &mut [f32],
    ) -> usize {
        let Some(queue) = self.audio_queue.as_mut() else {
            out_interleaved_stereo.fill(0.0);
            return 0;
        };
        self.renderer.render_callback(
            queue,
            m_host_time_us,
            output_latency_us,
            out_interleaved_stereo,
        )
    }

    /// `AVAudioSourceNode` 等の外部リアルタイムオーディオスレッドへ
    /// `RetainingQueue` と `AudioRenderer` の単一 Reader 所有権を移譲する（ロックフリー駆動用）。
    pub fn take_realtime_audio_reader(&mut self) -> Option<(RetainingQueue, AudioRenderer)> {
        let queue = self.audio_queue.take()?;
        let renderer = AudioRenderer::new(
            GhostXForm::default(),
            self.latency_offset_us,
            DEFAULT_SAMPLE_RATE,
            self.playhead_time_us.clone(),
        );
        Some((queue, renderer))
    }

    /// Mac 実機の CoreAudio DefaultOutput AudioUnit を起動し、
    /// `RetainingQueue` の Reader 所有権を CoreAudio リアルタイムスレッドに移して実時間出力を開始する。
    #[cfg(target_os = "macos")]
    pub fn start_coreaudio_output(&mut self) -> Result<MacCoreAudioOutput> {
        let Some((queue, hw_renderer)) = self.take_realtime_audio_reader() else {
            bail!("CoreAudio output has already been started for this BurstViewer");
        };
        MacCoreAudioOutput::start(queue, hw_renderer)
    }

    /// CoreAudio が公開した最新の `playhead_time_us` に達した空間状態をすべて反映して取得する。
    pub fn sync_spatial_state(&self) -> BTreeMap<String, TimedSlotValue> {
        let playhead = self.playhead_time_us();
        let mut guard = self.state_buffer.lock().expect("state_buffer lock");
        guard.advance_to(playhead).clone()
    }

    /// 現在の `playhead_time_us` における空間状態を同期し、
    /// `.club` slot に KDL Blueprint が入っていればそれを（無ければ `fallback_club` を）用いて
    /// 3D 描画用の `EvaluatedSceneFrame` を導出する。
    pub fn evaluate_current_scene(&self, fallback_club: &ClubBlueprint) -> EvaluatedSceneFrame {
        let playhead = self.playhead_time_us();
        let slots = {
            let mut guard = self.state_buffer.lock().expect("state_buffer lock");
            guard.advance_to(playhead).clone()
        };
        let dynamic_club = slots
            .get(CLUB_BLUEPRINT_SLOT)
            .and_then(|entry| entry.value.as_str())
            .and_then(|kdl_src| ClubBlueprint::parse_kdl(kdl_src).ok());
        let club_ref = dynamic_club.as_ref().unwrap_or(fallback_club);
        let mut frame = evaluate_scene(club_ref, &self.timeline(), playhead, &slots);
        if !self.field.is_empty() {
            frame.field = Some(self.field.clone());
        }
        frame.divers = self.presence.lock().expect("presence lock").evaluate();
        frame
    }

    pub async fn wait_for_audio_chunks(
        &self,
        target_count: usize,
        timeout: Duration,
    ) -> Result<()> {
        let mut rx = self.audio_count_rx.clone();
        tokio::time::timeout(timeout, async move {
            rx.wait_for(|&c| c >= target_count).await.map(|_| ())
        })
        .await
        .context("timed out waiting for audio chunks")?
        .context("audio stream closed before receiving requested chunks")
    }

    pub async fn wait_for_pending_state(&self, timeout: Duration) -> Result<()> {
        let mut rx = self.state_count_rx.clone();
        tokio::time::timeout(timeout, async move {
            rx.wait_for(|&c| c >= 1).await.map(|_| ())
        })
        .await
        .context("timed out waiting for state update")?
        .context("state stream closed before receiving update")
    }

    pub async fn close(self) {
        for task in self.tasks {
            task.abort();
        }
        let _ = self.control.close().await;
        let _ = self.client.disconnect().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::Beats;

    // Memory: mem_1ChaRYA6npD2rGb3zUmGsi
    #[tokio::test]
    async fn snapshot_retains_delivery_watermark_when_timeline_clears_audio_cache() {
        let timeline = Timeline::with_bpm(120., TimeUs(0));
        let hub = BurstHub::new(timeline);
        assert_eq!(hub.snapshot().await.2, None);
        let mut rx = hub.audio_tx.subscribe();
        hub.broadcast_audio(Bytes::from_static(b"old timeline"));
        let (_, recent, watermark) = hub.snapshot().await;
        assert_eq!(watermark, recent.back().map(|(id, _)| *id));
        hub.set_timeline(Timeline {
            time_origin_us: TimeUs(1_000_000),
            ..timeline
        })
        .await;
        let (_, recent, watermark) = hub.snapshot().await;
        assert!(recent.is_empty());
        let (stale_delivery, _) = rx.recv().await.unwrap();
        assert_eq!(
            watermark,
            Some(stale_delivery),
            "the snapshot must exclude already-subscribed old audio even when the cache is empty"
        );
        hub.broadcast_audio(Bytes::from_static(b"new timeline"));
        let (new_delivery, _) = rx.recv().await.unwrap();
        assert!(Some(new_delivery) > watermark);
    }

    // Memory: mem_1Chc6NFZiiBVWEyFavb9Eg
    #[tokio::test]
    async fn set_timeline_preserves_contiguous_live_audio_cache_for_late_joiners() {
        let initial = Timeline::with_bpm(120., TimeUs(1_000_000));
        let hub = BurstHub::new(initial);
        let samples = vec![42_000_i32; 480 * 2];
        for seq in 0..5_u64 {
            let begin = TimeUs(1_000_000 + seq as i64 * 10_000);
            let chunk = AudioChunk::from_s24_frames(seq, begin, Beats(0), 48_000, 2, &samples);
            hub.broadcast_audio(chunk.encode_bytes());
        }
        // Live band shifts BPM to 124 and declares Downbeat 250ms ahead at capture horizon (1_300_000 us)
        hub.set_timeline(Timeline::with_bpm(124., TimeUs(1_300_000)))
            .await;
        let (_, recent, _) = hub.snapshot().await;
        assert_eq!(
            recent.len(),
            5,
            "contiguous real-time AudioChunks within 640ms window stay cached across live SetTimeline"
        );

        // Tempo shift on the same origin 30s into a song also preserves cache
        let hub_long = BurstHub::new(Timeline::with_bpm(120., TimeUs(1_000_000)));
        let chunk_30s =
            AudioChunk::from_s24_frames(3000, TimeUs(31_000_000), Beats(0), 48_000, 2, &samples);
        hub_long.broadcast_audio(chunk_30s.encode_bytes());
        hub_long
            .set_timeline(Timeline::with_bpm(126., TimeUs(1_000_000)))
            .await;
        assert_eq!(hub_long.snapshot().await.1.len(), 1);

        // Rewinding origin far into the past (new session at t=0) MUST evict old chunks!
        hub_long.set_timeline(Timeline::real_time(TimeUs(0))).await;
        assert!(
            hub_long.snapshot().await.1.is_empty(),
            "backward jump outside 640ms window must clear stale audio cache"
        );
    }
}
