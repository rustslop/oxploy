import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test.use({ storageState: { cookies: [], origins: [] } });

test("the sign-in page signs the admin in", async ({ page }) => {
	await open(page, "");
	await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
	await page.getByLabel("Email").fill(stack.email);
	await page.getByLabel("Password").fill(stack.password);
	await page.getByRole("button", { name: "Login", exact: true }).click();
	await expect(page).toHaveURL(/\/dashboard$/);
	await expect(page.getByRole("heading", { name: "Welcome back" })).toBeVisible();
});
