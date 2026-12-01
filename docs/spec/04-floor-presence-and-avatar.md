# 04. Floor Presence と Diver Avatar

> **Status**: Active
> **Related**: spec 03、`mem_1Chabj6D7EXF5maDguFD2U`、`mem_1Chabe7tfiDM4U9CYbU75f`
> **対象**: `src/presence.rs`, `src/avatar.rs`, `src/transport.rs`, `viewer-macos/FloorBurstViewer.swift`

## Abstract / Motivation

同じ Club にいる観客を名前付きの丸みを帯びた正四面体で表示し、移動と視点切り替えで Dive in together を実現する。

## Scope

Guest 入室、将来の Creo ID を表現できる型、位置同期、入退室、補間、アバター、WASD/矢印移動、C カメラ切り替えを含む。
Creo ID の認証、永続アカウント、物理衝突、インターネット越しの時計同期は含まない。

## Requirements

- 空の Join `{}` は `guest-xxxx` を発行する。`--name` は Guest の表示名になる。
- Join で自己 ID・秘密トークン・現在一覧を返す。入退室は Reliable State Lane、移動は `burst.presence.dg`。
- 未登録 ID、誤トークン、古い seq、非有限・範囲外の pose を採用しない。
- 切断時に退室し、他者画面から除去する。補間は壁時計の経過時間と角度の最短経路を使う。
- 正四面体の面、辺、角を保持した bevel と解析法線を使い、ビートでホバーする。名前を頭上に表示する。
- Stage Camera が既定。C で Follow Self と往復する。WASD/矢印で床上を移動し、HUD でモードを示す。
- 音声と演出の既存 Reliable 配信、CLI/demo の互換性を維持する。

## Status log

- 2026-12-01: Phase 3 の実装対象を Draft として記載。
