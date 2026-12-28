export type Target = { exe: string; className: string; title: string };
export type GameWindow = Target & { minimized?: boolean };
export type Method = "game_capture" | "window_capture";
export type Mode = "manual" | "suggest" | "auto";
export type Series = { name: string; title: string; history: string[]; number: number; numbered: boolean; prefix: string; suffix: string };
export type Game = {
	id: string;
	name: string;
	category: string;
	target?: Target;
	series: Series[];
	method: Method | "auto";
	last?: Method;
	played?: number;
	existing?: string;
	source?: string;
};
export type Catalog = {
	version: 1;
	games: Game[];
	mode: Mode;
	startup: boolean;
	parent: string;
	scene: string;
	location: string;
	monitor: number;
	notify: boolean;
	quiet: boolean;
	seconds: number;
	strategy: "create" | "attach" | "existing";
	broadcaster: string;
	hotkey: boolean;
};
export const fresh = (): Catalog => ({
	version: 1,
	games: [game("雑談", undefined, "Just Chatting")],
	mode: "suggest",
	startup: false,
	parent: "",
	scene: "",
	location: "bottom-right",
	monitor: -1,
	notify: true,
	quiet: true,
	seconds: 7,
	strategy: "attach",
	broadcaster: "",
	hotkey: false,
});
export function series(name: string, title: string): Series {
	return { name, title, number: 0, numbered: true, prefix: "#", suffix: "", history: [] };
}
export function game(name: string, target?: Target, category = name): Game {
	const first = series("通常", name);
	first.numbered = !!target;
	return {
		name,
		id: target ? crypto.randomUUID() : "chat",
		category,
		target: target && { exe: target.exe, title: target.title, className: target.className },
		series: [first],
		method: "auto",
	};
}
export function matches(target: Target, windows: GameWindow[]) {
	const candidates = windows.filter((w) => w.exe.toLowerCase() === target.exe.toLowerCase() && w.className === target.className);
	return candidates.length > 1 ? candidates.filter((w) => w.title === target.title) : candidates;
}
export function running(c: Catalog, windows: Target[]) {
	return c.games.filter((g) => g.target && matches(g.target, windows).length === 1);
}
export function label(s: Series) {
	return s.title.trim() + (s.numbered ? " " + s.prefix + s.number + s.suffix : "");
}
export type Session = Record<string, Series>;
const key = (g: Game, s: Series) => JSON.stringify([g.id, s.name]);
export function next(g: Game, s: Series, session: Session): Series {
	return structuredClone(session[key(g, s)] ?? { ...s, number: s.number + 1 });
}
export function commit(c: Catalog, g: Game, s: Series, session: Session) {
	const prev = g.series.find((v) => v.name === s.name);
	const used = { ...s, history: [...new Set([s.title, ...(prev?.history ?? [])])].slice(0, 100) };
	session[key(g, s)] = used;
	g.series = [{ ...used, number: s.numbered ? s.number : (prev?.number ?? 0) }, ...g.series.filter((v) => v.name !== s.name)];
	g.played = Date.now();
	c.games = [g, ...c.games.filter((t) => t.id !== g.id)];
}
export function obsTarget(t: Target) {
	return [t.title, t.className, t.exe].map((v) => v.replaceAll("#", "#22").replaceAll(":", "#3A")).join(":");
}
export function parseTarget(value: string): Target | undefined {
	const [title, className, exe] = value.split(":").map((v) => v.replaceAll("#3A", ":").replaceAll("#22", "#"));
	if (exe && className) return { title, className, exe };
}
export type Picture = "empty" | "dark" | "visible";
export function visible(data: Uint8ClampedArray) {
	return classifyPicture(data) === "visible";
}
export function classifyPicture(data: Uint8ClampedArray): Picture {
	// A cursor or a loading label can raise the peak brightness of a black frame.
	const bins = new Uint32Array(256);
	let lit = 0,
		opaque = 0;
	for (let i = 0; i < data.length; i += 4) {
		if (data[i + 3] < 32) continue;
		const l = Math.max(data[i], data[i + 1], data[i + 2]);
		if (l > 14) lit++;
		bins[l]++;
		opaque++;
	}
	const count = data.length / 4;
	if (!opaque) return "empty";
	if (lit < count * 0.1) return "dark";
	// Trim isolated highlights and shadows. A still menu can be valid.
	const tail = opaque * 0.025;
	let lo = 0,
		hi = 255,
		sum = 0;
	while ((sum += bins[lo]) < tail) lo++;
	sum = 0;
	while ((sum += bins[hi]) < tail) hi--;
	return hi - lo > 6 ? "visible" : "dark";
}

