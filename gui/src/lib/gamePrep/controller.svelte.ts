import { eventsStore } from "../events.svelte";
import { api } from "../api";
import { GameObs } from "./obs";
import {
	commit,
	fresh,
	label,
	next,
	matches,
	running,
	errorText,
	type Catalog,
	type GameWindow,
	type Game,
	type Series,
	type Session,
} from "./model";

export const panel = new URLSearchParams(location.search).get("gamePrep");
export const native = "__vacGameHost" in window || "__vacGamePanel" in window;
const obs = new GameObs();
// Browser tabs may share the origin. Only the opener owns a browser panel.
const browserKey = panel ? new URLSearchParams(location.search).get("owner") : crypto.getRandomValues(new Uint32Array(4)).join("-");
const bus = new BroadcastChannel("vac-game-prep-v1-" + (native ? "desktop" : browserKey));
type View = {
	c: Catalog;
	loaded: boolean;
	armed: boolean;
	busy: boolean;
	live: boolean;
	connected: boolean;
	windows: GameWindow[];
	scenes: string[];
	imports: Game[];
	session: Session;
	heading: string;
	detail: string;
	level: "idle" | "ok" | "warn" | "error";
	notice: number;
	current?: Game;
	draft?: Series;
};
export const state = $state<View>({
	c: fresh(),
	loaded: false,
	armed: false,
	busy: false,
	connected: false,
	live: false,
	windows: [],
	scenes: [],
	imports: [],
	session: {},
	heading: "配信するゲームを選択",
	detail: "",
	level: "idle",
	notice: 0,
});
type Cmd =
	| { kind: "start" | "stop" | "refresh" | "test" | "retry" | "edit" | "sync" | "open" | "dismiss" }
	| { kind: "import"; scene: string }
	| { kind: "save"; catalog: Catalog }
	| { kind: "apply" | "register"; game: Game; series: Series };
const copy = <T>(v: T): T => JSON.parse(JSON.stringify(v));
let revision = "",
	lastSeen = "",
	preparing = false,
	pending = false,
	editing = false;
