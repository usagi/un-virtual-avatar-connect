# Tutorial: stream-control

配信中の操作を Flowgraph から扱うサンプル集。command set、Twitch Helix action、OBS scene control を入口として確認する。

> ソース: [`flowgraph.example/command-sets/main.flowgraph.toml`](https://github.com/usagi/un-virtual-avatar-connect/blob/main/flowgraph.example/command-sets/main.flowgraph.toml) + [`flowgraph.example/twitch-stream-tools/main.flowgraph.toml`](https://github.com/usagi/un-virtual-avatar-connect/blob/main/flowgraph.example/twitch-stream-tools/main.flowgraph.toml) + [`flowgraph.example/vmc-obs-scene-control/main.flowgraph.toml`](https://github.com/usagi/un-virtual-avatar-connect/blob/main/flowgraph.example/vmc-obs-scene-control/main.flowgraph.toml)

## ねらい

- `flowgraph.command.set` で scene / pose / subtitle などの複合 cue をまとめて発火する
- Twitch stream marker / clip / chat settings update などの Helix action node を確認する
- VMC expression trigger から OBS scene を切り替える標準形を読む

## command set

`command-sets` は `/command` へ `morning` / `gaming` / `ending` を POST すると、対応する `ChannelDatum` 群をまとめて push する例。

```powershell
Invoke-RestMethod -Method Post -Uri http://127.0.0.1:46000/command -Body "gaming"
```

`channel_contents` には `obs_scene` / `vmc_pose` など任意の channel を置けます。OBS や motion へ実接続する場合は、後段で `channel_subscribe` し、OBS / UNMF / VMC node へ配線します。

## Twitch stream tools

`twitch-stream-tools` は `flowgraph.twitch.stream_marker_create` / `clip_create` / `chat_settings_update` のロード確認用サンプル。

実運用では literal の `access_token` / `client_id` / `broadcaster_id` / `moderator_id` を直接共有しないこと。`flowgraph.twitch.get_token` や `flowgraph.twitch.user_id_by_login` で解決する構成へ置き換えるのが安全。

## OBS scene control

`vmc-obs-scene-control` は VMC の `Joy > 0.7` を検出したとき、OBS WebSocket の `SetCurrentProgramScene` を呼ぶ例。

1. OBS Studio で WebSocket Server を有効化
2. `obs_url` / `obs_password` / `scene_name` literal を環境に合わせる
3. VMC sender から `properties.bind` の UDP port へ送る

この例は gesture / expression から配信画面を動かすための最小形。UNMF/Z を標準入口にする場合は [motion-unmfz](./motion-unmfz.md) の `flowgraph.ingress.unmfz` から `flowgraph.unmf.extract_blendshape` へ接続する。

## 関連ノード

[`flowgraph.command.set`](../node-catalog.md#flowgraphcommandset) / [`flowgraph.twitch.stream_marker_create`](../node-catalog.md#flowgraphtwitchstream_marker_create) / [`flowgraph.obs.set_current_program_scene`](../node-catalog.md#flowgraphobsset_current_program_scene) / [`flowgraph.vmc.extract_blendshape`](../node-catalog.md#flowgraphvmcextract_blendshape)

## アプリの起動・終了をまとめて行う

OBS や U.N. Avatar などを配信に合わせて開く・閉じるには、配線ではなく **支度** を使います（[取扱説明書](../../manual.ja.md)）。前の版で作ったモードは、支度の一覧に並びます。

`conf.toml` で直接決める時の書き方は [conf.toml リファレンス](../conf-reference.md) にあります。
