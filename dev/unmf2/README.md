# 4製品の UNMF / UNLink 互換試験

[UNLink 1.0.1 の構成と移行・再現手順](UNLINK.md) を参照。旧形式はペイロードの互換試験で、旧Zenoh版との直接通信は含まない。

同じ親ディレクトリに un-connect、un-motion、un-avatar、un-virtual-eye-tracker の開発ツリーを置く。
通常のビルドが他製品を必要としないよう、ここだけは別の Cargo workspace とする。
兄弟製品の実装を直接使うため各 HEAD と未コミット差分も結果に影響する。

Windows PowerShell で un-connect 直下から以下を実行する。試験用のプロセス番号に由来する
専用の名前付きパイプを使う。カメラ、ゲーム、音声出力、アプリの設定は不要。
同じ PC の製品群の API とフレームを調べるもので、旧アプリのネットワーク探索や画面描画は範囲外。

```powershell
$env:CARGO_TARGET_DIR = "$PWD/../un-link/target/review"
$env:CARGO_PROFILE_DEV_DEBUG = "0"
$env:CARGO_PROFILE_TEST_DEBUG = "0"
$env:CARGO_INCREMENTAL = "0"
$env:CARGO_BUILD_JOBS = "3"
$artifacts = cargo test --offline --locked -p virtual-avatar-connect --lib --no-run --message-format=json
if ($LASTEXITCODE) { throw 'UNC build failed' }
$peer = @($artifacts | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object { $_.profile.test -and $_.executable })
if ($peer.Count -ne 1) { throw 'Expected one UNC test executable' }
$env:PATH = "$env:CARGO_TARGET_DIR/debug;$env:CARGO_TARGET_DIR/debug/deps;$env:PATH"
cargo run --offline --manifest-path dev/unmf2/Cargo.toml -- $($peer[0].executable)
if ($LASTEXITCODE) { throw 'UNMF/Z interoperability check failed' }
```

UNC のテスト実行ファイル側で isolated_companion_peer だけを起動する。起動時は /v1 のみ、
次に UNM の /v2 のみ、送信側を再生成して /v1 と /v2 の併送を試す。
1.1.0 の相互変換には旧 crate をそのまま使用する。
試験の elapsed は購読成立や複数の姿勢を待つ時間も含む。1フレームの遅延ではない。

## F0の変換・資産診断

上記と同じ環境変数で、un-connect 直下から次を実行する。初回は開発用依存の解決が必要。
ネットワークも実設定も使わず、OSC、JSON、MessagePack、.unmotion はメモリで生成する。
追加でリポジトリ同梱の姿勢・解除JSONを4件読み込む。

```powershell
cargo run --offline --manifest-path dev/unmf2/Cargo.toml --example f0
```

[観測結果と設計への提案](../../docs/unmf2-f0.md)。現状の差を検出する観測用で、情報欠落を正しい挙動として固定する合否テストではない。
