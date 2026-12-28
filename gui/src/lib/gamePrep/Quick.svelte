<script lang="ts">
	import { tick } from "svelte";
	import Icon from "./Icon.svelte";
	import { state as v, send, openPanel, panel, closePanel, native } from "./controller.svelte";
	import { running, next, label, game, series, type Catalog, type Game, type Series } from "./model";
	import "./quick.css";
	const notice = panel === "prep-notice";
	let creating = $state(false);
	let section = $state<"list" | "edit" | "new" | "settings">("list");
	let search = $state(""),
		index = $state(0),
		hover = $state(false);
	let chosen = $state<Game>(game("雑談")),
		draft = $state<Series>(series("通常", "")),
		conf = $state<Catalog>();
	let searchBox = $state<HTMLInputElement>(),
		titleBox = $state<HTMLInputElement>();
	let waiting = $state(false),
		submitted = $state(false);
	const clone = <T,>(v: T): T => JSON.parse(JSON.stringify(v));
	const active = $derived(running(v.c, v.windows));
	const on = (g: Game) => active.some((a) => a.id === g.id);
	const rows = $derived(
		[...active, ...v.c.games.filter((g) => g.target && !on(g)).sort((a, b) => (b.played ?? 0) - (a.played ?? 0))].filter((g) =>
			[g.name, g.category, g.target?.exe, ...g.series.flatMap((s) => [s.name, s.title, ...s.history])]
				.join(" ")
				.toLowerCase()
				.includes(search.trim().toLowerCase())
		)
	);
	const chat = $derived(v.c.games.find((g) => g.id === "chat")!);
	const preview = $derived(label(draft));
	const numbered = $derived(draft.numbered);
	const sources = $derived(v.imports.filter((g) => !v.c.games.some((a) => a.existing === g.existing)));
	function choose(g: Game) {
		creating = false;
		chosen = clone(g);
		draft = v.current?.id === g.id && v.draft ? clone(v.draft) : next(clone(g), clone(g.series[0]), clone(v.session));
		section = "edit";
		send({ kind: "edit" });
		void tick().then(() => titleBox?.focus());
	}
	function settings() {
		conf = clone(v.c);
		section = "settings";
		send({ kind: "edit" });
	}
	function back() {
		section = "list";
		search = "";
		index = 0;
		send({ kind: "dismiss" });
		void tick().then(() => searchBox?.focus());
	}
	function move(e: KeyboardEvent) {
		if (e.isComposing) return;
		if (e.key === "Escape") {
			e.preventDefault();
			if (section === "list" || notice) void closePanel();
			else back();
			return;
		}
		if (section !== "list" || notice) return;
		if (e.key === "ArrowDown" || e.key === "ArrowUp") {
			e.preventDefault();
			index = Math.max(0, Math.min(rows.length - 1, index + (e.key === "ArrowDown" ? 1 : -1)));
			document.getElementById("row" + index)?.scrollIntoView({ block: "nearest" });
			searchBox?.focus();
		} else if (e.key === "Enter" && e.target === searchBox && rows[index]) {
			e.preventDefault();
			choose(rows[index]);
		}
	}
	$effect(() => {
		if (notice || section !== "list") return;
		searchBox?.focus();
	});
	$effect(() => {
		if (!notice || hover || !v.notice || v.level !== "ok") return;
		const t = setTimeout(() => void closePanel(), Math.max(3, v.c.seconds) * 1000);
		return () => clearTimeout(t);
	});
	$effect(() => {
		if (!submitted) return;
		if (v.busy) waiting = true;
		else if (waiting) {
			waiting = false;
			submitted = false;
			if (v.level !== "error") back();
		}
	});
	function submit(kind: "apply" | "register") {
		submitted = true;
		send({ kind, game: chosen, series: draft });
	}
</script>

