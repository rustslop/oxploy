import { expect, test } from "@playwright/test";
import { SESSION } from "./session";
import { open, stack } from "./stack";

test.use({ storageState: { cookies: [], origins: [] } });

// The admin signs in once; the projects that depend on this one start signed in.
test("the admin is signed in", async ({ page }) => {
	await open(page, "");
	await page.getByLabel("Email").fill(stack.email);
	await page.getByLabel("Password").fill(stack.password);
	await page.getByRole("button", { name: "Login", exact: true }).click();
	await expect(page).toHaveURL(/\/dashboard$/);
	await page.context().storageState({ path: SESSION });
});
