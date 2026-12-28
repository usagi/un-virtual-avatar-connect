<script lang="ts">
	import { api } from "./api";
	import { flowgraphStore } from "./flowgraphStore.svelte";
	import { tabNavStore } from "./tabs.svelte";
	import type { FlowgraphTreeResponse } from "./types";
	let { query, refreshKey = 0, noMenus = false }: { query: string; refreshKey?: number; noMenus?: boolean } = $props();
	let tree = $state<FlowgraphTreeResponse | null>(null);
	let loading = $state(false), opening = $state(false), error = $state("");
	const active = $derived(!!query.trim());
	const normalize = (s: string) => s.normalize("NFKC").toLocaleLowerCase();
	const matches = $derived(tree?.files.filter(f => normalize(`${f.fq} ${f.title ?? ""} ${f.path}`).includes(normalize(query.trim()))) ?? []);
	$effect(() => {
		if (!active) return;
		void refreshKey;
		let cancelled = false;
		loading = true; tree = null; error = "";
		api.flowgraphTree().then(value => { if (!cancelled) tree = value; })
			.catch(e => { if (!cancelled) error = `Flowgraph一覧を取得できません: ${String(e)}`; })
			.finally(() => { if (!cancelled) loading = false; });
		return () => { cancelled = true; };
	});
	async function open(fq: string) {
		if (opening || !tree) return;
		if (!tabNavStore.canLeaveCurrent() || flowgraphStore.mutating) { error = "現在の操作を完了してから開いてください。"; return; }
		const root = tree.root_dir;
		if (!tabNavStore.setActive("flowgraph")) return;
		tabNavStore.openFeature("flowgraph", "flowgraph-studio");
		opening = true; error = "";
		try { if (!await flowgraphStore.openFile(fq, root)) error = "ファイルを開けませんでした。Studioの案内を確認してください。"; }
		finally { opening = false; }
	}
</script>

{#if active}
	<section aria-label="Flowgraphの検索結果" class="mt-3 min-w-0 border-t border-surface-300-700 pt-2">
		<h3 class="text-xs font-semibold">Flowgraphファイル{tree ? ` · ${matches.length}件` : ""}</h3>
		<p class="my-1 text-xs opacity-65">現在の構成から検索・選択するとStudioで開きます。</p>
		{#if loading}<p role="status" class="text-xs">一覧を取得中…</p>{/if}
		{#if error}<p role="status" class="break-words text-xs">{error}</p>{/if}
		{#if noMenus && tree && !loading && !error && !matches.length}
			<p class="text-xs" role="status">一致するメニューやファイルはありません。</p>
		{/if}
		{#each matches as file (file.fq)}
			<button type="button" class="my-1 block w-full rounded border border-surface-300-700 p-2 text-left text-xs hover:bg-surface-50-950" disabled={opening} onclick={() => open(file.fq)}>
				<strong class="block break-words">{file.title || file.fq.split("/").at(-1)}</strong>
				<span class="block break-all opacity-70">{file.fq}</span>
				{#if file.parse_error}<span class="block">読込エラーあり・編集して確認</span>{/if}
			</button>
		{/each}
		{#if tree && !matches.length}<p class="text-xs opacity-65">一致するファイルはありません。</p>{/if}
	</section>
{/if}
