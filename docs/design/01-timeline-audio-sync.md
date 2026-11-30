# 01. 共通 Timeline と Lock-Free Audio / Field 同期バッファ設計

> **Status**: Active
> **Related**: spec 01 (`docs/spec/01-floor-burst.md`)、`mem_1ChYmtCKck91QnJFXzXetU`、`mem_1ChYozhYAyPTjN3HD1AjFb`、`mem_1ChYqPt1E4nDXjbM4P3xSh`、`mem_1ChYqo1fz7JKpBGeEDTpRk`、`mem_1ChYqoEqzifLSKCqyQU1UG`
> **対象**: `docs/design/01-timeline-audio-sync.md`

## Abstract

spec 01（共通時間による Audio 24/48 と Field 状態の同期配信）を実現するためのアーキテクチャとバッファ設計を定義する。Ableton Link / LinkAudio の設計知見（`Timeline` 全単射、`GhostXForm` クロック変換、Lock-Free Multi-Slot Retaining Queue、CoreAudio 出力時刻基準のドリフト吸収補間）を取り入れ、QUIC 上の信頼度分離された専用レーン（Reliable State Stream ＋ Reliable Audio Stream、および将来のフロア位置同期用 Unreliable Datagram）の上に構成する。

## Architecture

```mermaid
flowchart LR
  subgraph Feeder["Feeder (Origin 送り手)"]
    FClock["Timeline & Clock\n(tempo, beat_origin, time_origin_us)"]
    FAudio["24/48 PCM Source\n+ Packet Resizer"]
    FState["Field State Feeder\n(slot, value, at_time_us)"]
  end

  subgraph FieldServer["Field Server (QUIC Transport)"]
    Slots["State Lane (Reliable QUIC Stream)\nSnapshot + Timed Slot Updates"]
    AudioStream["Audio Lane (Reliable QUIC Stream)\nContinuous 24/48 AudioChunk"]
    PresenceDg["Floor Presence Lane (Future: QUIC Datagram)\nUnreliable Avatar Position Sync"]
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
  FState -->|"TimedSlotUpdate (rev, at_time_us, value)"| Slots
  AudioStream -->|"Reliable Stream"| NetRx
  Slots -->|"Reliable Stream"| NetRx
  NetRx --> LFQueue
  NetRx --> SlaveState
  LFQueue -->|"target_time window (cubic interp)"| CoreAudio
  CoreAudio -->|"playhead target_time_us"| Renderer
  SlaveState -->|"state at <= target_time_us"| Renderer
```

## Transport Reliability Tiering（データの性質による信頼度の分離）

1 つの QUIC コネクション上で、データの性質（途切れたら体験が壊れるか／最新値で上書きされればよいか）に応じて経路を明確に分ける：

| レーン | QUIC 経路 | 運ぶデータ | 理由 |
|---|---|---|---|
| **Audio Lane** | **Reliable Stream** | `AudioChunk`（24-bit / 48kHz PCM） | 音は 1 パケットでも欠落して途切れると「気持ち良い状態が途切れてしまう」ため。ジッターは Viewer 側の `Timeline` 再生オフセットと Lock-Free Queue で吸収し、波形欠落ゼロを保証する。 |
| **State Lane** | **Reliable Stream** | `Timeline` および空間状態（`light`, `scene`, `color` 等の `(rev, at_time_us, value)`） | 空間演出の切り替わりや基準タイムラインの欠落を防ぎ、途中入場（Late Join）時には全 slot の最新スナップショットを即座に渡すため。 |
| **Floor Presence Lane（将来）** | **Unreliable Datagram** | フロアに入ってくる観客（人）の位置・姿勢同期 | 高頻度に更新され、パケットロスしても次の位置フレームが届けば問題なく、再送による Head-of-Line Blocking を避けるべきデータであるため。 |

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

## やってはいけない（Anti-Patterns / Invariants）

- **オーディオを Unreliable（パケット欠落許容）な経路で送ってはいけない**:
  視覚情報（フロア上の人の位置など）はフレーム補間や予測である程度ごまかせるが、**音の途切れ・クリックノイズは人間の耳に対して一切ごまかせず、気持ち良い状態が即座に壊れる**。音は必ず Reliable Stream で欠落なく届け、ネットワーク揺らぎは Timeline の再生オフセット（ジッターバッファ）と Lock-Free Queue で吸収する。
- **CoreAudio コールバック内でロック（`Mutex`）やヒープアロケーション（`Vec::push` / `Box::new`）を行ってはいけない**:
  リアルタイムオーディオスレッドでのロック待ちやアロケーションは優先度逆転による音飛び（グリッチ）の原因となる。必ず事前確保済みの `RetainingQueue`（4 atomic インデックス）を用いる。
- **空間状態の時計とオーディオの時計を別々に進めてはいけない**:
  壁時計（`Instant::now()`）で直接空間状態を描画すると、オーディオの出力バッファ遅延分だけ映像が先行してしまう。必ず CoreAudio のハードウェア出力時刻（`mHostTime + outputLatency`）から逆算した `playhead_time_us` を唯一の再生ヘッドとする。

## Status log

- 2026-11-30: 初版 Draft 作成。
- 2026-11-30: トランスポート信頼度分離（音と空間演出 = Reliable Stream、フロアの人の位置同期 = Unreliable Datagram）と「視覚はごまかせても音はごまかせない」原則を追記。
- 2026-11-30: `AudioToolbox.framework` の DefaultOutput AudioUnit を直結した `MacCoreAudioOutput`（`AudioTimeStamp.mHostTime` + `kAudioUnitProperty_Latency` 実機コールバック駆動）とプリロール無音待機を実装。
- 2026-11-30: `v0.1.0` としてリリース（Status を Active に更新）。
