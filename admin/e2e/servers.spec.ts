import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S07/S22: the Servers page opens, picking this host shows its validation - which
// runs from its button and lists its checks - and its traffic analytics, which can be
// switched on from the page and stay on after a reload.
test("the Servers page opens and this host shows validation and traffic analytics", async ({ page }) => {
	test.setTimeout(240_000);
	await open(page, "dashboard/settings/servers");
	await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
	await page.locator("#server-detail-server").selectOption("local");
	await expect(page.getByRole("heading", { name: "Validation" })).toBeVisible({ timeout: 30_000 });

	await page.getByRole("button", { name: /^Validate/ }).click();
	const validationSection = page.locator("section").filter({ has: page.locator("#server-validation") });
	await expect(validationSection.locator("table tbody tr").first()).toBeVisible({ timeout: 60_000 });

	await expect(page.locator("#server-traffic")).toHaveText("Traffic analytics");
	await expect(page.locator("#server-traffic")).toBeVisible();

	const analyticsSwitch = page.getByRole("checkbox", { name: "Count the access log of the proxy" });
	await expect(analyticsSwitch).toBeVisible({ timeout: 30_000 });
	if (!(await analyticsSwitch.isChecked())) await analyticsSwitch.click();
	await page.getByRole("button", { name: "Save analytics settings" }).click();
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/servers/local/traffic`);
				const body = (await answer.json().catch(() => null)) as { enabled?: boolean } | null;
				return body?.enabled === true;
			},
			{ timeout: 30_000 },
		)
		.toBe(true);

	await page.reload();
	await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
	await page.locator("#server-detail-server").selectOption("local");
	await expect(page.getByText(/Analytics are on for this server/)).toBeVisible({ timeout: 30_000 });

	// Counting: a request through the proxy to the application (its domain was
	// made by the requests spec) is counted in its traffic overview once the
	// collector next reads the access log.
	const applications = await page.request.get(`${stack.url}/api/v1/applications`, {
		timeout: 30_000,
	});
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const counted = await page.request.get(`${stack.proxy}/analytics-probe`, {
		headers: { Host: `${stack.application}.e2e.test` },
		timeout: 30_000,
	});
	expect(counted.ok(), "the application answers through the proxy").toBe(true);

	await expect
		.poll(
			async () => {
				const answer = await page.request
					.get(`${stack.url}/api/v1/applications/${application!.id}/traffic`, { timeout: 10_000 })
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as
					| { overview?: { requests?: number } }
					| null;
				return body?.overview?.requests ?? 0;
			},
			{ timeout: 150_000 },
		)
		.toBeGreaterThan(0);
});
