# F0　4製品のモーション通信と移行の棚卸し

2026-12-27。対象は **UNMF 2.0.0-draft.1**、全製品の Cargo.lock は同一の [d51db304](https://github.com/usagi/un-motion-frame/tree/d51db304d4aee502d22d7cb26f157011f57e6dfa)。
基準は [schema.md](https://github.com/usagi/un-motion-frame/blob/d51db304d4aee502d22d7cb26f157011f57e6dfa/docs/schema.md) と [zenoh-transport.md](https://github.com/usagi/un-motion-frame/blob/d51db304d4aee502d22d7cb26f157011f57e6dfa/docs/zenoh-transport.md)。各製品の integration/un-next 作業ツリーを参照。下記の短縮IDは HEAD で、UNA・UNCには未コミット差分もある。

**方針**　4製品のリアルタイムUNMF通信を版2専用にする。VMCPを独立した外部入出力として維持する。設定・記録・グラフには旧形式を読む移行経路を残す。F0は調査と診断で、廃止や移行は未実施。[前回の比較](unmf2-compatibility.md)は撤去前の基準で、旧版併送の記述は現行の動作を示す。

## 1　利用実態と必要な保証

パスは各リポジトリのルートから。通信成立・採用・最終出力はそれぞれ別の判定にする。

| 製品 | 動作と利用者が必要とすること | 実装上の境界・残件 |
|---|---|---|
| UNM 2c3d053 | カメラ・マイク・VMCP・記録等を扱い、正規化した動きを加工して送信。複数の Capturer が同じアバターを補完できること | runtime_host.rs が v1 併送を渡す。zenoh_output.rs の送信連番は生成し直す。撮影からの経過を送信時に部位へ加算する。再送・再生時に時計を混ぜない |
| UNA d0368cdd | 複数購読から部位を選び、受信時刻で再生。顔と頭、腕と手首、マイクと合成音声を独立に扱う | 旧版併読。専用キー単独時のみ同じIDの Companion も許可。Owner は通るため、同一キー上の混在は完全に分離できない。設定画面が先頭の購読だけを扱う場面がある |
| UNC 308a9678 | Flowgraphの常時受信・単発購読・変換・送信、AIの発話と身振りを合成。発話中にも表情・手を保持し、終了で正しく解放する | 版2既定で通常ノードは版1指定可。AIプレイヤーは版2専用。viseme:auto は型付き Speech、明示マッピングは表情。汎用送信はPublisherを経ずバイト列を直接送るため送信者IDの自動付与を仮定できない |
| UNVET 8bf73ae | 頭・目を個別に集約して運転視点へ。アバターの表情や共演者でカメラが飛ばないこと | 旧版併読。Ownerだけ採用。独自の頭・目の保持と送信元選択。VMCPは別入力で、パケット転送もある。接続先を指定した場合は明示TCP、無指定はローカル |

根拠となる箇所

- UNM の crates/un-motion-core/src/{unmotion_source,runtime_host}.rs、crates/un-motion-runtime/src/{vmc_unmotion_source,zenoh_output}.rs、crates/un-motion-output-vmc/src/lib.rs。
- UNA の crates/un-avatar-zenoh/src/lib.rs の accepts_subject と declare_with_backend、crates/un-avatar-render-wgpu/src/{gpu,senders,motion_playback}.rs、crates/un-avatar-vmc/src/lib.rs。
- UNC の [合成](../src/avatar_motion.rs)、[通常送受信](../src/flowgraph/nodes/unmf.rs)、[常時受信](../src/bridges/unmfz_ingress.rs)、[変換](../crates/vac-motion/src/unmf.rs)、[接続](../src/unmfz_transport.rs)。
- UNVET の crates/input-unmf-z/src/lib.rs の Holder、apply_at、eye_rotation_deg と crates/input-vmc-osc/src/lib.rs の parse_tracking_frame_from_packet、VmcPose、forward_payload。

## 2　同じ入力で確認した差

[再現コード](../dev/unmf2/examples/f0.rs) は各製品の実装を直接呼ぶ。OSCバンドルをメモリ内で生成。UNMは VmcPacketDecoder と変換関数、UNAはデコーダーと保持器、UNCはOSC解析と変換、UNVETは単一パケット・単一フレームの解釈を試験した。実際のUDP配信、画面、ゲームの最終角度、音声は対象外。UNMの複数パケット蓄積はコード確認と区別する。

| 入力 | 実測 | 影響 |
|---|---|---|
| OK=1、Head、LookLeft=0.6、Apply | UNVET直結の頭ヨー23.421824°、左目21°。UNM変換関数またはUNC→版2符号化・復号→UNVETでは頭23.421822°、左目0° | 表情値自体は残る。UNVETの版2側は eyeLookIn/Out 等を読むが LookLeft を拾わない。0°は正面の実測とは限らない |
| Head、LookLeftを別々に送る | 直結では頭のパケットが目0°、表情だけのパケットはフレームなし | 同一束への依存。片眼だけの場合は両眼に複製する。欠測と推定を区別する |
| 事前に表情と指を送った後、OK=0 と Head を同梱 | UNM変換は Lost、UNVETへ渡すと採用なし。UNA保持器は Valid で前の指と表情も残る。UNCは Valid。UNVET直結は角度あり | 追跡停止後の古い値や誤復帰の原因候補。実アプリで無期限に残るとは断定できない |
| 左人差し指3関節とHead | 型付き左指はUNAで1本、UNM入力変換・UNCで0本 | UNM出力には型付き指をVMCPへ戻す機能がある。中継した時だけ指を失い得る |
| Companion、送信元host、身体・指・LookLeft・Speech母音0.6 | 版2往復は主体、送信元、指、口を保持。UNC→VMCP→UNCでは Owner、送信元なし、指なし、専用口なし。UNC出力は Bone/Pos と Blend/Val のみ | 非本人を明示的に同意した外部経路だけに送り、受信側の対象指定も必要。一般のVMCPから元の主体は復元できない |
| 同じデータのUNM出力関数 | OK、Root、Head、指3関節、LookLeft、Blend/Apply を確認。専用口由来の表情はなし | 出力ごとの口形マッピングが必要。UNCのApply欠落は確定待ちの相手と組むと問題になる |

**コードで追加確認**　UNMは merge_bundle で Blend/Apply まで値を保留し、未確定の期限とOK消失処理を持つ。デコーダー単体のValと実送信の時点は異なる。UNAはValで保持器を更新しApply自体は何もしない。GPU入口では腕と顎の古い観測を一部除く。UNCの変換関数はメッセージごとで、OSCの生転送とは別。UNVET直結は頭が必須。UNA・UNMは Vmc/LeftHanded/Meter、UNCは Vmc/Unknown/Meter。UNAは wall_clock_ns() を Monotonic と表示する。UNMは受信時刻を取り込み時刻にもセットする。これらを実際の撮影遅延と解釈しない。

## 3　資産移行の実測と手順

同じ合成フレームを版1互換エンコーダーに通し、旧1.1.0 crateでデコード。その結果から長さ付き名前付きMessagePackとJSONを作った。旧ユーザーの私物を読んでいない。拡張に元のIDと口がある試験なので、すべての旧ファイルに復元材料があるとは限らない。

| 入力経路 | ヘッダー | 指回転 x, y | 口・送信元 |
|---|---|---|---|
| 版2原値 | 2 | +0.1, +0.2 | 型付き、host |
| 旧通信の decode_frame_v1 | 2 | 軸補正処理あり | 型付き、host |
| UNM decode_framed_stream | 2 | +0.1, +0.2 | 表情7個、型付きなし、送信元欄なし。metadataは1.1.0 |
| UNC JSON読込→版2通信 | 1→2 | −0.1, −0.2のまま | 表情7個、型付きなし、送信元欄なし。metadataは1.1.0 |

- **移行時の最優先**　旧通信の変換を資産用の純関数として抽出し、JSON、名前付き記録、旧通信の各読み取り後に一度だけ適用する。入力の版と座標を保持してから軸、視線、口、ID、単位を変換。現行ヘッダーと由来を分ける。既に補正済みの録画には重ねない。矛盾・不明版は原本を保持して報告する。
- **同梱4件**　UNCの assets/avatar-poses/compact-greeting/{greeting-hand,neutral}.unmf.json と flowgraph.example/avatar-pose-asset/{pose,neutral}.unmf.json は全て版1.1.0で読み込み成功。今回検査した左指は0本。合成例の反転が4件で発生したという意味ではない。姿勢と解除をペアで移行し、所有ボーン・左右指・参照先・解除後を比較する。
- **現行記録も要確認**　UNM の crates/un-motion-record/src/clip.rs の ClipWriter→Clip→Player で、.unmotion の as_sent=true に入力元付き表情を与えると、sources は空なのに source_index=0 が残った。sender_id は host のまま。再生時に由来を保持するなら番号を再対応し、削除するなら参照も消す。再生セッションの送信元と収録時の由来を分離する。コンテナ版とUNMF版は別に判定する。

### 製品別の移行対象

| 製品 | 保存・変換の対象 | 自動化してはいけないこと |
|---|---|---|
| UNM | profile_settings.rs の zenohV1Enabled を非稼働化。zenohKeyExpr、zenohTopicMode、zenohStreamId、送信元、カメラ・マイク、VMCP入出力を保持 | 旧版併送の有効値を理由にLANを新規開放しない。zenohPlainTcpPort と zenohLanEnabled は別判定 |
| UNA | apps/un-avatar/src/profiles.rs の motion.unmotion_zenoh.key と subscriptions 全件・順序、部位設定、表情対応、VMCP設定を保持 | 先頭IDだけで全購読を置き換えない。キー名の ai だけで本人を共演者にしない |
| UNC | conf.toml の un_avatar.links.*.unmfz、登録テンプレート、Graph・プリセット、ポーズ・解除JSON、バイト列、明示TCP、xtask replayを照合 | schema_major を全置換しない。共有の整数ノード、動的端点、任意バイト列、外部宛先は影響箇所を示す。通信キー内の /v1、HTTP APIや独立したJSONスキーマの版も一括置換しない |
| UNVET | crates/config/src/lib.rs の unmf_z_key、unmf_z_topic_mode、unmf_z_connect、VMCP選択・転送、正面補正、感度・割当を保持 | 明示TCPを別PC用の認証接続に勝手に変えない。追跡欠測で正面補正を再保存しない |

**移行案**　読取り専用の事前診断→新設定をメモリで構築→対象別差分と未解決の配線を表示→別領域で再読込・参照検査→変更がある場合だけ原本退避と一括切替。中断時は次回に旧一式か検証済み新一式へ戻す。設定フォーマットの世代とUNMFの版を分け、再適用時の差分ゼロ、未知項目・コメント保持、旧アプリ復帰時の旧設定復元を試す。解決できない外部送信だけ止め、他のプロファイルを巻き込まない。手動更新でも必要な相手だけ案内する。

## 4　F1で決めること

版2草案には既に Subject、sender_id、Parts、absence、年齢、MouthMotion、送り手を1秒保持する原則がある。まず意味と例外を固定し、追加フィールドは不足が再現できた場合に絞る。

| 優先 | 規格側の決定案 | 製品側の受入条件 |
|---|---|---|
| P0 主体 | Owner は送信元から見た本人。受信対象に許可した主体・送信元を束縛し、キーと永続ID、起動ごとの送信元、streamを区別する。未知主体は駆動不可 | 専用キー重複・混在を検出し、本人と共演者を入れ替えない。VMCPからの新規変換には受信先で役割を割り当てる。無指定の既存直結は従来動作を保ち、自動再転送はしない |
| P0 欠測と確定 | 更新なし、値0、Lost、遮蔽、保持、代替、明示解除の遷移表。部位と上下の骨が競合する時の優先順位、疎な更新と全量更新を定義 | OK=0 と古い骨を同時に受けても再採用しない。Applyあり・なし・分割時の運用を共通試験化。旧送信者向けの即時反映と期限はVMCPアダプター側で扱う |
| P0 資産 | 正規化前の旧版フレームを新版として再ラベルしない。正規化入口と単位・座標の検証規則を規定 | 指・視線・口・入力元・欠測を同じ基準で比較。二重変換ゼロ、全参照が有効 |
| P1 時刻と競合 | 受信単調時計、計測時刻、送信までの経過、再生位置を区別。番号リセット、送信元不明、再接続、先着1秒の境界を定義 | UNAはID欠落時に座標・producer・streamを使い、VETのHolderはIDなし同士を区別できない。直前・境界・直後、遅着、同じIDの複数streamで比較 |
| P1 口・視線 | Speech/Voice、Silent/Muted、閉唇、発話権解放の例を追加。終了と息継ぎを既存状態で区別できなければ明示解除を検討。視線の基準座標と符号を明文化 | 表情名と型付き口の二重適用なし。LookLeft・eyeLook・眼球骨・型付き視線を同じ回転で比較。モデル固有の係数や表情名は規格に固定しない |
| P1 通信 | 版2専用の購読範囲、未知のminor・列挙値、接続状態と対応版の診断を確定 | 版1ペイロードを運転・描画に採用しない。未接続と非対応版は証拠がある時だけ区別。LANや旧版への暗黙の切替なし |

### 実装順と完了判定

1. **F1**　主体束縛・欠測・資産の3項目を先に決定。現行の成功例と今回の差を共通入力ベクトルとして固定する。
2. **F2**　共通の変換・検証処理を整備。VMCPは座標・骨名・指・表情・確定・喪失の共通処理を優先し、ゲーム用角度、モデル別補正、生転送を独立に維持。新crate化は依存量を測って判断する。
3. **F3**　資産移行を通してから UNM の with_v1、UNA・VET の declare_with_v1、UNC の通常送受信・ノード・CLIの版1指定を撤去。テスト専用の旧デコーダーと移行用リーダーは残す。既存の版1併送成功試験を廃止後の拒否・診断試験に切り替える。
4. **F4→β**　4製品の起動順と再起動、旧版混在、単独・複数入力、本人＋共演者、同時音声、指・視線、VMCP分割と停止、誤ループ防止を隔離試験。保存・再読込・中断復旧、実描画・実音声・実ゲーム出力、負荷と遅延の比較を経て判定。今回のF0でこれらの実機受入は行っていない。
