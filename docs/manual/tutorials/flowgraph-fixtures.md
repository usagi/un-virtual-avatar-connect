# Flowgraph Fixture Testing

Virtual Avatar Connect の Flowgraph fixture runner は、Flowgraph を headless に実行するための開発者向けテスト機構です。
外部 HTTP / ファイル IO を mock し、trace と recorded effects を検証することで、Flowgraph 言語コアと標準ノードの回帰を小さく確認できます。

GUI E2E が「画面と Control API の往復」を見るのに対し、Flowgraph fixture は「Flowgraph そのものの実行結果」を見る層です。
OpenAI / Twitch / OBS / TTS などの実サービスを叩かず、`flowgraph.example/` 配下だけで再現可能な fixture を増やしていく方針。

## 単体 fixture の実行

`--flowgraph-test-dir` には、`*.flowgraph.test.toml` を含むディレクトリを指定します。
テスト定義が 1 件も見つからない場合は、誤ったディレクトリを成功扱いしないため失敗します。

```console
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-dir flowgraph.example/table-write-tsv-mock
```

リリース前の代表 smoke としては、UNAA/Z control plane と UNMF/Z motion data plane の dry-run fixture も使えます。

```console
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-dir flowgraph.example/un-app-control
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-dir flowgraph.example/unmf-vmc-adapter
```

UNVAC 2.0 の AI アバター制御だけをまとめて確認する場合:

```console
cargo xtask avatar-control smoke
```

個別に切り分ける場合:

```console
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-dir flowgraph.example/ai-avatar-unmfz
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-dir flowgraph.example/ai-avatar-unmfz-invalid
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-dir flowgraph.example/twitch-command-to-avatar-expression
```

機械処理や差分確認には JSON 出力を使います。
通常出力でも `capabilities` 行に `file_read=1` のような集計が出ます。

```console
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-dir flowgraph.example/table-write-tsv-mock --flowgraph-test-json
```

## suite 実行

`--flowgraph-test-root` は、指定 root 以下から `*.flowgraph.test.toml` を含む fixture ディレクトリを探索してまとめて実行します。
fixture ディレクトリを見つけたらそこで探索を止めるため、fixture 内部の補助ファイルは別 fixture として扱われません。
fixture が 1 件も見つからない root は失敗扱いです。

```console
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-root flowgraph.example
```

JSON 出力では suite 全体の成否、fixture 件数、失敗件数、各 fixture の report を返します。
`test_count` / `failed_tests` / `trigger_count` / `effect_count` / `state_restore_count` / `state_snapshot_count` も suite 直下に出るため、CI やスクリプト側で全 report を走査せずに要約を読めます。
各 fixture report には `capability_summary` と `graph_signature` も含まれるため、テスト対象 graph が要求する file / network などの capability と、外部 trigger / 未接続 boundary port の surface も同じ JSON で確認できます。
`[tests.expect]` では `graph_signature_file_count` / `graph_signature_edge_count` / `graph_signature_trigger_count` / `graph_signature_boundary_input_count` / `graph_signature_boundary_output_count` / `graph_signature_required_capabilities` で、graph の公開面が意図せず変わっていないかを固定できます。

```console
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-test-root flowgraph.example --flowgraph-test-json
```

`--flowgraph-test-dir` と `--flowgraph-test-root` は同時指定できません。

## load-check 実行

`--flowgraph-load-dir` は、fixture test file を持たない実運用 Flowgraph をロード検証して終了します。
生成した local Flowgraph や配信用 graph の構文・型接続だけを確認したいときに使います。

```console
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-load-dir flowgraph.avatar-ai-control.local
cargo run -p virtual-avatar-connect --bin un-connect-cli -- --flowgraph-load-dir flowgraph.avatar-ai-control.local --flowgraph-test-json
```

## fixture ファイル構成

fixture ディレクトリには、通常の `*.flowgraph.toml` とテスト定義 `*.flowgraph.test.toml` を置きます。
runner は指定ディレクトリ内の Flowgraph をまとめてロードするため、テスト定義側に対象 Flowgraph ファイル名は書きません。
テスト定義の最小構成は次の形です。
`[test]` / `[[tests]]` が 1 件もないテスト定義ファイルは失敗扱いです。

```toml
[test]
name = "single smoke"

[test.expect]
node_count = 2
trigger_count = 1
graph_signature_file_count = 1
graph_signature_edge_count = 2
graph_signature_trigger_count = 1
trace_count = 2
effect_count = 1

[[triggers]]
node = "ingress"

[[triggers.overrides]]
port = "text"
value = "hello"
```

単一ケースは `[test]`、複数ケースは従来通り `[[tests]]` を使います。

`[tests.expect]` には実行結果の件数や trace を書けます。

