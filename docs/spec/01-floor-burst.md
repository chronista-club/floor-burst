# 01. floor-burst — 共通時間による Audio (24/48) と Field 状態の同期配信

> **Status**: Active
> **Related**: `mem_1ChEoNp4mDRD85MRbVj698`（Chronista Club 原点）, `mem_1ChV3fj5XgSEvJgEAwoGRp`（field の原点と体験）, `mem_1ChYmtCKck91QnJFXzXetU`（floor-burst 新設とミニマム裁定）, `mem_1ChYozhYAyPTjN3HD1AjFb`（Ableton Link 調査と共通時間・24/48 設計）, `mem_1ChYqPt1E4nDXjbM4P3xSh`（既存制約を無視し直進する裁定）, `mem_1ChYqo1fz7JKpBGeEDTpRk`（データの性質による信頼度分離）, `mem_1ChYqoEqzifLSKCqyQU1UG`（アクション）
> **対象**: `docs/spec/01-floor-burst.md`

## Abstract

`floor-burst` は、演者側（Feeder）から **空間の状態（パラメータ）** と **オーディオ（既定: 24-bit / 48kHz PCM）** を**単一の共通時間（Timeline）** に乗せて送り出し、`field` に入った観客側（Mac / Apple Vision Pro ネイティブ Viewer）が両者を時間軸で完全同期して受け取り・体験するシステムである。

## Motivation

1. **平面映像ではなく「場（Field）」と「体験」を届ける**:
   2 次元の映像ストリームを配るのではなく、音と空間演出の状態を送り、受け手の手元（Mac / Vision Pro）で立体的に立ち上げる。
2. **音と空間の単一時間軸（Common Timeline）**:
   オーディオと空間の状態（照明・カメラ・オブジェクト等）が別々の時計で動くと、ビートと空間演出の間にズレが生じる。音と `field` が共通の時間軸（`time_us` ⇄ `beats`）を持ち、スピーカーから音が出るまさにその瞬間に、対応する時刻の空間状態が反映されなければならない。
3. **現場・制作標準の 24-bit / 48kHz PCM と将来の拡張性**:
   Dante（プロ音響ネットワーク標準）および制作・録音の標準である **24-bit / 48kHz 非圧縮 PCM** を既定フォーマットとして妥協のない音質を通す。同時に、将来の圧縮配信（FLAC / Opus 等）や会場固定・小規模での高解像度化（96kHz / 192kHz / 32-bit float 等）も同じ時間軸の上で透過的に扱える構造とする。
4. **データの性質に応じたトランスポート信頼度の分離**:
   音が途切れると「気持ち良い状態が途切れてしまう」ため、**オーディオと空間状態の演出は必ず Reliable な経路（QUIC Stream）** で欠落なく届ける。一方、将来フロアに入ってくる観客（人）の位置同期など「パケットロスしても次のフレームで上書きされれば問題ないデータ」には Unreliable な経路（QUIC Datagram）を使い分ける。

## Scope

### In Scope（ミニマムの対象）

- **共通時間（Timeline）の定義**:
  特定のサンプルレートに依存しない時間（マイクロ秒 `time_us`）と音楽的な拍（マイクロ拍 `beats`）の双方向変換を表す `Timeline (tempo, beat_origin, time_origin_us)`。
- **Feeder（送り手）**:
  固定の空間状態パラメータ列と、固定の 24-bit / 48kHz PCM オーディオデータを共通時間の刻印付きで `field` に送り出す機能。
- **Field Server 経由の Reliable 2 レーン中継・同期**:
  QUIC 上の **State レーン（Reliable Stream + 途中入場時最新スナップショット）** と **Audio レーン（Reliable Stream）** を通じた、時刻付き状態（slot）とオーディオチャンクの配信。
- **Viewer（受け手: Mac / Apple Vision Pro ネイティブ）**:
  `field` に入り、CoreAudio のハードウェア出力時刻（`mHostTime + outputLatency`）を基準として、オーディオ再生と空間状態の反映を同期させる機能。

### Out of Scope（ミニマムでは扱わない）

- ブラウザ（Web）クライアントでの受信・再生（`chronista.club` ポータルは別レポで管理し、Web 対応は最後または非対象）
- フロアに入ってくる観客（人）の位置同期（将来 QUIC Datagram レーンとして追加）
- 観客側から空間演出への書き込み（まずは見る・聴くだけ）
- 認可・課金・クラウドマルチリージョン配置

## Requirements

### REQ-FB-001: 共通時間軸（Timeline）の共有

- **Acceptance Criteria:**
  - [ ] `Timeline` は `tempo`（BPM / 1拍あたりのマイクロ秒）、`beat_origin`（基準拍）、`time_origin_us`（基準時刻マイクロ秒）の 3 要素で定義され、任意の時刻 `t` と拍 `b` の全単射（`to_beats(t)` / `from_beats(b)`）を計算できる。
  - [ ] タイムライン自体は 48kHz 等の特定サンプルレートに縛られず、サンプルレートやコーデックが変わっても同じ時間座標を維持できる。

### REQ-FB-002: 自己記述オーディオチャンクと 24-bit / 48kHz PCM Reliable 配信

- **Acceptance Criteria:**
  - [ ] オーディオチャンクはヘッダとして `(seq, begin_time_us, begin_beats, num_frames, sample_rate, channels, codec)` を持つ。
  - [ ] 既定フォーマットとして `sample_rate = 48000`, `channels = 2`, `codec = PcmS24Le`（24-bit / 48kHz PCM）を Reliable な QUIC Stream で欠落なく送受信できる。
  - [ ] 将来 `sample_rate`（96kHz 等）や `codec`（PcmF32Le / FLAC / Opus 等）を追加してもタイムライン同期仕様を変更せずに拡張できる。

### REQ-FB-003: 空間状態（Field State）とオーディオの出力時刻同期

- **Acceptance Criteria:**
  - [ ] 空間の状態更新には共通タイムライン上の適用時刻（`at_time_us` / `at_beats`）を付与でき、途中入場した Viewer は現在の全 slot の最新スナップショットを即座に受け取れる。
  - [ ] Viewer（Mac / Vision Pro）は CoreAudio のレンダーコールバックが提供するハードウェア出力時刻（`mHostTime` ＋ 出力デバイスレイテンシ）から目標再生区間を算出し、その瞬間のオーディオ波形と空間状態を一致させて出力する。

## Status log

- 2026-11-30: 初版 Draft 作成（Conception: 母艦 `floor-burst` 立ち上げ、Ableton Link / LinkAudio 調査に基づく共通時間・24/48 PCM 同期仕様）。
- 2026-11-30: トランスポート信頼度分離（音と空間状態 = Reliable QUIC Stream、将来の人の位置同期 = Unreliable QUIC Datagram）の裁定（`mem_1ChYqo1fz7JKpBGeEDTpRk`）を反映。
