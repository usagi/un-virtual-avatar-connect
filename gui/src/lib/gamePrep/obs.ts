import { ObsWsClient } from "../widgets/obsWsClient";
import {
	CaptureHealth,
	FrameCheck,
	game,
	obsTarget,
	parseTarget,
	classifyPicture,
	type Catalog,
	type Game,
	type GameWindow,
	type Method,
	type Target,
} from "./model";

type Item = { sceneItemId: number; sourceName: string; sceneItemEnabled: boolean; inputKind?: string };
type Source = { inputKind: string; inputSettings: { window?: string } };
const wait = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const sourceName = (g: Game, kind: Method) => "VAC · " + g.name + " · " + kind + " · " + g.id.slice(0, 8);

class CaptureTimeout extends Error {}

export class GameObs {
	private client?: ObsWsClient;
	private connecting?: Promise<void>;
	private endpoint = "";
	private async connect() {
		const url = localStorage.getItem("vac.obs.url") || "ws://127.0.0.1:4455";
		if (this.connecting) await this.connecting;
		if (!this.client?.connected || url !== this.endpoint) {
			this.endpoint = url;
			this.client?.disconnect();
			this.client = new ObsWsClient(url, localStorage.getItem("vac.obs.password"));
			try {
				this.connecting = this.client.connect();
				await this.connecting;
			} finally {
				this.connecting = undefined;
			}
		}
		return this.client;
	}
	close() {
		this.client?.disconnect();
		this.client = undefined;
	}
	async call<T>(type: string, data?: Record<string, unknown>): Promise<T> {
		return (await this.connect()).request<T>(type, data);
	}
	async status() {
		return this.call<{ outputActive: boolean; outputReconnecting: boolean; outputDuration: number }>("GetStreamStatus");
	}
	async scenes() {
		return (await this.call<{ scenes: { sceneName: string }[] }>("GetSceneList")).scenes.map((s) => s.sceneName);
	}
	async items(sceneName: string) {
		return (await this.call<{ sceneItems: Item[] }>("GetSceneItemList", { sceneName })).sceneItems;
	}
	async imports(sceneName: string) {
		const result: Game[] = [];
		for (const item of await this.items(sceneName)) {
			if (item.inputKind !== "game_capture" && item.inputKind !== "window_capture") continue;
			const { inputSettings } = await this.call<Source>("GetInputSettings", { inputName: item.sourceName });
			const target = parseTarget(inputSettings.window ?? "");
			if (!target) continue;
			const g = game(item.sourceName, target);
			g.existing = item.sourceName;
			g.last = item.inputKind;
			result.push(g);
		}
		return result;
	}
	async configure(c: Catalog) {
		if (c.strategy === "existing") {
			if (!c.parent) throw Error("既存のシーンを選択してください");
			c.scene = c.parent;
			return;
		}
		if (c.strategy === "attach" && !c.parent) throw Error("追加先のシーンを選択してください");
		const scenes = await this.scenes();
		if (c.scene && scenes.includes(c.scene)) return;
		const sceneName = "VAC · Game " + crypto.randomUUID().slice(0, 8);
		await this.call("CreateScene", { sceneName });
		try {
			if (c.strategy === "attach") {
				const { sceneItemId } = await this.call<{ sceneItemId: number }>("CreateSceneItem", {
					sceneName: c.parent,
					sourceName: sceneName,
					sceneItemEnabled: false,
				});
				await this.call("SetSceneItemIndex", { sceneName: c.parent, sceneItemId, sceneItemIndex: 0 });
				await this.call("SetSceneItemEnabled", { sceneName: c.parent, sceneItemId, sceneItemEnabled: true });
			}
		} catch (e) {
			await this.call("RemoveScene", { sceneName });
			throw e;
		}
		c.scene = sceneName;
	}
	private async picture(sourceName: string) {
		const { imageData } = await this.call<{ imageData: string }>("GetSourceScreenshot", {
			sourceName,
			imageFormat: "png",
			imageWidth: 160,
			imageHeight: 90,
		});
		if (imageData?.startsWith("data:image/png;base64,")) {
			const canvas = document.createElement("canvas");
			canvas.width = 160;
			canvas.height = 90;
			const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
			const img = new Image();
			img.src = imageData;
			await img.decode();
			ctx.clearRect(0, 0, 160, 90);
			ctx.drawImage(img, 0, 0, 160, 90);
			return classifyPicture(ctx.getImageData(0, 0, 160, 90).data);
		}
		throw Error("OBS から画像を取得できませんでした");
	}
	private health = new CaptureHealth();
	resetHealth() {
		this.health = new CaptureHealth();
	}
	get signalLost() {
		return this.health.lost;
	}
	async monitor(c: Catalog, g: Game, target: GameWindow, onSwitch?: () => void) {
		try {
			return await this.checkSignal(c, g, target, onSwitch);
		} catch (e) {
			// Even a transient OBS request error needs confirmed recovery.
			this.health.interrupt();
			throw e;
		}
	}
	private async checkSignal(c: Catalog, g: Game, target: GameWindow, onSwitch?: () => void) {
		if (!g.last) return "steady";
		const existing = c.strategy === "existing";
		const name = existing ? g.existing : sourceName(g, g.last);
		const item = (await this.items(c.scene)).find((i) => i.sourceName === name);
		if (!name || !item?.sceneItemEnabled) throw Error("OBS のゲームソースが非表示か、削除されています");
		const source = await this.call<Source>("GetInputSettings", { inputName: name });
		const linked = parseTarget(source.inputSettings.window ?? "");
		if (source.inputKind !== g.last || linked?.exe.toLowerCase() !== target.exe.toLowerCase() || linked.className !== target.className)
			throw Error("OBS の対象が登録と異なります");
		const minimized = !!target.minimized;
		const change = await this.health.observe(g.last, minimized, () => this.picture(name), wait);
		if (existing || g.method !== "auto" || g.last !== "window_capture" || minimized || change !== "lost") return change;
		onSwitch?.();
		let staged;
		try {
			staged = await this.stage(c, { ...g, method: "game_capture" }, target);
		} catch (e) {
			// A failed optional upgrade should not invalidate a working window.
			if (e instanceof CaptureTimeout && (await this.picture(name)) === "visible") {
				await wait(350);
				if ((await this.picture(name)) === "visible") {
					this.health = new CaptureHealth();
					return "restored";
				}
			}
			throw e;
		}
		try {
			// Preserve a recovered window if the hook took time to connect.
			if ((await this.health.observe(g.last, false, () => this.picture(name), wait)) === "restored") {
				await staged.cancel();
				return "restored";
			}
			await staged.finish();
		} catch (e) {
			await staged.cancel();
			throw e;
		}
		g.last = "game_capture";
		this.resetHealth();
		return "switched";
	}
	private async verify(
		sourceName: string,
		sceneName: string,
		sceneItemId: number,
		method: Method,
		canFallback: boolean,
		report: (phase: string) => void
	) {
		const check = new FrameCheck(method, canFallback);
		const start = performance.now();
		let hasSize = false;
		let delay = 140;
		report("映像の受信を待っています");
		for (;;) {
			await wait(delay);
			// Zero size is different from an opaque black frame. Don't spend
			// time encoding screenshots until OBS has a texture to return.
			if (!hasSize) {
				const { sceneItemTransform: t } = await this.call<{ sceneItemTransform: { sourceWidth?: number; sourceHeight?: number } }>(
					"GetSceneItemTransform",
					{ sceneName, sceneItemId }
				);
				hasSize = (t.sourceWidth ?? 0) > 0 && (t.sourceHeight ?? 0) > 0;
			}
			const good = hasSize && (await this.picture(sourceName)) === "visible";
			const phase = check.sample(performance.now() - start, good, !hasSize);
			if (phase === "ready") return true;
			if (phase === "failed") return false;
			report(
				phase === "checking"
					? "映像が安定するまで確認中"
					: hasSize
						? "暗転・読み込みの終了を待っています"
						: "映像の受信を待っています"
			);
			delay = good ? 180 : 320;
		}
	}
	// A pending input is enabled outside the canvas. Keep the previous item
	// visible until both the new picture and the channel metadata are verified.
	async stage(c: Catalog, g: Game, target: Target | undefined, progress?: (heading: string, detail: string) => void) {
		const start = performance.now();
		const sceneName = c.scene;
		if (!sceneName) throw Error("「接続と動作」で OBS のシーンを設定してください");
		const items = await this.items(sceneName);
		if (c.strategy === "attach" && !(await this.items(c.parent)).some((item) => item.sourceName === sceneName && item.sceneItemEnabled))
			throw Error("追加先で専用シーンが非表示か、削除されています");
		const existing = c.strategy === "existing";
		const owned = new Set(
			c.games.flatMap((v) =>
				existing ? [v.existing].filter(Boolean) : [sourceName(v, "game_capture"), sourceName(v, "window_capture")]
			)
		);
		const old = items.filter((i) => i.sceneItemEnabled && owned.has(i.sourceName));
		const enable = (sceneItemId: number, sceneItemEnabled: boolean) =>
			this.call("SetSceneItemEnabled", { sceneName, sceneItemId, sceneItemEnabled });
		const move = (sceneItemId: number, sceneItemTransform: Record<string, unknown>) =>
			this.call("SetSceneItemTransform", { sceneName, sceneItemId, sceneItemTransform });
		const switchTo = async (id?: number) => {
			const changed: Item[] = [];
			try {
				for (const item of old)
					if (item.sceneItemId !== id) {
						await enable(item.sceneItemId, false);
						changed.push(item);
					}
			} catch (e) {
				for (const item of changed) await enable(item.sceneItemId, true);
				throw e;
			}
		};
		if (!g.target) return { finish: () => switchTo(), cancel: async () => {} };
		if (existing && !g.existing) throw Error("既存構成では「OBS から取り込む」で対象を指定してください");
		if (!target && !existing) throw Error("対象ウィンドウを一意に特定できません。起動状態と登録を確認してください");
		const methods: Method[] =
			g.method === "auto"
				? g.last === "window_capture"
					? ["window_capture", "game_capture"]
					: ["game_capture", "window_capture"]
				: [g.method];
		const { baseWidth, baseHeight } = await this.call<{ baseWidth: number; baseHeight: number }>("GetVideoSettings");
		for (let method of methods) {
			const inputName = existing ? g.existing! : sourceName(g, method);
			const item = items.find((i) => i.sourceName === inputName);
			if (existing && !item) throw Error("登録した OBS ソースがシーンにありません");
			let id = item?.sceneItemId;
			if (item) {
				const source = await this.call<Source>("GetInputSettings", { inputName });
				if (source.inputKind !== "game_capture" && source.inputKind !== "window_capture") throw Error("対象ソースが変わりました");
				const linked = parseTarget(source.inputSettings.window ?? "");
				if (!linked || linked.exe.toLowerCase() !== g.target.exe.toLowerCase() || linked.className !== g.target.className)
					throw Error("OBS の対象が登録と異なります");
				method = source.inputKind;
			}
			const settings = {
				window: target ? obsTarget(target) : "",
				priority: 0,
				// OBS automatic can select BitBlt and return black when focus changes.
				...(method === "game_capture" ? { capture_mode: "window" } : { method: g.method === "auto" ? 2 : 0 }),
			};
			if (id === undefined) {
				id = (
					await this.call<{ sceneItemId: number }>("CreateInput", {
						sceneName,
						inputName,
						inputKind: method,
						inputSettings: settings,
						sceneItemEnabled: false,
					})
				).sceneItemId;
			} else if (!existing && !item?.sceneItemEnabled) {
				await this.call("SetInputSettings", { inputName, inputSettings: settings, overlay: true });
			}
			const sceneItemId = id;
			let restore: Record<string, unknown> | undefined;
			const cancel = async () => {
				if (!item?.sceneItemEnabled) {
					await enable(sceneItemId, false);
					if (restore) await move(sceneItemId, restore);
				}
			};
			try {
				if (!item?.sceneItemEnabled) {
					const { sceneItemTransform: t } = await this.call<{ sceneItemTransform: { positionX: number; positionY: number } }>(
						"GetSceneItemTransform",
						{ sceneName, sceneItemId }
					);
					restore = { positionX: t.positionX, positionY: t.positionY };
					if (!item)
						restore = {
							positionX: 0,
							positionY: 0,
							alignment: 5,
							boundsType: "OBS_BOUNDS_SCALE_INNER",
							boundsWidth: baseWidth,
							boundsHeight: baseHeight,
						};
					await move(sceneItemId, { positionX: baseWidth * 10, positionY: baseHeight * 10 });
					await enable(sceneItemId, true);
				}
				const fallback = !existing && methods.length === 2 && method === methods[0];
				const name = method === "game_capture" ? "ゲームキャプチャー" : "ウィンドウキャプチャー";
				const second = !existing && method !== methods[0];
				if (
					await this.verify(inputName, sceneName, sceneItemId, method, fallback, (phase) => {
						const elapsed = Math.floor((performance.now() - start) / 1000);
						progress?.(name + (second ? "に切り替えて確認中" : "を確認中"), phase + " · " + elapsed + "秒");
					})
				) {
					const verified = await this.items(sceneName);
					if (!verified.some((i) => i.sceneItemId === sceneItemId && i.sourceName === inputName && i.sceneItemEnabled))
						throw Error("検証中に OBS のソースが変更されました");
					g.last = method;
					return {
						cancel,
						finish: async () => {
							if (restore) await move(sceneItemId, restore);
							await switchTo(sceneItemId);
						},
					};
				}
			} catch (e) {
				await cancel();
				throw e;
			}
			await cancel();
			if (existing) break;
		}
		throw new CaptureTimeout("映像を確認できません。暗転・最小化を解消して再試行してください");
	}
}
