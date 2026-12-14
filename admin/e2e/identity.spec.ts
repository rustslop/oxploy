import { expect, request, test } from "@playwright/test";
import { openService } from "./service";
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

// P17.S09 (UI-027): with step-up confirmation on, a destructive action from the page
// (removing a variable) is held until the password is confirmed in the prompt, and
// then goes through. Step-up is turned off again whatever happens, for later specs.
test("a destructive action asks for the step-up confirmation and then goes through", async ({
	page,
}) => {
	test.setTimeout(180_000);

	const enabled = await page.request.put(`${stack.url}/api/v1/settings/step-up`, {
		data: { enabled: true },
		timeout: 30_000,
	});
	expect(enabled.ok(), await enabled.text()).toBe(true);

	try {
		const applications = await page.request.get(`${stack.url}/api/v1/applications`, {
			timeout: 30_000,
		});
		const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
		const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
		expect(application, "the stack's application is listed").toBeTruthy();

		const written = await page.request.post(
			`${stack.url}/api/v1/applications/${application!.id}/env-vars`,
			{ data: { key: "E2E_STEPUP", value: "1" }, timeout: 30_000 },
		);
		expect(written.ok(), await written.text()).toBe(true);

		await openService(page, stack.application);
		await page.getByRole("tab", { name: "Environment", exact: true }).click();
		await expect(page.getByText("E2E_STEPUP", { exact: true }).first()).toBeVisible({
			timeout: 30_000,
		});

		await page.getByRole("button", { name: "Remove E2E_STEPUP" }).click({ timeout: 30_000 });
		await page.getByLabel("Type E2E_STEPUP to confirm").fill("E2E_STEPUP");
		await page.getByRole("button", { name: "Remove", exact: true }).click({ timeout: 30_000 });

		await expect(page.getByRole("heading", { name: "Confirm it is you" })).toBeVisible({
			timeout: 30_000,
		});
		await page.getByLabel("Password").fill(stack.password);
		await page.getByRole("button", { name: "Confirm", exact: true }).click({ timeout: 30_000 });

		await expect(page.getByText("E2E_STEPUP", { exact: true }).first()).toBeHidden({
			timeout: 30_000,
		});
	} finally {
		const disabled = await page.request
			.put(`${stack.url}/api/v1/settings/step-up`, {
				data: { enabled: false },
				timeout: 30_000,
			})
			.catch(() => null);
		expect(disabled?.ok(), "step-up is turned off again").toBe(true);
	}
});