import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test.use({ storageState: { cookies: [], origins: [] } });

test("the sign-in page signs the admin in", async ({ page }) => {
	test.setTimeout(60_000);
	await open(page, "");
	await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
	await page.getByLabel("Email").fill(stack.email);
	await page.getByLabel("Password").fill(stack.password);
	await page.getByRole("button", { name: "Login", exact: true }).click();
	// The same wait as setup.ts: the sign-in is an Argon2 verification, and this one
	// runs beside the other specs rather than alone.
	await expect(page).toHaveURL(/\/dashboard$/, { timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Welcome back" })).toBeVisible();
});
