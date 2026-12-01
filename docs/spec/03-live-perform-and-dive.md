# 03. Perform & Dive in Together

> **Status**: Active
> **Related**: `mem_1ChaRYA6npD2rGb3zUmGsi`、`mem_1ChaQ8byjvnBdqshTXLGcM`、spec 01・02
> **対象**: `src/main.rs`, `src/transport.rs`, `src/wav.rs`

## Abstract / Motivation

**Make your club. Perform. Dive in together.**
自分の「欲しい場所（Club）」を作り、演じ、みんなで飛び込もう。
音楽の club、VTuber の部屋、朗読会、演劇、ライブ会場を、共通 Timeline の音と立体空間で味わう。
単一プロセスの demo から、演者と複数観客が独立して入退室できる実行形へ進める。

## Scope

同一 Mac の独立プロセスで server / feed / view を実行する。既存 demo の引数・録画を維持する。
別ホスト間の時計推定、認証、Presence Datagram、圧縮音声、リサンプル、同時複数演者のミキシングは対象外。

## Requirements

- Server は Timeline と空間状態を保持し、24/48 音声を Reliable QUIC Stream で中継する。
- Feeder は BPM と原点を設定し、既存 Viewer にも Timeline を通知する。
- 途中入場は直近 64 音声チャンクと後続を重複なく受け取り、同じ target_begin で同じ波形・空間を出力する。
- WAV は 48kHz、PCM16/24/32 または float32、1/2ch。モノラルは左右複製し、端数フレームを保持する。未対応形式は明示的なエラーにする。
- feed は現在時刻 + 250ms までを送信し、ループでも時刻と連番を継続する。
- view は CoreAudio、または mute によるホスト時計で再生ヘッドを進める。duration / Ctrl-C / ウィンドウ終了で閉じる。
- キャッシュ窓外の過去音声の再生は保証しない。過負荷時の無限バッファは作らない。

## Status log

- 2026-12-01: Phase 2 の受け入れ要件を Draft として追加。実機の音・見た目の合流確認は lead の確認事項。
