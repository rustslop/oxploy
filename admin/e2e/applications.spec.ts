import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

test("an application's page opens with its sections", async ({ page }) => {
	await openService(page, stack.application);
	await expect(page).toHaveURL(/\/application\/[^/]+$/);
	await expect(page.getByRole("tab")).toHaveText([
		"General",
		"Source",
		"Build",
		"Domains",
		"Environment",
		"Secrets",
		"Mounts",
		"Ports",
		"Security",
		"Resources",
		"Health Check",
		"Health Monitor",
		"Swarm",
		"Hooks",
		"Deployments",
		"Preview",
		"Rollbacks",
		"Vol. Backups",
		"Monitoring",
		"Schedules",
		"Logs",
		"Terminal",
		"Advanced",
	]);
});

// P17.S03/S16/S22: options saved from the application page forms are still shown after a
// reload - the Heroku builder version on Build, a health-check port set and then cleared
// on Health Check (UI-032), the preview settings on Preview, and the health monitor
// policy on Health Monitor. The Swarm stop grace period is cleared through the API and
// shown empty after a reload.
test("options saved from its forms are shown after a reload, and a cleared port stays empty", async ({
	page,
}) => {
	test.setTimeout(180_000);

	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const appId = application!.id;

	const applicationOf = async () => {
		const answer = await page.request.get(`${stack.url}/api/v1/applications/${appId}`);
		return (await answer.json()) as Record<string, unknown> & {
			preview?: { enabled: boolean; limit: number | null };
		};
	};
	const openTab = async (name: string) => {
		await openService(page, stack.application);
		await page.getByRole("tab", { name, exact: true }).click({ timeout: 30_000 });
	};

	// Build: the Heroku builder version saved here is the one shown after a reload.
	await openTab("Build");
	await page.getByLabel("Heroku builder version").fill("24", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Builder" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).heroku_version, { timeout: 30_000 }).toBe("24");
	await openTab("Build");
	await expect(page.getByLabel("Heroku builder version")).toHaveValue("24");

	// Health Check: set the port, then clear it; empty after the second reload (UI-032).
	await openTab("Health Check");
	await page.getByLabel("Port", { exact: true }).fill("8080", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Health Check" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).health_check_port, { timeout: 30_000 }).toBe(8080);
	await page.getByLabel("Port", { exact: true }).fill("", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Health Check" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).health_check_port, { timeout: 30_000 }).toBeNull();
	await openTab("Health Check");
	await expect(page.getByLabel("Port", { exact: true })).toHaveValue("");

	// Swarm: the stop grace period set and cleared through the API (UI-032).
	const setGrace = await page.request.patch(`${stack.url}/api/v1/applications/${appId}`, {
		data: { stop_grace_period_swarm: 30_000_000_000 },
	});
	expect(setGrace.ok(), await setGrace.text()).toBe(true);
	await expect.poll(async () => (await applicationOf()).stop_grace_period_swarm, { timeout: 30_000 })
		.toBe(30_000_000_000);
	const clearGrace = await page.request.patch(`${stack.url}/api/v1/applications/${appId}`, {
		data: { stop_grace_period_swarm: null },
	});
	expect(clearGrace.ok(), await clearGrace.text()).toBe(true);
	await expect.poll(async () => (await applicationOf()).stop_grace_period_swarm, { timeout: 30_000 })
		.toBeNull();
	await openTab("Swarm");
	await expect(page.getByLabel("Stop grace period (nanoseconds)")).toHaveValue("");

});

// P17.S03/S22: the Preview settings and the health monitor policy, saved from their
// tabs, are shown after a reload.
test("preview settings and the health monitor policy are shown after a reload", async ({ page }) => {
	test.setTimeout(180_000);

	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const appId = application!.id;

	const applicationOf = async () => {
		const answer = await page.request.get(`${stack.url}/api/v1/applications/${appId}`);
		return (await answer.json()) as Record<string, unknown> & {
			preview?: { enabled: boolean; limit: number | null };
		};
	};
	const openTab = async (name: string) => {
		await openService(page, stack.application);
		await page.getByRole("tab", { name, exact: true }).click({ timeout: 30_000 });
	};

	// Preview: switch previews on and keep three, shown after a reload.
	await openTab("Preview");
	const previewsSwitch = page.getByRole("checkbox", { name: "Deploy pull requests as previews" });
	await expect(previewsSwitch).toBeVisible({ timeout: 30_000 });
	if (!(await previewsSwitch.isChecked())) await previewsSwitch.click({ timeout: 30_000 });
	await page.getByLabel("Previews to keep").fill("3", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Preview Settings" }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const preview = (await applicationOf()).preview;
				return preview?.enabled === true && preview.limit === 3;
			},
			{ timeout: 30_000 },
		)
		.toBe(true);
	await openTab("Preview");
	await expect(page.getByRole("checkbox", { name: "Deploy pull requests as previews" })).toBeChecked();
	await expect(page.getByLabel("Previews to keep")).toHaveValue("3");

	// Health Monitor: the policy saved here is the one shown after a reload.
	await openTab("Health Monitor");
	const threshold = page.getByLabel("Checks in a row that fail before a restart");
	await threshold.fill("5", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save policy" }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/applications/${appId}/health-monitor`);
				return JSON.stringify(await answer.json().catch(() => null)).includes('"failure_threshold":5');
			},
			{ timeout: 30_000 },
		)
		.toBe(true);
	await openTab("Health Monitor");
	await expect(page.getByLabel("Checks in a row that fail before a restart")).toHaveValue("5");
});

