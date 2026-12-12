<script lang="ts">
	import { api } from "../api";
	import { flowgraphStore } from "../flowgraphStore.svelte";
	import type { TriggerNodeResponse } from "../types";
	import { ControlApiError } from "../types";
	import { trialEvents, trialInputs, type TwitchTrial } from "./twitchTrial";
	let { open = $bindable(false), fqNodeId, savedTarget }: { open: boolean; fqNodeId: string; savedTarget?: { fq: string; root: string; digest: string; properties: Record<string, unknown> } } = $props();
	const targetFq = $derived(savedTarget?.fq ?? flowgraphStore.currentFq);
	const targetRoot = $derived(savedTarget?.root ?? flowgraphStore.currentFile?.root_dir);
	const dirty = $derived(!!targetFq && flowgraphStore.hasDraftForFile(targetFq, targetRoot));
	let draft = $state<TwitchTrial>({
		event: "channel.raid",
		actor: "",
		name: "テストゲスト",
		broadcaster: "",
		viewers: 10,
		rewardId: "",
		rewardTitle: "",
		cost: 100,
		text: "",
		actorId: "",
		broadcasterId: "",
	});
	let acknowledged = $state(false),
		sending = $state(false),
		error = $state("");
	let result = $state<{ label: string; at: string; response: TriggerNodeResponse } | null>(null);
	$effect(() => {
		if (!open) return;
		const node = flowgraphStore.draftNodes?.find((n) => `${flowgraphStore.currentFq}::${n.id}` === fqNodeId);
		draft.broadcaster = String((savedTarget?.properties ?? node?.properties)?.broadcaster_login ?? "");
		draft.rewardId = String((savedTarget?.properties ?? node?.properties)?.channel_points_reward_id ?? "");
		acknowledged = false;
		result = null;
		error = "";
	});
	async function send() {
		if (sending || !acknowledged || dirty || flowgraphStore.mutating) return;
		const fq = targetFq,
			root = targetRoot;
		const digest = savedTarget?.digest ?? flowgraphStore.tree?.files.find((f) => f.fq === fq)?.source_digest;
		const target = fqNodeId;
		sending = true;
		error = "";
		result = null;
		let attempted = false;
		try {
			if (!root || !digest || !fq || !target.startsWith(`${fq}::`)) throw Error("対象の保存・適用状態を確認してください。");
			const inputs = trialInputs(draft, target, crypto.randomUUID(), new Date().toISOString());
			const label = `${trialEvents.find((e) => e.value === draft.event)?.label} · ${draft.name} (${draft.actor})${draft.event === "channel.raid" ? ` · ${draft.viewers}人` : draft.event.endsWith("redemption.add") ? ` · ${draft.rewardTitle}` : ""}`;
			const diagnostics = await api.flowgraphDiagnostics();
			if (
				targetFq !== fq ||
				targetRoot !== root ||
				dirty ||
				flowgraphStore.mutating ||
				diagnostics.root_dir !== root ||
				diagnostics.source_digests?.[fq] !== digest
			)
				throw Error("保存内容と実行内容が一致しません。保存・適用後に試してください。");
			attempted = true;
			const response = await api.triggerFlowgraphNode(target, {
				inputs,
				exec_port: "__trigger__",
				expected_root: root,
				expected_source_digest: digest,
				observe: [[target, "exec_out"]],
				wait_ms: 30000,
			});
			result = { label, at: new Date().toLocaleTimeString(), response };
		} catch (e) {
			error = `${e instanceof Error ? e.message : e}${attempted && !(e instanceof ControlApiError) ? "。受付済みの可能性があります。出力を確認してから再実行してください。" : ""}`;
		} finally {
			sending = false;
			acknowledged = false;
		}
	}
	function showDialog(el: HTMLDialogElement) {
		el.showModal();
		return { destroy: () => el.close() };
	}
</script>

