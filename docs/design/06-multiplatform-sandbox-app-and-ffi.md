# 06. マルチプラットフォーム App Sandbox バンドル・Rust C-FFI・TestFlight パイプライン設計

> **Status**: Active
> **Related**: spec 06、design 02・04・05、`mem_1ChjK5XawJnDTwUYUY7sL2`、`mem_1ChUzagbE8BKt1GRpZTjim`、`mem_1Chjegd5HWXea5vRG2XbaW`
> **対象**: `Cargo.toml`, `src/ffi.rs`, `src/macos_audio.rs`, `apps/apple/`, `scripts/build-apple-app.sh`

## Architecture

```mermaid
flowchart TB
    subgraph SwiftApp["SwiftUI Multiplatform App (apps/apple/FloorBurst)"]
        Lobby["Dive Bar / URL Handler (floorburst://)<br/>Live Server Dive | Built-in Club Demo | KDL Picker"]
        AudioNode["AVAudioEngine + AVAudioSourceNode<br/>mHostTime + outputLatency (RT Lock-Free)"]
        SCN["SceneKit + Metal Shaders<br/>macOS & visionOS Window"]
        Spatial["RealityView ImmersiveSpace<br/>visionOS Spatial Club (#if os(visionOS))"]
    end

    subgraph RustCore["libfloor_burst.a (staticlib C-FFI: src/ffi.rs)"]
        Reader["FbAudioReader (Single-Reader)<br/>RetainingQueue + Catmull-Rom AudioRenderer"]
        Session["FbSession<br/>Live BurstViewer (QUIC P-384 + X25519MLKEM768) | In-Memory DemoEngine"]
        Eval["evaluate_scene + Bundle Resource Resolver + Rounded Tetrahedron Mesh"]
    end

    Lobby -->|"fb_session_connect_live / fb_session_start_demo"| Session
    AudioNode -->|"fb_audio_reader_render_planar_f32 (0 lock, 0 alloc)"| Reader
    Reader -.->|"AtomicI64 playhead_time_us"| Session
    Session -->|"fb_session_poll_frame_json @ 60fps"| SCN
    Session -->|"fb_session_poll_frame_json @ 60fps"| Spatial
```

visionOS では子プロセス生成（`Process`）が禁止されており、macOS App Sandbox でもバンドル内リソース解決と最小権限が求められるため、CLI バイナリの子プロセス呼び出しではなく **Rust コアの `staticlib` 直リンク方式** を採る。既存の CLI（`src/main.rs`）は一切壊さずそのまま開発・サーバー運用に使える。

## Data Model & FFI Boundary (`src/ffi.rs`)

1. **所有権の分離によるリアルタイム安全性**:
   - `FbSession` 生成時に `fb_session_take_audio_reader(session)` で `FbAudioReader` を 1 度だけ取り出し、`AVAudioSourceNode` のレンダーブロックへ渡す。
   - `FbAudioReader` は内部に `RetainingQueue`（Reader 側）・`AudioRenderer`・事前確保済みインターリーブ作業バッファ（`16,384` float = 最大 `8,192` ステレオフレーム）を持ち、オーディオ RT スレッド上でロックもアロケーションも一切発生しない。
2. **ソケット不要の Built-in Club Demo ＆ アイドル 3D プレビュー**:
   - `network.server` エンタイトルメントを不要にするため、内蔵デモはローカル UDP ポートを bind せず、バックグラウンドスレッドから `QueueWriter` と `TimedStateBuffer` へ直接 24-bit/48kHz シンセチャンク・`.energy`・`.cue`・会場ホットスワップ（`mako-underground` ⇄ `starlight-arena`）を実時間ペーシングで供給する。
   - `fb_preview_club_frame_json` により、オーディオハードウェアを開く前のロビー待機状態（`.idle`）でも背面の `ClubSceneView` に `mako-underground` / `starlight-arena` の 3D 空間と 3 体の Diver を描画し、`fb_session_set_demo_club_preset`（`AtomicU8`）でデモ再生中も無瞬断で会場とコード進行セクションを切り替えられる。
