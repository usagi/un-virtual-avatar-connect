/**
 * Shared helpers for Phase ν Playwright specs.
 *
 * - TOKEN must stay in sync with conf.fixture.e2e.toml `[control_api].bearer_token`.
 * - authHeader() / tokenQuery() are the two ways the GUI accepts Bearer tokens:
 *   HTTP Authorization header for REST, and `?token=...` query for WebSocket
 *   (browsers cannot attach Authorization to ws:// upgrade). We mirror both in
 *   the specs so any future regression on either path is caught.
 */

import { expect, type Page } from "@playwright/test";

export const TOKEN = "e2e-fixture-token";

export function authHeader(): Record<string, string> {
	return { Authorization: `Bearer ${TOKEN}` };
}

/** Returns `?token=<TOKEN>` (URL-safe) for attaching to a navigation URL. */
export function tokenQuery(): string {
	return `?token=${encodeURIComponent(TOKEN)}`;
}

export async function openFlowgraphStudio(page: Page): Promise<void> {
	await expect(page.getByRole("heading", { name: "Flowgraph Studio" })).toBeVisible({ timeout: 15_000 });
}

declare global {
	interface Window {
		recordBundle(bytes: number[]): Promise<void>;
	}
}

// WebKit omits Blob payloads from intercepted requests. Observe the original
// Blob at fetch time as well, without replacing the request or its body.
export async function observeBundle(page: Page) {
	if (page.context().browser()?.browserType().name() !== "webkit") return (body: Buffer | null) => body;
	let sent: Buffer | null = null;
	await page.exposeFunction("recordBundle", (bytes: number[]) => { sent = Buffer.from(bytes); });
	await page.addInitScript(() => {
		const fetch = window.fetch.bind(window);
		window.fetch = async (input, init) => {
			const url = input instanceof Request ? input.url : String(input);
			if (new URL(url, location.href).pathname === "/api/v1/control/desktop/profiles/import-bundle" && init?.body instanceof Blob) {
				const bytes = new Uint8Array(await init.body.arrayBuffer());
				await window.recordBundle(Array.from(bytes));
			}
			return fetch(input, init);
		};
	});
	return (body: Buffer | null) => body?.length ? body : sent;
}
