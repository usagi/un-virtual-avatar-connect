<script lang="ts">
	import { api } from "../api";
	import { tabNavStore } from "../tabs.svelte";
	import TwitchTrialDialog from "../flowgraph/TwitchTrialDialog.svelte";
	import type { FlowgraphDiagnosticsResponse } from "../types";
	let diagnostics = $state<FlowgraphDiagnosticsResponse | null>(null);
	let loading = $state(false), error = $state(""), selected = $state(""), open = $state(false);
	let target = $state<{ fq: string; root: string; digest: string; properties: Record<string, unknown> } | undefined>();
	const nodes = $derived(Object.entries(diagnostics?.node_meta ?? {}).filter(([, n]) => n.feature === "flowgraph.ingress.twitch_eventsub").map(([id]) => id).sort());
	$effect(() => tabNavStore.guardLeaving(() => !open && !loading));
	async function refresh() {
		if (loading || open) return;
		loading = true; error = ""; diagnostics = null; selected = ""; target = undefined;
		try { diagnostics = await api.flowgraphDiagnostics(); }
		catch (e) { error = `入力一覧を取得できません: ${String(e)}`; }
		finally { loading = false; }
	}
	async function prepare() {
		if (loading || open || !selected || !diagnostics) return;
		loading = true; error = "";
		const id = selected, root = diagnostics.root_dir;
		const separator = id.lastIndexOf("::"), fq = id.slice(0, separator), nodeId = id.slice(separator + 2);
		try {
			const digest = diagnostics.source_digests?.[fq];
			if (separator < 0 || !digest) throw Error("この入力の定義元を確認できません。Studioで入力ノードを確認してください。");
			const file = await api.flowgraphFile(fq);
			const node = file.parsed?.nodes.find(n => n.id === nodeId && n.feature === "flowgraph.ingress.twitch_eventsub");
			const tree = await api.flowgraphTree();
			if (file.root_dir !== root || tree.root_dir !== root || tree.files.find(f => f.fq === fq)?.source_digest !== digest || !node)
				throw Error("保存内容と実行内容が一致しません。保存・適用後に入力一覧を更新してください。");
			target = { fq, root, digest, properties: node.properties }; open = true;
		} catch (e) { error = String(e); }
		finally { loading = false; }
	}
</script>

<section class="rounded-xl border border-surface-300-700 p-4" aria-label="Twitchイベントの動作確認">
	<h3 class="font-semibold">Twitchイベントを待たずに演出を試す</h3>
	<p class="my-2 text-sm">Raid・フォロー・チャネポ交換の入力から、自分の演出を確認できます。音声・投稿なども実際に動きます。実行前に対象と内容を確認します。</p>
	<button type="button" class="rounded border px-3 py-2 text-sm" disabled={loading || open} onclick={refresh}>{loading ? "確認中…" : diagnostics ? "入力一覧を更新" : "Twitch入力を確認"}</button>
	{#if diagnostics}
		{#if nodes.length}
			<label class="my-3 block text-sm">試すTwitch入力
				<select class="input mt-1 w-full" bind:value={selected} disabled={loading || open}>
					<option value="">入力先を選んでください</option>
					{#each nodes as id}<option value={id}>{id}</option>{/each}
				</select>
			</label>
			<button type="button" class="rounded border px-3 py-2 text-sm" disabled={!selected || loading || open} onclick={prepare}>試験内容を設定…</button>
		{:else}
			<p class="mt-2 text-sm" role="status">読み込まれた構成にTwitchイベント入力はありません。</p>
			<div class="mt-2 flex flex-wrap gap-2">
				<button type="button" class="rounded border px-2 py-1 text-xs" onclick={() => tabNavStore.openFeature("flowgraph", "feature-library")}>通知テンプレートを見る</button>
				<button type="button" class="rounded border px-2 py-1 text-xs" onclick={() => tabNavStore.openFeature("flowgraph", "flowgraph-studio")}>Studioで入力を確認</button>
			</div>
		{/if}
	{/if}
	{#if error}<p role="status" class="mt-2 break-words text-sm">{error}</p>{/if}
	{#if target}<TwitchTrialDialog bind:open fqNodeId={selected} savedTarget={target} />{/if}
</section>
