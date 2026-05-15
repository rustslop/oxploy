import { test, expect } from "@playwright/test";

test.beforeEach(async ({ page }) => {
	await page.goto("/login");
	await page.locator('input[type="email"]').fill("admin@oxploy.com");
	await page.locator('input[type="password"]').fill("adminadmin");
	await page.getByRole("button", { name: /login/i }).click();
	await page.waitForURL(/\/dashboard/, { timeout: 10000 });
});

test.describe("Settings Pages", () => {
	test("profile page renders", async ({ page }) => {
		await page.getByRole("button", { name: /^Profile$/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/profile/);
		await expect(page.getByRole("heading", { name: /profile/i })).toBeVisible();
	});

	test("users page renders with user list", async ({ page }) => {
		await page.getByRole("button", { name: /^Users$/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/users/);
		await expect(page.getByRole("heading", { name: /users/i })).toBeVisible();
		await expect(page.getByRole("cell", { name: /admin@oxploy/ })).toBeVisible();
	});

	test("SSH keys page renders", async ({ page }) => {
		await page.getByRole("button", { name: /SSH/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/ssh-keys/);
		await expect(page.getByRole("heading", { name: /ssh/i })).toBeVisible();
	});

	test("git providers page renders", async ({ page }) => {
		await page.getByRole("button", { name: /Git Providers/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/git-providers/);
		await expect(page.getByRole("heading", { name: /git provider/i })).toBeVisible();
	});

	test("registry page renders", async ({ page }) => {
		await page.getByRole("button", { name: /^Registry$/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/registry/);
		await expect(page.getByRole("heading", { name: /registry/i })).toBeVisible();
	});

	test("notifications page renders", async ({ page }) => {
		await page.getByRole("button", { name: /Notifications/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/notifications/);
		await expect(page.getByRole("heading", { name: /notification/i })).toBeVisible();
	});

	test("certificates page renders", async ({ page }) => {
		await page.getByRole("button", { name: /Certificates/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/certificates/);
		await expect(page.getByRole("heading", { name: /certificate/i })).toBeVisible();
	});

	test("servers page renders", async ({ page }) => {
		await page.getByRole("button", { name: /^Servers$/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/servers/);
		await expect(page.getByRole("heading", { name: /server/i })).toBeVisible();
	});

	test("servers page shows add server button", async ({ page }) => {
		await page.getByRole("button", { name: /^Servers$/i }).first().click();
		await page.waitForTimeout(1000);
		await expect(page.getByRole("button", { name: /add server/i }).first()).toBeVisible();
	});

	test("S3 destinations page renders", async ({ page }) => {
		await page.getByRole("button", { name: /S3/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/destinations/);
		await expect(page.getByRole("heading", { name: /s3|storage|destination/i })).toBeVisible();
	});
});

test.describe("Other Pages", () => {
	test("schedules page renders", async ({ page }) => {
		await page.getByRole("button", { name: /^Schedules$/i }).first().click();
		await expect(page).toHaveURL(/\/schedules/);
		await expect(page.getByRole("heading", { name: /schedule/i })).toBeVisible();
	});

	test("swarm page renders", async ({ page }) => {
		await page.getByRole("button", { name: /^Swarm$/i }).first().click();
		await expect(page).toHaveURL(/\/swarm/);
		await expect(page.getByRole("heading", { name: /swarm/i })).toBeVisible();
	});

	test("web server page renders", async ({ page }) => {
		await page.getByRole("button", { name: /Web Server/i }).first().click();
		await expect(page).toHaveURL(/\/settings\/server/);
		await expect(page.getByRole("heading", { name: /web server/i })).toBeVisible();
	});

	test("access logs page renders", async ({ page }) => {
		await page.getByRole("button", { name: /Access Logs/i }).first().click();
		await expect(page).toHaveURL(/\/access-logs/);
	});
});
