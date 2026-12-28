import { strict as assert } from "node:assert";
import { test } from "node:test";
import {
	CaptureHealth,
	classifyPicture,
	type Picture,
	FrameCheck,
	commit,
	fresh,
	game,
	label,
	next,
	obsTarget,
	parseTarget,
	running,
	series,
	visible,
	type Session,
} from "../src/lib/gamePrep/model.ts";
const t = { exe: "game.exe", title: "A:B #3A", className: "Window" };
test("preparation does not consume numbers and one stream reuses each series", () => {
	const c = fresh(),
		session: Session = {};
	const a = game("A", t),
		b = game("B", { ...t, exe: "other.exe" });
	a.series[0].number = 11;
	b.series[0].number = 128;
	const first = next(a, a.series[0], session);
	assert.equal(first.number, 12);
	assert.equal(next(a, a.series[0], session).number, 12);
	assert.equal(a.series[0].number, 11);
	first.title = "攻略";
	commit(c, a, first, session);
	commit(c, b, next(b, b.series[0], session), session);
	assert.equal(b.series[0].number, 129);
	assert.equal(label(next(a, a.series[0], session)), "攻略 #12");
	assert.equal(label(next(a, a.series[0], {})), "攻略 #13");
	const second = series("解説", "初めての操作");
	second.number = 3;
	second.prefix = "第";
	second.suffix = "回";
	assert.equal(label(next(a, second, session)), "初めての操作 第4回");
	commit(c, a, next(a, second, session), session);
	assert.deepEqual(a.series[1].history, ["攻略"]);
	assert.equal(next(a, a.series[1], session).number, 12);
	const disabled = { ...next(a, a.series[1], session), numbered: false, number: 99 };
	commit(c, a, disabled, session);
	assert.equal(a.series[0].number, 12);
	assert.equal(label(a.series[0]), "攻略");
});
test("window identity excludes ambiguous matches, unrelated classes and other processes", () => {
	const c = fresh();
	c.games.push(game("A", t));
	assert.equal(running(c, []).length, 0);
	assert.equal(running(c, [{ ...t, exe: "GAME.EXE", title: "New title" }]).length, 1);
	assert.equal(running(c, [t, t]).length, 0);
	assert.equal(
		running(c, [
			{ ...t, className: "Other" },
			{ ...t, exe: "Other.exe" },
		]).length,
		0
	);
	assert.deepEqual(parseTarget(obsTarget(t)), t);
});
test("an empty source, solid loading screen and fully transparent RGB fail", () => {
	const data = new Uint8ClampedArray(400);
	assert.equal(visible(data), false);
	data.fill(255);
	assert.equal(visible(data), false);
	data.fill(0, 0, 200);
	for (let i = 3; i < data.length; i += 4) data[i] = 0;
	assert.equal(visible(data), false);
	for (let i = 3; i < data.length; i += 4) data[i] = 255;
	assert.equal(visible(data), true);
});

