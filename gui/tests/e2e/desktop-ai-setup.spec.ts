import { expect, test } from "@playwright/test";

import { tokenQuery } from "./fixtures";

const emptySnapshot = {
	schema: 1,
	app_version: "e2e",
	now: "2026-07-14T00:00:00Z",
	runtime: { session_id: "e2e", root: "C:\\vac", session_dir: "C:\\vac\\sessions\\e2e", inline_max_bytes: 4096 },
	processors: [],
	ai_personas: [],
	twitch: null,
};

for (const provider of ["OpenAI", "Gemini", "Grok", "Claude"]) test(provider + " managed profileへAI設定を保存して再起動する", async ({ page }, testInfo) => {
	const gemini = provider === "Gemini";
	const claude = provider === "Claude";
	const grok = provider === "Grok";
	let setupRequest: unknown = null;
	let restartRequest: unknown = null;
	await page.route("**/api/v1/control/desktop/profiles", async (route) => {
		await route.fulfill({
			json: {
				root: "C:\\Users\\test\\AppData\\Roaming\\UN Virtual Avatar Connect",
				managed_mode: true,
				onboarding_completed: true,
				active_profile_id: "streaming",
				profiles: [
					{
						id: "streaming",
						label: "配信AI",
						conf_path: "C:\\Users\\test\\AppData\\Roaming\\UN Virtual Avatar Connect\\profiles\\streaming\\conf.toml",
						is_active: true,
						template_id: "streaming-companion",
					},
				],
			},
		});
	});
	await page.route("**/api/v1/control/desktop/active-profile/ai", async (route) => {
		if (route.request().method() === "GET") {
			await route.fulfill({
				json: {
					configured: false,
					enabled: false,
					persona_id: null,
					display_name: null,
					model: null,
					custom_instructions: null,
					observe_triggers: [],
					avatar_actions: false,
					avatar_link_id: null,
					avatar_base_key: null,
					avatar_publish: false,
					credential_source: "missing",
					template_id: "streaming-companion",
				},
			});
			return;
		}
		setupRequest = route.request().postDataJSON();
		await route.fulfill({
			json: {
				status: {
					configured: true,
					enabled: true,
					persona_id: "companion",
					display_name: "Kalt'sit Pseudo",
					model: claude ? "claude-sonnet-5-5" : grok ? "grok-4.3" : gemini ? "gemini-4-neon" : "gpt-6.3-astra",
					custom_instructions: "配信を支援する。",
					observe_triggers: ["user", "twitch.chat"],
					avatar_actions: true,
					avatar_link_id: "companion_avatar",
					avatar_base_key: "un-motion/frame/companion-avatar",
					avatar_publish: true,
					credential_source: claude || grok || gemini ? "environment" : "profile_file",
					template_id: "streaming-companion",
				},
				restart_required: true,
			},
		});
	});
	await page.route("**/api/v1/control/snapshot", async (route) => route.fulfill({ json: emptySnapshot }));
	await page.route("**/api/v1/control/restart", async (route) => {
		restartRequest = route.request().postDataJSON();
		await route.fulfill({ json: { new_pid: 4321 } });
	});

	await page.goto(`/gui/${tokenQuery()}#ai`);
	const panel = page.getByRole("region", { name: "AIセットアップ" });
	await expect(panel.getByRole("heading", { name: "AIアシスタント" })).toBeVisible();
	await expect(panel.getByLabel("OpenAI model")).toHaveValue("gpt-6-luna");
	await expect(panel.locator("#desktop-ai-models option")).toHaveCount(4);
	const participation = panel.getByRole("combobox", {name:/会話への参加/});
	await expect(participation).toHaveValue("conversation");
	await participation.selectOption("watch");
	await expect(panel.getByText(/最後の発言から応答/)).toBeVisible();
	await participation.selectOption("active");
	await expect(panel.getByText(/感想にも短く相槌/)).toBeVisible();
	await participation.selectOption("conversation");
	await participation.locator("..").screenshot({path:testInfo.outputPath("participation.png")});
	await panel.getByLabel("OpenAI model").fill("gpt-6.3-astra");
	await panel.getByLabel("表示名").fill("Kalt'sit Pseudo");
	await expect(panel.getByLabel("環境変数名")).toHaveValue("VAC_OPENAI_API_KEY");
	await panel.getByRole("combobox", { name: "AIサービス" }).selectOption("gemini");
	await expect(panel.getByLabel("環境変数名")).toHaveValue("VAC_GEMINI_API_KEY");
	await panel.getByLabel("Gemini モデル").selectOption("gemini-4-carbon");
	await panel.getByLabel("APIキーの取得方法").selectOption("inline");
	await expect(panel.getByRole("alert").filter({hasText:"平文"})).toBeVisible();
	await panel.getByLabel("Gemini API key").fill("discard-on-switch");
	await panel.getByRole("combobox", { name: "AIサービス" }).selectOption("xai");
	await expect(panel.getByLabel("環境変数名")).toHaveValue("VAC_XAI_API_KEY");
	await expect(panel.getByLabel("Grok モデル")).toHaveValue("grok-4.7");
	await panel.getByLabel("Grok モデル").selectOption("grok-4.3");
	await panel.getByLabel("APIキーの取得方法").selectOption("file");
	await expect(panel.getByLabel("Grok API key")).toHaveValue("");
	await panel.getByLabel("Grok API key").fill("discard-xai-on-switch");
	await panel.getByRole("combobox", { name: "AIサービス" }).selectOption("openai");
	await panel.getByLabel("OpenAI model").fill("gpt-6.3-astra");
	await panel.getByLabel("APIキーの取得方法").selectOption("file");
	await expect(panel.getByLabel("OpenAI API key")).toHaveValue("");
	if (claude) {
		await panel.getByRole("combobox", { name: "AIサービス" }).selectOption("anthropic");
		await expect(panel.getByLabel("Claude モデル")).toHaveValue("claude-haiku-5-5");
		await expect(panel.getByLabel("Claude モデル").locator("option")).toHaveCount(4);
		await expect(panel.getByLabel("環境変数名")).toHaveValue("VAC_ANTHROPIC_API_KEY");
		await panel.getByLabel("Claude モデル").selectOption("claude-sonnet-5-5");
	} else if (grok) {
		await panel.getByRole("combobox", { name: "AIサービス" }).selectOption("xai");
		await panel.getByLabel("Grok モデル").selectOption("grok-4.3");
	} else if (gemini) {
		await panel.getByRole("combobox", { name: "AIサービス" }).selectOption("gemini");
		await panel.getByLabel("Gemini モデル").selectOption("gemini-4-neon");
		await panel.getByLabel("環境変数名").fill("TEST_GOOGLE_VAR");
	} else {
		await panel.getByLabel("OpenAI API key").fill("sk-test-secret");
	}
	if (provider === "OpenAI") {
        await panel.getByLabel("会話のテンポ").selectOption({label:"短め（配信向け）"});
        await panel.getByLabel("会話の履歴").selectOption("64");
        await panel.getByLabel("会話への参加").selectOption("watch");
        await expect(panel.getByLabel("会話のテンポ")).toBeDisabled();
        await panel.getByLabel("会話への参加").selectOption("conversation");
        await panel.getByLabel("会話のテンポ").scrollIntoViewIfNeeded();
        await panel.getByLabel("会話のテンポ").evaluate(el=>el.scrollIntoView({block:"center"}));
        await page.screenshot({path:testInfo.outputPath("tempo.png")});
		const gestures = panel.getByLabel("会話中のしぐさ");
		await expect(gestures.locator("option:checked")).toHaveText("標準");
		await gestures.selectOption({ label: "豊か（うなずき・表情）" });
		await gestures.evaluate(el => el.scrollIntoView({ block: "center" }));
		await page.screenshot({ path: testInfo.outputPath("gestures.png") });
    }
    await panel.getByLabel("Twitchコメント").check();
	await panel.getByLabel("AvatarLink ID").fill("companion_avatar");
	await panel.getByLabel("UNMF/Z base key").fill("un-motion/frame/companion-avatar");
	await panel.getByLabel("接続先へ実際に出力する").check();
	await panel.getByRole("button", { name: "保存して適用へ…" }).click();

	await expect.poll(() => setupRequest).not.toBeNull();
	if (claude || gemini || grok) expect(setupRequest).not.toHaveProperty("api_key");
	expect(setupRequest).toEqual(
		expect.objectContaining({
			persona_id: "companion",
			display_name: "Kalt'sit Pseudo",
			...(claude ? {model: "claude-sonnet-5-5", api_key_env: "VAC_ANTHROPIC_API_KEY", api_key_source: "environment"} : grok ? {model: "grok-4.3", api_key_env: "VAC_XAI_API_KEY", api_key_source: "environment"} : gemini
				? {model: "gemini-4-neon", api_key_env: "TEST_GOOGLE_VAR", api_key_source: "environment"}
				: {model: "gpt-6.3-astra", api_key: "sk-test-secret", api_key_source: "file"}),
			observe_triggers: ["user", "twitch.chat"],
			response_policy: "conversation",
			avatar_actions: true,
			avatar_link_id: "companion_avatar",
			avatar_base_key: "un-motion/frame/companion-avatar",
			avatar_publish: true,
		})
	);
	if (provider === "OpenAI") expect(setupRequest).toMatchObject({ concise_turns: true, memory_capacity: 64, expressive_gestures: true });
	else {
		expect(setupRequest).not.toHaveProperty("memory_capacity");
		expect(setupRequest).not.toHaveProperty("expressive_gestures");
		expect(setupRequest).not.toHaveProperty("concise_turns");
	}
	expect(restartRequest).toBeNull();
	const confirmation = page.getByRole("dialog", { name: "このVACを再起動して適用" });
	await confirmation.getByRole("button", { name: "再起動", exact: true }).click();
	await expect.poll(() => restartRequest).toEqual({ graceful_ms: 800 });
	const screenshot = await page.screenshot({ fullPage: true, path: testInfo.outputPath("desktop-ai-setup.png") });
	expect(screenshot.byteLength).toBeGreaterThan(15_000);
});
