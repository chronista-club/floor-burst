# 01. Getting Started — 最小同期ループの実行と確認

> **Related**: spec 01 (`docs/spec/01-floor-burst.md`)、design 01 (`docs/design/01-timeline-audio-sync.md`)、`mem_1ChYqoEqzifLSKCqyQU1UG`
> **対象**: `docs/guide/01-getting-started.md`

## 1. テストの実行

同期コア（`Timeline`、`GhostXForm`、`AudioChunk` 24/48 PCM、4 atomic `RetainingQueue`、4点 Catmull-Rom 補間レンダラ、`TimedStateBuffer`）および QUIC Reliable 2 レーン＋Presence Datagram＋実機 CoreAudio AudioUnit の結合テストを実行します：

```bash
cargo test
swiftc -typecheck viewer-macos/FloorBurstViewer.swift
# ウィンドウ終了・キー入力・カメラ切替の契約テスト（GUI は開かない）
swiftc -D VIEWER_LIFECYCLE_TESTS viewer-macos/FloorBurstViewer.swift -o /tmp/floor-burst-lifecycle-tests
/tmp/floor-burst-lifecycle-tests
```

## 2. 実機 CoreAudio スピーカー出力＋空間状態同期デモ

ローカル QUIC 上で `BurstServer`（Field Server）、`BurstFeeder`（送り手）、`BurstViewer`（Mac CoreAudio 受け手）を立ち上げ、24-bit / 48kHz の 4 つ打ちクラブビート＋コードシンセと空間演出（`stage` slot）を共通 `Timeline` で同期再生します：

```bash
# 既定: 128 BPM、8 拍（2 小節）
cargo run -- demo

# BPM と拍数を指定して再生（例: 128 BPM、8 拍 = 2 小節）
cargo run -- demo --bpm 128 --beats 8
```

## 3. Mac ネイティブ 3D Viewer ウィンドウと KDL Club の差し替え

`--window` を付けると、Swift + SceneKit / Metal による Mac ネイティブ 3D Viewer ウィンドウが立ち上がり、CoreAudio の `playhead_time_us` に完全同期して 3D モデル（`.usdz` / `.obj`）・カスタム Metal シェーダ（`shaders/*.metal`）・照明・カメラワークがリアルタイム描画されます：

```bash
# mako-underground (clubs/underground-floor.kdl) を 3D ウィンドウで同期再生
cargo run -- demo --window --club clubs/underground-floor.kdl --beats 8

# starlight-arena (clubs/live-arena.kdl) に差し替えて 3D ウィンドウで同期再生
cargo run -- demo --window --club clubs/live-arena.kdl --beats 8

# 演奏の途中（5拍目のドロップ）で mako-underground から starlight-arena へ空間ごと動的ホットスワップ
cargo run -- demo --window --beats 8 --club clubs/underground-floor.kdl --swap-club clubs/live-arena.kdl

# 60fps 3D 映像（HUD 付き）と 24-bit/48kHz 由来オーディオを完全同期した MP4 動画に録画
cargo run -- demo --window --beats 16 --club clubs/underground-floor.kdl --swap-club clubs/live-arena.kdl --record floor-burst-demo.mp4

# C キー押下時と同じ自分追従視点（follow-self [C]）で MP4 動画に録画
cargo run -- demo --window --follow-self --beats 16 --club clubs/underground-floor.kdl --swap-club clubs/live-arena.kdl --record floor-burst-follow-cam.mp4
```

実行すると Mac のデフォルト出力デバイス（スピーカー／ヘッドホン）から音が鳴り、`AudioTimeStamp.mHostTime + outputLatency` から算出された `playhead_time_us` が各拍に到達した瞬間に空間状態・照明・カメラアングル（`wide` → `orbit` → `drop-closeup`）および `.club` 空間全体が同期発火します。

## 4. Perform & Dive in Together — 別ターミナルで実行

同一 Mac 上の独立プロセスを対象とします。macOS / Rust が必要です。ウィンドウ表示には `swiftc`（Xcode Command Line Tools）、既存 demo の録画には ffmpeg を使います。
すべてリポジトリ直下から実行してください（Club の asset / shader パスもここを基準とします）。

```bash
cargo build
```

ターミナル A — Server を起動。既定は BPM を強制しない実時間 `TimeUs`（Free-Time）モードで起動し、`Ladyland` の生演奏や朗読・演劇もそのまま受け入れます（固定 BPM を初期設定したい場合のみ `--bpm 128` を付与）。Ctrl-C で停止します。

