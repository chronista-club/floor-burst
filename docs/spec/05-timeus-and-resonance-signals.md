# 05. 実時間 `TimeUs` 土台純化と共鳴シグナル（`.energy` / `.pulse` / `.cue`）

> **Status**: Active
> **Related**: spec 01・03、`mem_1Chc2LeUbgKnpuJuTPTF3C`、`mem_1Chc2Lvnca1WCLC3CwEk6h`、`mem_1Chc6NFZiiBVWEyFavb9Eg`
> **対象**: `src/timeline.rs`, `src/signals.rs`, `src/club.rs`, `src/transport.rs`, `src/main.rs`, `viewer-macos/FloorBurstViewer.swift`, `schemas/floor_burst.kdl`

## Abstract / Motivation

`floor-burst`（場・空気）の時間軸の前提を固定 BPM マスターから解放し、単調増加する物理時間 `TimeUs` のみで 24-bit / 48kHz 音声と空間状態（`at_time_us`）がマイクロ秒単位で完全一致する土台へ純化する。
あわせて、音の楽器である `Ladyland` と空間演奏楽器である `DarkNight`（`dark-night`）がバンドのように共鳴・アイコンタクトするための標準シグナル規約（`.energy` / `.pulse` / `.cue`）を定める。

## Scope

**In Scope:**
- `Timeline` の `tempo` オプショナル化（`tempo: Option<Tempo>`）による Free-Time（BPM 非依存）駆動と、既存 `{ tempo, beat_origin, time_origin_us }` ワイヤ互換の維持
- `server` / `feed --wav` における `--bpm` 省略時の Free-Time `TimeUs` 動作
- 生演奏中の `SetTimeline` 更新（テンポ変化・頭出し再アンカー）時に連続した `TimeUs` 音声キャッシュを破棄しない保護
- 標準共鳴・合図スロット `.energy`・`.pulse`・`.cue` のデータ規約と、明示演出スロット（`DarkNight` 等）が無い場合でも空間が自然に呼吸・反応する共鳴評価、および Mac 3D Viewer HUD 表示

**Out of Scope:**
- 空間演奏専用アプリ `DarkNight`（`chronista-club/dark-night`）本体の GUI / コントローラ実装
- 別マシン間のネットワーク越しの `GhostXForm` 自動ドリフト推定

## Requirements

- **REQ-TIME-001（`TimeUs` 単独駆動）**: `Timeline` は `tempo: None`（JSON 上 `tempo: null` または省略）の Free-Time 状態を正規に表現できなければならない。`tempo: Some(t)` 指定時は `t.micros_per_beat > 0` を検証し、0 以下の不正値のみ拒否する。
- **REQ-TIME-002（生演奏中の連続音声キャッシュ維持）**: `SetTimeline` 受信時、直近キャッシュ内の `AudioChunk` が新しい `time_origin_us` と実時間 `TimeUs` 上で連続している場合は `audio_cache` を維持し、途中入場 Viewer の音声欠落を防がなければならない。不連続なセッション再開や不正チャンクは破棄する。
- **REQ-SIG-001（共鳴シグナル `.energy` / `.pulse` / `.cue`）**: `State Lane` 上の `.energy`（`rms`, `peak`, `selected_track`, `active_tracks`）、`.pulse`（`bpm`, `playing`, `story_beat`）、`.cue`（`kind`, `label`）を時刻 `at_time_us` で同期受容し、`EvaluatedSceneFrame` へ導出する。
- **REQ-SIG-002（明示演出との優先順位）**: `DarkNight` 等からエンティティ束縛スロット（`stage`, `laser`, `floor` 等）に明示値が届いている場合はそれを優先し、未指定時は `.energy` の音量エネルギーと `.cue`（`downbeat` / `drop` / `break` / `blackout`）で空間が自然に共鳴する。
- **REQ-VIEW-001（Free-Time / シグナル HUD とカメラ呼吸）**: BPM が無い Free-Time 時は架空の拍数を出さず実時間経過（`FREE`）を表示し、カメラ周回や空間の呼吸も実時間 `TimeUs` で滑らかに動作する。

## Status log

- 2026-12-02: `Ladyland` × `FloorBurst` × `DarkNight` 分離裁定に基づき Phase A 仕様を作成。
