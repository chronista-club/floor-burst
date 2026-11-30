# 01. 共通 Timeline と Lock-Free Audio / Field 同期バッファ設計

> **Status**: Draft
> **Related**: spec 01 (`docs/spec/01-floor-burst.md`)、`mem_1ChYmtCKck91QnJFXzXetU`、`mem_1ChYozhYAyPTjN3HD1AjFb`
> **対象**: `docs/design/01-timeline-audio-sync.md`

## Abstract

spec 01（共通時間による Audio 24/48 と Field 状態の同期配信）を実現するためのアーキテクチャとバッファ設計を定義する。Ableton Link / LinkAudio の設計知見（`Timeline` 全単射、`GhostXForm` クロック変換、Lock-Free Multi-Slot Retaining Queue、CoreAudio 出力時刻基準のドリフト吸収補間）を取り入れ、`club-field` / `club-unison` 上に構成する。

## Architecture

```mermaid
flowchart LR
  subgraph Feeder["Feeder (Origin 送り手)"]
    FClock["Timeline & Clock\n(tempo, beat_origin, time_origin_us)"]
    FAudio["24/48 PCM Source\n+ Packet Resizer"]
    FState["Field State Feeder\n(slot, value, at_time_us)"]
  end

  subgraph FieldServer["club-field (Origin / Relay)"]
    Slots["State Slots\n(timeline, light, scene...)"]
    AudioStream["Audio Stream Relay\n(QUIC / club-unison)"]
  end

  subgraph Viewer["Viewer (Mac / Vision Pro Native)"]
    NetRx["QUIC Receiver"]
    LFQueue["Lock-Free Multi-Slot Queue\n(retainSlot / releaseSlot)"]
    SlaveState["Local Slave Field\n+ Timed State Buffer"]
    CoreAudio["CoreAudio Render Callback\n(mHostTime + outputLatency)"]
    Renderer["Metal / RealityKit Renderer"]
  end

  FClock --> FAudio
  FClock --> FState
  FAudio -->|"AudioChunk (seq, begin_time_us, 24/48 PCM)"| AudioStream
  FState -->|"Slot Update (rev, at_time_us, value)"| Slots
  AudioStream --> NetRx
  Slots --> NetRx
  NetRx --> LFQueue
  NetRx --> SlaveState
  LFQueue -->|"target_time window (cubic interp)"| CoreAudio
  CoreAudio -->|"playhead target_time_us"| Renderer
  SlaveState -->|"state at <= target_time_us"| Renderer
```

## Data Model

### 1. `Timeline`（時間と拍の全単射）

浮動小数点の累積誤差を避けるため、時刻は整数マイクロ秒（`i64`）、拍は整数マイクロ拍（`i64`、`1 beat = 1_000_000 microbeats`）、テンポは 1 拍あたりのマイクロ秒（または BPM）で表現する。

- `to_beats(time_us) -> Beats`:
  `beat_origin + (time_us - time_origin_us) / micros_per_beat`
- `from_beats(beats) -> TimeUs`:
  `time_origin_us + (beats - beat_origin) * micros_per_beat`

この `Timeline` 自体を `field` の `timeline` slot として保持・自動同期する。

### 2. `AudioChunk`（自己記述オーディオチャンク）

| フィールド | 型 | 説明 |
|---|---|---|
| `seq` | `u64` | チャンク連番 |
| `begin_time_us` | `i64` | チャンク先頭サンプルの共通 Timeline 時刻（マイクロ秒） |
| `begin_beats` | `i64` | チャンク先頭サンプルの拍位置（マイクロ拍） |
| `num_frames` | `u16` | このチャンクに含まれるサンプルフレーム数（例: 10ms @ 48kHz = 480 frames） |
| `sample_rate` | `u32` | サンプルレート（既定: `48_000`。将来 `96_000` / `192_000` 等も可） |
| `channels` | `u8` | チャンネル数（既定: `2`） |
| `codec` | `u8` | `1 = PcmS24Le`（既定: 24-bit signed little-endian PCM, 3 bytes/sample）、将来 `PcmF32Le`, `Flac`, `Opus` 等 |
| `payload` | `Bytes` | エンコード済みオーディオデータ（24/48 2ch で 480 frames なら `480 * 2 * 3 = 2,880 bytes`） |

### 3. 時刻付き状態更新（Timed Field Slot Value）

`club-field` の各 slot（`light`, `scene`, `color` 等）の値には、適用目標時刻 `at_time_us`（または `at_beats`）を持たせる。
- **途中入場（Late Join）**: `club-field` の `Slave` が入室時に全 slot の最新スナップショットを即座に受け取るため、途中から入った観客も現在の空間状態をすぐに構築できる。
- **リアルタイム変動**: 入室後に届く変動は `at_time_us <= playhead_time_us` に達したタイミングで描画に反映する。

## Implementation（バッファと同期の仕組み）

### 1. Lock-Free Multi-Slot Retaining Queue（受信 → CoreAudio スレッド間）

ネットワーク受信スレッド（Writer）と CoreAudio リアルタイムコールバック（Reader）の間は、ロック・動的アロケーション・不要なメモリコピーを一切行わない SPSC リングバッファで繋ぐ（Ableton `link_audio::Queue` 方式）。

- 4 つの atomic インデックス（`writer_begin`, `writer_end`, `reader_begin`, `reader_end`）で「保持中のスロット窓（Retained Window）」を管理する。
- CoreAudio スレッド（Reader）は `retain_slot()` で到着済みチャンクをすべて窓に取り込み、`queue[0..n]` として複数チャンクを跨いで直接サンプルを参照する。
- 読み出し位置（`frame_idx`）が先頭チャンクの `num_frames` を超えた分だけ `release_slot()` で順次解放する。

### 2. CoreAudio 出力時刻基準の再生とクロックドリフト吸収

Mac / Vision Pro の CoreAudio レンダーコールバックでは、以下の手順で再生区間を決定する：

1. **ハードウェア出力時刻の算出**:
   コールバックに渡される `AudioTimeStamp.mHostTime`（バッファが DAC に渡る時刻）に、出力デバイス固有レイテンシ（`kAudioDevicePropertyLatency` / `AVAudioSession.outputLatency`）を加算し、実際に音が耳に届くホスト時刻 `output_host_time` を求める。
2. **共通 Timeline 上の目標区間 `[target_begin, target_end)`**:
   ホスト時計と共通 Timeline 時計の変換（`GhostXForm: ghost_time = slope * host_time + intercept`）を通し、一定のジッターバッファ遅延 `latency_offset` を引いた `[target_begin, target_end)` を今回レンダリングすべき時間区間とする。
3. **ドリフト・レート差の吸収**:
   - キュー内の `[target_begin, target_end)` に該当する受信サンプルフレーム総数 `total_frames` を求める。
   - 出力が要求する `num_frames` との比 `frame_increment = total_frames / num_frames` を算出する。
   - クロックが完全一致かつ同サンプルレート（48kHz → 48kHz）なら `frame_increment == 1.0` で 24-bit 原音そのまま、水晶ドリフトやサンプルレート差（例: 96kHz → 48kHz）がある場合は 4 点 Catmull-Rom キュービック補間で滑らかに追従する。
4. **Field State の同期反映**:
   算出した現在の再生時刻 `target_begin`（`playhead_time_us`）を共有 atomic 変数に公開し、描画スレッド（Metal / RealityKit）は `at_time_us <= playhead_time_us` の状態を適用する。

## Status log

- 2026-11-30: 初版 Draft 作成。
