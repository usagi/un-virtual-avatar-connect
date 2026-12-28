<script lang="ts">
	// WebSocket 接続状態の小さなバッジ。
	// eventsStore は runes ベースなのでここで import するだけで自動追従する。
	import { eventsStore } from "./events.svelte";

	let { onReview }: { onReview: () => void } = $props();

	const classByState: Record<string, string> = {
		idle: "preset-tonal",
		connecting: "preset-tonal-warning",
		open: "preset-filled-success-500",
		closed: "preset-filled-error-500",
		error: "preset-filled-error-500",
	};

	const labelByState: Record<string, string> = {
		idle: "待機中",
		connecting: "接続中…",
		open: "稼働中",
		closed: "接続に問題があります",
		error: "接続に問題があります",
	};
</script>

<div class="flex items-center gap-2 text-xs">
	<button type="button" title="VAC本体との接続を確認" aria-controls="vac-connection-details" onclick={onReview} class="badge {classByState[eventsStore.connection]}">
		{import.meta.env.VITE_UN_DESIGN_PREVIEW === "1" ? "比較用・稼働通知なし" : labelByState[eventsStore.connection]}
	</button>
</div>
