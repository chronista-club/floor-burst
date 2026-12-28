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
4. **観客スロットのクォータと回収（REQ-AUTH-005）**:
   - `JoinReply` は全スロットと履歴を 1 フレームで返し、`club-unison` のフレーム上限は 8 MiB。観客の書き込みを無制限にすると 1 人で全員の入場を止められるため、入口（`BurstHub::apply_state_as`）で名前長・サイズ・件数を確かめる。
   - 入室数 `audience_sessions` とスロットは同じ `HubState` の lock で守る。`Role` は QUIC 接続に残るので、同じ `sub` の最後の入室セッションが閉じた後に、同じ接続の別 channel から書かれても `not_joined` で拒否し、回収漏れを作らない。
   - 回収は `DiverSession::drop` で同期的に行う（このため `HubState` は `await` をまたがない std の `RwLock`）。名簿から消すより先に回収する。
   - 観客 1 `sub` が `JoinReply` に占める量は、通常の名前で約 10 KiB、名前を JSON エスケープで膨らむ制御文字で埋めた場合で約 14 KiB（8 スロット、圧縮前）。会場全体の総量上限は設けていないため、上限まで使う観客が同時に数百人規模になると、圧縮前の `JoinReply` は 8 MiB に近づく。
   - サーバー側の回収は既存 Viewer へ通知しない。Viewer の手元には退場した観客の最後の値が残る。

## Status log

- 2026-12-27: 初版作成。
- 2026-12-29: 観客スロットのクォータ・履歴除外・退場時回収を追加（監査 F-05）。
