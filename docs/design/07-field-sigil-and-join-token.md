# 07. `FieldKey`・EdDSA `join_token` 認可・ConnectionContext Principal 設計

> **Status**: Active
> **Related**: spec 07、`mem_1CiPkjSqK3g1rKMcNpmMw1`、`mem_1CiPnAk3E2R8d7j5JdfwN5`、`mem_1CiSKxy3htMnh6eZWZsawu`
> **対象**: `src/auth.rs`, `src/presence.rs`, `src/transport.rs`, `src/ffi.rs`, `apps/apple/`

## Architecture

```mermaid
sequenceDiagram
    participant Hub as Chronista Hub (/@owner~slug)
    participant Perf as Ladyland / DarkNight (performer)
    participant Srv as Field / BurstServer (--field, --jwks)
    participant App as FloorBurst.app (audience)

    Hub-->>Srv: Ed25519 JWKS (/.well-known/hub-jwks.json)
    Perf->>Hub: fields.Join("@owner~slug")
    Hub-->>Perf: endpoints + join_token (role: performer)
    Perf->>Srv: burst.control Authorize(owner, name, join_token)
    Note over Srv: JwksStore.verify -> ctx.set_principal(Role::Performer)
    Perf->>Srv: SetTimeline / FeedState / burst.audio.ingest (raw 24/48 PCM)

    App->>Hub: fields.Join("@owner~slug") or floorburst://dive?field=...
    Hub-->>App: endpoints + join_token (role: audience, handle, persona.color)
    App->>Srv: burst.control Join(owner, name, join_token)
    Note over Srv: JwksStore.verify -> CreoId(@handle) + avatar #RRGGBB
    Srv-->>App: JoinReply + burst.state.feed + burst.audio.feed + presence.dg
```

## Key Design Decisions

1. **チャンク単位オーバーヘッドゼロの QUIC 接続 Principal 認可**:
   - `burst.audio.ingest` は 10ms 周期の生バイナリ `AudioChunk` 専用ストリームであり、フレームごとに JWT を載せない。
   - `club-unison 2.5` の `ConnectionContext::set_principal` を用い、`burst.control` 上の `Authorize`（演者）または `Join`（観客）成功時に同一 QUIC 接続へ `Role` を記録する。`serve_audio_ingest` は初回フレーム受信時に 1 度だけ `Role::Performer` を確認してローカルフラグにキャッシュするため、以降の RT 音声転送のオーバーヘッドはゼロになる。
2. **Rust `FieldKey` 単一正本（FFI 共有）**:
   - `~<name>` / `@<owner>~<name>` のパース・全角チルダ正規化・`#` Room 拒否ロジックは `src/auth.rs` の `FieldKey::parse` を唯一の正本とし、Swift アプリ側（`FieldAddress.normalize` / `DiveDeepLink.parse`）も `fb_normalize_field_key` C-FFI 経由で同じ検証器を呼ぶ。
3. **短命 Bearer Token の揮発保持**:
   - `FloorBurstEngine.joinToken` はメモリ上のみに保持し、`UserDefaults` へは書き込まない。また Rust 側の `JoinRequest` / `AuthorizeRequest` の `Debug` 実装は `join_token` を `"…"` にマスクし、失敗ログも 1 秒に 1 回へレート制限してログ肥大・漏洩を防ぐ。

## Status log

- 2026-12-27: 初版作成。
