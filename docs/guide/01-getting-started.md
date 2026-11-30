# 01. Getting Started — 最小同期ループの実行と確認

> **Related**: spec 01 (`docs/spec/01-floor-burst.md`)、design 01 (`docs/design/01-timeline-audio-sync.md`)、`mem_1ChYqoEqzifLSKCqyQU1UG`
> **対象**: `docs/guide/01-getting-started.md`

## 1. テストの実行

同期コア（`Timeline`、`GhostXForm`、`AudioChunk` 24/48 PCM、4 atomic `RetainingQueue`、4点 Catmull-Rom 補間レンダラ、`TimedStateBuffer`）および QUIC Reliable 2 レーン＋実機 CoreAudio AudioUnit の結合テストを実行します：

```bash
cargo test
```

## 2. 実機 CoreAudio スピーカー出力＋空間状態同期デモ

ローカル QUIC 上で `BurstServer`（Field Server）、`BurstFeeder`（送り手）、`BurstViewer`（Mac CoreAudio 受け手）を立ち上げ、24-bit / 48kHz の 4 つ打ちクラブビート＋コードシンセと空間演出（`stage` slot）を共通 `Timeline` で同期再生します：

```bash
# 既定: 128 BPM、4 拍（1 小節）
cargo run -- demo

# BPM と拍数を指定して再生（例: 128 BPM、8 拍 = 2 小節）
cargo run -- demo --bpm 128 --beats 8
```

実行すると Mac のデフォルト出力デバイス（スピーカー／ヘッドホン）から音が鳴り、`AudioTimeStamp.mHostTime + outputLatency` から算出された `playhead_time_us` が各拍に到達した瞬間に空間状態（`beat-1-deep-blue` → `beat-2-neon-cyan` → `beat-3-burst-gold` → `beat-4-starlight-white`）が同期発火します。
