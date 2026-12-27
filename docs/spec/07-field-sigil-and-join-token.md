# 07. Field アドレス（`~`）と Chronista Hub `join_token` 入口契約

> **Status**: Active
> **Related**: spec 04・06、`club-field` CC-SPEC-001、`mem_1CiPkjSqK3g1rKMcNpmMw1`、`mem_1CiPnAk3E2R8d7j5JdfwN5`、`mem_1CiSKxy3htMnh6eZWZsawu`
> **対象**: `src/auth.rs`, `src/presence.rs`, `src/transport.rs`, `src/main.rs`, `src/ffi.rs`, `apps/apple/`

## Abstract / Motivation

`Chronista Hub`（会場台帳・入口 Web `/@handle~slug`）・`club-field`（会場サーバー）・`FloorBurst`（空間体験クライアント）および演者ツール群（`Ladyland` / `DarkNight`）の間で、会場アドレス表記と入場・ロール認可を単一のステートレス契約に揃える。

## Requirements

- **REQ-AUTH-001（2段フラット `~` アドレスと `#` 分離）**:
  - 会場（Field）の正規表記は `@<owner>~<name>`（手元省略形は `~<name>`、既定 `~hq`）とする。
  - 入力中の全角チルダ（`〜` U+301C、`～` U+FF5E）は半角 `~` に正規化する。
  - `#` は Chronista Hub の Room（`@handle#room`）専用記号であるため、`#` を含む会場指定は明確な案内エラーで拒否する。
- **REQ-AUTH-002（EdDSA `join_token` / RFC 8037 JWKS ステートレス検証）**:
  - サーバーに `--jwks <path>` が指定された場合、`aud: "club-field"`・対象 `field`・有効期限（許容ずれ 30 秒）・`kid` 一致の Ed25519 署名を検証する（DB 不要、公開鍵の無停止差し替え対応）。
  - `--jwks` 未指定の開発モード（`OpenLocal`）は loopback 待ち受けに限定し、外部インターフェースでの待ち受けには `--jwks` を必須とする。
- **REQ-AUTH-003（`performer` / `audience` ロール分離と複数演者共存）**:
  - `role: "performer"` は同一会場に複数セッション（例: `Ladyland` + `DarkNight`）が同時接続でき、`SetTimeline`・全空間スロット `FeedState`・`burst.audio.ingest` 送出を行える。
  - `role: "audience"` は 24/48 音声・空間状態・Presence の視聴と自身の移動（Datagram）、および自分専用スロット `presence.<sub>.<rest>` のみ更新でき、ステージ上書きや音声送出は `forbidden` で拒否される。
- **REQ-AUTH-004（Creo Identity & Persona 色反映・Deep Link 連携）**:
  - `join_token` に `handle` がある場合は `DiverIdentity::CreoId`（フロア表示 `@handle`）、無い場合（公開会場の未ログイン観客）は `Guest` として入室し、`persona.color`（`#RRGGBB`）があれば正四面体アバター色に反映する。
  - `FloorBurst.app` は `floorburst://dive?field=@handle~slug[&host=<ip:port>&token=<jwt>]` Deep Link およびロビー入力欄を受け付ける（短命 `join_token` はメモリ上のみに保持しディスクへ永続化しない）。

## Status log

- 2026-12-27: 横断 Conception（`mem_1CiPkjSqK3g1rKMcNpmMw1`）および `club-field` CF1/CF2 と揃えて作成。
