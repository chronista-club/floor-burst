# floor-burst

> **Make your club. Perform. Dive in together.**
>
> 自分の「欲しい場所（Club）」を作り、演じ、みんなで飛び込もう。

音楽の club、VTuber の部屋、朗読会、演劇、ライブ会場。**floor-burst** は、それぞれの「欲しい場所（Club）」を作り、24-bit / 48kHz の無欠落な音声転送と立体空間を一緒に味わう母艦です。
KDL で場所を組み、演者が送り、観客は演奏途中から同じ Timeline に合流します。現在の CLI は同一 Mac 上で動作します。

## 位置づけ

| レポ | 役割 |
|---|---|
| **[`floor-burst`](https://github.com/chronista-club/floor-burst)（このレポ）** | **母艦**。Feeder（状態＋24/48 Audio の送り手）と Mac / Vision Pro ネイティブ Viewer（受け手）、および全体仕様・設計 |
| [`club-field`](https://github.com/chronista-club/club-field) | `field` サーバ・Relay・正本（Origin）と写し（Slave）の自動同期基盤 |
| [`club-unison`](https://github.com/chronista-club/club-unison) | QUIC 通信・汎用オブジェクト同期プロトコル基盤 |
| [`club-kdl`](https://github.com/chronista-club/club-kdl) | KDL データ記述・シリアライズ基盤 |
| [`ladyland`](https://github.com/chronista-club/ladyland) | 音・グルーヴに集中する演奏用 macOS アプリケーション（24/48 音声＋`.energy` / `.pulse` / `.cue` 送出） |
| [`dark-night`](https://github.com/chronista-club/dark-night) | 空間演奏用アプリケーション（`DarkNight` — 光・建築・カメラ・シェーダを即興演奏する5人目のメンバー） |
| [`chronista.club`](https://github.com/chronista-club/chronista.club) | Web ポータル（`https://chronista.club`） |

## ミニマムの構成（Conception → Core & E2E 最小ループ）

```
[Feeder (Origin 送り手)]           [Field Server (QUIC Transport)]     [Viewer (Mac / Vision Pro Native)]
・空間の状態（時刻付きパラメータ）──▶ State Lane (Reliable Stream)   ──▶ TimedStateBuffer (Snapshot + 時刻同期)
・音（24-bit / 48kHz AudioChunk）──▶ Audio Lane (Reliable Stream)   ──▶ Lock-Free Multi-Slot Retaining Queue
                                                                          └──▶ CoreAudio (mHostTime + outputLatency)
[Viewer の移動]                  Presence Lane (QUIC Datagram)     ──▶ 他の Viewer の補間アバター
```

### Mac App Store / visionOS Universal App (`FloorBurst.app`)

Xcode + XcodeGen 環境では、単一の Bundle ID `tech.anycreative.floorburst` で **macOS App Sandbox 対応アプリ** と **Apple Vision Pro (`ImmersiveSpace` 対応) アプリ** を一括ビルド・検証できます（外部サーバ不要の **Built-in Club Demo** と `floorburst://dive?host=...` ディープリンク同梱）。

```bash
# macOS .app + XCTest + visionOS Simulator .app の一括ビルド＆バンドル検証
./scripts/build-apple-app.sh

# ~/Applications/FloorBurst.app へ再配置する場合
./scripts/build-apple-app.sh --reinstall
```

App Store / TestFlight 配布アーキテクチャと C-FFI ブリッジの詳細は [spec 06](docs/spec/06-app-store-testflight-viewer.md) と [design 06](docs/design/06-multiplatform-sandbox-app-and-ffi.md) を参照してください。

### CLI で動かす・確かめる

macOS と Rust、`--window` には Xcode Command Line Tools が必要です。まず `cargo build` を実行し、別々のターミナルで起動します。

```bash
# 1. Server
./target/debug/floor-burst server

# 2. 演者: シンセを繰り返し演奏。WAV を使う場合は --wav music-48k.wav
./target/debug/floor-burst feed --beats 32 --loop --swap-club clubs/live-arena.kdl

# 3. 観客: いつでも途中入場
./target/debug/floor-burst view --window --name mako

# 4. もう一人の観客: 同じ Mac では --mute で二重発音を避ける
./target/debug/floor-burst view --window --mute --name friend

# 既存の単一プロセスデモ・録画も利用可能
./target/debug/floor-burst demo --beats 8 --window
cargo test
```

フロアには名前付きの丸みを帯びた正四面体アバターが現れます。`--name` 省略時は `guest-xxxx`。ウィンドウを選択して **WASD / 矢印キー**で移動し、**C** で Club の演出カメラと自分の背後を追うフォロー視点を切り替えます。移動は QUIC Datagram、入退室は Reliable State Lane で同期します。

終了は Ctrl-C、Viewer はウィンドウを閉じても終了します。自動終了は `view --duration-secs 10`。
WAV 入力は 48kHz PCM16/24/32 または float32、mono/stereo に対応します。
Presence の仕様・設計は [spec 04](docs/spec/04-floor-presence-and-avatar.md) と [design 04](docs/design/04-datagram-presence-and-tetra-avatar.md)、実時間 `TimeUs` 土台純化と共鳴シグナル（`.energy` / `.pulse` / `.cue`）は [spec 05](docs/spec/05-timeus-and-resonance-signals.md) と [design 05](docs/design/05-timeus-purification-and-resonance.md) を参照してください。Creo ID はデータ型のみの将来拡張で、現在の入室は Guest です。
詳しい実行手順と同期の範囲は [Getting Started](docs/guide/01-getting-started.md)、[spec 03](docs/spec/03-live-perform-and-dive.md)、[design 03](docs/design/03-live-cli-and-wav-ingest.md) を参照してください。

## ライセンス

MIT
