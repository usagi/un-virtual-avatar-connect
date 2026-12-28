<script lang="ts">
	import { connectionSetup, paths, type Step } from "./resources/connectionSetup.svelte";
	import { tabNavStore } from "./tabs.svelte";
	let { target }: { target: string } = $props();
	let dialog: HTMLDialogElement;
	const selected = $derived(paths.find(path => path.id === connectionSetup.selected) ?? paths[0]);

	function open(step: Step) {
		dialog.close();
		tabNavStore.openFeature(step.tab, step.target);
	}
</script>

<button type="button" class="setup-launch" aria-haspopup="dialog" onclick={() => dialog.showModal()}>
	目的別ガイド
</button>
<dialog bind:this={dialog} aria-labelledby="setup-title">
	<div class="guide">
		<div class="heading">
			<h2 id="setup-title">何をしたいですか？</h2>
			<button type="button" onclick={() => dialog.close()}>閉じる</button>
		</div>
		<p>操作対象 · {target}</p>
		<div class="choices">
			{#each paths as goal}
				<button type="button" aria-pressed={selected.id === goal.id} onclick={() => connectionSetup.selected = goal.id}>{goal.title}</button>
			{/each}
		</div>
		<ol aria-live="polite">
			{#each selected.steps as step, index}
				<li>
					<span>{index + 1}</span>
					<div><strong>{step.title}</strong><p>{step.description}</p></div>
					<button type="button" aria-label={step.action} onclick={() => open(step)}>開く →</button>
				</li>
			{/each}
		</ol>
		<p>「開く」で該当画面に移動します。次の手順は「目的別ガイド」から。</p>
	</div>
</dialog>

<style>
	.setup-launch { white-space: nowrap; border: 1px solid var(--accent, #d183af); border-radius: 6px; padding: .35rem .7rem; font-size: .85rem; }
	dialog { margin: auto; padding: 0; width: min(760px, 94vw); max-height: 90vh; overflow: auto; border: 1px solid var(--border, #8888); border-radius: 16px; background: var(--panel, Canvas); color: var(--text, CanvasText); box-shadow: 0 16px 70px #080d203d; }
	dialog::backdrop { background: #10132c66; }
	.guide { padding: clamp(14px, 3vw, 26px); text-align: left; white-space: normal; font-size: 14px; line-height: 1.5; overflow-wrap: anywhere; }
	.heading, li { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
	h2 { margin: 0; font-size: 21px; font-weight: 700; }
	p { margin: 4px 0 0; opacity: .82; }
	.choices { display: grid; grid-template-columns: repeat(auto-fit,minmax(min(220px,100%),1fr)); gap: 8px; margin: 12px 0; }
	.guide button { padding: 7px 12px; border-radius: 8px; border: 1px solid var(--border, #8888); font-size: 14px; white-space: normal; cursor: pointer; color: inherit; }
	.guide button:hover, .guide [aria-pressed=true] { background: var(--accent-soft, #d183af35); border-color: var(--accent, #d183af); }
	.guide [aria-pressed=true] { font-weight: bold; box-shadow: inset 4px 0 var(--accent, #d183af); }
	ol { margin: 0 0 14px; padding: 0; }
	li { border-bottom: 1px solid var(--border, #8888); padding: 8px 0; }
	li div { flex: 1; }
	li span { width: 26px; line-height: 26px; text-align: center; border-radius: 50%; background: var(--accent-soft, #d183af35); font-weight: bold; }
</style>
