<script lang="ts">
	import { state, openPanel, send } from "./controller.svelte";
	import Icon from "./Icon.svelte";
</script>

<div class="game-entry">
	<Icon name="game" size={24} />
	<div>
		<strong>配信するゲーム</strong>　<span class:fail={state.level === "error"}>{state.heading}</span>
		<small>{state.detail || "OBS の映像、Twitch のタイトルとカテゴリーをまとめて準備します。"}</small>
	</div>
	{#if !state.live}
		<button disabled={state.busy} onclick={() => send({ kind: state.armed ? "stop" : "start" })}
			>{state.armed ? "準備を終了" : "準備を開始"}</button
		>
	{/if}
	<button onclick={openPanel}>配信準備を開く <Icon name="arrow" /></button>
</div>

<style>
	.game-entry {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 14px;
		padding: 14px 16px;
		border: 1px solid #9386a966;
		border-radius: 14px;
		background: #a481c00c;
	}
	.game-entry div {
		flex: 1;
		min-width: 200px;
	}
	.game-entry small {
		display: block;
		opacity: 0.8;
		overflow-wrap: anywhere;
	}
	.game-entry button {
		display: flex;
		align-items: center;
		cursor: pointer;
		border: 1px solid #af93b9;
		border-radius: 8px;
		padding: 8px 12px;
	}
	.game-entry button:last-child {
		color: #23192c;
		background: #eca1cc;
	}
	.fail {
		color: #f18978;
	}
</style>
