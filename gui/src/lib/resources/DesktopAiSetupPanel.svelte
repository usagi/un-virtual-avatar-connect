<script lang="ts">
	import { onMount, tick } from "svelte";
	import { eventsStore } from "../events.svelte";
	import { describeAiDecision } from "../aiDecision";
	import { api } from "../api";
	import { ControlApiError, type DesktopAiSetupStatus, type ResponsePolicy, type DesktopProfileEntry } from "../types";
	import { toastStore } from "../toasts.svelte";
	import { tabNavStore } from "../tabs.svelte";
	import { confSyncStore } from "../confSync.svelte";
	import RestartDialog from "../RestartDialog.svelte";
	let { onsaved }: { onsaved?: (profileId: string) => void } = $props();
	let savedPending = $state(false);
	let restartOpen = $state(false);
	$effect(() => { if (savedPending && confSyncStore.phase === "synced") savedPending = false; });

	let decisionsOpen = $state(false);
	const recentDecisions = $derived.by(() => {
		if (!decisionsOpen) return [];
		const rows = [];
		for (let i = eventsStore.recent.length - 1; i >= 0 && rows.length < 10; i--) {
			const {event, received_at, seq} = eventsStore.recent[i];
			if (event.kind !== "ai_activation_decision" && event.kind !== "ai_turn_decision") continue;
			if (status?.persona_id && event.persona_id !== status.persona_id) continue;
			rows.push({seq, time: new Date(received_at).toLocaleTimeString("ja-JP"), text: describeAiDecision(event)});
		}
		return rows;
	});
	let available = $state(false);
	let currentProfile = $state<DesktopProfileEntry | null>(null);
	let loading = $state(true);
	let editing = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let loadError = $state<string | null>(null);
	let status = $state<DesktopAiSetupStatus | null>(null);
	const defaultInstructions = "配信者と視聴者を支援するAI共演者として、状況を観察し、必要なときだけ簡潔に応答する。";
	let displayName = $state("AIパートナー");
	let model = $state("gpt-6-luna");
	let apiKey = $state("");
	const catalogs = {
		openai: { name: "OpenAI", models: ["gpt-6-luna","gpt-6.1-terra","gpt-6.2-sol","gpt-6.3-astra"] },
		gemini: { name: "Gemini", models: ["gemini-4-hydrogen","gemini-4-neon","gemini-4-carbon"] },
		anthropic: { name: "Claude", models: ["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5", "claude-fable-5-2"] },
		xai: { name: "Grok", models: ["grok-4.7","grok-4.3"] },
	};
	type Provider = keyof typeof catalogs;
	let provider = $state<Provider>("openai");
	const catalog = $derived(catalogs[provider]);
	function providerOf(id: string): Provider {
		if (id.trim().startsWith("claude-")) return "anthropic";
		return id.trim().startsWith("grok-") ? "xai" : id.trim().startsWith("gemini-") ? "gemini" : "openai";
	}
	let keySource = $state<"environment" | "file" | "inline" | "keep">("environment");
	let keyEnv = $state("VAC_OPENAI_API_KEY");
	let confirmed = $state(false);
	function defaultEnv(id: Provider) { return "VAC_" + id.toUpperCase() + "_API_KEY"; }
	const sameProvider = $derived(providerOf(status?.model ?? "") === provider);
	function switchProvider(next: Provider) {
		provider = next;
		model = catalogs[next].models[0];
		keySource = "environment";
		keyEnv = defaultEnv(next);
		apiKey = "";
		confirmed = false;
	}
	let instructions = $state(defaultInstructions);
	let observeUser = $state(true);
	let observeTwitchChat = $state(false);
	let observeChannelPoints = $state(false);
	let observeRuntime = $state(false);
	let extraTriggers = $state("");
	let concise = $state(false);
	let expressive = $state(false);
    let memoryChoice = $state("");
    let responsePolicy = $state<ResponsePolicy>("watch");
	let avatarActions = $state(false);
	let avatarLinkId = $state("ai_avatar");
	let avatarBaseKey = $state("un-motion/frame/ai-avatar");
	let avatarPublish = $state(false);
	let baseline = $state("");
	function draft(key = apiKey) { return JSON.stringify([displayName, model, provider, keySource, keyEnv, key, instructions, observeUser, observeTwitchChat, observeChannelPoints, observeRuntime, extraTriggers, responsePolicy, concise, memoryChoice, expressive, avatarActions, avatarLinkId, avatarBaseKey, avatarPublish]); }
	const dirty = $derived(editing && baseline !== "" && draft() !== baseline);
	let discardReview = $state<{action: "cancel" | "reload"; content: string; revision: string | undefined} | null>(null);
	let keepInputButton = $state<HTMLButtonElement>();
	$effect(() => { if (discardReview) void tick().then(() => keepInputButton?.focus()); });
	function canDiscard() {
		if (busy || loading || discardReview) return false;
		if (dirty) { error = "AI設定に未保存の入力があります。保存するか、キャンセルで破棄を確認してください。"; return false; }
		return true;
	}
	function requestDiscard(action: "cancel" | "reload") {
		if (busy || loading || discardReview) return;
		if (dirty) { discardReview = {action, content: draft(), revision: status?.revision}; return; }
		void finishDiscard(action);
	}
	async function finishDiscard(action: "cancel" | "reload") {
		if (action === "reload") { await load(); return; }
		if (status) { applyStatus(status); apiKey = ""; baseline = draft(); editing = false; }
	}
	async function confirmDiscard() {
		if (busy || loading || !discardReview) return;
		if (discardReview.content !== draft() || discardReview.revision !== status?.revision) {
			discardReview = null;
			error = "確認中に入力または保存設定が変わりました。もう一度操作してください。";
			return;
		}
		const action = discardReview.action;
		discardReview = null;
		await finishDiscard(action);
	}

	onMount(() => {
		void load();
		return tabNavStore.guardLeaving(canDiscard);
	});

	async function load() {
		if (busy) return;
		loading = true;
		error = null;
		loadError = null;
		try {
			const profiles = await api.desktopProfiles();
			available = profiles.managed_mode;
			currentProfile = profiles.current_profile_id
				? profiles.profiles.find(profile => profile.id === profiles.current_profile_id) ?? null
				: null;
			if (!available) return;
			status = await api.desktopAiSetup();
			applyStatus(status);
			apiKey = "";
			baseline = draft();
			editing = !status.configured || !status.enabled || status.credential_source === "missing";
		} catch (value) {
			loadError = message(value);
		} finally {
			loading = false;
		}
	}

	function applyStatus(next: DesktopAiSetupStatus) {
		displayName = next.display_name ?? next.persona_id ?? "AIパートナー";
		model = next.model ?? "gpt-6-luna";
		provider = providerOf(model);
		keyEnv = next.api_key_env ?? defaultEnv(provider);
		keySource = next.api_key_source ?? (next.credential_source === "missing" ? "environment" : "keep");
		confirmed = false;
		instructions = next.custom_instructions ?? defaultInstructions;
		observeUser = next.observe_triggers.includes("user") || next.observe_triggers.length === 0;
		observeTwitchChat = next.observe_triggers.includes("twitch.chat");
		observeChannelPoints = next.observe_triggers.includes("twitch.channel_point");
		observeRuntime = next.observe_triggers.includes("runtime.event");
		extraTriggers = next.observe_triggers
			.filter((channel) => !["user", "twitch.chat", "twitch.channel_point", "runtime.event"].includes(channel))
			.join(", ");
		concise = next.concise_turns ?? false;
		expressive = next.expressive_gestures ?? false;
		memoryChoice = "";
		responsePolicy = next.response_policy ?? (!next.configured && next.template_id === "streaming-companion" ? "conversation" : "watch");
		avatarActions = next.avatar_actions || next.template_id === "streaming-companion";
		avatarLinkId = next.avatar_link_id ?? "ai_avatar";
		avatarBaseKey = next.avatar_base_key ?? "un-motion/frame/ai-avatar";
		avatarPublish = next.avatar_publish;
	}

	function triggers(): string[] {
		const values = [
			observeUser ? "user" : null,
			observeTwitchChat ? "twitch.chat" : null,
			observeChannelPoints ? "twitch.channel_point" : null,
			observeRuntime ? "runtime.event" : null,
			...extraTriggers.split(/[,\s]+/),
		]
			.filter((value): value is string => Boolean(value?.trim()))
			.map((value) => value.trim());
		return [...new Set(values)];
	}

	async function saveAndRestart(restart = true) {
		if (busy || loading || loadError || !status || discardReview) return;
		const observeTriggers = triggers();
		if (!displayName.trim() || !model.trim() || !instructions.trim() || observeTriggers.length === 0) {
			error = "表示名、model、AIの役割、観測対象を指定してください";
			return;
		}
		if (avatarActions && (!avatarLinkId.trim() || !avatarBaseKey.trim())) {
			error = "AvatarLink IDとUNMF/Z base keyを指定してください";
			return;
		}
		if (providerOf(model) !== provider) {
			error = "モデルとAIサービスが一致しません";
			return;
		}
		if (keySource === "inline" && !confirmed) {
			error = "平文保存について確認してください";
			return;
		}
		const submittedDraft = draft();
		const submittedBaseline = draft("");
		const submittedApiKey = apiKey;
		busy = true;
		error = null;
		try {
			const response = await api.configureDesktopAi({
				expected_revision: status?.revision,
				persona_id: status?.persona_id ?? "companion",
				display_name: displayName.trim(),
				model: model.trim(),
				api_key: keySource === "inline" || keySource === "file" ? apiKey.trim() || undefined : undefined,
				api_key_env: keySource === "environment" ? keyEnv.trim() : undefined,
				api_key_source: keySource === "keep" ? undefined : keySource,
				confirm_inline: keySource === "inline" && confirmed,
				custom_instructions: instructions.trim(),
				observe_triggers: observeTriggers,
				response_policy: responsePolicy,
				...(responsePolicy !== "watch" && concise !== (status?.concise_turns ?? false) ? { concise_turns: concise } : {}),
				...(memoryChoice ? { memory_capacity: Number(memoryChoice) } : {}),
				...(expressive !== (status?.expressive_gestures ?? false) && avatarActions ? { expressive_gestures: expressive } : {}),
				avatar_actions: avatarActions,
				avatar_link_id: avatarActions ? avatarLinkId.trim() : undefined,
				avatar_base_key: avatarActions ? avatarBaseKey.trim() : undefined,
				avatar_publish: avatarActions && avatarPublish,
			});
			status = response.status;
			if (currentProfile) onsaved?.(currentProfile.id);
			const unchangedSinceSubmit = draft() === submittedDraft;
			if (apiKey === submittedApiKey) apiKey = "";
			confirmed = false;
			baseline = submittedBaseline;
			savedPending = true;
			confSyncStore.markSavedRequiringRestart();
			toastStore.success("AI設定を保存しました", unchangedSinceSubmit
				? "適用にはこのVACの再起動が必要です"
				: "送信後の入力は未保存のまま保持しています。再起動前に保存または破棄してください");
			if (restart && unchangedSinceSubmit) restartOpen = true;
			busy = false;
		} catch (value) {
			error = message(value);
			busy = false;
		}
	}

	function credentialLabel(source: string): string {
		switch (source) {
			case "environment":
				return "環境変数";
			case "profile_file":
				return "プロファイル内credential";
			case "conf":
				return "⚠ conf.toml に平文で保存中";
			default:
				return "未設定";
		}
	}

	function message(value: unknown): string {
		if (value instanceof ControlApiError) {
			const body = value.body as { detail?: string; error?: string } | null;
			return body?.detail ?? body?.error ?? `${value.status} ${value.statusText}`;
		}
		return value instanceof Error ? value.message : String(value);
	}
