import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
	await page.goto("/login");
	await page.locator('input[type="email"]').fill("admin@oxploy.com");
	await page.locator('input[type="password"]').fill("adminadmin");
	await page.getByRole("button", { name: /login/i }).click();
	await page.waitForURL(/\/dashboard/, { timeout: 10000 });
});

test.describe("Docker Page", () => {
	test("docker page shows container tabs", async ({ page }) => {
		await page.getByRole("button", { name: /^Docker$/i }).first().click();
		await expect(page).toHaveURL(/\/dashboard\/docker/);
		await expect(page.getByRole("button", { name: "Containers" })).toBeVisible();
		await expect(page.getByRole("button", { name: "Images" })).toBeVisible();
		await expect(page.getByRole("button", { name: "Networks" })).toBeVisible();
		await expect(page.getByRole("button", { name: "Volumes" })).toBeVisible();
	});

	test("containers tab shows container list", async ({ page }) => {
		await page.getByRole("button", { name: /^Docker$/i }).first().click();
		await page.waitForTimeout(2000);
		await expect(page.getByRole("cell", { name: /oxploy/i }).first()).toBeVisible();
	});

	test("can switch to images tab", async ({ page }) => {
		await page.getByRole("button", { name: /^Docker$/i }).first().click();
		await page.getByRole("button", { name: "Images" }).click();
		await page.waitForTimeout(1000);
		const hasImages = await page.getByText(/no images/i).isVisible().catch(() => false);
		const hasTable = await page.getByRole("table").isVisible().catch(() => false);
		expect(hasImages || hasTable).toBeTruthy();
	});

	test("can switch to networks tab", async ({ page }) => {
		await page.getByRole("button", { name: /^Docker$/i }).first().click();
		await page.getByRole("button", { name: "Networks" }).click();
		await page.waitForTimeout(1000);
		const hasNetworks = await page.getByText(/no networks/i).isVisible().catch(() => false);
		const hasTable = await page.getByRole("table").isVisible().catch(() => false);
		expect(hasNetworks || hasTable).toBeTruthy();
	});

	test("can switch to volumes tab", async ({ page }) => {
		await page.getByRole("button", { name: /^Docker$/i }).first().click();
		await page.getByRole("button", { name: "Volumes" }).click();
		await page.waitForTimeout(1000);
		const hasVolumes = await page.getByText(/no volumes/i).isVisible().catch(() => false);
		const hasTable = await page.getByRole("table").isVisible().catch(() => false);
		expect(hasVolumes || hasTable).toBeTruthy();
	});
});
