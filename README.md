# floor-burst

Chronista Club の **floor-burst** —— `field` の上に立ち上がり、演者が音（24-bit / 48kHz）と空間の状態を送り（Feed）、入った観客が Mac / Apple Vision Pro で受け取って体験する場所。

## 位置づけ

| レポ | 役割 |
|---|---|
| **[`floor-burst`](https://github.com/chronista-club/floor-burst)（このレポ）** | **母艦**。Feeder（状態＋24/48 Audio の送り手）と Mac / Vision Pro ネイティブ Viewer（受け手）、および全体仕様・設計 |
| [`club-field`](https://github.com/chronista-club/club-field) | `field` サーバ・Relay・正本（Origin）と写し（Slave）の自動同期基盤 |
| [`club-unison`](https://github.com/chronista-club/club-unison) | QUIC 通信・汎用オブジェクト同期プロトコル基盤 |
| [`club-kdl`](https://github.com/chronista-club/club-kdl) | KDL データ記述・シリアライズ基盤 |
| [`ladyland`](https://github.com/chronista-club/ladyland) | 演奏用 macOS アプリケーション |
| [`chronista.club`](https://github.com/chronista-club/chronista.club) | Web ポータル（`https://chronista.club`） |

## ミニマムの構成（Conception → Core & E2E 最小ループ）

```
[Feeder (Origin 送り手)]           [Field Server (QUIC Transport)]     [Viewer (Mac / Vision Pro Native)]
・空間の状態（時刻付きパラメータ）──▶ State Lane (Reliable Stream)   ──▶ TimedStateBuffer (Snapshot + 時刻同期)
・音（24-bit / 48kHz AudioChunk）──▶ Audio Lane (Reliable Stream)   ──▶ Lock-Free Multi-Slot Retaining Queue
                                                                          └──▶ CoreAudio (mHostTime + outputLatency)
```

## 動かす・確かめる

```bash
cargo test              # 同期コア単体テスト (11件) ＋ QUIC Reliable 2レーン End-to-End 同期テスト
cargo run -- demo       # Feeder ──▶ Field Server ──▶ Mac Viewer (CoreAudio 時計駆動) の最小ループ実行
```

## ライセンス

MIT