```bash
./target/debug/floor-burst server --listen 127.0.0.1:7880
```

ターミナル B — 演者（`Ladyland` アプリ、または `floor-burst feed`）が音と気配を送ります。

```bash
# 32 拍を繰り返し演奏。各周の後半で Club を交換
./target/debug/floor-burst feed --connect 127.0.0.1:7880 --bpm 128 --beats 32 --loop \
  --club clubs/underground-floor.kdl --swap-club clubs/live-arena.kdl

# 実音源: 48kHz WAV（--bpm 省略時は Free-Time 実時間モードで .energy 共鳴とともに送出）
./target/debug/floor-burst feed --wav /path/to/music-48k.wav --loop
```

WAV は PCM16/24/32 または IEEE float32、mono/stereo に対応します。PCM24 はビットを保ち、PCM16 は24-bitスケールへ、PCM32/float32 は24-bitへ変換します。mono は L=R に展開します。
未知の RIFF メタデータと奇数長パディングを読み飛ばします。WAVE_FORMAT_EXTENSIBLE / RF64 / 圧縮 WAV は未対応です。
ライブラリの WAV ローダーはサンプルレートを保持しますが、この live CLI は 48kHz を要求します（暗黙のリサンプルはしません）。
ファイルはメモリに読み込みます。ネットワークには現在時刻 + 250ms までを送信するため、長い音源を一括転送しません。
`--loop` なしは最後まで演奏して終了、ありは Ctrl-C まで時刻と連番を進めながら繰り返します。

ターミナル C — 観客が途中入場。既定は CoreAudio 出力です。

```bash
./target/debug/floor-burst view --connect 127.0.0.1:7880 --window --latency-ms 40 --name mako
```

ターミナル D（必要なだけ追加）— 音を重ねず、同じ空間を別 Viewer で確認。

```bash
./target/debug/floor-burst view --connect 127.0.0.1:7880 --window --mute --name friend
# ウィンドウ・音声デバイスを開かず、10 秒間ログを確認
./target/debug/floor-burst view --mute --duration-secs 10
```

`.club` が未設定なら `--club` の KDL（既定 underground-floor）が使われます。
mute も音声キューを消費し、ホスト時刻 - latency の再生ヘッドで空間を評価します。
Server が継続している間は、Viewer の再入場・複数 Performer（例: `Ladyland` の音声投入と `DarkNight` の照明・空間演出の同時接続）が可能です。

### 名前・移動・視点

未認証のローカル公開時（または `join_token` に `handle` が無い場合）に `--name` を省くと `guest-0001` のような名前が割り当てられます。表示名は32文字までで、制御文字は除去します。Chronista Hub 発行の EdDSA `join_token`（`--jwks` / `--token`）で入室した場合は Creo ID の `@handle` と `persona.color`（`#RRGGBB`）が 3D アバターに反映されます。

各 Viewer のウィンドウをクリックして操作します。

| キー | 操作 |
|---|---|
| W / ↑ | ステージ方向（-Z）へ移動 |
| S / ↓ | 後ろ（+Z）へ移動 |
| A / ←、D / → | 左右（-X / +X）へ移動 |
| C | Stage Camera ⇄ Follow Self |

斜め移動の速さは一定で、床の X/Z ±20 の範囲で動きます。移動方向にアバターが滑らかに向きます。フォロー視点でもキーは同じワールド座標方向です。
HUD の `[Stage | Press C]` / `[Follow | Press C]` が現在のモードです。既定の Stage Camera では Club の wide / orbit / drop-closeup がそのまま動きます。
ウィンドウのフォーカスを外すと押下状態を解除します。復帰後はもう一度キーを押してください。

`demo` / `demo --record` は `demo-xxxx` という3体のサンプル観客を表示します。実際の複数人同期と操作の確認には上記の `server` / `view --name` を使ってください。

名前ラベルの付いた正四面体がビートに合わせてホバーします。移動は低遅延の Datagram（欠落を許す）を補間し、停止位置も定期再送します。入退室の一覧は Reliable Stream で更新するので、退室した人は削除されます。
音声が止まっていても入退室・移動は反映されます。ネットワーク断の検知は QUIC の切断通知に従うため、ケーブル断のような無通知の切断では検知まで時間がかかります。

### 同期の範囲と困ったとき

