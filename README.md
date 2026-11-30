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

## ミニマムの構成（Conception）

```
[Feeder]                          [Field Server / Relay]            [Viewer (Mac / Vision Pro)]
・空間の状態（固定パラメータ） ──▶  club-field                   ──▶  Slave で状態の変動を受け取り描画
・音（24-bit / 48kHz Audio）  ──▶  (Origin ──▶ Relay ──▶ Slave) ──▶  24/48 PCM を受け取り再生
```

## ライセンス

MIT
