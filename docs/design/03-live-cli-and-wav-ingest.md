# 03. Live CLI と WAV Ingest

> **Status**: Active
> **Related**: spec 03、design 01・02、`mem_1ChaRYA6npD2rGb3zUmGsi`
> **対象**: `src/main.rs`, `src/transport.rs`, `src/wav.rs`, `schemas/floor_burst.kdl`

## Architecture

Server は中継とスナップショット、Feeder は入力変換と送信時計、Viewer は出力と空間評価を所有する。
既存 demo は入口を維持し、共用する WAV writer のみライブラリへ移動する。

## WAV

`parse_wav_bytes` は純粋計算、`read_wav_file` は I/O。RIFF の宣言長内を走査し、奇数長チャンクのパディングを含めて未知チャンクをスキップする。
PCM16 は <<8、PCM24 は符号拡張のみ、PCM32 は >>8、float32 は既存の f32_to_s24 で変換する。
出力は元のサンプルレートを保持する stereo S24。live CLI は 48kHz を検証する。壊れた長さ・不正 align・非有限 float を拒否する。
時刻は累積加算でなく絶対フレーム位置から整数演算で求める。最後の 480 未満のフレームも出す。

## Timeline / Late Join

SetTimeline は正のテンポを検証し、予約 slot `.timeline` に通知する。Viewer は共有 Timeline を更新する。
音声キャッシュは最大64チャンク。subscribe 後 snapshot を取り、キャッシュを先に送り、内部のサーバー連番で重複を除く。
サーバー連番は Feeder の seq と独立なので、新たな演奏で seq=0 になっても後続を落とさない。
slot ごとに直近128更新を JoinReply.history に載せ、Viewer は最新値も含め時刻順に予約する。これにより先行送信された未来 cue の早期適用を防ぐ。観客の `presence.*` は履歴に載せない（design 07）。
SetTimeline は前の音声キャッシュを消す。既存 Viewer の古いチャンクは再生時刻の進行で解放する。

## Pacing / Lifecycle

origin = MachTimebase::system().now_micros() + 120ms。送信は現在時刻 + 250ms まで。
各チャンクの送信時に、その開始時刻までの拍キューと swap を送る。ループは原点を変えず、絶対フレーム位置と seq を増やす。
mute でもキューを消費し、host - latency を同じ再生ヘッドへ公開する。CoreAudio は開かない。
Ctrl-C は送信中・待機中も受け、接続とウィンドウを閉じる。

## やってはいけない

- WAV / loop 全体を一瞬で送らない。メモリを無制限のネットワーク待ち行列にしない。
- Feeder seq をキャッシュ重複判定の唯一の根拠にしない。
- 48kHz 以外を黙って 48kHz として再生しない。
- mute Viewer の音声受信だけを止めてバッファを詰まらせない。
- 同一 Mac の Mach clock を別ホストの共通時計だと扱わない。
- 実機で聴いた・見た事実と、決定的な波形/scene テストを混同しない。

## Status log

- 2026-12-01: 独立 CLI、WAV、途中入場とペーシングの Draft。
- 2026-12-01: Late Join の未来 cue 即適用を E2E で再現し履歴を追加。CoreAudio テストはデバイス初期化後に演奏原点を置く。Swift の最終ウィンドウ終了ポリシーを追加。
- 2026-12-01: 受信待ちの watch channel 切断を成功扱いしないよう修正し、切断 E2E を追加。
- 2026-12-01: レビュー反映。snapshot に音声キャッシュと同時に配送済み連番の上限を保持し、SetTimeline で空になっても subscribe 済みの旧音声を除外する。ウィンドウ終了時の write/flush BrokenPipe は正常終了とする。他の I/O エラーは伝播する。
- 2026-12-01: `v0.2.0` としてリリース（Status を Active に更新）。
