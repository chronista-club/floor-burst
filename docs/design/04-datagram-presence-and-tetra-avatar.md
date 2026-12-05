# 04. Datagram Presence と Rounded Tetra Avatar

> **Status**: Active
> **Related**: spec 04、design 01・03、`mem_1Chabj6D7EXF5maDguFD2U`
> **対象**: `src/presence.rs`, `src/avatar.rs`, `src/transport.rs`, `src/main.rs`, `viewer-macos/FloorBurstViewer.swift`

## Architecture / Data Model

`DiverIdentity` は serde tagged enum の Guest / CreoId。Join は表示名だけを受理し、認証未実装の CreoId をクライアントから自己申告できない。
サーバーは単調 ID、OS 乱数の 64-bit session token、最新 pose と seq を保持する。token は本人の JoinReply だけに含め、一覧や frame には出さない。
control handler の RAII guard が正常終了・エラー・キャンセル時に退室する。同じ control 上の二重 Join は拒否する。
`.presence` は予約 slot。State stream で単調 revision 付き全員一覧を送る。watch の集約で途中通知が省略されても最後の一覧は保たれる。入室時は subscribe → register → snapshot の順。
位置は `club-unison 2.5` の DatagramChannel / broadcast。KDL は `backend="datagram" channel_id=1`。ID/token/seq/finite/bounds を照合する。床は Y=0、X/Z は±20、yaw は±360度以内。表現と描画は最短角へ正規化する。
Viewer は一覧の revision、Diver ごとの seq を独立に保持し、古い roster が新しい pose を巻き戻さない。退室済み ID の Datagram は新しいノードを作らない。

## Interpolation / Input

描画時の単調時計で exponential lerp、yaw は最短経路。音声停止中も操作できる。
Swift の key state は main thread に閉じ、Rust への stdout JSON lines 以外を出さない。Rust は別 reader から最新入力を受け取り、Datagram に渡す。

## Geometry

内側正四面体を囲む細分化球の方向 q から三角形面への最近接点 c を求め、n = normalize(q-c)、p = c + r*n とする。連続曲面は Minkowski sum、描画メッシュは有限三角形による近似であり、解析法線を補間する。
法線長、距離、正四面体対称性、index 範囲、閉じた manifold を検証する。Rust の同じ生成器のメッシュを起動時の `avatar_mesh` JSON 行で Swift に一度渡して計算の二重実装を避ける。258 頂点・512 三角形。SceneKit の normal source に解析法線を設定する。

Swift は自機をローカル予測表示し、他機は Rust の補間結果を使う。移動中はフレームごと、静止中は10Hzで pose を再送し、最後の Datagram 欠落から回復する。入室の Reliable roster より先に届いた未知 ID の Datagram は破棄し、後続 pose で追いつく。
`demo` / `demo --record` には明示的な `demo-xxxx` 3体の fixture を同じ描画経路へ載せる（実接続の人数とは区別する）。

## やってはいけない

- datagram handler に存在しない ConnectionContext を仮定しない。ID だけを信用しない。
- token を broadcast・ログ・frame に載せない。
- roster を音声の再生時刻まで遅延させない。切断した観客を残さない。
- seq を時刻で代用しない。遅延 roster で新しい pose を巻き戻さない。
- 無限座標や NaN を SceneKit に渡さない。
- 有限メッシュそのものを厳密な C1 曲面と称さない。
- 基底を回転するときに determinant を負にしない。鏡映になると全三角形の表裏が反転する。
- SceneKit emission の強さを alpha だけで落とさない。RGB をスケールしないと面の陰影が消える。
- 自動テストの成功を macOS の見た目・操作の実機確認と同一視しない。

## Status log

- 2026-12-01: 3 レーンと lifecycle、補間、bevel の Draft。

- 2026-12-01: 実装・RED/GREEN・ネイティブ描画 PNG を確認。位相停止時の lifecycle、未知 ID / stale pose、法線、反転防止を検証対象に追加。
- 2026-12-01: `v0.2.0` としてリリース（Status を Active に更新）。
- 2026-12-05: `club-unison 2.5.0`（ECDSA P-384 + 耐量子ハイブリッド鍵交換 `X25519MLKEM768`）へ更新・全件検証。