<svelte:window onkeydown={move} />
<main class="vacQuick" class:notice onmouseenter={() => (hover = true)} onmouseleave={() => (hover = false)}>
	<header>
		{#if section !== "list"}<button aria-label="戻る" onclick={back}><Icon name="back" /></button>{/if}
		<span class="brand"><Icon name="live" size={21} /> U.N. VAC</span>
		<span class="slash">/</span>
		<strong
			>{notice
				? "配信準備"
				: section === "settings"
					? "接続と動作"
					: section === "new"
						? "ゲームを登録"
						: section === "edit"
							? "配信内容"
							: v.live
								? "配信中"
								: "配信準備"}</strong
		>
		<span class="space"></span>
		{#if !notice && section === "list"}
			<button aria-label="再取得" title="再取得" disabled={v.busy} onclick={() => send({ kind: "refresh" })}
				><Icon name="refresh" /></button
			>
			<button aria-label="接続と動作" title="接続と動作" onclick={settings}><Icon name="settings" /></button>
		{/if}
		<button aria-label="閉じる" onclick={() => void closePanel()}><Icon name="close" /></button>
	</header>
	{#if notice}
		<article class:failure={v.level === "error"} class:caution={v.level === "warn"}>
			<span class="badge"><Icon name={v.level === "ok" ? "ok" : v.level === "error" ? "alert" : "game"} size={25} /></span>
			<div>
				<div class="notice-title">
					<h1>{v.heading}</h1>
					{#if v.level === "ok" && v.current}<strong>{v.current.name}</strong>{/if}
				</div>
				<p>{v.detail}</p>
			</div>
		</article>
		<footer>
			{#if v.level === "ok"}<span class="check"><Icon name="ok" /> OBS</span><span class="check"><Icon name="ok" /> Twitch</span>{/if}
			<span class="space"></span>
			<button
				class="primary"
				onclick={() => {
					openPanel();
					void closePanel();
				}}>{v.level === "ok" ? "変更する" : v.level === "error" ? "確認する" : "ゲームを選択"}<Icon name="arrow" /></button
			>
		</footer>
	{:else}
		{#if v.level === "error" || v.busy}
			<div role="status" class="issue" class:failure={v.level === "error"}>
				{#if v.busy && v.level === "idle"}
					<div class="checking">
						<span aria-hidden="true"></span>
						<div><strong>{v.heading}</strong><small>{v.detail}</small></div>
					</div>
				{:else}
					{v.level === "error" ? v.detail : v.heading}
				{/if}
			</div>
		{/if}
		{#if section === "list"}
			<div class="search">
				<Icon name="search" /><input
					placeholder="ゲーム、シリーズ、過去のタイトルを検索"
					aria-label="検索"
					bind:this={searchBox}
					bind:value={search}
					oninput={() => (index = 0)}
				/>
			</div>
			<div class="scroll">
				{#if !v.loaded}<p>{v.detail || "VAC に接続中…"}</p>{/if}
				{#each rows as g, i (g.id)}
					{@const s = next(clone(g), clone(g.series[0]), clone(v.session))}
					{#if !i || on(rows[i - 1]) !== on(g)}<h2>{on(g) ? "起動中" : "最近の配信・登録済み"}</h2>{/if}
					<button id={"row" + i} class="row" class:highlight={i === index} onclick={() => choose(g)}>
						<span class="badge" class:running={on(g)}><Icon name="game" size={24} /></span>
						<span class="info"
							><strong
								><span>{g.name}</span>{#if g.series.length > 1}<span class="series-name">{s.name}</span>{/if}</strong
							><small>{s.title}</small></span
						>
						{#if s.numbered}<span class="number">{s.prefix}{s.number}{s.suffix}</span>{/if}<Icon name="arrow" />
					</button>
				{:else}
					<p>{search ? "該当するゲームはありません" : "起動中のウィンドウから、最初のゲームを登録できます。"}</p>
				{/each}
				<h2>その他</h2>
				<button class="row" onclick={() => choose(chat)}
					><span class="badge"><Icon name="chat" /></span>雑談<span class="space"></span><Icon name="arrow" /></button
				>
				<button
					class="row"
					onclick={() => {
						section = "new";
						send({ kind: "edit" });
						send({ kind: "refresh" });
					}}><span class="badge"><Icon name="add" /></span>ゲームを登録<span class="space"></span><Icon name="arrow" /></button
				>
			</div>
			<footer>
				<small>{v.level === "ok" || v.level === "warn" ? v.heading : "↑ ↓ 選択　Enter 編集　Esc 閉じる"}</small><span class="space"
				></span>
				{#if !v.live}{#if v.armed && v.level === "error"}<button onclick={() => send({ kind: "retry" })}>再試行</button>{/if}
					<button disabled={v.busy} class:primary={!v.armed} onclick={() => send({ kind: v.armed ? "stop" : "start" })}
						>{v.armed ? "準備を終了" : "準備を開始"}</button
					>{/if}
			</footer>
		{:else if section === "new"}
			<div class="scroll">
				{#if v.c.strategy === "existing"}
					<h2>管理するソースを選択</h2>
					<p>登録したソースは、ゲームの切り替え時に表示・非表示が変わります。</p>
					<button onclick={() => send({ kind: "import", scene: v.c.scene })}>OBS から取り込む</button>
					{#each sources as g}<button class="row" onclick={() => choose(g)}>{g.name}<small>{g.target?.exe}</small></button>{/each}
				{:else}
					<h2>起動中のウィンドウ</h2>
					{#each v.windows as t}
						<button class="row" onclick={() => choose(game(t.title, t))}
							><Icon name="game" /><span class="info"><strong>{t.title}</strong><small>{t.exe}</small></span></button
						>
					{:else}<p>表示できるウィンドウがありません。</p>{/each}
					{#if v.c.parent}
						<button onclick={() => send({ kind: "import", scene: v.c.parent })}>OBS から取り込む</button>
						{#each sources as g}<button class="row" onclick={() => choose(g)}>{g.name}</button>{/each}
					{/if}
				{/if}
			</div>
		{:else if section === "edit"}
			<div class="scroll form">
				{#if !v.c.games.some((g) => g.id === chosen.id)}<label>ゲーム名<input bind:value={chosen.name} /></label>
				{:else}<h1><Icon name={chosen.target ? "game" : "chat"} size={24} />{chosen.name}</h1>{/if}
				<label
					>シリーズ
					<select
						value={draft.name}
						onchange={(e) => {
							const s = chosen.series.find((a) => a.name === e.currentTarget.value);
							creating = !s;
							draft = s ? next(clone(chosen), clone(s), clone(v.session)) : series("", chosen.name);
							if (!s) draft.number = 1;
						}}
					>
						{#each chosen.series as s}<option value={s.name}>{s.name}</option>{/each}
						<option value="">＋ 新しいシリーズ</option>
					</select>
				</label>
				{#if creating}<label>シリーズ名<input bind:value={draft.name} /></label>{/if}
				<label>配信タイトル<input bind:this={titleBox} bind:value={draft.title} maxlength="140" list="past-titles" /></label>
				<datalist id="past-titles"
					>{#each draft.history as title}<option value={title}></option>{/each}</datalist
				>
				{#if draft.history.length}
					<details>
						<summary>過去のタイトルから選ぶ</summary>
						{#each draft.history as title}<button
								class="row"
								onclick={(e) => {
									draft.title = title;
									e.currentTarget.closest("details")?.removeAttribute("open");
								}}>{title}</button
							>{/each}
					</details>
				{/if}
				<div class="fields">
					<label class="inline"><input type="checkbox" bind:checked={draft.numbered} />通し番号</label>
					{#if numbered}<input aria-label="番号の前" bind:value={draft.prefix} maxlength="10" /><input
							aria-label="番号"
							type="number"
							min="0"
							bind:value={draft.number}
						/><input aria-label="番号の後" bind:value={draft.suffix} placeholder="末尾" maxlength="10" />{/if}
				</div>
				<div class="pair">
					<label>Twitch カテゴリー<input bind:value={chosen.category} /></label>
					{#if chosen.target && v.c.strategy !== "existing"}<label
							>OBS キャプチャー
							<select bind:value={chosen.method}
								><option value="auto">自動</option><option value="game_capture">ゲーム</option><option
									value="window_capture">ウィンドウ</option
								></select
							>
						</label>{/if}
				</div>
				{#if creating && chosen.series.some((a) => a.name === draft.name)}<small>すでに登録されているシリーズ名です</small>{/if}
				<div class="preview"><small>タイトルのプレビュー</small><strong>{preview}</strong></div>
				<small
					>{v.c.broadcaster
						? "反映先　" + v.c.broadcaster
						: "「接続と動作」で配信先を設定してください"}　·　配信は開始しません</small
				>
			</div>
			<footer>
				<button
					disabled={v.busy || !!(creating && chosen.series.some((a) => a.name === draft.name))}
					onclick={() => submit("register")}>登録のみ</button
				><span class="space"></span>
				<button
					class="primary"
					disabled={v.busy ||
						!!(creating && chosen.series.some((a) => a.name === draft.name)) ||
						!v.c.scene ||
						!v.c.broadcaster ||
						!draft.title.trim() ||
						!draft.name.trim() ||
						!chosen.category.trim()}
					onclick={() => submit("apply")}>{v.live ? "配信内容を変更" : "OBS・Twitch に適用"}</button
				>
			</footer>
		{:else if conf}
			{@const c = conf}
			<div class="scroll form">
				<label>配信者の Twitch ログイン名<input bind:value={c.broadcaster} /></label>
				<label
					>OBS との連携<select bind:value={c.strategy}
						><option value="attach">既存シーンに専用シーンを追加</option><option value="create">専用シーンを新規作成</option
						><option value="existing">登録した既存ソースを切り替える</option></select
					></label
				>
				{#if c.strategy !== "create"}<label
						>対象シーン<select bind:value={c.parent}
							><option value="">選択してください</option>{#each v.scenes as name}<option value={name}>{name}</option
								>{/each}</select
						></label
					>{/if}
				<small>接続先は「ライブ → OBS操作」と共通です。専用シーンは保存時に作成します。元のソースは削除しません。</small>
				<label
					>ゲーム検出時<select bind:value={c.mode}
						><option value="manual">手動で選ぶ</option><option value="suggest">候補を提案</option><option value="auto"
							>準備中に既知のゲームが1本なら自動適用</option
						></select
					></label
				>
				<label class="inline"><input type="checkbox" bind:checked={c.startup} />このプロファイルの起動時に準備を開始</label>
				{#if c.mode === "auto"}<small>準備中に OBS と Twitch のタイトル・カテゴリーを自動変更します。</small>{/if}
				{#if native}<label class="inline"><input type="checkbox" bind:checked={c.hotkey} />Ctrl + Alt + G でパネルを開く</label
					>{/if}
				<label class="inline"><input type="checkbox" bind:checked={c.notify} />独立通知を表示</label>
				{#if c.notify}
					<label class="inline"><input type="checkbox" bind:checked={c.quiet} />配信中は成功通知を抑制</label>
					<div class="pair">
						<label
							>モニター<select bind:value={c.monitor}
								><option value={-1}>副画面を優先</option>{#each [0, 1, 2, 3] as n}<option value={n}>画面 {n + 1}</option
									>{/each}</select
							></label
						>
						<label
							>位置<select bind:value={c.location}
								>{#each Object.entries( { "bottom-right": "右下", "top-right": "右上", "bottom-left": "左下", "top-left": "左上", top: "上中央", bottom: "下中央", center: "中央" } ) as [k, name]}<option
										value={k}>{name}</option
									>{/each}</select
							></label
						>
					</div>
					<label>成功通知の秒数<input type="number" min="3" max="120" bind:value={c.seconds} /></label>
				{/if}
			</div>
			<footer>
				<button onclick={back}>キャンセル</button><span class="space"></span><button
					class="primary"
					disabled={v.busy || v.live || !v.loaded}
					onclick={() => {
						submitted = true;
						send({ kind: "save", catalog: c });
					}}>設定を保存</button
				>
			</footer>
		{/if}
	{/if}
</main>
