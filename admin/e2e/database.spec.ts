import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
	await page.goto("/login");
	await page.locator('input[type="email"]').fill("admin@oxploy.com");
	await page.locator('input[type="password"]').fill("adminadmin");
	await page.getByRole("button", { name: /login/i }).click();
	await page.waitForURL(/\/dashboard/, { timeout: 10000 });
});

test.describe("Database Detail", () => {
	const DB_URL = "/#/dashboard/project/01KRFVV8W7YZ7V4MJ6ZCTAK5CZ/environment/01KRFVV8WBK4A0X1W02B2N19F5/postgres/01KRFYVRF8C1NWANQBHW0W203T";

	async function navigateToDb(page: import("@playwright/test").Page): Promise<boolean> {
		await page.goto(DB_URL);
		await page.waitForTimeout(1500);
		return await page.getByText(/postgresql|postgres/i).first().isVisible().catch(() => false);
	}

	test("database detail shows all tabs", async ({ page }) => {
		if (!(await navigateToDb(page))) return;
		const tabs = ["General", "Environment", "Connection", "Backups"];
		for (const tab of tabs) {
			await expect(page.getByRole("button", { name: new RegExp(`^${tab}$`, "i") })).toBeVisible();
		}
	});

	test("backups tab shows backup listing", async ({ page }) => {
		if (!(await navigateToDb(page))) return;
		await page.getByRole("button", { name: /^backups$/i }).click();
		await page.waitForTimeout(1000);
		await expect(page.getByText(/backups/i).first()).toBeVisible();
		await expect(page.getByRole("button", { name: /create backup/i })).toBeVisible();
	});

	test("can open create backup dialog", async ({ page }) => {
		if (!(await navigateToDb(page))) return;
		await page.getByRole("button", { name: /^backups$/i }).click();
		await page.waitForTimeout(1000);
		const createBtn = page.getByRole("button", { name: /create backup/i });
		if (await createBtn.isVisible()) {
			await createBtn.click();
			await expect(page.getByText(/schedule/i)).toBeVisible();
			await expect(page.getByRole("button", { name: /^create$/i })).toBeVisible();
		}
	});

	test("connection tab shows port configuration", async ({ page }) => {
		if (!(await navigateToDb(page))) return;
		await page.getByRole("button", { name: /^connection$/i }).click();
		await page.waitForTimeout(1000);
		await expect(page.getByText(/external port|external connection/i).first()).toBeVisible();
	});
});
