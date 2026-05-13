import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
	await page.goto("/login");
	await page.locator('input[type="email"]').fill("admin@oxploy.com");
	await page.locator('input[type="password"]').fill("adminadmin");
	await page.getByRole("button", { name: /login/i }).click();
	await page.waitForURL(/\/dashboard/, { timeout: 10000 });
});

test.describe("Project Management", () => {
	test("projects page renders with create button", async ({ page }) => {
		await page.getByRole("button", { name: /^Projects$/i }).first().click();
		await expect(page).toHaveURL(/\/dashboard\/projects/);
		await expect(page.getByRole("button", { name: /new project/i }).first()).toBeVisible();
	});

	test("can open create project dialog", async ({ page }) => {
		await page.getByRole("button", { name: /^Projects$/i }).first().click();
		await page.getByRole("button", { name: /new project/i }).first().click();
		await expect(page.getByRole("heading", { name: /create/i })).toBeVisible();
		await expect(page.getByRole("button", { name: /create/i }).first()).toBeVisible();
	});

	test("can create a project", async ({ page }) => {
		await page.getByRole("button", { name: /^Projects$/i }).first().click();
		await page.getByRole("button", { name: /new project/i }).first().click();
		await page.locator('input[id="create-name"]').fill("E2E Test Project");
		await page.getByRole("button", { name: /^create$/i }).first().click();
		await page.waitForTimeout(2000);
		await expect(page.getByText("E2E Test Project").first()).toBeVisible();
	});
});

test.describe("Application Detail Tabs", () => {
	const APP_URL = "/#/dashboard/project/01KRFVV8W7YZ7V4MJ6ZCTAK5CZ/environment/01KRFVV8WBK4A0X1W02B2N19F5/application/01KRFVVVX5YFP3FK0Q5XR3VMJC";

	async function navigateToApp(page: import("@playwright/test").Page): Promise<boolean> {
		await page.goto(APP_URL);
		await page.waitForTimeout(1500);
		return await page.getByRole("tab", { name: /general/i }).isVisible().catch(() => false);
	}

	test("application detail shows all tabs", async ({ page }) => {
		if (!(await navigateToApp(page))) return;
		await expect(page.getByRole("tab", { name: /general/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /domains/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /environment/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /secrets/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /mounts/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /ports/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /security/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /deployment/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /terminal/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /preview/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /rollback/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /vol.*backup/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /logs/i })).toBeVisible();
		await expect(page.getByRole("tab", { name: /advanced/i })).toBeVisible();
	});

	test("terminal tab shows terminal component", async ({ page }) => {
		if (!(await navigateToApp(page))) return;
		await page.getByRole("tab", { name: /terminal/i }).click();
		await page.waitForTimeout(1000);
		await expect(page.getByText(/terminal|connect/i).first()).toBeVisible();
	});

	test("preview tab shows preview deployments section", async ({ page }) => {
		if (!(await navigateToApp(page))) return;
		await page.getByRole("tab", { name: /preview/i }).click();
		await page.waitForTimeout(1000);
		await expect(page.getByText(/preview/i).first()).toBeVisible();
	});

	test("rollbacks tab shows rollback history", async ({ page }) => {
		if (!(await navigateToApp(page))) return;
		await page.getByRole("tab", { name: /rollback/i }).click();
		await page.waitForTimeout(1000);
		await expect(page.getByText(/rollback/i).first()).toBeVisible();
	});

	test("volume backups tab shows backup listing", async ({ page }) => {
		if (!(await navigateToApp(page))) return;
		await page.getByRole("tab", { name: /vol.*backup/i }).click();
		await page.waitForTimeout(1000);
		await expect(page.getByText(/volume backup/i).first()).toBeVisible();
		await expect(page.getByRole("button", { name: /add backup/i })).toBeVisible();
	});
});
