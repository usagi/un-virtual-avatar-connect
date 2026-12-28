// Serve only built GUI assets on loopback. Block all outbound connections and
// intercept control + OBS inside the test page. Never proxy to a local VAC.
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
const root = fileURLToPath(new URL("../dist/", import.meta.url));
function fixture() {
	const panel = new URLSearchParams(location.search).get("gamePrep");
	window.__vacGameHost = !panel;
	const entries = [
		["DUNGREED", "Dungreed", "のんびりダンジョン攻略", 11],
		["EVE Online", "EVE Online", "ニューエデンで暮らす", 128],
		["アークナイツ", "Arknights", "イベント攻略の続き", 286],
		["Euro Truck Simulator 2", "Euro Truck Simulator 2", "北欧を走る", 36],
		["雑談", "Just Chatting", "今日の雑談", 0],
	];
	const games = entries.map(([name, category, title, number], i) => ({
		name,
		category,
		id: number ? "id" + i : "chat",
		method: "auto",
		target: number ? { exe: name + ".exe", title: name, className: "UnityWndClass" } : undefined,
		series: [
			{ name: "通常プレイ", title, number, numbered: !!number, prefix: "#", suffix: "", history: [title, "のんびり配信"] },
			{ name: "初心者向け解説", title: "はじめての冒険", number: 3, numbered: true, prefix: "第", suffix: "回", history: [] },
		],
	}));
	let catalog = {
		version: 1,
		mode: "suggest",
		games,
		scene: "VAC · Game",
		strategy: "attach",
		parent: "Main",
		notify: true,
		quiet: true,
		location: "bottom-right",
		seconds: 60,
		monitor: -1,
		broadcaster: "vac_demo",
		startup: false,
		hotkey: false,
	};
	const control = (window.sim = {
		online: false,
		fail: false,
		black: false,
		requests: [],
		count: 1,
		history: [],
		windows: games.slice(0, 2).map((g) => g.target),
	});
	const params = new URLSearchParams(location.search);
	if (params.has("auto")) {
		catalog.mode = "auto";
		catalog.startup = true;
		control.count = Number(params.get("auto"));
	}
	Object.assign(control, { catalog });
	const response = (v, status = 200) => new Response(JSON.stringify(v), { status, headers: { "Content-Type": "application/json" } });
	window.fetch = async (url, init) => {
		if (!String(url).endsWith("/control/game-prep")) return response({}, 404);
		const data = JSON.parse(init.body);
		control.requests.push(data.action);
		switch (data.action) {
			case "windows":
				return response(control.windows.slice(0, control.count));
			case "load":
				return response({ catalog, revision: "r" });
			case "save":
				catalog = control.catalog = data.catalog;
				control.history.push(catalog);
				return response({ revision: "s" });
			case "channel":
				control.last = data;
				return control.fail
					? response({ reason: "Twitch の反映を確認できません。開始前に再確認してください。" }, 409)
					: response({ verified: true });
			case "panel": {
				if (data.corner === "dismiss") {
					window.close();
					return response({});
				}
				const name = data.notice ? "prep-notice" : "prep-panel";
				window.open("/gui/?gamePrep=" + name, name, data.notice ? "popup,width=410,height=224" : "popup,width=548,height=680");
				return response({});
			}
		}
		return response({});
	};
	const inputs = [];
	window.WebSocket = class {
		static OPEN = 1;
		addEventListener() {}
		readyState = 1;
		constructor(url) {
			if (String(url).includes("4455")) queueMicrotask(() => this.onmessage({ data: '{"op":0,"d":{}}' }));
		}
		close() {
			this.readyState = 3;
		}
		send(raw) {
			const { op, d } = JSON.parse(raw);
			if (op === 1) {
				this.onmessage({ data: '{"op":2,"d":{}}' });
				return;
			}
			const t = d.requestType,
				q = d.requestData || {};
			control.requests.push(t);
			let result = {};
			const item = inputs.find((i) => i.sourceName === q.inputName || i.sceneItemId === q.sceneItemId);
			switch (t) {
				case "GetStreamStatus":
					result = { outputActive: control.online, outputDuration: 0, outputReconnecting: control.reconnecting };
					break;
				case "GetSceneList":
					result = { scenes: [{ sceneName: "Main" }, { sceneName: "VAC · Game" }] };
					break;
				case "GetSceneItemList":
					result = {
						sceneItems:
							q.sceneName === "Main" ? [{ sourceName: "VAC · Game", sceneItemId: 55, sceneItemEnabled: true }] : inputs,
					};
					break;
				case "GetVideoSettings":
					result = { baseWidth: 1920, baseHeight: 1080 };
					break;
				case "CreateInput":
					result = { sceneItemId: inputs.length + 1 };
					inputs.push({ ...q, ...result, sourceName: q.inputName });
					break;
				case "GetInputSettings":
					result = item;
					break;
				case "SetInputSettings":
					item.inputSettings = q.inputSettings;
					break;
				case "GetSceneItemTransform":
					result = { sceneItemTransform: { positionX: 0, positionY: 0, sourceWidth: 1920, sourceHeight: 1080 } };
					break;
				case "SetSceneItemEnabled":
					item.sceneItemEnabled = q.sceneItemEnabled;
					break;
				case "GetSourceScreenshot": {
					const c = document.createElement("canvas");
					const ctx = c.getContext("2d");
					if (!control.black || q.sourceName.includes("window_capture")) {
						ctx.fillStyle = "#224477";
						ctx.fillRect(0, 0, 300, 150);
						ctx.fillStyle = "white";
						ctx.fillRect(50, 40, 100, 50);
					}
					result = { imageData: c.toDataURL() };
					break;
				}
			}
			this.onmessage({
				data: JSON.stringify({ op: 7, d: { requestId: d.requestId, requestStatus: { result: true }, responseData: result } }),
			});
		}
	};
	control.inputs = inputs;
}
createServer((req, res) => {
	const path = new URL(req.url, "http://127.0.0.1").pathname;
	res.setHeader("Content-Security-Policy", "default-src 'self' data: blob: 'unsafe-inline'; connect-src 'none'; frame-src 'none'");
	if (path === "/gui/") {
		res.setHeader("Content-Type", "text/html; charset=UTF-8");
		res.end(readFileSync(join(root, "index.html"), "utf8").replace("<head>", "<head><script>(" + fixture.toString() + ")()</script>"));
		return;
	}
	if (/^\/gui\/(assets\/)?[a-zA-Z0-9._-]+\.(css|js|png|woff2)$/.test(path)) {
		res.setHeader(
			"Content-Type",
			path.endsWith("js") ? "text/javascript" : path.endsWith("css") ? "text/css" : "application/octet-stream"
		);
		try {
			res.end(readFileSync(join(root, path.slice(5))));
			return;
		} catch {}
	}
	res.writeHead(404);
	res.end();
}).listen(51794, "127.0.0.1", () => console.log("Isolated VAC game-prep GUI http://127.0.0.1:51794/gui/"));