let offlineSince = 0;
let resumeCapture = false;
function publish() {
	bus.postMessage({ view: copy(state) });
}
export function readyForStream() {
	return !state.armed || (pending && state.connected && !state.busy && !obs.signalLost && state.level === "ok");
}
function message(level: View["level"], heading: string, detail: string, notify = true) {
	resumeCapture = false;
	Object.assign(state, { heading, detail, level });
	if (notify && state.c.notify && !(state.live && state.c.quiet && level === "ok")) {
		state.notice++;
		if (native)
			void show(true).catch(() => {
				state.detail += " · 通知先を確認してください";
				publish();
			});
	}
	publish();
}
async function show(notice: boolean, dismiss = false) {
	await api.gamePrep("panel", { notice, monitor: state.c.monitor, corner: dismiss ? "dismiss" : notice ? state.c.location : "center" });
}
export async function closePanel() {
	if (panel === "prep-panel") send({ kind: "dismiss" });
	if (native) await show(panel === "prep-notice", true);
	else window.close();
}
export function openPanel() {
	if (native) send({ kind: "open" });
	else {
		const url = new URL(location.href);
		url.search = "";
		url.hash = "";
		url.searchParams.set("gamePrep", "prep-panel");
		url.searchParams.set("owner", browserKey ?? "");
		const win = window.open(url, "vac-preparation", "popup,width=548,height=680");
		if (!win) message("warn", "パネルを開けません", "ポップアップを許可してください", false);
		else win.focus();
	}
}
async function load() {
	const saved = await api.gamePrep<{ catalog: Catalog | null; revision: string }>("load");
	if (saved.catalog && saved.catalog.version !== 1) throw Error("履歴の形式に対応していません");
	revision = saved.revision;
	state.c = saved.catalog ?? fresh();
	state.loaded = true;
}
async function save(c: Catalog) {
	const result = await api.gamePrep<{ revision: string }>("save", { revision, catalog: c });
	revision = result.revision;
	state.c = c;
}
async function record() {
	if (!pending || !state.current || !state.draft) return;
	const catalog = copy(state.c),
		session = copy(state.session);
	commit(catalog, copy(state.current), copy(state.draft), session);
	await save(catalog);
	state.session = session;
	pending = false;
}
async function status() {
	const s = await obs.status().catch((e) => {
		state.connected = false;
		if (!state.live) pending = false;
		throw e;
	});
	state.connected = true;
	if (s.outputReconnecting) {
		offlineSince = 0;
		if (!state.live) throw Error("配信の再接続中です。完了を待ってください");
		return;
	}
	if (s.outputActive) {
		offlineSince = 0;
		if (!state.live || pending) {
			state.live = true;
			if (pending) {
				await record();
				message("ok", "配信中", state.detail, false);
			} else message("warn", "配信中 · 設定を確認", "開始前の反映を確認できません。ゲームを選んでください");
		}
	} else if (state.live) {
		offlineSince ||= Date.now();
		if (Date.now() - offlineSince > 15000) {
			state.session = {};
			state.live = false;
			state.current = undefined;
			state.draft = undefined;
			pending = false;
			state.armed = false;
			lastSeen = "";
			offlineSince = 0;
			message("idle", "配信を終了しました", "次回の準備を開始できます", false);
		}
	}
}
async function refresh() {
	state.windows = await api.gamePrep<GameWindow[]>("windows");
	await status();
	state.scenes = await obs.scenes();
}
function reportCapture(heading: string, detail: string) {
	if (state.heading !== heading || state.detail !== detail) message("idle", heading, detail, false);
}
async function apply(g: Game, s: Series) {
	if (
		!s.title.trim() ||
		!g.name.trim() ||
		!s.name.trim() ||
		!g.category.trim() ||
		Array.from(label(s)).length > 140 ||
		!Number.isSafeInteger(s.number) ||
		s.number < 0
	)
		throw Error("タイトル・カテゴリー・シリーズと番号を確認してください");
	if (!state.c.broadcaster) throw Error("「接続と動作」で配信者を指定してください");
	state.armed = true;
	editing = false;
	await refresh();
	lastSeen = signature();
	const live = state.live;
	if (live && offlineSince) throw Error("OBS の再接続を待っています");
	const target = g.target ? matches(g.target, state.windows) : [];
	if (g.target && target.length !== 1) throw Error("対象が見つからないか複数あります。ゲームを確認してください");
	if (!state.c.games.some((t) => t.id === g.id)) {
		const catalog = copy(state.c);
		catalog.games.push({ ...g, series: [{ ...s, number: 0, history: [] }] });
		await save(catalog);
		lastSeen = signature();
	}
	pending = false;
	message("idle", "OBS 映像を確認中", g.name, false);
	const staged = await obs.stage(state.c, g, target[0], reportCapture);
	try {
		await status();
		if (live !== state.live || !state.armed) throw Error("配信状態が変わりました。再確認してください");
		message("idle", "Twitch に反映中", label(s), false);
		const ack = await api.gamePrep<{ verified: boolean }>("channel", {
			broadcaster: state.c.broadcaster,
			category: g.category,
			title: label(s),
		});
		if (!ack.verified) throw Error("Twitch 未確認");
		await staged.finish();
	} catch (e) {
		await staged.cancel();
		throw e;
	}
	obs.resetHealth();
	state.current = g;
	state.draft = s;
	pending = live;
	if (live) await record();
	else if ((await obs.status()).outputActive) {
		pending = false;
		state.live = true;
		throw Error("準備完了前に配信が開始されました。開始時の情報と番号を確認してください");
	}
	pending = !live;
	lastSeen = signature();
	message("ok", live ? "配信内容を変更しました" : "配信準備完了", label(s));
}
function signature() {
	return running(state.c, state.windows)
		.map((g) => g.id)
		.sort()
		.join(",");
}
async function watch() {
	if (!state.armed || preparing || state.busy) return;
	preparing = true;
	try {
		await status();
		if (!state.armed) return;
		if (editing || (state.c.mode === "manual" && !state.current?.target)) return;
		state.windows = await api.gamePrep<GameWindow[]>("windows");
		const sig = signature();
		if (state.current?.target && state.draft && !resumeCapture && (pending || state.live)) {
			const targets = matches(state.current.target, state.windows);
			if (targets.length === 1) {
				try {
					const change = await obs.monitor(state.c, state.current, targets[0], () => {
						state.busy = true;
						message("warn", "ゲーム映像が途絶えました", "ゲームキャプチャーで映像を確認しています", false);
					});
					if (change === "lost")
						message(
							"warn",
							"ゲーム映像を確認できません",
							targets[0].minimized
								? "ゲームを最小化から戻してください。復帰を自動で確認します"
								: "暗転・読み込みや OBS の映像を確認してください。復帰を待っています"
						);
					else if (change === "restored" || change === "switched")
						message(
							"ok",
							change === "switched" ? "ゲームキャプチャーに切り替えました" : "ゲーム映像が復帰しました",
							label(state.draft)
						);
				} catch (e) {
					if (state.heading !== "ゲーム映像の確認に失敗しました") message("warn", "ゲーム映像の確認に失敗しました", errorText(e));
				}
				lastSeen = sig;
				return;
			}
		}
		if (sig === lastSeen) return;
		lastSeen = sig;
		const list = running(state.c, state.windows);
		if (state.c.mode === "manual" && !state.current?.target) return;
		if (!state.current && !state.live && state.c.mode === "auto" && list.length === 1) {
			state.busy = true;
			const g = copy(list[0]);
			await apply(g, next(g, g.series[0], {}));
		} else if (state.current?.target && !list.some((g) => g.id === state.current?.id)) {
			const canResume = pending || state.live || resumeCapture;
			pending = false;
			message("warn", "ゲームを見失いました", "再起動を待つか、雑談に切り替えられます");
			resumeCapture = canResume;
		} else if (list.length === 1 && list[0].id === state.current?.id && resumeCapture && state.draft) {
			const g = copy(list[0]);
			state.busy = true;
			const staged = await obs.stage(state.c, g, matches(g.target!, state.windows)[0], reportCapture);
			try {
				await staged.finish();
			} catch (e) {
				await staged.cancel();
				throw e;
			}
			state.current.last = g.last;
			obs.resetHealth();
			pending = !state.live;
			message("ok", "ゲーム映像が復帰しました", label(state.draft));
		} else if (list.length) message("warn", "配信するゲームを選択", list.map((g) => g.name).join("  ·  "));
	} catch (e) {
		state.connected = false;
		if (state.level !== "error") message("error", "配信準備を確認してください", errorText(e));
	} finally {
		state.busy = false;
		preparing = false;
		publish();
	}
}
async function dispatch(cmd: Cmd) {
	if (cmd.kind === "sync") {
		publish();
		return;
	}
	if (cmd.kind === "edit") {
		editing = true;
		return;
	}
	if (cmd.kind === "dismiss") {
		editing = false;
		return;
	}
	if (cmd.kind === "open") {
		await show(false);
		return;
	}
	if (state.busy) return;
	if (preparing) {
		setTimeout(() => void dispatch(cmd), 200);
		return;
	}
	state.busy = true;
	publish();
	try {
		if (!state.loaded) await load();
		switch (cmd.kind) {
			case "save": {
				await status();
				const c = cmd.catalog;
				// Discard stale history from an editor held open over a stream transition.
				c.games = copy(state.c.games);
				if (state.live) throw Error("配信中は構成を変更できません");
				if (c.strategy !== state.c.strategy || c.parent !== state.c.parent) {
					state.imports = [];
					c.scene = "";
					if (c.strategy === "existing") for (const g of c.games) delete g.existing;
				}
				if (!c.broadcaster.trim()) throw Error("Twitch の配信者ログイン名を入力してください");
				if (!c.scene) await obs.configure(c);
				if (native && c.hotkey !== state.c.hotkey) await api.gamePrep("hotkey", { enable: c.hotkey });
				try {
					await save(c);
				} catch (e) {
					if (native && c.hotkey !== state.c.hotkey) await api.gamePrep("hotkey", { enable: state.c.hotkey });
					throw e;
				}
				pending = false;
				state.current = undefined;
				state.draft = undefined;
				message("idle", "設定を保存しました", c.scene, false);
				break;
			}
			case "import":
				state.imports = await obs.imports(cmd.scene);
				if (!state.imports.length) throw Error("取り込めるソースがありません。ウィンドウを指定したソースを選択してください");
				break;
			case "register": {
				const g = cmd.game;
				if (!g.name.trim() || !cmd.series.name.trim()) throw Error("ゲームとシリーズの名前を入力してください");
				const c = copy(state.c);
				const old = c.games.find((v) => v.id === g.id);
				const prev = old?.series.find((v) => v.name === cmd.series.name);
				g.series = [
					{ ...cmd.series, number: prev?.number ?? 0, history: prev?.history ?? [] },
					...(old?.series ?? g.series).filter((v) => v.name !== cmd.series.name),
				];
				c.games = [g, ...c.games.filter((v) => v.id !== g.id)];
				await save(c);
				// Registration alone must not trigger auto-apply on the next poll.
				lastSeen = signature();
				if (!pending) message("idle", "登録しました", g.name, false);
				break;
			}
			case "apply":
				await apply(cmd.game, cmd.series);
				break;
			case "start":
				state.armed = true;
				lastSeen = "";
				editing = false;
				message("idle", "ゲームを検出中", "いつでも手動で選べます", false);
				await refresh();
				if (!state.live && (!signature() || state.c.mode === "manual"))
					message("idle", "配信するゲームを選択", "起動中のウィンドウから登録できます", false);
				break;
			case "refresh":
				await refresh();
				if (!state.armed && state.level === "error") message("idle", "配信するゲームを選択", "", false);
				break;
			case "stop":
				if (state.live) throw Error("配信中です");
				state.armed = false;
				state.current = undefined;
				state.draft = undefined;
				pending = false;
				obs.close();
				state.connected = false;
				message("idle", "準備を終了しました", "適用済みの OBS・Twitch 設定は維持されます", false);
				break;
			case "test":
				await show(true);
				break;
			case "retry":
				lastSeen = "";
				await refresh();
				if (!state.current) message("idle", "ゲームを再確認中", "", false);
				break;
		}
	} catch (e) {
		message("error", "準備を完了できません", errorText(e));
	} finally {
		state.busy = false;
		publish();
		if (cmd.kind === "start" || cmd.kind === "retry") void watch();
	}
}
export function send(cmd: Cmd) {
	if (panel) bus.postMessage({ cmd: copy(cmd) });
	else void dispatch(copy(cmd)).catch((e) => message("error", "パネルを開けません", errorText(e), false));
}
export function startController() {
	if (panel) {
		bus.onmessage = (e) => {
			if (e.data.view) Object.assign(state, e.data.view);
		};
		send({ kind: "sync" });
		if (panel === "prep-panel") {
			send({ kind: "refresh" });
			window.addEventListener("pagehide", () => send({ kind: "dismiss" }));
		}
		return;
	}
	bus.onmessage = (e) => {
		if (e.data.cmd) send(e.data.cmd);
	};
	eventsStore.subscribe(({ event }) => {
		if (
			native &&
			event.kind === "channel_datum" &&
			event.channel === "vac.game-prep.open" &&
			event.phase === "pushed" &&
			event.content === "open"
		)
			openPanel();
	});
	void load()
		.then(async () => {
			publish();
			if (native && state.c.hotkey)
				try {
					await api.gamePrep("hotkey", { enable: true });
				} catch (e) {
					message("warn", "ショートカットを設定できません", errorText(e));
				}
			if (native && state.c.startup) send({ kind: "start" });
		})
		.catch((e) => message("error", "設定を確認してください", errorText(e), false));
	setInterval(() => void watch(), 2500);
}