3. **3言語ライブ切り替え基盤（`Localization/AppLanguage.swift`）**:
   - `LocalizationStore`（`@MainActor ObservableObject`）が `AppLanguage`（`en` [初回既定] / `ja` / `de`）を `UserDefaults`（`floorburst.appLanguage`）に保持し、ロビー右上・HUD・macOS メニューバーから再起動なしで全 UI 文言を即時切り替える。`FloorBurstEngine` の接続先履歴（`floorburst.recentServers`）も同様に注入可能な `UserDefaults` で管理し、単体テストの完全分離を保つ。
4. **バンドル内アセット解決**:
   - KDL 内の相対パス（`assets/dj_monolith.obj`、`shaders/holo_core.metal`）は、`Bundle.main.resourceURL` から渡されたリソースディレクトリを基準に実ファイルが存在すれば絶対パスへ解決する。

## Packaging & TestFlight Pipeline (`apps/apple/project.yml`, `scripts/build-apple-app.sh`)

- **ブランドアイコン生成（`assets/brand/source.svg`, `apps/apple/scripts/make-appicons.swift`）**: `Front Door`（二重アーチ＋光の道＋ステージ灯、`mem_1CiQSXQi8tPTfHL98FTKZH`）の正本 SVG と同一座標系から、macOS `AppIcon.appiconset`（824/1024 HIG スクワークル）と visionOS 3 層 `AppIcon.solidimagestack`（不透明 RGB `Back` / 二重アーチ `Middle` / 光の道＋太輪郭＋灯り `Front`）を決定論的に生成する。
- **XcodeGen 正本**: `apps/apple/project.yml` から `FloorBurst.xcodeproj`（git 管理外）を生成する（App Store Connect 1 枠同居 Universal App として両プラットフォーム同一 Bundle ID）。
  - `FloorBurst`（macOS, `PRODUCT_BUNDLE_IDENTIFIER = tech.anycreative.floorburst`, `FloorBurst.entitlements`）
  - `FloorBurstVision`（visionOS, `PRODUCT_NAME = FloorBurst`, `PRODUCT_BUNDLE_IDENTIFIER = tech.anycreative.floorburst`）
- **Pre-Build Script**: `apps/apple/scripts/build-rust-ffi.sh` が `PLATFORM_NAME`（`macosx` / `xros` / `xrsimulator`）と `CONFIGURATION` を判定し、対応する Rust ターゲットの `libfloor_burst.a` をビルドして `${BUILT_PRODUCTS_DIR}` に配置する。これにより Xcode GUI の **Product > Archive** からも CLI の `xcodebuild archive` からもワンステップで TestFlight 用アーカイブが作れる。

## やってはいけない

- `AVAudioSourceNode` のレンダーコールバック内で `Mutex::lock`・`Vec` 再確保・Swift オブジェクト確保・JSON エンコードを行わない。
- `@MainActor` 隔離メソッドの中で直接 `AVAudioSourceNode(format:) { ... }` クロージャを生成しない（Objective-C の `AVAudioSourceNodeRenderBlock` は `@Sendable` 未注釈のため Swift 6 が暗黙の `MainActor` 分離チェックを挿入し、CoreAudio の RT IO スレッド上でトラップする。必ずファイルスコープ等の非分離関数 `makeRealtimeAudioSourceNode` で生成すること）。
- Built-in Demo のためにローカルサーバーソケットを `bind` して `com.apple.security.network.server` 権限を増やさない。
- `MachTimebase::system()` を `target_os = "macos"` 限定のままにしない（visionOS でも `target_vendor = "apple"` で実機 Mach 時間基準を使う）。
- MAS / TestFlight ターゲットに `Sparkle` や `com.apple.security.cs.disable-library-validation` を入れない。

## Status log

- 2026-12-06: macOS & visionOS Universal App (`tech.anycreative.floorburst`) マルチプラットフォーム App Sandbox + C-FFI 設計を作成。