export type FrameState = "waiting" | "dark" | "checking" | "ready" | "failed";
export class FrameCheck {
	private first = 0;
	private consecutive = 0;
	private textureAt?: number;

	constructor(method: Method, canFallback: boolean) {
		this.game = method === "game_capture";
		// OBS can take several hook attempts even on a running game.
		this.connectMs = this.game ? 7000 : canFallback ? 3000 : 6500;
	}
	private readonly game: boolean;
	private readonly connectMs: number;

	// Times are monotonic milliseconds since this input was enabled.
	sample(ms: number, good: boolean, noDimensions: boolean): FrameState {
		if (noDimensions) {
			this.consecutive = 0;
			return ms >= this.connectMs ? "failed" : "waiting";
		}
		// Give a newly hooked game its own loading budget. A flash must
		// neither restart this clock nor certify the following blackout.
		this.textureAt ??= ms;
		const deadline = this.game ? Math.min(this.textureAt + 15000, 22000) : 6500;
		if (ms >= deadline + 700 || (ms >= deadline && !good)) return "failed";
		if (good) {
			if (this.consecutive === 0) this.first = ms;
			this.consecutive++;
			if (this.consecutive >= 3 && ms - this.first >= 350) return "ready";
		} else {
			this.consecutive = 0;
		}
		return good ? "checking" : "dark";
	}
}
// Polls run every 2.5s. A still image can be a real menu; only use
// minimization as a stale-frame signal for window capture.
export class CaptureHealth {
	private resume: "normal" | "minimized" | "grace" = "normal";
	private misses = 0;
	private hits = 0;
	lost = false;
	interrupt() {
		this.hits = this.misses = 0;
		this.lost = true;
	}
	async observe(method: Method, minimized: boolean, picture: () => Promise<Picture>, wait: (ms: number) => Promise<void>) {
		if (minimized && method === "window_capture") {
			const change = this.sample(false, true, method);
			if (change === "lost" || this.resume === "grace") this.resume = "minimized";
			return change;
		}
		// WGC may need a moment to resume after a minimize. Give it a
		// full polling interval before requesting a new game hook.

		let frame = await picture();
		// A missing texture can be confirmed quickly. Do not accelerate
		// the normal dark-frame countdown for opaque fades or loading.
		if (!this.lost && frame === "empty") {
			for (let i = 0; i < 2 && frame === "empty"; i++) {
				await wait(300);
				frame = await picture();
			}
			if (frame === "empty") {
				this.interrupt();
				return "lost";
			}
		}
		let result = this.sample(frame === "visible", minimized, method);
		if (this.lost && frame === "visible") {
			await wait(350);
			result = this.sample((await picture()) === "visible", minimized, method);
		}
		if (!this.lost) this.resume = "normal";
		else if (this.resume === "minimized") this.resume = "grace";
		else if (this.resume === "grace") {
			this.resume = "normal";
			return "lost";
		}
		return result;
	}
	sample(good: boolean, minimized: boolean, method: Method) {
		if (good && !(minimized && method === "window_capture")) {
			this.misses = 0;
			if (this.lost && ++this.hits >= 2) {
				this.lost = false;
				this.hits = 0;
				return "restored";
			}
		} else {
			this.hits = 0;
			if (!this.lost && ++this.misses >= (minimized ? 2 : 3)) {
				this.lost = true;
				return "lost";
			}
		}
		return "steady";
	}
}

export function errorText(e: unknown) {
	if (e && typeof e === "object" && "body" in e) {
		const reason = (e.body as { reason?: string })?.reason;
		if (reason) return reason;
	}
	return e instanceof Error ? e.message : String(e);
}
