<script lang="ts">
	import { onMount } from "svelte";
	import { api } from "../api";
	import { tabNavStore } from "../tabs.svelte";
	import { connectionSetup, paths } from "./connectionSetup.svelte";
	const path = $derived(paths.find(item => item.id === connectionSetup.selected)!);
	let scope = $state("操作対象を確認中…");
	onMount(() => {
		void api.desktopProfiles().then(info => {
			const label = info.profiles.find(item => item.id === info.current_profile_id)?.label;
			scope = info.current_conf_path ? `${label ?? "設定ファイル"} · ${info.current_conf_path}` : "操作対象を確認できません。接続認証を確認してください。";
		}).catch(() => scope = "操作対象を確認できません。接続認証を確認してください。");
	});
</script>

<section class="vac-panel p-4" aria-label="接続の準備">
	<h3 class="font-semibold">何を使いたいですか？</h3>
	<p class="mt-2 break-all text-xs opacity-65">操作対象: {scope}</p>
	<p class="my-3 text-xs opacity-65">必要な用途だけ選べます。この案内を開くだけでは設定の変更・認証・送信は行いません。</p>
	<div class="flex flex-wrap gap-2" role="group" aria-label="接続する用途">
		{#each paths as item}<button class="rounded border px-3 py-2 text-sm" class:border-primary-500={connectionSetup.selected === item.id} aria-pressed={connectionSetup.selected === item.id} onclick={() => connectionSetup.selected = item.id}>{item.title}</button>{/each}
	</div>
	<p class="my-3 text-sm">{path.description}</p>
	<ol class="grid gap-3 md:grid-cols-2">
		{#each path.steps as step, index}<li class="rounded border border-surface-300-700 p-3">
			<h4 class="text-sm font-semibold">{index + 1}. {step.title}</h4>
			<p class="my-2 text-xs opacity-75">{step.description}</p>
			<button class="rounded border px-3 py-2 text-xs" onclick={() => tabNavStore.openFeature(step.tab, step.target)}>{step.action}</button>
		</li>{/each}
	</ol>
	<p class="mt-3 text-xs opacity-65">案内の順番は接続完了の判定ではありません。資格情報や外部ファイルを複数プロファイルで共有している場合、その変更も共有されます。</p>
	<button class="mt-2 text-xs underline" onclick={() => tabNavStore.openFeature("settings", "profiles")}>プロファイルを作成・設定内容を編集</button>
</section>
