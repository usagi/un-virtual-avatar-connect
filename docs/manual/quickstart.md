# Quickstart — 設定の置き場所、つなぎ先、ソースからの起動

使い始めの手順と画面の説明は [取扱説明書](../manual.ja.md) にあります。この文書は、その裏側を触る人のための入口です。

2.1 までの窓の説明は、[2.1.0 の Quickstart](https://github.com/usagi/un-virtual-avatar-connect/blob/2.1.0/docs/manual/quickstart.md) に残っています。

## 二つのプログラム

| 実行ファイル | 役目 |
|---|---|
| `un-connect.exe` | 窓。設定と表示を受け持ち、本体を始めたり止めたりする |
| `un-connect-cli.exe` | 本体。Twitch・AI・音声・配線・OBS へのページを動かす。窓が無くても動く |

窓は、同じフォルダーの `un-connect-cli.exe` を `--active-profile` で始めます。どちらか一方だけを取り出さず、ZIP の中身をそろえて置いてください。

## 設定の置き場所

設定は、プロファイルという単位で `%APPDATA%\UN Virtual Avatar Connect\profiles\` に入ります。置き場所は、環境変数 `UN_VAC_CONFIG_DIR` で変えられます。試し用の設定を分けたい時に使ってください。実行ファイルを別のフォルダーへ置いても、設定は分かれません。

| 物 | 中身 |
|---|---|
| `conf.toml` | サービスの設定（[リファレンス](conf-reference.md)） |
| `flowgraph\` | 配線（`*.flowgraph.toml`）。場所は `conf.toml` の `flowgraph_dir` で決まる |
| `credentials\` | 鍵とトークン。人に渡さない |

プロファイルの ZIP には、鍵と編集の履歴が入りません。環境を丸ごと残すには、[更新・バックアップ・復元](update-and-recovery.md) のとおりにフォルダーごと写してください。取り込める ZIP は、圧縮後 32 MiB、展開後 64 MiB、1ファイル 16 MiB、1024 ファイルまでです。

## つなぎ先

ポート番号は、始め方で変わります。

| 始め方 | 既定のアドレス |
|---|---|
| 窓から（プロファイル） | `http://127.0.0.1:46000` |
| `un-connect-cli.exe <conf.toml>` で、`web_ui_address` を書いていない時 | `http://127.0.0.1:57000` |

どちらも `conf.toml` の `web_ui_address` で変えられます。チュートリアルは、窓から始めた時の `46000` で書いています。

| 用途 | パス |
|---|---|
| Control API | `/api/v1/control/` |
| 出来事の受信（WebSocket） | `/api/v1/control/events` |
| 言葉を送り込むページ | `/input` |
| OBS に出すページ | [OBS のブラウザソース](obs-browser-sources.md) |

同じ PC からの接続に、認証は要りません（既定）。LAN へ開く時と、認証を必須にした時の設定は、[`conf.example-control-api.toml`](../../conf.example-control-api.toml) にあります。

マイクの声を受け付けるかどうかは、`PUT /api/v1/control/voice-input` に `{"muted":true}` か `{"muted":false}` を送って切り替えられます。OS やほかのアプリのミュートは変えません。返事に `persistence_error` がある時は、いまの受付は変わっていて、次に始める時のための保存だけが失敗しています。

## 見本の配線を試す

1. [`flowgraph.example/`](../../flowgraph.example) から見本を選び、プロファイルの `flowgraph\` へフォルダーごと写します。
2. U.N. Connect を終わらせて、もう一度始めます。窓で直して保存した配線は、始め直さなくても効きます。
3. 見本ごとの説明を [チュートリアル](index.md#tutorials各-flowgraphexample-の解説) で見て、`/input` などから動かします。

見本には、実際に声を出したり、チャットへ投稿したりする物があります。中身を見てから動かしてください。外へ出さずに確かめるには、[Flowgraph fixture](tutorials/flowgraph-fixtures.md) を使います。

## 設定を検査する

外のアプリもマイクも動かさずに、設定と配線を調べます。

```powershell
.\un-connect-cli.exe "C:\path\to\profile\conf.toml" --validate-conf
```

## うまくいかない時

| 症状 | 見る所 |
|---|---|
| 配線の検査に「型不一致」と出る | つないだ両端の型。[ノード一覧](node-catalog.md) に端子ごとの型がある |
| `/api/v1/control/*` が 401 | 認証を必須にしている。`Authorization: Bearer <token>` を付ける |
| `/api/v1/control/*` が 403 | ほかの Web ページからの操作。`web_ui_allowed_origins` に送り元を書く |
| `resources` が無いというログ | 自分の素材を `/resources/` で配る時だけ要るフォルダー。使わないなら問題ない |

## ソースから始める

Rust の版は `rust-toolchain.toml` で決まります。窓は、同じ出力先にある `un-connect-cli.exe` を使うので、両方を作ります。

```powershell
cargo build --release --locked --workspace --bin un-connect --bin un-connect-cli
.\target\release\un-connect.exe
```

普段の設定と分けて試すには、先に `UN_VAC_CONFIG_DIR` を試し用のフォルダーにしてください。Whisper と英語読みの部品は、この手順では作りません。全部入りの配布物は `cargo xtask make-unpm-package` で作ります（[xtask](xtask.md)）。
