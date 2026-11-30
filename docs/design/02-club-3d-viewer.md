# 02. KDL Club Blueprint・Entity 状態評価エンジンと Mac ネイティブ 3D Viewer 設計

> **Status**: Active
> **Related**: spec 02 (`docs/spec/02-pluggable-club-blueprint.md`)、design 01 (`docs/design/01-timeline-audio-sync.md`)、`mem_1ChYxmkNXSRVAmEz8e89oC`、`mem_1ChYxxosvCqYLVQsM9dS2z`
> **対象**: `docs/design/02-club-3d-viewer.md`

## Abstract

「それぞれのオーナーが自分の `club` を作り、育てていける」構造を最小かつ直線的（Straightforward）に実現するため、**`ClubBlueprint`（data）**、**`evaluate_scene`（calculations: `ClubBlueprint` × `TimedStateBuffer` × `Timeline` × `playhead_time_us` → `EvaluatedSceneFrame`）**、および **Mac ネイティブ 3D Viewer（actions: Metal / SceneKit リアルタイム描画）** の 3 層に分離する。

## Architecture

```mermaid
flowchart LR
  subgraph Creator["Club Creator (KDL & Assets)"]
    KDL["clubs/*.kdl\n(ClubBlueprint)"]
    Assets["3D Models (.usdz / .glb)\n& Metal Shaders (.metal)"]
  end

  subgraph Core["floor-burst Rust Core (Calculations)"]
    Blueprint["ClubBlueprint\n(club-kdl Parser)"]
    StateBuf["TimedStateBuffer\n(at_time_us <= playhead_time_us)"]
    Eval["evaluate_scene()\nPure Calculation -> EvaluatedSceneFrame"]
  end

  subgraph NativeViewer["Mac / Vision Pro Native 3D Window"]
    CoreAudio["CoreAudio Output\n(24/48 PCM -> playhead_time_us)"]
    Scene3D["Swift Native 3D Renderer\n(SceneKit / Metal / USDZ Loader)"]
  end

  KDL --> Blueprint
  Blueprint -->|"slot '.club' or file"| Eval
  CoreAudio -->|"playhead_time_us"| StateBuf
  CoreAudio -->|"playhead_time_us + beat_phase"| Eval
  StateBuf -->|"active slot values"| Eval
  Eval -->|"EvaluatedSceneFrame"| Scene3D
  Assets --> Scene3D
```

## Data Model (`src/club.rs`)

### 1. KDL 表現（`ClubBlueprint`）

```kdl
club "mako-underground" owner="mako" {
    ambient color="#070913" fog-density=0.02

    camera "wide" pos="0.0, 4.5, 11.0" target="0.0, 1.2, -3.0" fov=55.0 orbit-speed=0.05
    camera "drop-closeup" pos="0.0, 2.0, 4.2" target="0.0, 1.3, -2.5" fov=42.0 orbit-speed=0.25

    entity "floor" {
        model primitive="plane" size="22.0, 0.1, 22.0"
        transform pos="0.0, 0.0, 0.0"
        shader kind="grid-wave" metal="shaders/floor_grid.metal" base-color="#0d1b2a"
        bind slot="floor"
    }

    entity "center-monolith" {
        model asset="assets/monolith.usdz" fallback-primitive="box" size="2.4, 2.8, 1.2"
        transform pos="0.0, 1.4, -3.0"
        shader kind="emissive-metal" base-color="#1b263b"
        light kind="omni" intensity=2.0
        bind slot="stage"
    }
}
```

### 2. 純粋計算（`evaluate_scene`）

`Simplicity` 原則に従い、3D 描画スレッドに渡すフレーム状態 `EvaluatedSceneFrame` の導出は I/O や GUI に一切依存しない純粋関数とする：

- **入力**: `(&ClubBlueprint, &Timeline, TimeUs /* playhead_time_us */, &BTreeMap<String, TimedSlotValue>)`
- **出力**: `EvaluatedSceneFrame`
  - `club_name`, `owner`, `playhead_time_us`, `beat` (`f64`), `beat_phase` (`0.0..1.0`)
  - `active_camera: EvaluatedCamera`（`camera` slot で選択されたカメラリグ、およびビート同期したオービット位置）
  - `entities: Vec<EvaluatedEntity>`（各 `FieldEntity` が `bind` された `slot` の JSON 値 `color`, `intensity`, `scale_pulse`, `rot_y`, `shader_energy` を適用した後の確定パラメータ）

この分離により、「ある時刻 `playhead_time_us` でどの Entity が何色に光り、どのカメラに切り替わるか」を GUI 無しの Rust 単体テスト（TDD）で 100% 検証できる。

## やってはいけない（Anti-Patterns）

- **Viewer 側に特定の会場名・Entity ID・照明色をハードコードしてはいけない**:
  Viewer は常に `EvaluatedSceneFrame`（`ClubBlueprint` から導出された汎用 Entity リストとカメラ）だけを描画する。
- **3D 描画ループ側で独自の壁時計タイマーを持ってビートを計算してはいけない**:
  必ず CoreAudio コールバックが更新する `playhead_time_us` から `Timeline::to_beats` で拍位相（`beat_phase`）と slot 適用状態を計算する。

## Status log

- 2026-11-30: 初版 Draft 作成。
- 2026-11-30: `v0.1.0` としてリリース（Status を Active に更新）。
