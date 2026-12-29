# U.N. Connect

旧 U.N. Virtual Avatar Connect（UNVAC）

**あのコメントに、誰がどう応えた？**<br>
Follow a comment from chat to the moment your co-host speaks.

コメントが届く。共演者が振り向く。字幕が出て、声が聞こえる。配信ログの光の線をたどると、ひとつのきっかけから何が動いたかがわかります。

[UNPM で入れる](https://github.com/usagi/un-packagemanager/releases/latest) · [Windows x64 ZIP](https://github.com/usagi/un-connect/releases/latest) · [取扱説明書](docs/manual.ja.md) · [English manual](docs/manual.en.md) · [公式サイト](https://usagi.github.io/un-connect/)

![「AIに質問」の交換から、カメラ移動、AIの返答、字幕、読み上げへと線が伸びる配信ログ](docs/images/manual-live.png)

*配信例。視聴者が「AIに質問」を交換すると、カメラが動き、AI共演者が答えます。線を選ぶと、字幕や読み上げまでにかかった時間を確認できます。*

*Example stream. Follow the “Ask the AI” reward from the camera move to the co-host’s reply, captions and speech.*

## まずはコメントを声にする

以前からお使いの方は、先に UNPM を 2.12.1 以上に更新してください。単独版 UNPM で **U.N. Connect** を選ぶか、Windows x64 ZIP をすべて展開して `un-connect.exe` を開きます。

1. 「チャットを読み上げる」を選んで「この内容で始める」を押します。
2. 「接続先」で Twitch にログインします。
3. チャットにひと言送って、配信ログと読み上げを確認します。

読み上げや通知だけなら AI の契約や API キーは不要です。字幕や通知を配信に載せるには OBS のブラウザソースを使います。

**旧版からの更新**　旧 UNMF/Z と UNLink は直接通信できません。連携する場合は、送る側と受け取る側を一緒に更新してください。 [変更点と移行手順](docs/releases/3.0.0.md)

## 配信中に手を離せないときも

チャネルポイントの交換でアバターを動かしたり、レイドを画面に知らせたり。よく使う組み合わせは「配信準備」に登録して、次回も呼び出せます。[チャネルポイントの設定](docs/manual/twitch-channel-points.md)

### Quick start · Windows x64

Install **U.N. Connect** with [UNPM](https://github.com/usagi/un-packagemanager/releases/latest) or extract the ZIP and open `un-connect.exe`. Formerly U.N. Virtual Avatar Connect (UNVAC). Choose the chat read-aloud preset, connect Twitch and send a message. Follow its path in the live log. Basic alerts and read-aloud work without an AI subscription. Update both ends of a legacy UNMF/Z connection to UNLink.

[機能別マニュアル](docs/manual/index.md) · [更新と復元](docs/manual/update-and-recovery.md) · [v1からの移行](docs/manual/v1-to-v2-migration.md) · [更新履歴](CHANGELOG.md) · [開発ガイド](docs/development-guidelines.md)

## LICENSE

U.N. Connect は **MIT ライセンス**のオープンソースソフトウェアです。

- [MIT License](LICENSE)

third-party なライブラリ・外部サービスはそれぞれのライセンス/利用規約に従います（主要な依存は `Cargo.toml` 参照）。

## Contributing

バグ報告・機能要望・PR はいずれも [Issues](https://github.com/usagi/un-connect/issues) / Pull Requests からどうぞ。設計方針や大きな破壊的変更の相談は Issue 起票 → 合意 → PR の順が行き違いが少なく助かります。

## Author

- Usagi Ito / USAGI.NETWORK
  - [Twitch](https://www.twitch.tv/usaginetwork)
  - [X(Twitter)](https://twitter.com/usagi_network)
  - [BOOTH](https://usagi-network.booth.pm/)

## ライセンスと公式ブランド

自作のコード、テーマ、操作を示すピクトグラムは MIT です。公式名称、公式・製品ロゴ、アプリアイコン（トレイ画像を含む）は別扱いです。公式版の利用・無改変での再配布（権利表示を保持）、ソースに含めたままの複製と手元でのビルド、紹介・レビュー・サポート・互換性説明での事実に即した掲載ができます。ロゴとアイコンは縦横比を保つ縮小を除き加工せず、公式提供や提携と誤認させないでください。改変版や独自ビルドの配布には独自の名称とアイコンを使い、公式ロゴを配布者の目印にせず、出典を残してください。ブランド素材単体の再配布・改変・転用には別途許諾が必要です。法令上の利用や既存の許諾を制限しません。独立作品と第三者素材にはそれぞれの条件が適用されます。

## License and official branding

Our code, themes and action pictograms are MIT licensed. Official names, brand and product logos and app icons (including tray icons) are separate. You may use and redistribute official releases unchanged with notices intact, copy the assets as part of the source and build locally, and use them for accurate identification in coverage, reviews, support or compatibility guides. Keep logos and icons unchanged except for proportional downscaling. Do not imply endorsement. When distributing a modified or independent build, use your own name and icons, retain attribution and do not use official logos as your branding. Standalone redistribution, modification or reuse of brand assets requires separate permission. Statutory rights and prior permissions remain unaffected. Standalone works and third-party assets retain their own terms.
