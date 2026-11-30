# 02. Pluggable Club Blueprint — クリエイターに解放された Field Entity と 3D Viewer の最小同期

> **Status**: Active
> **Related**: spec 01 (`docs/spec/01-floor-burst.md`)、`mem_1ChYxhB8ecJYMR83rnzMiD`、`mem_1ChYxmkNXSRVAmEz8e89oC`、`mem_1ChYxxosvCqYLVQsM9dS2z`
> **対象**: `docs/spec/02-pluggable-club-blueprint.md`

## Abstract

`floor-burst` の Viewer は特定の単一会場をハードコードしたアプリではなく、各クリエイター／オーナーが自分の **`club`**（空間とそこに置く **`Entity`** 群）を KDL で定義・差し替え・育成し、`field` に入った観客の手元（Mac / Apple Vision Pro ネイティブ 3D ウィンドウ）で CoreAudio の `playhead_time_us` と完全同期して立ち上げるシステムである。

## Motivation

1. **「私が club を作り、別の人もまた別の club を作り、それぞれの club をどんどん良くしていける」**:
   アンダーグラウンドなテクノフロアも、VTuber の 3D ライブアリーナも、同じ `floor-burst` の同期基盤の上でそれぞれのオーナーが独自のハコ（`club`）として作り、照明・3D モデル・シェーダ・カメラワークを育てていけるようにする。
2. **Field における Entity の解放（まずはミニマムから）**:
   エンジン側が固定の照明プリセットで縛るのではなく、汎用的な `entity`（位置・3D モデル `.usdz`/`.glb` または基本形状・シェーダ効果・ライト・カメラ・`slot` バインディング）を最小の KDL で記述できるようにし、将来クリエイターが自由に拡張できる余白を最初から確保する。

## Scope

### In Scope（今回のミニマム対象）

- **`ClubBlueprint` & `FieldEntity`（KDL 定義、`club-kdl` パーサ）**:
  - `club "<name>" owner="<owner>"` の下に複数の `entity "<id>"` と `camera "<id>"` を配置できる最小 KDL スキーマ。
  - 各 `entity` は `transform`（`pos`, `rot`, `scale`）、`model`（`.usdz` / `.glb` アセットパス、または `box` / `cylinder` / `sphere` / `plane` / `torus` プリミティブ）、`shader`（Metal シェーダ名／パス＋カラー・強度）、`light`（スポット／オムニ／レーザー）、および `bind`（`field` の状態 `slot` 名から Entity プロパティへのバインディング）を持つ。
- **Field 経由での `ClubBlueprint` 配信（`.club` slot）**:
  - Feeder（または Server 起動時）に `.club` slot として `ClubBlueprint` を保持・配信し、途中入場した Viewer や稼働中の差し替えで空間全体が置き換わる仕組み。
- **Mac ネイティブ 3D Viewer ウィンドウ**:
  - ハードコードされたステージを持たず、受け取った `ClubBlueprint` から 3D シーン（`.usdz` モデル・プリミティブ・ライト・シェーダ効果・カメラ）を動的に構築し、CoreAudio の `playhead_time_us`（24-bit / 48kHz 出力時刻）に完全同期して描画・カメラ切り替えを行うネイティブウィンドウ。

## Requirements

### REQ-FB-004: KDL による置き換え可能な `ClubBlueprint` と `FieldEntity`

- **Acceptance Criteria:**
  - [ ] `club-kdl` を用いて KDL テキストから `ClubBlueprint`（`entities`, `cameras`）をパース・シリアライズできる。
  - [ ] 各 `FieldEntity` に 3D モデル（`.usdz` / `.glb` または基本形状）、シェーダ指定、ライト、および `field` の任意 `slot` との `bind` を記述できる。

### REQ-FB-005: `playhead_time_us` 駆動の動的 3D シーン評価と Mac ネイティブ 3D 描画

- **Acceptance Criteria:**
  - [ ] `ClubBlueprint` と `playhead_time_us` 時点の `TimedStateBuffer` スナップショットから、各 Entity の現在の描画状態（色・発光強度・位置・回転・シェーダパラメータ）とアクティブなカメラワークを純粋関数（calculations）として導出できる。
  - [ ] 2 種類以上の異なる `club` KDL（例: `clubs/underground-floor.kdl` と `clubs/live-arena.kdl`）を切り替えるだけで、Viewer のコードを変更せずに Mac ネイティブ 3D ウィンドウの空間・3D モデル・照明・カメラワークが丸ごと置き換わり、24/48 Audio のビートと同期して動作する。

## Status log

- 2026-11-30: 初版 Draft 作成（Phase 1: クリエイターに解放された Field Entity と KDL Club Blueprint のミニマム仕様）。
