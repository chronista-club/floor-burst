# Phase 3 検証・引き継ぎ

Action: `mem_1Chabj6D7EXF5maDguFD2U`

2026-12-01、`nightly` の `79e4fcf` を起点に実装。`club-unison` は既存 lock の 2.4.1 を使用。新規依存は OS 乱数の `getrandom` の直接参照のみ。

## 最終ゲート

以下はこの変更で実行し、すべて exit 0。コンパイラ警告なし。

| 検証 | 結果 |
|---|---|
| `cargo fmt --check` | 通過 |
| `cargo clippy --all-targets -- -D warnings` | 通過 |
| `cargo test` | 51 passed / 0 failed / 0 ignored |
| `swiftc -warnings-as-errors -typecheck viewer-macos/FloorBurstViewer.swift` | 通過 |
| `swiftc -warnings-as-errors -D VIEWER_LIFECYCLE_TESTS viewer-macos/FloorBurstViewer.swift -o target/viewer-controls-tests` と実行 | 入力・法線 source・最終ウィンドウ終了契約を通過 |
| `git diff --check` | 通過 |

Rust 内訳: lib 24、CLI 単体 4、CLI プロセス 4、従来同期 E2E 9、Presence E2E 6、WAV 4。
CoreAudio 実デバイス callback の既存テストを含む。人が聴いた品質の判定とは別。

## RED → GREEN と検証対象

生ログは lane の `target/presence-evidence/` に保存（ビルド出力と同じローカル検証資料、Git 対象外）。

| 対象 | 観測した RED | GREEN / 補強 |
|---|---|---|
| 空 JSON Join | `01-join-red.log`: Diver ID がない | ID・Guest 名・秘密 token・一覧を発行。token は一覧に出ない |
| Datagram / roster | `03-movement-roster-red.log`: 配信と scene roster がない | 実 QUIC 配信・途中入場 pose・音声停止中の入退室 |
| pose guard | `04-guards-red.log`: 有効な Datagram も届かない | 誤 token・未知 ID・範囲外・古い seq・壊れた JSON の拒否。後続の正常受信 |
| rounded mesh | `06-avatar-red.log`: 空の mesh | 258 頂点 / 512 三角形。法線単位長、支持平面、bevel 距離、正四面体対称性、閉曲面、外向き・非退化三角形 |
| mesh の基底 | `09-avatar-investigation.log`: 全三角形の向きが反転 | 原因は determinant が負の座標基底。回転へ修正 |
| CLI | `08-cli-red.log`: `--name` がない | CLI の2実プロセスから指定名が共有 roster へ届く |
| Swift 操作 | `12-swift-red.log`: C トグルがない | C リピート抑止、Stage 復帰、W/矢印、keyup、斜め速度、床範囲 |
| stdout bridge | `14-input-red.log`: pose を拾わない | 最新の有効な move のみ取得。noise / 範囲外 / 別 kind を無視 |
| 補間 | `17-interpolation-red.log`: 補間を外すと midpoint assertion が失敗 | 位置 midpoint、yaw ±180 最短経路、stale roster / 退室後の再出現防止 |
| demo crowd | `22-demo-red.log`: 観客が0体 | 3体、重複しない配置、フォロー対象1体 |

最終実行ログ: `final-fmt.log`, `final-clippy.log`, `final-test.log`, `final-swift-typecheck.log`, `final-swift-contract.log`。
`schema_discovery_accepts_presence_and_feeder_cannot_forge_roster` で KDL の `backend="datagram" channel_id=1` と予約 `.presence` の保護も検証。

既存の2 Viewer scene 比較は、各 `is_self` をそれぞれの ID と照合し、その viewer 固有フラグ以外の共有 scene を完全比較する。音声サンプル一致の assertion は維持。

## ネイティブ描画と録画

`cargo run -- demo --beats 8 --window --snapshot artifacts/presence/avatar-preview.png` を実行。
最終 PNG を視認し、3体の丸み、面の陰影、名前ラベルを確認。SceneKit emission の alpha では光量が下がらないため、RGB を0.08倍にして面の陰影を保持した。
終了後に `target/FloorBurstViewer` のプロセスが存在しないことを確認。

![Native avatar preview](avatar-preview.png)

`cargo run -- demo --beats 2 --record artifacts/presence/avatar-demo.mp4` も成功。
ffprobe で H.264 映像（55フレーム）と AAC / 48kHz 音声、コンテナ長0.93秒を確認。MP4 は既存 `.gitignore` に従いローカルに保持。録画の観客は `demo-xxxx` の明示的な fixture。

## lead への引き継ぎ

- クロスレビューと、実際に2つの `view --window --name ...` を操作しての WASD/矢印・C 往復・退室表示は lead の実機確認待ち。PNG の視認を対話操作の成功とは扱わない。
- Creo ID は拡張用の型。認証して入室する処理は未実装で、現在は Guest のみ。
- 同一 Mac の時計を使う既存の同期範囲を維持。無通知の通信断は QUIC の切断検知まで時間がかかる。
- 有限メッシュは Minkowski sum 曲面の近似。厳密な C1 曲面そのものとは称さない。
- リポジトリに `.github` workflow は存在せず、この記録はローカル検証。CI 成功とは扱わない。
- マージは lead が行う。この lane では実行しない。
