import { expect, test } from "@playwright/test";

import { tokenQuery } from "./fixtures";

test.describe("GUI: ホーム", () => {
	test("ホームを最初に表示し、利用者の役割単位で状態を示す", async ({ page }) => {
		await page.goto(`/gui/${tokenQuery()}`);

		await expect(page.getByRole("heading", { name: "ホーム" })).toBeVisible({
			timeout: 15_000,
		});
		const main = page.getByRole("main");
		const readiness = main.getByRole("region", { name: "利用状態" });
		await expect(readiness).toBeVisible();
		await expect(readiness.getByText("準備完了")).toBeVisible();
		await expect(readiness.getByRole("listitem")).toHaveCount(0);
		await expect(main.getByRole("group", { name: "未使用のAI機能" }).locator("summary").getByText("AIパートナー", { exact: true })).toBeVisible();
		await expect(main.getByText("Twitchチャット入力", { exact: true })).toBeVisible();
		await expect(main.getByText("連携アプリ", { exact: true }).filter({ visible: true })).toBeVisible();
		await expect(main.getByText("現在のモード:", { exact: true })).toBeVisible();
		await expect(main.getByRole("heading", { name: "音声入力" })).toBeVisible();
		await expect(main.getByText(/worker/i)).toHaveCount(0);
		await expect(main.getByText(/Renderer PID/i)).toHaveCount(0);
		await expect(main.getByText(/EventSub/i)).toHaveCount(0);
		await expect(main.getByText("Session", { exact: true })).toHaveCount(0);
		await expect(main.getByText("最近のイベント")).toHaveCount(0);
	});

	test("利用状態は要確認の項目だけを並べ、奇数件の最後は全幅で表示する", async ({ page }) => {
		await page.route("**/api/v1/control/snapshot", async (route) => {
			const response = await route.fetch();
			const snapshot = await response.json();
			const checks = ["attention", "ready", "blocked", "unverified"].map((status, index) => ({
				id: String(index), area: "system", title: "Check " + index, detail: status, status, required: true, action: null,
			}));
			await route.fulfill({ response, json: { ...snapshot, readiness: { ...snapshot.readiness, status: "blocked", checks } } });
		});
		await page.goto(`/gui/${tokenQuery()}`);
		const readiness = page.getByRole("main").getByRole("region", { name: "利用状態" });
		const readinessList = readiness.getByRole("list");
		const readinessItems = readinessList.getByRole("listitem");
		await expect(readinessItems).toHaveCount(3);
		const [listBox, lastItemBox] = await Promise.all([readinessList.boundingBox(), readinessItems.last().boundingBox()]);
		expect(lastItemBox?.width).toBeCloseTo(listBox?.width ?? 0, 0);
		await expect(readiness.getByText("Check 1")).toHaveCount(0);
	});

	for (const viewport of [
		{ name: "desktop", width: 1366, height: 768 },
		{ name: "mobile", width: 390, height: 844 },
	]) {
		test(`ホームが${viewport.name}で横にはみ出さない`, async ({ page }, testInfo) => {
			await page.setViewportSize({ width: viewport.width, height: viewport.height });
			await page.goto(`/gui/${tokenQuery()}`);
			await expect(page.getByRole("heading", { name: "ホーム" })).toBeVisible({ timeout: 15_000 });
			const metrics = await page.evaluate(() => ({
				viewport: document.documentElement.clientWidth,
				content: document.documentElement.scrollWidth,
			}));
			expect(metrics.content).toBeLessThanOrEqual(metrics.viewport);
			const screenshot = await page.screenshot({ path: testInfo.outputPath(`home-${viewport.name}.png`), fullPage: false });
			expect(screenshot.byteLength).toBeGreaterThan(15_000);
		});
	}

	test("ホームから対応する操作面へ移動できる", async ({ page }) => {
		await page.goto(`/gui/${tokenQuery()}`);
		const main = page.getByRole("main");

		await main.getByRole("button", { name: "診断を見る" }).click();
		await expect(main.getByRole("heading", { name: "診断", exact: true })).toBeVisible();
		await page.getByRole("navigation", { name: "機能から操作する" }).getByRole("button", { name: "動作モード", exact: true }).click();
		await expect(page.getByRole("heading", { name: "動作モード" })).toBeVisible({ timeout: 15_000 });

		await page
			.getByRole("navigation", { name: "機能から操作する" })
			.getByRole("button", { name: "ホーム", exact: true })
			.click();
		await main.getByRole("group", { name: "未使用のAI機能" }).locator("summary").click();
		await main.getByRole("button", { name: "AIの設定", exact: true }).click();
		await expect(main.getByRole("heading", { name: "AIパートナー", exact: true })).toBeVisible();

		await page
			.getByRole("navigation", { name: "機能から操作する" })
			.getByRole("button", { name: "ホーム", exact: true })
			.click();
		await main.getByRole("button", { name: "認証を管理" }).click();
		await expect(page.getByRole("heading", { name: "連携", exact: true })).toBeVisible({
			timeout: 15_000,
		});
	});

	test("複数のAIパートナーと入力実体をFlowgraph構成どおり表示する", async ({ page }) => {
		await page.route("**/api/v1/control/snapshot", async (route) => {
			const response = await route.fetch();
			const snapshot = (await response.json()) as Record<string, unknown> & { bridges?: Record<string, unknown> };
			await route.fulfill({
				response,
				json: {
					...snapshot,
					ai_personas: [
						{ index: 0, id: "kaltsit", display_name: "Kalt'sit Pseudo", paused: false, usage: { last_model: "gpt-5.6-luna" } },
						{ index: 1, id: "operator", display_name: "Operator", paused: true, usage: { last_model: null } },
					],
					voice_input: { muted: false, worker_count: 2 },
					bridges: {
						...(snapshot.bridges ?? {}),
						voice_ingresses: [
							{
								node_id: "voice/main::host",
								label: "配信用マイク",
								source: "CABLE Output",
								engine: "whisper",
								active_backend: "vulkan",
								running: true,
							},
							{
								node_id: "voice/main::guest",
								label: "ゲスト音声",
								source: "USB Audio",
								engine: "vosk",
								active_backend: "vosk",
								running: true,
							},
						],
						twitch_irc_ingresses: [
							{
								node_id: "twitch/main::primary",
								label: "配信コメント",
								credential_key: "broadcaster",
								configured_channels: ["usaginetwork"],
								joined_channels: ["usaginetwork"],
								ready: true,
							},
							{
								node_id: "twitch/main::collab",
								label: "コラボ先",
								credential_key: null,
								configured_channels: ["partner_channel"],
								joined_channels: ["partner_channel"],
								ready: true,
							},
						],
					},
				},
			});
		});

		await page.goto(`/gui/${tokenQuery()}`);
		const main = page.getByRole("main");
		await expect(main.getByText("Kalt'sit Pseudo", { exact: true })).toBeVisible();
		await expect(main.getByText("Operator", { exact: true })).toBeVisible();
		await expect(main.getByText("#partner_channel", { exact: false })).toBeVisible();
		await expect(main.getByText("配信用マイク", { exact: true })).toBeVisible();
		await expect(main.getByText("ゲスト音声", { exact: true })).toBeVisible();
		await expect(main.getByRole("switch", { name: "すべての音声入力を一時停止" })).toBeVisible();
	});

	test("ランタイム問題は影響と修正先を示す", async ({ page }) => {
		await page.route("**/api/v1/control/flowgraph/diagnostics", async (route) => {
			const response = await route.fetch();
			const diagnostics = (await response.json()) as Record<string, unknown>;
			await route.fulfill({
				response,
				json: {
					...diagnostics,
					runtime_issues: [
						{
							key: "voice:sample::in",
							severity: "error",
							component: "voice",
							code: "voice_worker_start_failed",
							message: "音声認識ワーカーを開始できない。",
							impact: "この音声入力から Flowgraph へ発話を渡せない。",
							resolution: "Model Pathに`vosk-model-small-ja-0.22`を設定し、Save、Reloadの順に実行する。",
							action: "flowgraph",
							node: "sample::in",
							updated_at: "2026-07-14T00:00:00Z",
						},
					],
				},
			});
		});

		await page.goto(`/gui/${tokenQuery()}`);
		const main = page.getByRole("main");
		await expect(main.getByText("音声認識ワーカーを開始できない。")).toBeVisible();
		await expect(main.getByText("影響: この音声入力から Flowgraph へ発話を渡せない。")).toBeVisible();
		await expect(main.getByText("現在、対応が必要な問題はない。")).toHaveCount(0);
		await page.unrouteAll({ behavior: "wait" });
		await main.getByRole("button", { name: "確認する" }).click();
		await expect(page.getByRole("heading", { name: "Flowgraph Studio" })).toBeVisible();
		await expect(main.getByRole("region", { name: "修正する問題" })).toContainText("音声認識ワーカーを開始できない。");
		await expect(main.getByRole("region", { name: "修正する問題" })).toContainText("vosk-model-small-ja-0.22");
		await expect(main.getByText("対象: sample::in")).toBeVisible();
		await expect(main.getByText("sample", { exact: true }).first()).toBeVisible();
		await expect(main.getByText("ノードが選択されていません。")).toHaveCount(0);
	});
});