```toml
[[tests]]
name = "main path"

[tests.expect]
node_count = 3
mock_count = 1
trigger_count = 1
trace_count = 3
effect_count = 1
trace = [
  "ingress -> transform",
  "transform -> out",
]
trace_contains = ["transform"]

[[tests.expect.exec_count]]
node = "out"
count = 1

[[tests.expect.stored_values]]
node = "result"
port = "value"
value = "expected"

[[tests.expect.stored_value_paths]]
node = "result"
port = "json"
pointer = "/items/0/name"
value = "amiya"
```

投入した trigger は `trigger_history[]` として記録され、node / exec / delay / override を検証できます。

```toml
[[tests.expect.trigger_history]]
node = "ingress"
exec = ["__trigger__"]
delay_ms = 0

[[tests.expect.trigger_history.overrides]]
port = "text"
ty = "string"
value = "hello"
```

## state restore / snapshot

テスト定義の top-level `[[state_snapshots]]` は、trigger 実行前に復元する state snapshot です。
永続化用 JSON envelope をそのまま fixture 入力にしたい場合は、テスト定義ファイルからの相対 path として `state_snapshot_file = "state.snapshot.json"` も指定できます。
現時点で snapshot / restore 対応済みの node は `flowgraph.state.bool`、`flowgraph.state.int_counter`、`flowgraph.state.latch`、`flowgraph.state.accumulator`、`flowgraph.util.rate_limit` です。

```toml
state_snapshot_file = "state.snapshot.json"
```

```toml
[[state_snapshots]]
node = "main::counter"
feature = "flowgraph.state.int_counter"
version = 41
format = "json"
value = { value = 41 }
```

`[tests.expect]` では、復元件数、復元された entry、実行後の state version、実行後 snapshot payload を検証できます。

```toml
[tests.expect]
state_restore_count = 1
state_snapshot_count = 1

[[tests.expect.state_restores]]
node = "main::counter"
feature = "flowgraph.state.int_counter"
version = 41

[[tests.expect.state_versions]]
node = "main::counter"
version = 42

[[tests.expect.state_snapshots]]
node = "main::counter"
version = 42
format = "json"
value = { value = 42 }
```

`state_restore` は実行前 restore の観測結果、`state_snapshots` は trigger 実行後に export された snapshot です。
時刻を含む state など payload が実行時に変わる node では、`[[tests.expect.state_snapshots]]` から `value` を省略して node / version / format だけを検証できます。
同じ node への重複 restore entry や `snapshot_node_count` と payload 件数の不一致は、部分適用せず restore error として失敗します。
`state_snapshot_file` は schema version 付きの永続化 envelope を読むため、file restore 経路そのものを fixture で固定できます。
fixture の top-level `[[state_snapshots]]` は、人間が書きやすい restore shorthand として envelope なしの entry 配列を使います。

## mock IO

fixture runner は現時点で HTTP、ファイル読み込み、ファイル書き込みを mock できます。
mock は node id 単位で対応付けます。

```toml
[[mocks.http]]
node = "request"
status = 200
json = { ok = true, message = "mocked" }

[[mocks.file_read]]
node = "load_table"
contents = "name\tscore\namiya\t100\n"

[[mocks.file_write]]
node = "write_table"
```

失敗 branch の検証には `error` を使います。

```toml
[[mocks.http]]
node = "request"
error = "mock network error"

[[mocks.file_read]]
node = "load_table"
error = "mock read error"

[[mocks.file_write]]
node = "write_table"
error = "mock write error"
```

## recorded effects

mock された副作用は `recorded_effects[]` として report に記録されます。
`kind` は `http` / `file_read` / `file_write` のいずれかです。

主な field:

| kind | field |
| --- | --- |
| `http` | `node`, `method`, `url`, `status`, `request_body`, `response_body`, `error` |
| `file_read` | `node`, `path`, `bytes`, `contents`, `error` |
| `file_write` | `node`, `path`, `bytes`, `contents`, `error` |

外部 IO のテストでは、trace 文字列より recorded effects の構造化 assertion を優先します。

```toml
[[tests.expect.http_requests]]
node = "request"
method = "POST"
url = "https://example.invalid/webhook"
status = 200
request_body = "{\"message\":\"hello\"}"
response_body = "{\"ok\":true}"

[[tests.expect.file_reads]]
node = "load_table"
path = "input.tsv"
contents = "name\tscore\namiya\t100\n"

[[tests.expect.file_writes]]
node = "write_table"
path = "output.tsv"
contents = "name\tscore\namiya\t100\n"
```

失敗を期待する場合は `error` を指定します。

```toml
[[tests.expect.file_writes]]
node = "write_table"
path = "output.tsv"
error = "mock write error"
```

## 使い分け

- Flowgraph 言語機能、ノードの入出力、mock 可能な副作用は Flowgraph fixture で見る。
- GUI、Control API、WebSocket、ブラウザー上の操作は Playwright E2E で見る。
- 実サービス連携は最小限にし、通常の回帰確認では mock fixture を優先する。

現状 CI 化は optional。まずはローカルで `--flowgraph-test-root flowgraph.example` を回し、fixture と実装の差分を小さく保つ運用を標準とします。