- 初期接続できない: Server の表示アドレスと `--connect` を合わせてください。
- WAV が拒否される: 48kHz、PCM16/24/32 または float32、1/2ch で書き出してください。
- Late Join は直近64チャンク（通常約640ms）と後続を受け取ります。入場前の全録音を取得する機能ではありません。大きな latency（先行送信250msを含めキャッシュ窓を超える値）は途中入場時の音声が不足します。
- 空間状態は slot ごとに直近128更新を保持し、未来の cue を先に適用しません。
- 別 Mac の時計推定・ドリフト校正は未実装です。`--connect` を別ホストに変えるだけでは同じ再生時刻を保証しません。
- キャッシュ・放送キューは有限です。受信が長時間追いつかない Viewer はストリームが終了します。負荷を解消して再入場してください。
- `--window` は Swift Viewer のビルド・起動が必要です。音と映像の実際の見え方・聴こえ方は実機で確認します。

## 5. Mac App Store / Apple Vision Pro ネイティブアプリ (`FloorBurst.app`)

App Sandbox 準拠の macOS / visionOS Universal App（Bundle ID: `tech.anycreative.floorburst`、Team ID: `3EQKG4B352`）は `apps/apple/` に配置されており、ルートスクリプト 1 本でアプリアイコン生成・Xcode プロジェクト生成・Rust `staticlib` C-FFI ビルド・バンドル検証・XCTest まで通せます（詳細は `docs/spec/06-app-store-testflight-viewer.md`、`docs/design/06-multiplatform-sandbox-app-and-ffi.md`）。

```bash
# 1. macOS Release .app + XCTest + visionOS Simulator .app のビルドと署名・バンドル検証
./scripts/build-apple-app.sh

# 2. dist/FloorBurst.app の単体バンドル検証のみ実行
./scripts/build-apple-app.sh --verify

# 3. ~/Applications/FloorBurst.app へのクリーン再配置
./scripts/build-apple-app.sh --reinstall

# 4. TestFlight / App Store Connect 提出用 .xcarchive 生成（Apple 配布証明書設定後）
./scripts/build-apple-app.sh --archive-macos
./scripts/build-apple-app.sh --archive-visionos
```

- **Dive into Built-in Club（内蔵クラブデモ）**: 起動直後から背面に 3D Club がプレビュー表示され、ロビーで会場プリセット（`Auto-Swap Set` / `Underground` / `Starlight Arena`）を選んでワンクリックで起動できます（デモ中も上部 HUD から即時切替可）。外部の `field` サーバ無しで 24-bit/48kHz 同期オーディオ・3 体の正四面体 Diver・カメラ／移動操作（macOS は WASD / 矢印 / `C`、visionOS は D-Pad ＋ `Spatial Club` の `RealityView` 立体空間）を確認できます。
- **接続先プリセット＆履歴・3言語ライブ切り替え**: ロビーからローカル既定（`127.0.0.1:7880`）や接続履歴チップをワンクリック選択でき、右上の地球アイコン（または macOS メニューバー `Language`）から **English（既定）/ 日本語 / Deutsch** を再起動なしで切り替えられます。
- **URL スキーム (`floorburst://`) と `@owner~slug` / `join_token`**: `open "floorburst://demo"` で内蔵デモ、`open "floorburst://dive?field=@chronista~party20270707&host=127.0.0.1:7880&token=<JWT>"` で Chronista Hub 認可付きの会場へワンタップ直結できます（CLI も `server --field ~hq --jwks hub-jwks.json`、`feed / view --field ~hq --token <JWT>` に対応。詳細は `docs/spec/07-field-sigil-and-join-token.md`）。

## Status log

- 2026-12-01: server / feed / view、複数 Viewer、WAV と実時間ペーシングの手順を追加。

- 2026-12-01: 名前付き複数 Diver、WASD/矢印、C 切替、Presence の同期範囲を追記。
- 2026-12-02: `server` / `feed --wav` の Free-Time `TimeUs` 既定動作と `.energy` / `.pulse` / `.cue` 共鳴を追記。
- 2026-12-06: macOS / visionOS Universal App (`FloorBurst.app`, `tech.anycreative.floorburst`) のビルド・検証・Built-in Club Demo・`floorburst://` スキーム手順を追記。
- 2026-12-27: `Front Door` ブランドアイコン、`~<name>` / `@<owner>~<name>` 会場表記、EdDSA `join_token` / JWKS ロール認可手順を追記。
