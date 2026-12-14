import { expect, request, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S09: the Authentication page opens, and a read-scoped API key made through the API is
// listed on the API Keys page with its scopes - and the key itself reads but cannot write.
test("Authentication opens and a read-scoped key is listed with its scopes", async ({ page }) => {
	test.setTimeout(120_000);
	const created = await page.request.post(`${stack.url}/api/v1/api-keys`, {
		data: { name: "E2E read key", scopes: ["read"] },
	});
	expect(created.ok(), await created.text()).toBe(true);
	const key = ((await created.json()) as { key?: string }).key;
	expect(key, "the created key is answered once").toBeTruthy();

	const scoped = await request.newContext({
		baseURL: stack.url,
		extraHTTPHeaders: { Authorization: `Bearer ${key}` },
	});
	const read = await scoped.get("/api/v1/applications");
	expect(read.ok(), "a read-scoped key can read").toBe(true);
	const write = await scoped.post("/api/v1/projects", { data: { name: "e2e-scoped-write" } });
	expect(write.ok(), "a read-scoped key cannot write").toBe(false);
	await scoped.dispose();

	await open(page, "dashboard/settings/authentication");
	await expect(page.getByRole("heading", { name: "Authentication", exact: true })).toBeVisible();

	await open(page, "dashboard/settings/api-keys");
	await expect(page.getByRole("heading", { name: "API Keys", exact: true })).toBeVisible();
	await expect(page.getByText("E2E read key", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.locator("table").first()).toContainText("read");
});