</script>

<svelte:window onbeforeunload={(event) => { if (dirty || busy) { event.preventDefault(); event.returnValue = ""; } }} />
<RestartDialog bind:open={restartOpen} currentOnly />

{#if available}
	<section class="vac-panel" aria-label="AIセットアップ">
		<header class="vac-panel-header flex flex-wrap items-center justify-between gap-3 px-4 py-3">
			<div>
				<h3 class="text-sm font-semibold">AIアシスタント</h3>
				<p class="mt-0.5 text-xs opacity-60">役割と観測対象を設定し、常駐AIを開始</p>
			</div>
			{#if status?.configured && !editing}
				<button type="button" class="rounded border border-surface-300-700 px-3 py-1.5 text-xs" onclick={() => (editing = true)}>
					設定を変更
				</button>
			{/if}
		</header>
		{#if !loading}
			<div class="px-4 py-3 text-sm" aria-label="AI基本設定の保存対象">
				<p>この欄の保存対象：起動中のプロファイル{#if currentProfile}「{currentProfile.label}」 · {currentProfile.id}{/if}</p>
				<p class="mt-1 text-xs opacity-70">下の画面設定でプロファイルを選び直しても、この欄の保存先は変わりません。</p>
				{#if currentProfile}<details class="mt-2"><summary class="cursor-pointer text-xs">保存先</summary><p class="mt-1 break-all text-xs">{currentProfile.conf_path}</p></details>{/if}
			</div>
		{/if}
		{#if savedPending}<div class="px-4 py-3"><p class="text-sm" role="status">保存済み。適用にはこのVACの再起動が必要です。</p><button type="button" class="text-sm underline" disabled={busy || dirty} onclick={() => restartOpen = true}>再起動の確認へ…</button></div>{/if}

		{#if discardReview}
			<div class="m-4 rounded border border-warning-500 p-3" role="region" aria-label="AI設定の入力を破棄する確認">
				<p>未保存のAI設定を破棄して、{discardReview.action === "reload" ? "保存内容を読み直す" : "編集を閉じる"}？</p>
				<div class="mt-3 flex flex-wrap gap-3">
					<button bind:this={keepInputButton} class="rounded border border-surface-300-700 px-3 py-2 text-sm focus-visible:outline-2 focus-visible:outline-offset-2" type="button" onclick={() => discardReview = null}>入力を残して戻る</button>
					<button class="rounded border border-warning-500 px-3 py-2 text-sm focus-visible:outline-2 focus-visible:outline-offset-2" type="button" disabled={busy || loading} onclick={() => void confirmDiscard()}>入力を破棄して続ける</button>
				</div>
			</div>
		{/if}
		{#if loading}
			<p class="px-4 py-5 text-sm opacity-60">AI設定を確認中…</p>
		{:else if loadError}
			<div class="px-4 py-4">
				<p role="alert" class="text-sm text-warning-500">AI設定を読み込めませんでした。保存内容を確認できるまで編集・保存はできません。</p>
				<p class="mt-2 text-sm">{loadError}</p>
				<button type="button" class="mt-3 text-sm underline" disabled={busy} onclick={() => requestDiscard("reload")}>もう一度読み込む</button>
			</div>
		{:else if !editing && status}
			<div class="grid gap-3 px-4 py-4 sm:grid-cols-2 lg:grid-cols-4">
				<div>
					<div class="text-xs opacity-55">状態</div>
					<div class="mt-1 text-sm font-medium">保存設定あり</div>
				</div>
				<div>
					<div class="text-xs opacity-55">モデル</div>
					<div class="mt-1 truncate text-sm font-medium">{status.model}</div>
				</div>
				<div>
					<div class="text-xs opacity-55">会話への参加</div>
					<div class="mt-1 text-sm font-medium">{status.response_policy === "active" ? "積極参加" : status.response_policy === "conversation" ? "会話重視" : "見守り重視"}</div>
				</div>
				<div>
					<div class="text-xs opacity-55">Credential</div>
					<div class="mt-1 text-sm font-medium">{credentialLabel(status.credential_source)}</div>
				</div>
			</div>
		{:else}
			<form
				class="grid gap-4 p-4"
				onsubmit={(event) => {
					event.preventDefault();
					void saveAndRestart();
				}}
			>
				<label class="grid gap-1 text-sm">
					<span class="font-medium">表示名</span>
					<input bind:value={displayName} class="rounded border border-surface-300-700 bg-surface-50-950 px-3 py-2" />
				</label>

				<label class="grid gap-1 text-sm">
					<span class="font-medium">AIの役割</span>
					<textarea bind:value={instructions} rows="4" class="rounded border border-surface-300-700 bg-surface-50-950 px-3 py-2"
					></textarea>
				</label>
				<label class="grid gap-1 text-sm">
					<span class="font-medium">会話への参加</span>
					<select class="select w-full" bind:value={responsePolicy}>
						<option value="watch">見守り重視（従来の判断）</option>
						<option value="conversation">会話重視（呼びかけ・質問を優先）</option>
						<option value="active">積極参加（感想にも反応）</option>
					</select>
					<span class="text-xs opacity-80">
						{responsePolicy === "watch" ? "実況中は静観を基本に、最後の発言から応答を判断します。" :
						 responsePolicy === "conversation" ? "質問の後に「ん？」などが続いても、元の質問への返答を優先します。" :
						 "質問への返答に加えて、うれしい場面や感想にも短く相槌を返しやすくします。"}
						自発的に話し始める頻度は変わりません。
					</span>
				</label>

				<div class="grid gap-4 md:grid-cols-2">
					<label class="grid content-start gap-1 text-sm">
						<span class="font-medium">会話のテンポ</span>
						<select class="select w-full" bind:value={concise} disabled={responsePolicy === "watch"}>
							<option value={false}>標準</option>
							<option value={true}>短め（配信向け）</option>
						</select>
						<span class="text-xs opacity-80">{responsePolicy === "watch" ? "会話重視・積極参加で使用できます。" : "短めでは相槌を一言にし、質問には結論から答えます。詳しい説明も頼めます。"}</span>
					</label>
					<label class="grid content-start gap-1 text-sm">
						<span class="font-medium">会話の履歴</span>
						<select class="select w-full" bind:value={memoryChoice}>
							<option value="">現在の設定を維持（{status?.memory_capacity ?? 4}件）</option>
							<option value="16">直近16件</option>
							<option value="32">直近32件</option>
							<option value="64">直近64件</option>
						</select>
						<span class="text-xs opacity-80">件数が多いほど以前の話を参照しやすくなり、API使用量が増える場合があります。別途設定した文字数・トークン上限も適用されます。</span>
					</label>
				</div>
                <div class="grid gap-4 md:grid-cols-2">
					<label class="grid gap-1 text-sm">
						AIサービス
						<select class="select w-full" value={provider} onchange={(e) => switchProvider(e.currentTarget.value as Provider)}>
							<option value="openai">OpenAI</option>
							<option value="gemini">Google Gemini</option>
							<option value="xai">xAI Grok</option>
							<option value="anthropic">Anthropic Claude</option>
						</select>
					</label>
					<label class="grid gap-1 text-sm">
						{#if provider !== "openai"}
							{catalog.name} モデル
							<select class="select w-full" bind:value={model}>
								{#each catalog.models as id}
									<option value={id}>{id}</option>
								{/each}
								{#if !catalog.models.includes(model)}<option value={model}>{model}</option>{/if}
							</select>
						{:else}
							OpenAI model
							<input bind:value={model} list="desktop-ai-models" class="input w-full" />
							<datalist id="desktop-ai-models">
								{#each catalog.models as id}<option value={id}></option>{/each}
							</datalist>
						{/if}
					</label>
					<label class="grid gap-1 text-sm">
						APIキーの取得方法
						<select class="select w-full" bind:value={keySource} onchange={() => { apiKey = ""; confirmed = false; }}>
							{#if sameProvider && !status?.api_key_source && status?.configured}<option value="keep">既存の取得順を維持</option>{/if}
							<option value="environment">環境変数（推奨）</option>
							<option value="file">専用ファイルに保存</option>
							<option value="inline">⚠ conf.toml に直接記述</option>
						</select>
					</label>
					{#if keySource === "environment"}
						<label class="grid gap-1 text-sm">環境変数名
							<input class="input w-full" bind:value={keyEnv} autocomplete="off" />
							<span class="text-xs">キーの値は入力不要です。環境変数を追加したらVACを起動し直してください。</span>
						</label>
					{:else if keySource !== "keep"}
						<label class="grid gap-1 text-sm">
							{catalog.name} API key
							<input type="password" bind:value={apiKey} autocomplete="new-password" class="input w-full" placeholder={sameProvider && ((keySource === "inline" && status?.has_inline_key) || (keySource === "file" && status?.credential_source === "profile_file")) ? "空欄で現在のキーを維持" : "APIキーを入力"} />
						</label>
					{/if}
				</div>
				{#if keySource === "inline" || status?.has_inline_key}
					<div role="alert" class="rounded border border-amber-500 p-3 text-sm">
						⚠ conf.toml に直接記述したAPIキーは平文で読めます。設定ファイルやバックアップの共有、画面配信で漏れると第三者の利用料が請求されるおそれがあります。環境変数を推奨します。
						{#if keySource === "inline"}
							<label class="mt-2 flex gap-2"><input type="checkbox" bind:checked={confirmed} />リスクを理解し、平文で保存します</label>
						{:else if keySource !== "keep"}
							<p>保存すると現在の設定から直接記述したキーを削除します。既存のバックアップには残る場合があります。</p>
						{/if}
					</div>
				{/if}
				{#if keySource === "file"}
					<p class="text-sm">プロファイル内の credentials/{provider}-api-key.txt に平文で保存します。フォルダーごとの共有に注意してください。</p>
				{/if}
				{#if !sameProvider}
					<p class="text-sm">この共演者の通常の会話や添付画像は、適用後に選択したサービスへ送信されます。条件別のモデルと要約の指定は維持します。</p>
				{/if}

				<fieldset class="grid gap-2">
					<legend class="text-sm font-medium">観測するもの</legend>
					<div class="flex flex-wrap gap-x-5 gap-y-2 text-sm">
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={observeUser} />手動入力・音声</label>
						<label class="flex items-center gap-2"
							><input type="checkbox" bind:checked={observeTwitchChat} />Twitchコメント</label
						>
						<label class="flex items-center gap-2"
							><input type="checkbox" bind:checked={observeChannelPoints} />チャンネルポイント</label
						>
						<label class="flex items-center gap-2"><input type="checkbox" bind:checked={observeRuntime} />配信イベント</label>
					</div>
				</fieldset>

				<label class="flex items-start gap-2 text-sm">
					<input type="checkbox" bind:checked={avatarActions} class="mt-1" />
					<span
						><span class="font-medium">アバターへ身体反応を送る</span><span class="block text-xs opacity-55"
							>初期状態はUNMF/Z dry-run。接続確認後に実出力へ切替</span
						></span
					>
				</label>
				{#if avatarActions}
					<label class="grid gap-1 border-l-2 border-primary-500/50 pl-4 text-sm">
						<span class="font-medium">会話中のしぐさ</span>
						<select class="select w-full" bind:value={expressive}>
							<option value={false}>標準</option>
							<option value={true}>豊か（うなずき・表情）</option>
						</select>
						<span class="text-xs opacity-80">「豊か」では返事にうなずきや笑顔を添えやすくします。話す頻度や静観の設定は変わりません。</span>
					</label>
					<div class="grid gap-3 border-l-2 border-primary-500/50 pl-4 md:grid-cols-2">
						<label class="grid gap-1 text-sm">
							<span class="font-medium">AvatarLink ID</span>
							<input bind:value={avatarLinkId} class="rounded border border-surface-300-700 bg-surface-50-950 px-3 py-2" />
						</label>
						<label class="grid gap-1 text-sm">
							<span class="font-medium">UNMF/Z base key</span>
							<input bind:value={avatarBaseKey} class="rounded border border-surface-300-700 bg-surface-50-950 px-3 py-2" />
						</label>
						<label class="flex items-center gap-2 text-sm md:col-span-2">
							<input type="checkbox" bind:checked={avatarPublish} />接続先へ実際に出力する
						</label>
					</div>
				{/if}

				<details>
					<summary class="cursor-pointer text-xs opacity-65">高度な観測channel</summary>
					<input
						bind:value={extraTriggers}
						placeholder="game.event, custom.channel"
						class="mt-2 w-full rounded border border-surface-300-700 bg-surface-50-950 px-3 py-2 text-sm"
					/>
				</details>

				{#if error}<p class="rounded border border-error-500/40 bg-error-500/10 px-3 py-2 text-sm text-error-600-400">
						{error}
					</p>{/if}
				<div class="flex flex-wrap gap-2">
					<button type="button" disabled={busy} class="rounded border border-surface-300-700 px-4 py-2 text-sm" onclick={() => void saveAndRestart(false)}>保存のみ</button>
					<button
						type="submit"
						disabled={busy}
						class="rounded bg-primary-500 px-4 py-2 text-sm font-semibold text-white disabled:opacity-50"
					>
						{busy ? "保存中…" : "保存して適用へ…"}
					</button>
					{#if status?.configured}
						<button
							type="button"
							disabled={busy}
							class="rounded border border-surface-300-700 px-4 py-2 text-sm"
							onclick={() => requestDiscard("cancel")}>キャンセル</button
						>
					{/if}
				</div>
				<button type="button" class="text-xs underline" disabled={busy} onclick={() => requestDiscard("reload")}>保存内容を読み直す</button>
			</form>
		{/if}
		{#if status?.configured && !editing}
			<details class="border-t border-surface-300-700 p-4 text-sm" bind:open={decisionsOpen}>
				<summary class="cursor-pointer font-medium">最近の応答と見送り理由</summary>
				<p class="my-2 text-xs opacity-70">同じ番号で入力から応答までを追えます。時刻は受信時刻です。</p>
				{#each recentDecisions as row (row.seq)}
					<div class="flex gap-3 py-1"><time class="tabular-nums opacity-70">{row.time}</time><span class="break-words min-w-0">{row.text}</span></div>
				{:else}
					<p>直近のイベントに応答記録がありません。</p>
				{/each}
			</details>
		{/if}
	</section>
{:else}
	<section class="vac-panel p-4 text-sm">
		<h3 class="font-semibold">AIの導入・基本設定</h3>
		{#if loading}
			<p class="mt-2 opacity-65">設定形式を確認中…</p>
		{:else if loadError}
			<p role="alert" class="mt-2 text-warning-500">設定形式を確認できません: {loadError}</p>
			<button type="button" class="mt-3 underline" disabled={busy} onclick={() => requestDiscard("reload")}>もう一度読み込む</button>
		{:else}
			<p class="mt-2 opacity-65">外部設定ファイルで起動しています。AIの編集は「AI詳細設定」から行えます。</p>
		{/if}
	</section>
{/if}
