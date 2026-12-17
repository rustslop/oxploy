import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P20: the Automation page lists its panels and the main automation resources can
// be created/used through the real admin UI against the running stack.
test("automation page manages procedures, actions, schedules, syncs, repos, webhooks and config", async ({ page }) => {
	test.setTimeout(300_000);

	const apps = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await apps.json()) as { data?: { id: string; name: string }[] };
	const app = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(app, "the stack application is listed").toBeTruthy();

	await open(page, "dashboard/automation");
	await expect(page.getByRole("heading", { name: "Automation", exact: true })).toBeVisible();
	for (const heading of [
		"Procedures",
		"Scripted actions",
		"Batch by name pattern",
		"Schedules",
		"Repo resources",
		"Resource sync",
		"Signed webhooks",
		"Runs",
		"Config as code (TOML)",
		"Copy a resource",
	]) {
		await expect(page.getByRole("heading", { name: heading, exact: true })).toBeVisible();
	}

	// Procedure
	await page.locator("#proc-name").fill("e2e-procedure");
	await page.getByRole("button", { name: "Create procedure", exact: true }).click();
	await expect(page.getByText("Create procedure done.")).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("e2e-procedure", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	// Action
	await page.locator("#action-name").fill("e2e-action");
	await page.getByRole("button", { name: "Create action", exact: true }).click();
	await expect(page.getByText("Create action done.")).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("e2e-action", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	// Schedule (targets the procedure we just created via API lookup)
	const procs = await page.request.get(`${stack.url}/api/v1/automation/procedures`);
	const procsBody = (await procs.json()) as { data?: { id: string; name: string }[] } | { id: string; name: string }[];
	const procRows = Array.isArray(procsBody) ? procsBody : (procsBody.data ?? []);
	const proc = procRows.find((p) => p.name === "e2e-procedure");
	expect(proc, "the created procedure is listed by the API").toBeTruthy();
	await page.locator("#sched-name").fill("e2e-schedule");
	await page.locator("#sched-target-id").fill(proc!.id);
	await page.getByRole("button", { name: "Create schedule", exact: true }).click();
	await expect(page.getByText("Create schedule done.")).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("e2e-schedule", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	// Repo resource
	await page.locator("#repo-name").fill("e2e-repo");
	await page.locator("#repo-url").fill("https://example.invalid/oxploy.git");
	await page.getByRole("button", { name: "Create repo", exact: true }).click();
	await expect(page.getByText("Create repo done.")).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("e2e-repo", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	// Resource sync (UI source) + preview
	await page.locator("#sync-name").fill("e2e-ui-sync");
	await page.getByRole("button", { name: "Create sync", exact: true }).click();
	await expect(page.getByText("Create sync done.")).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("e2e-ui-sync", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	const syncRow = page.locator("div.flex.items-center.justify-between", { hasText: "e2e-ui-sync" }).first();
	await syncRow.getByRole("button", { name: "Preview", exact: true }).click();
	await expect(page.locator("pre")).toContainText('"creates"', { timeout: 30_000 });

	// Webhook
	await page.locator("#hook-name").fill("e2e-webhook");
	await page.locator("#hook-target-id").fill(app!.id);
	await page.getByRole("button", { name: "Create webhook", exact: true }).click();
	await expect(page.getByText("e2e-webhook", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	// Config export
	await page.getByRole("button", { name: "Export all", exact: true }).click();
	await expect
		.poll(async () => page.getByPlaceholder("Exported TOML appears here; paste TOML to import.").inputValue(), { timeout: 30_000 })
		.toContain("version = 1");

	// Copy a resource via the UI
	await page.locator("#copy-id").fill(app!.id);
	await page.locator("#copy-name").fill("e2e-copied-app");
	await page.getByRole("button", { name: "Copy", exact: true }).click();
	await expect(page.getByText("Copied:", { exact: false }).first()).toBeVisible({ timeout: 30_000 });
});