test("a loading label and cursor highlights cannot certify a frame", () => {
	const data = new Uint8ClampedArray(160 * 90 * 4);
	for (let i = 3; i < data.length; i += 4) data[i] = 255;
	data.fill(255, 0, 4 * 600);
	assert.equal(visible(data), false);
	data.fill(96);
	data.fill(255, 0, 4 * 100);
	assert.equal(visible(data), false);
	data.fill(255, 0, 4 * 7200);
	assert.equal(visible(data), true);
});
test("transparent output is distinct from opaque darkness", () => {
	const pixels = new Uint8ClampedArray(160 * 90 * 4);
	assert.equal(classifyPicture(pixels), "empty");
	for (let i = 3; i < pixels.length; i += 4) pixels[i] = 255;
	assert.equal(classifyPicture(pixels), "dark");
});
test("ETS2: brief dropout clears, sustained transparency triggers once, then confirm recovery", async () => {
	const health = new CaptureHealth();
	const delays: number[] = [];
	const poll = (...frames: Picture[]) =>
		health.observe(
			"window_capture",
			false,
			async () => {
				const frame = frames.shift();
				assert.ok(frame);
				return frame;
			},
			async (ms) => {
				delays.push(ms);
			}
		);
	assert.equal(await poll("visible"), "steady");
	assert.equal(await poll("empty", "visible"), "steady");
	assert.equal(await poll("empty", "dark"), "steady");
	assert.equal(await poll("visible"), "steady");
	assert.equal(await poll("empty", "empty", "empty"), "lost");
	assert.equal(await poll("empty"), "steady");
	assert.equal(await poll("visible", "empty"), "steady");
	assert.equal(await poll("visible", "visible"), "restored");
	assert.equal(await poll("visible"), "steady");
	assert.deepEqual(delays, [300, 300, 300, 300, 350, 350]);
});
test("DUNGREED: wait while minimized and prefer natural recovery on restore", async () => {
	for (const recovers of [true, false]) {
		const health = new CaptureHealth();
		const poll = (minimized: boolean, good = false) =>
			health.observe(
				"window_capture",
				minimized,
				async () => {
					assert.equal(minimized, false);
					return good ? "visible" : "empty";
				},
				async () => {}
			);
		assert.equal(await poll(true), "steady");
		assert.equal(await poll(true), "lost");
		assert.equal(await poll(true), "steady");
		assert.equal(await poll(false), "steady");
		assert.equal(await poll(false, recovers), recovers ? "restored" : "lost");
		assert.equal(await poll(false, recovers), "steady");
	}
});
test("minimizing does not invalidate a still game hook or persist transient state", () => {
	const window = { ...t, minimized: true };
	assert.deepEqual(game("test", window).target, t);
	const health = new CaptureHealth();
	for (let i = 0; i < 10; i++) assert.equal(health.sample(true, true, "game_capture"), "steady");
	assert.equal(health.lost, false);
});
test("a minimized window can retain a stale frame and warns only once", () => {
	const health = new CaptureHealth();
	assert.equal(health.sample(true, true, "window_capture"), "steady");
	assert.equal(health.sample(true, true, "window_capture"), "lost");
	assert.equal(health.sample(true, true, "window_capture"), "steady");
	assert.equal(health.sample(true, false, "window_capture"), "steady");
	assert.equal(health.sample(false, false, "window_capture"), "steady");
	assert.equal(health.sample(true, false, "window_capture"), "steady");
	assert.equal(health.sample(true, false, "window_capture"), "restored");
	assert.equal(health.sample(true, false, "window_capture"), "steady");
});
test("short load and dark frames do not trigger recovery", () => {
	const health = new CaptureHealth();
	for (const good of [false, false, true, false, false]) assert.equal(health.sample(good, false, "window_capture"), "steady");
	assert.equal(health.sample(false, false, "window_capture"), "lost");
});
test("game hook retries have a bounded wait even when fallback is available", () => {
	for (const fallback of [true, false]) {
		const check = new FrameCheck("game_capture", fallback);
		assert.equal(check.sample(3000, false, true), "waiting");
		assert.equal(check.sample(6999, false, true), "waiting");
		assert.equal(check.sample(7000, false, true), "failed");
	}
});
test("late DUNGREED and ETS2 textures have a separate loading budget", () => {
	for (const [texture, menu] of [
		[3334, 8736],
		[2287, 15634],
		[6514, 6514],
	]) {
		const check = new FrameCheck("game_capture", true);
		assert.equal(check.sample(texture - 100, false, true), "waiting");
		if (menu > texture) {
			assert.equal(check.sample(texture, false, false), "dark");
			assert.equal(check.sample(6500, true, false), "checking");
			assert.equal(check.sample(6800, false, false), "dark");
		}
		assert.equal(check.sample(menu, true, false), "checking");
		assert.equal(check.sample(menu + 190, true, false), "checking");
		assert.equal(check.sample(menu + 380, true, false), "ready");
	}
});
test("a permanently black game and a late flash cannot extend the timeout", () => {
	const check = new FrameCheck("game_capture", true);
	assert.equal(check.sample(2000, false, false), "dark");
	assert.equal(check.sample(16999, true, false), "checking");
	assert.equal(check.sample(17000, false, false), "failed");
	assert.equal(new FrameCheck("game_capture", false).sample(22700, true, false), "failed");
	assert.equal(new FrameCheck("window_capture", false).sample(4000, false, true), "waiting");
});
test("missing dimensions allow early fallback but a real dark frame gets the full wait", () => {
	const check = new FrameCheck("window_capture", true);
	assert.equal(check.sample(2950, false, true), "waiting");
	assert.equal(check.sample(3000, false, true), "failed");
	const dark = new FrameCheck("window_capture", true);
	assert.equal(dark.sample(3100, false, false), "dark");
	assert.equal(dark.sample(6500, false, false), "failed");
});
test("a flash resets on blackout, and a static menu must stay visible for 350 ms", () => {
	const check = new FrameCheck("window_capture", true);
	assert.equal(check.sample(500, true, false), "checking");
	assert.equal(check.sample(690, true, false), "checking");
	assert.equal(check.sample(900, false, false), "dark");
	assert.equal(check.sample(4100, true, false), "checking");
	assert.equal(check.sample(4200, true, false), "checking");
	assert.equal(check.sample(4300, true, false), "checking");
	assert.equal(check.sample(4450, true, false), "ready");
});
test("a late first image gets time to settle without extending the wait indefinitely", () => {
	const check = new FrameCheck("window_capture", true);
	assert.equal(check.sample(6480, true, false), "checking");
	assert.equal(check.sample(6700, true, false), "checking");
	assert.equal(check.sample(6900, true, false), "ready");
	assert.equal(new FrameCheck("window_capture", true).sample(7200, true, false), "failed");
});
