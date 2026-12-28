<p align="center">
  <img src="assets/brand/vac/derived/vac-tray-default-512.png" width="160" alt="U.N. Connect">
</p>

# U.N. Connect

チャットを読み上げる。フォローやレイドを知らせる。チャネルポイントでアバターを動かす。AIの共演者と話す。U.N. Connect は、配信の支度から振り返りまでを手伝う Windows アプリです。2.1 までの名前は U.N. Virtual Avatar Connect です。

[公式サイト](https://usagi.github.io/un-virtual-avatar-connect/) · [Windows版をダウンロード](https://github.com/usagi/un-virtual-avatar-connect/releases/latest) · [取扱説明書 (日本語)](docs/manual.ja.md) · [Manual (English)](docs/manual.en.md)

![配信で起きたことが、AI・声・字幕・アバターへ届く様子](docs/images/manual-live.png)

## はじめかた

1. ZIPをすべて展開し、`un-connect.exe` を開きます。
2. やりたいことを一つ選び、「この内容で始める」を押します。
3. 「接続先」で Twitch や OBS との連携を設定します。

AIを使わない読み上げ・通知・アバター操作には、AIサービスの契約もAPIキーも要りません。

[機能別マニュアル](docs/manual/index.md) · [更新と復元](docs/manual/update-and-recovery.md) · [v1からの移行](docs/manual/v1-to-v2-migration.md) · [更新履歴](CHANGELOG.md) · [開発ガイド](docs/development-guidelines.md)

## LICENSE

U.N. Connect は **MIT ライセンス**のオープンソースソフトウェアです。

- [MIT License](LICENSE)

third-party なライブラリ・外部サービスはそれぞれのライセンス/利用規約に従います（主要な依存は `Cargo.toml` 参照）。

## Contributing

バグ報告・機能要望・PR はいずれも [Issues](https://github.com/usagi/un-virtual-avatar-connect/issues) / Pull Requests からどうぞ。設計方針や大きな破壊的変更の相談は Issue 起票 → 合意 → PR の順が行き違いが少なく助かります。

## Author

- Usagi Ito / USAGI.NETWORK
  - [Twitch](https://www.twitch.tv/usaginetwork)
  - [X(Twitter)](https://twitter.com/usagi_network)
  - [BOOTH](https://usagi-network.booth.pm/)

## ライセンスと公式ブランド

自作のコード、テーマ、操作を示すピクトグラムは MIT です。公式名称、公式・製品ロゴ、アプリアイコン（トレイ画像を含む）は別扱いです。公式版の利用・無改変での再配布（権利表示を保持）、ソースに含めたままの複製と手元でのビルド、紹介・レビュー・サポート・互換性説明での事実に即した掲載ができます。ロゴとアイコンは縦横比を保つ縮小を除き加工せず、公式提供や提携と誤認させないでください。改変版や独自ビルドの配布には独自の名称とアイコンを使い、公式ロゴを配布者の目印にせず、出典を残してください。ブランド素材単体の再配布・改変・転用には別途許諾が必要です。法令上の利用や既存の許諾を制限しません。独立作品と第三者素材にはそれぞれの条件が適用されます。

## License and official branding

Our code, themes and action pictograms are MIT licensed. Official names, brand and product logos and app icons (including tray icons) are separate. You may use and redistribute official releases unchanged with notices intact, copy the assets as part of the source and build locally, and use them for accurate identification in coverage, reviews, support or compatibility guides. Keep logos and icons unchanged except for proportional downscaling. Do not imply endorsement. When distributing a modified or independent build, use your own name and icons, retain attribution and do not use official logos as your branding. Standalone redistribution, modification or reuse of brand assets requires separate permission. Statutory rights and prior permissions remain unaffected. Standalone works and third-party assets retain their own terms.
