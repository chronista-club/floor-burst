# 06. Mac App Store & visionOS App Store / TestFlight 展開（Step 1）

> **Status**: Active
> **Related**: spec 02・04・05、`mem_1ChjK5XawJnDTwUYUY7sL2`、`mem_1ChUzagbE8BKt1GRpZTjim`、`mem_1Chjegd5HWXea5vRG2XbaW`
> **対象**: `src/ffi.rs`, `src/macos_audio.rs`, `apps/apple/`, `scripts/build-apple-app.sh`

## Abstract / Motivation

観客（Viewer）がターミナル操作なしでワンクリックで Club に飛び込めるよう、`FloorBurst` を macOS `.app` バンドルおよび Apple Vision Pro（visionOS）ネイティブアプリとして構築し、App Sandbox 適合・TestFlight / App Store 配布パイプライン（Step 1）を開通させる。

## Scope

**In Scope:**
- 統一 Bundle ID 構成（Team: `ANYCREATIVE, K.K.` / `3EQKG4B352`、App Store Connect 1 枠同居 Universal App）:
  - macOS & visionOS 共通: `tech.anycreative.floorburst`
- Rust コア（`libfloor_burst.a`）の `aarch64-apple-darwin` / `aarch64-apple-visionos` / `aarch64-apple-visionos-sim` 共通 `staticlib` C-FFI 化（既存の `cargo run -- server / feed / view / demo` CLI は無変更で維持）
- macOS App Sandbox Entitlements（`com.apple.security.app-sandbox`, `com.apple.security.network.client`, `com.apple.security.files.user-selected.read-only`、Sparkle 不使用；OS 標準サンドボックスの visionOS は macOS 専用キーを含めない）、`NSLocalNetworkUsageDescription`、および `ITSAppUsesNonExemptEncryption = false`
- ワンクリック Live Dive UI（ローカル既定・接続先履歴チップの永続化、`floorburst://dive?host=...&name=...` URL スキーム対応）＋ Apple App Review（Guideline 2.1 / 4.2）対策の起動直後 3D 空間プレビューおよびオフライン完結「Built-in Club Demo」モード（`Auto-Swap Set` / `Underground` / `Starlight Arena` プリセット即時切替）
- 3言語ライブ切り替え基盤（`English` [初回既定 `en`] / `日本語` [`ja`] / `Deutsch` [`de`]、ロビー右上・HUD・メニューバーから再起動不要で即時反映、`UserDefaults` 保存、`CFBundleLocalizations` 宣言）
- visionOS でのウィンドウ 3D 描画に加え、`ImmersiveSpace`（`RealityView`）による空間立体 Club モード
- macOS / visionOS アプリアイコン（`Front Door` ブランド正本 `assets/brand/source.svg`、visionOS 3 層 `solidimagestack` 含む）およびビルド・バンドル検証・Archive / `.pkg` / `.ipa` 生成スクリプト

**Out of Scope:**
- Creo ID 本番 OAuth / Passkey 認証連携（現在は Guest 表示名で Dive）
- アプリ内課金（StoreKit）

## Requirements

- **REQ-APP-001（App Sandbox 最小権限）**: macOS 版は `app-sandbox`・`network.client`・`files.user-selected.read-only` のみで動作し、`network.server` や `disable-library-validation` や Sparkle に依存してはならない。
- **REQ-APP-002（Built-in Club Demo & 起動時 3D プレビューによる単体完結体験）**: 外部 `floor-burst server` が存在しない環境（Apple 審査環境や初見起動時）でも、起動直後から背面に 3D Club 空間が表示され、ワンタップで 24-bit/48kHz 同期サウンド・会場プリセット即時切替・丸みを帯びた正四面体アバター群・移動・カメラ切替が完全に動作しなければならない。
- **REQ-APP-003（ロックフリー実時間オーディオ）**: `AVAudioEngine` / `AVAudioSourceNode` のリアルタイムレンダーコールバック内では Mutex ロックやヒープ確保を行わず、`MachTimebase`（`mHostTime`）と `RetainingQueue` + `AudioRenderer` で `playhead_time_us` を駆動する。
- **REQ-APP-004（macOS & visionOS Universal App 両対応）**: 同一 Swift コードベースと Rust コアから、同一 Bundle ID `tech.anycreative.floorburst` の macOS 版と visionOS 版（空間 `ImmersiveSpace` 対応）の両方がビルド・検証を通過すること。
- **REQ-APP-005（3言語ライブ切り替え）**: 初回既定言語を英語（`en`）とし、英語・日本語（`ja`）・ドイツ語（`de`）の 3 言語をアプリ再起動なしで即座に切り替え・ローカル保持できること。

## Status log

- 2026-12-06: 4 プロダクト年内 App Store / TestFlight 先行開通裁定（`mem_1ChjK5XawJnDTwUYUY7sL2`）に基づき作成。
- 2026-12-07: Wave 2 裏下拵え（`mem_1Chm3Yf63HhnxExdLMEeRK`、`mem_1Chm3iF2iSpTkDCF1KBjW3`）として起動直後 3D プレビュー・会場プリセット切替・接続先履歴・3言語ライブ切り替え（`REQ-APP-005`）を追記。
