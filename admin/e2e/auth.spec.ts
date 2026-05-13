import { test, expect } from "@playwright/test";

const TEST_EMAIL = "admin@oxploy.com";
const TEST_PASSWORD = "adminadmin";

test.describe("Authentication", () => {
	test("login page renders correctly", async ({ page }) => {
		await page.goto("/login");
		await expect(page.getByRole("heading", { name: /sign in/i })).toBeVisible();
		await expect(page.locator('input[type="email"]')).toBeVisible();
		await expect(page.locator('input[type="password"]')).toBeVisible();
		await expect(page.getByRole("button", { name: /login/i })).toBeVisible();
	});

	test("login with valid credentials", async ({ page }) => {
		await page.goto("/login");
		await page.locator('input[type="email"]').fill(TEST_EMAIL);
		await page.locator('input[type="password"]').fill(TEST_PASSWORD);
		await page.getByRole("button", { name: /login/i }).click();
		await page.waitForURL(/\/dashboard/, { timeout: 10000 });
		await expect(page).toHaveURL(/\/dashboard/);
	});

	test("login with invalid credentials shows error", async ({ page }) => {
		await page.goto("/login");
		await page.locator('input[type="email"]').fill("wrong@example.com");
		await page.locator('input[type="password"]').fill("wrongpassword");
		await page.getByRole("button", { name: /login/i }).click();
		await expect(page.getByText(/invalid|unauthorized|error|401/i)).toBeVisible({ timeout: 5000 });
	});

	test("register page link is visible", async ({ page }) => {
		await page.goto("/login");
		await expect(page.getByRole("link", { name: /create an account/i })).toBeVisible();
	});

	test("forgot password link is visible", async ({ page }) => {
		await page.goto("/login");
		await expect(page.getByRole("link", { name: /lost your password/i })).toBeVisible();
	});
});
