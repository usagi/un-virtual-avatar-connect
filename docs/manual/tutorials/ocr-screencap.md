# Tutorial: ocr-screencap

Windows のウィンドウをキャプチャして OCR にかけるサンプル。

OCRノードの責務は画像から文字列を得るところまで。AI、読み上げ、字幕などの後段は必要な場合だけ利用者がFlowgraphで明示的に接続する。

> ソース: [`flowgraph.example/ocr-screencap/main.flowgraph.toml`](https://github.com/usagi/un-virtual-avatar-connect/blob/main/flowgraph.example/ocr-screencap/main.flowgraph.toml)

## ねらい

- `screenshot.capture` でウィンドウタイトル部分一致のスクリーンショット取得
- `ocr.recognize` で Windows.Media.Ocr 経由のテキスト化
- 結果を `util.log` に流して確認

## プラットフォーム

- Windows 10/11 のみ（`screenshot.capture` / `ocr.recognize` は `#[cfg(windows)]`）。
- 日本語 OCR を使う場合は Windows の言語パックに `ja-JP` OCR を追加しておく。
- PNG以外のJPEG等も入力できる。backend呼出し前に内部で一時PNGへ変換される。

## グラフ構造

```
ingress.web_input (trigger) → screenshot.capture (title="メモ帳") → ocr.recognize (lang="ja-JP") → util.log
                                      ↓ data_url
                                 util.log (base64 dataurl)
```

## 実行手順

1. Windows でメモ帳（notepad）を起動、何か日本語を入力
2. <http://127.0.0.1:46000/input> に任意の文字列を投げる（トリガーとしてのみ使用）
3. VAC ログに OCR 認識結果が出る

## 応用

- `screenshot.capture` の `title` を OBS / ゲーム名に差し替え
- `ocr.recognize` の `lang` を `en-US` など別言語に
- `lines = true` で認識行を改行区切り、`false` で空白区切りの1行として取得

画像取得、画像decode、未導入の言語pack、OCR backendの失敗は `on_error` と `result.err` に返る。OCR失敗だけでVAC本体は終了しない。

## 関連ノード

[`flowgraph.screenshot.capture`](../node-catalog.md#flowgraphscreenshotcapture) / [`flowgraph.ocr.recognize`](../node-catalog.md#flowgraphocrrecognize)
