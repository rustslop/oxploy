import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
	await page.goto("/login");
	await page.locator('input[type="email"]').fill("admin@oxploy.com");
	await page.locator('input[type="password"]').fill("adminadmin");
	await page.getByRole("button", { name: /login/i }).click();
	await page.waitForURL(/\/dashboard/, { timeout: 10000 });
});

test.describe("Monitoring Page", () => {
	test("monitoring page shows header and controls", async ({ page }) => {
		await page.getByRole("button", { name: /^Monitoring$/i }).first().click();
		await page.waitForTimeout(1000);
		await expect(page.getByRole("heading", { name: /monitoring/i })).toBeVisible();
		await expect(page.getByRole("button", { name: /pause|resume/i })).toBeVisible();
	});

	test("monitoring page shows stat cards", async ({ page }) => {
		await page.getByRole("button", { name: /^Monitoring$/i }).first().click();
		await page.waitForTimeout(2000);
		await expect(page.getByText(/cpu usage/i).first()).toBeVisible();
		await expect(page.getByText(/memory usage/i).first()).toBeVisible();
		await expect(page.getByText(/disk usage/i).first()).toBeVisible();
	});

	test("monitoring page shows container stats section", async ({ page }) => {
		await page.getByRole("button", { name: /^Monitoring$/i }).first().click();
		await page.waitForTimeout(2000);
		await expect(page.getByText(/container stats/i)).toBeVisible();
	});

	test("monitoring page shows charts", async ({ page }) => {
		await page.getByRole("button", { name: /^Monitoring$/i }).first().click();
		await page.waitForTimeout(2000);
		await expect(page.getByText(/cpu usage/i).first()).toBeVisible();
		await expect(page.getByText(/network/i).first()).toBeVisible();
	});

	test("can pause and resume polling", async ({ page }) => {
		await page.getByRole("button", { name: /^Monitoring$/i }).first().click();
		await page.waitForTimeout(1500);
		const pauseBtn = page.getByRole("button", { name: /pause/i });
		if (await pauseBtn.isVisible()) {
			await pauseBtn.click();
			await expect(page.getByRole("button", { name: /resume/i })).toBeVisible();
			await page.getByRole("button", { name: /resume/i }).click();
			await expect(page.getByRole("button", { name: /pause/i })).toBeVisible();
		}
	});
});
