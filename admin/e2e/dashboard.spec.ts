import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
	await page.goto("/login");
	await page.locator('input[type="email"]').fill("admin@oxploy.com");
	await page.locator('input[type="password"]').fill("adminadmin");
	await page.getByRole("button", { name: /login/i }).click();
	await page.waitForURL(/\/dashboard/, { timeout: 10000 });
});

test.describe("Dashboard", () => {
	test("dashboard shows stats cards", async ({ page }) => {
		await expect(page.getByText(/cpu/i).first()).toBeVisible();
		await expect(page.getByText(/projects/i).first()).toBeVisible();
	});

	test("dashboard shows navigation sidebar", async ({ page }) => {
		await expect(page.getByRole("button", { name: /^Projects$/i }).first()).toBeVisible();
		await expect(page.getByRole("button", { name: /^Docker$/i }).first()).toBeVisible();
		await expect(page.getByRole("button", { name: /Monitoring/i }).first()).toBeVisible();
	});

	test("navigate to Docker page", async ({ page }) => {
		await page.getByRole("button", { name: /^Docker$/i }).first().click();
		await expect(page).toHaveURL(/\/dashboard\/docker/);
	});

	test("navigate to Monitoring page", async ({ page }) => {
		await page.getByRole("button", { name: /Monitoring/i }).first().click();
		await expect(page).toHaveURL(/\/dashboard\/monitoring/);
	});

	test("navigate to Deployments page", async ({ page }) => {
		await page.getByRole("button", { name: /Deployments/i }).first().click();
		await expect(page).toHaveURL(/\/dashboard\/deployments/);
	});

	test("navigate to Swarm page", async ({ page }) => {
		await page.getByRole("button", { name: /^Swarm$/i }).first().click();
		await expect(page).toHaveURL(/\/dashboard\/swarm/);
	});

	test("navigate to Access Logs page", async ({ page }) => {
		await page.getByRole("button", { name: /Access Logs/i }).first().click();
		await expect(page).toHaveURL(/\/dashboard\/access-logs/);
	});
});