{#if open}
	<dialog
		use:showDialog
		class="nodrag nopan fixed inset-0 m-auto max-h-[90dvh] w-[min(42rem,94vw)] overflow-y-auto rounded-xl border border-surface-300-700 bg-surface-50-950 p-5 text-surface-950-50 shadow-xl"
		aria-labelledby="twitch-trial-title"
		oncancel={(e) => {
			e.preventDefault();
			if (!sending) open = false;
		}}
	>
		<h2 id="twitch-trial-title" class="text-lg font-semibold">Twitchイベントを試す</h2>
		<p class="my-2 break-all text-xs">入力先: {fqNodeId}</p>
		<p class="my-2 text-sm">
			保存・適用済みの構成に試験イベントを1回送ります。Twitchで本物のRaidや交換を発生させる操作ではありません。接続・認可・購読の確認は別途必要です。
		</p>
		<div class="my-3 rounded border border-warning-500 bg-warning-500/10 p-3 text-sm">
			この構成につながる音声・画面演出・アバター操作・チャット投稿は実際に実行されます。API利用料やファイル変更が発生する場合もあります。カウンターや待機時間などの実行状態も変わります。
		</div>
		<fieldset disabled={sending} class="grid grid-cols-1 gap-3 sm:grid-cols-2">
			<label
				>イベント<select class="input w-full" bind:value={draft.event}
					>{#each trialEvents as event}<option value={event.value}>{event.label}</option>{/each}</select
				></label
			>
			<label>配信者のログイン名<input class="input w-full" bind:value={draft.broadcaster} placeholder="通知を受ける配信者" /></label>
			<label
				>{draft.event === "channel.raid" ? "Raid元" : "実行者"}のログイン名<input
					class="input w-full"
					bind:value={draft.actor}
				/></label
			>
			<label>実行者の表示名<input class="input w-full" bind:value={draft.name} /></label>
			{#if draft.event === "channel.raid"}<label
					>Raid人数<input class="input w-full" type="number" min="1" step="1" bind:value={draft.viewers} /></label
				>{/if}
			{#if draft.event.endsWith("redemption.add")}
				<label>報酬ID<input class="input w-full" bind:value={draft.rewardId} /></label>
				<label>報酬名<input class="input w-full" bind:value={draft.rewardTitle} /></label>
				<label>ポイント数<input class="input w-full" type="number" min="0" step="1" bind:value={draft.cost} /></label>
				<label>交換時の入力文<input class="input w-full" bind:value={draft.text} /></label>
			{/if}
			<details class="sm:col-span-2">
				<summary>ユーザーIDを使う構成の場合</summary>
				<p class="text-xs">IDを条件判定やAPI呼び出しに使う場合は実際のIDを入力してください。空欄のIDは自動取得しません。</p>
				<label>実行者のID<input class="input w-full" bind:value={draft.actorId} /></label>
				<label>配信者のID<input class="input w-full" bind:value={draft.broadcasterId} /></label>
			</details>
		</fieldset>
		{#if dirty}<p class="my-3" role="status">未保存の変更があります。保存・適用してから試してください。</p>{/if}
		<label class="my-4 flex items-start gap-2"
			><input type="checkbox" bind:checked={acknowledged} disabled={sending} />上記の入力先で、音声・投稿なども実際に実行する</label
		>
		{#if error}<p role="alert" class="my-3 break-words text-error-700-300">{error}</p>{/if}
		{#if result}
			<section aria-label="今回の試験結果" class="my-4 rounded border border-surface-300-700 p-3" aria-live="polite">
				<h3 class="font-semibold">今回の試験結果 · {result.at} · {result.label}</h3>
				<p class="my-2 break-all text-xs">実行した入力先: {result.response.node_id}</p>
				{#if result.response.receipt?.phase === "finished"}<p>今回の同期処理が終了しました。</p>
				{:else if result.response.receipt?.phase === "failed"}<p>今回の処理でエラーが発生しました。</p>
				{:else}<p>入力受付済み。30秒以内には終了を確認できませんでした。処理は取り消されていません。</p>{/if}
				<p class="my-2 text-xs">
					以下はこの入力だけの記録です。遅延ノードの後続や非同期処理、実画面・音声・投稿の到達を保証しません。実際の出力も確認してください。
				</p>
				<ol class="space-y-2 text-xs">
					{#each result.response.receipt?.steps ?? [] as step}
						<li class="break-all">
							<code>{step.node}</code> — {step.status === "failed"
								? "エラー（診断・ログを確認）"
								: step.status === "suppressed"
									? "現在の動作モードにより抑止"
									: step.outputs.length
										? `実行出力: ${step.outputs.join(", ")}`
										: "処理終了・実行出力なし（後続へ進まない場合があります）"}
						</li>
					{/each}
				</ol>
				{#if result.response.receipt?.truncated}<p>記録は先頭256件までです。</p>{/if}
			</section>
		{/if}
		<footer class="mt-4 flex justify-end gap-3">
			<button class="btn preset-outlined" disabled={sending} onclick={() => (open = false)}>閉じる</button>
			<button
				class="btn preset-filled-primary-500"
				disabled={sending || !acknowledged || dirty || flowgraphStore.mutating}
				onclick={() => void send()}>{sending ? "結果を確認中（最大30秒）…" : "この入力で演出を実行"}</button
			>
		</footer>
	</dialog>
{/if}
