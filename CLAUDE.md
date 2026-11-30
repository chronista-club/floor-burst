# floor-burst — Chronista Club 母艦

`floor-burst` は、`club-field` の上で音（24-bit / 48kHz PCM）と空間状態（パラメータ）を送り（Feed）、field に入った観客が Mac / Apple Vision Pro ネイティブ環境で受け取るシステムの本丸レポです。

## 開発の原則（Chronista Style）

- **Issue-first & Memory SSOT**: Issue / 決定 / 仕様の背景は `creo-memories`（Atlas: `chronista-club`）を正本とする。
- **ブランチ運用**:
  - 開発 trunk は `nightly`、`main` はリリース済みの状態のみ。
  - ブランチ名は `<stage>/<slug>`（`spike/` → `wip/` → `review/`）。`git next` で進める。
- **Living Documentation (SDG)**:
  - `docs/spec/`（What & Why）、`docs/model/`（Quint 等による形式検証）、`docs/design/`（How）、`docs/guide/`（Usage）をコードと同じ PR で育てる。
- **規律**:
  - TDD（テストが先に失敗しない限りプロダクションコードを書かない）
  - Systematic Debugging（根本原因を特定してから修正する）
  - Verification（検証の証拠なしに完了を宣言しない。実機確認が必要なものは「実機確認待ち」で止める）
