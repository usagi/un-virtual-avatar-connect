import { expect, test } from "@playwright/test";

import { tokenQuery } from "./fixtures";

const THEMES = ["standard", "dark-crimson", "light-silver", "soft-cute"] as const;

test.describe("GUI visual regression", () => {
	for (const theme of THEMES) {
		test(`settings surface baseline: ${theme}`, async ({ page, browserName }) => {
			await page.setViewportSize({ width: 1366, height: 768 });
			await page.addInitScript(
				({ storageKey, themeId }) => {
					window.localStorage.setItem(storageKey, themeId);
				},
				{ storageKey: "vac.gui.theme", themeId: theme }
			);

			await page.goto(`/gui/${tokenQuery()}#settings`);
			await expect(page.locator("html")).toHaveAttribute("data-vac-theme", theme);
			await expect(page.getByRole("heading", { name: "テーマ" })).toBeVisible({ timeout: 15_000 });

			const choices = page.getByRole("group", { name: "GUI テーマ" });
			await expect(choices.getByRole("button", { pressed: true })).toHaveCount(1);
			// Screenshot baselines are recorded on Windows Chromium.
			if (process.platform !== "win32" || browserName !== "chromium") return;
			// Snap the crop origin to a device pixel. Fractional offsets from the
			// heading above otherwise shift the entire snapshot by one pixel.
			await choices.evaluate((element) => {
				const { y } = element.getBoundingClientRect();
				element.style.position = "relative";
				element.style.top = `${Math.round(y) - y}px`;
			});
			await expect(choices).toHaveScreenshot(`settings-${theme}.png`, {
				animations: "disabled",
				caret: "hide",
				maxDiffPixelRatio: 0.01,
			});
		});
	}
});
