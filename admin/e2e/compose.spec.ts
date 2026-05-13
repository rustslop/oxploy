import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
	await page.goto("/login");
	await page.locator('input[type="email"]').fill("admin@oxploy.com");
	await page.locator('input[type="password"]').fill("adminadmin");
	await page.getByRole("button", { name: /login/i }).click();
	await page.waitForURL(/\/dashboard/, { timeout: 10000 });
});

test.describe("Compose Creation", () => {
	test("can open create compose dialog", async ({ page }) => {
		await page.getByRole("button", { name: /^Projects$/i }).first().click();
		await page.waitForTimeout(1000);
		const projectBtn = page.getByRole("button", { name: /^Test Project\b/i }).first();
		if (await projectBtn.isVisible()) {
			await projectBtn.click();
			await page.waitForTimeout(2000);
			await page.getByRole("button", { name: /create service/i }).first().click();
			await page.getByRole("menuitem", { name: /compose/i }).click();
			await expect(page.getByRole("heading", { name: /create compose/i })).toBeVisible();
			await expect(page.locator("#compose-name")).toBeVisible();
			await expect(page.getByRole("button", { name: /create compose/i }).first()).toBeVisible();
		}
	});

	test("can create a compose service", async ({ page }) => {
		await page.getByRole("button", { name: /^Projects$/i }).first().click();
		await page.waitForTimeout(1000);
		const projectBtn = page.getByRole("button", { name: /^Test Project\b/i }).first();
		if (await projectBtn.isVisible()) {
			await projectBtn.click();
			await page.waitForTimeout(2000);
			await page.getByRole("button", { name: /create service/i }).first().click();
			await page.getByRole("menuitem", { name: /compose/i }).click();

			const composeName = "e2e-compose-" + Date.now();
			await page.locator("#compose-name").fill(composeName);
			await page.locator("#compose-content").fill('services:\n  web:\n    image: nginx:alpine\n    ports:\n      - "8080:80"');
			await page.getByRole("button", { name: /create compose/i }).first().click();
			await page.waitForTimeout(2000);

			await expect(page.getByText(composeName).first()).toBeVisible();
		}
	});
});

test.describe("Compose Detail Tabs", () => {
	const COMPOSE_URL = "/#/dashboard/project/01KRFVV8W7YZ7V4MJ6ZCTAK5CZ/environment/01KRFVV8WBK4A0X1W02B2N19F5/compose/01KRFYVRE8C1NWANQBHW0W203T";

	async function navigateToComposeDetail(page: import("@playwright/test").Page) {
		await page.goto(COMPOSE_URL);
		// Wait for the page to fully load - data must be fetched before tabs are interactive
		await page.getByRole("heading", { name: /test-compose|Loading/i }).waitFor({ state: "visible", timeout: 10000 });
		await page.getByRole("tab", { name: /general/i }).waitFor({ state: "visible", timeout: 10000 });
		// Extra wait for Svelte component initialization
		await page.waitForTimeout(1000);
		return true;
	}

	async function clickTab(page: import("@playwright/test").Page, name: RegExp) {
		const tab = page.getByRole("tab", { name });
		await tab.click();
		await page.waitForTimeout(500);
	}

	test("general tab shows service info", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await expect(page.getByRole("tab", { name: /general/i })).toBeVisible();
		await expect(page.getByText(/service info/i)).toBeVisible();
	});

	test("compose file tab shows editor", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /compose file/i);
		await expect(page.getByText(/docker compose file/i).first()).toBeVisible();
		await expect(page.getByRole("button", { name: /save/i }).first()).toBeVisible();
		await expect(page.getByRole("button", { name: /reset/i }).first()).toBeVisible();
	});

	test("containers tab renders", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /containers/i);
		await expect(page.getByRole("tab", { name: /containers/i, selected: true })).toBeVisible();
	});

	test("deployments tab renders", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /deployments/i);
		await expect(page.getByRole("tab", { name: /deployments/i, selected: true })).toBeVisible();
	});

	test("domains tab shows add button", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /domains/i);
		await expect(page.getByRole("button", { name: /add domain/i }).first()).toBeVisible();
	});

	test("environment tab shows add and save buttons", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /environment/i);
		await expect(page.getByRole("button", { name: /^add$/i })).toBeVisible();
		await expect(page.getByRole("button", { name: /^save$/i })).toBeVisible();
	});

	test("logs tab shows deployment selector", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /logs/i);
		await expect(page.getByText(/deployment logs/i).first()).toBeVisible();
	});

	test("advanced tab shows settings form", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /advanced/i);
		await expect(page.getByText(/advanced settings/i).first()).toBeVisible();
		await expect(page.getByRole("button", { name: /save advanced/i })).toBeVisible();
	});

	test("terminal tab shows terminal component", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /terminal/i);
		await page.waitForTimeout(1000);
		await expect(page.getByText(/terminal|server/i).first()).toBeVisible();
	});

	test("backups tab shows create backup button", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /^backups$/i);
		await page.waitForTimeout(1000);
		await expect(page.getByRole("button", { name: /create backup/i })).toBeVisible();
	});

	test("volume backups tab shows add backup button", async ({ page }) => {
		if (!(await navigateToComposeDetail(page))) return;

		await clickTab(page, /vol.*backup/i);
		await page.waitForTimeout(1000);
		await expect(page.getByRole("button", { name: /add backup/i })).toBeVisible();
	});
});
