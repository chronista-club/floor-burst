# 05. `TimeUs` 土台純化・連続音声キャッシュ保護・共鳴シグナル設計

> **Status**: Active
> **Related**: spec 05、design 01・02・03、`mem_1Chc2LeUbgKnpuJuTPTF3C`、`mem_1Chc2Lvnca1WCLC3CwEk6h`、`mem_1Chc6NFZiiBVWEyFavb9Eg`
> **対象**: `src/timeline.rs`, `src/signals.rs`, `src/club.rs`, `src/transport.rs`, `src/wav.rs`, `src/main.rs`, `viewer-macos/FloorBurstViewer.swift`, `schemas/floor_burst.kdl`

## Architecture

```mermaid
flowchart LR
    Ladyland["Ladyland (音の楽器)<br/>24/48 AudioChunk + .energy / .pulse / .cue"] -->|"TimeUs 同期"| Hub["BurstServer (場・空気)<br/>Timeline { tempo: Option, time_origin_us }"]
    DarkNight["DarkNight (空間楽器)<br/>.club / stage / laser / camera"] <-->|"State Lane"| Hub
    Hub -->|"Audio + State Lanes"| Viewer["BurstViewer / Mac 3D Viewer<br/>CoreAudio playhead_time_us 駆動"]
```

`AudioRenderer` と `TimedStateBuffer` は元来 `TimeUs` 単独で動作している。Phase A では上位の `Timeline`・`BurstHub`・`evaluate_scene`・Viewer HUD から「固定 BPM 必須」の仮定を取り除き、BPM を任意の音楽シグナルへ降ろす。

## Data Model

### 1. Optional Tempo `Timeline` (`src/timeline.rs`)
- `Timeline { pub tempo: Option<Tempo>, pub beat_origin: Beats, pub time_origin_us: TimeUs }`
- JSON デシリアライズ時は `#[serde(default)]` により、`Ladyland` 現行の `{ "tempo": { "micros_per_beat": 500000 }, "beat_origin": 0, "time_origin_us": ... }` と、Free-Time の `{ "tempo": null, "time_origin_us": ... }` / `{ "time_origin_us": ... }` の双方を無変換で受理する。
- `AudioChunk` 32-byte バイナリヘッダは互換維持のため変更せず、Free-Time 時の `begin_beats` には `Beats(0)` を格納する。

### 2. 共鳴シグナル (`src/signals.rs`)
`Ladyland`（`FloorBurstProtocol.swift`）と 1 対 1 で対応し、非有限値や範囲外レベルを正規化する純粋データ＋抽出関数として分離する：
- `.energy` (`EnergySignal`): `rms` (`0.0..=1.0`), `peak` (`0.0..=1.0`), `selected_track` (`usize`), `active_tracks: Vec<TrackEnergy>` (`track`, `name`, `level`, `color`)
- `.pulse` (`PulseSignal`): `bpm: Option<f64>`, `playing: bool`, `story_beat: Option<f64>`
- `.cue` (`CueSignal`): `kind: String` (`"downbeat"` / `"drop"` / `"break"` / `"blackout"` 等), `label: String`, `at_time_us: Option<i64>`（`TimedSlotValue.at_time_us` から補完）

## Implementation

### 1. `SetTimeline` と連続 `AudioChunk` キャッシュの両立 (`src/transport.rs`)
- 生演奏中に `Ladyland` がテンポ変化（±2 BPM 以上）や PLAY 頭出しで `SetTimeline` を送った際、無条件に `audio_cache.recent.clear()` すると、直前数十〜数百 ms の再生中チャンクが消えて途中入場 Viewer の音が欠ける。
- `AudioCache` でチャンクヘッダから先頭・末尾 `TimeUs` と `seq` を読み取り：
  - `set_timeline(timeline)` 時は、末尾チャンクが `timeline.time_origin_us` と実時間上で連続している範囲（末尾と新 origin の乖離がキャッシュ窓 `640ms` 以内かつ有効なヘッダを持つ）ならキャッシュを保持し、不連続な別セッション（ギャップ過大または非チャンクデータ）ならクリアする。
  - `broadcast_audio` でも `seq` の巻き戻しや前チャンク末尾からの不連続ジャンプ（`> 100ms`）を検知した際は古いキャッシュを切り替えて別セッションの混入を防ぐ。

### 2. シーン評価の純粋計算 (`src/club.rs`)
- 実効 BPM は `.pulse.bpm`（正の有限値）→ `timeline.tempo` の順で導出する。両方 `None` なら Free-Time とする。
- Free-Time 時は `elapsed_sec = (playhead_time_us - timeline.time_origin_us) / 1e6` から滑らかな呼吸位相とカメラ周回角を計算する。
- エンティティに束縛された明示スロット（`stage` 等）が存在しないか `intensity` 未指定のとき、`.energy` が届いていれば `rms` / `peak` から発光・ライト強度を共鳴増幅し、`.cue` が届いていれば `"blackout"` で減光、`"drop"` / `"downbeat"` で発火時刻 `at_time_us` からの指数減衰フラッシュを加える。`DarkNight` が明示スロットで `intensity` / `color` を送った場合はその値が優先される。

## やってはいけない

- Free-Time を `micros_per_beat = 0` の番兵値で表さない（ゼロ除算の温床になるため必ず `Option<Tempo>` で表す）。
- 生演奏中の `SetTimeline` で連続した `TimeUs` 音声キャッシュを無条件クリアしない。一方で下限チェック無しに未来側閾値だけで判定すると過去時刻への再開時に古いチャンクが先頭を塞ぐため、同一 `time_origin_us` または `±640ms` 窓の両側で判定する。
- `TimeUs` (`i64` / Swift `Int64`) 同士を直接引き算しない（極端な境界値でオーバーフロー panic / trap するため、Rust は `i128` 昇格後減算、Swift は `subtractingReportingOverflow` を使う）。
- `.energy` / `.pulse` に NaN・無限大や JSON `null` が混入してもスロット全体を落としたり SceneKit 側へ非有限値を流したりしない（`src/signals.rs` 境界で `null` 許容デシリアライズ＋正規化する）。

## Status log

- 2026-12-02: Phase A の `TimeUs` 純化・連続音声キャッシュ保護・`.energy`/`.pulse`/`.cue` 共鳴設計を記載。
- 2026-12-05: `v0.3.0` としてリリース。
