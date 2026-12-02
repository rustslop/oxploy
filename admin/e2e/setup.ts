import { expect, test } from "@playwright/test";
import { SESSION } from "./session";
import { open, stack } from "./stack";

test.use({ storageState: { cookies: [], origins: [] } });

// The admin signs in once; the projects that depend on this one start signed in.
test("the admin is signed in", async ({ page }) => {
	test.setTimeout(60_000);
	await open(page, "");
	await page.getByLabel("Email").fill(stack.email);
	await page.getByLabel("Password").fill(stack.password);
	await page.getByRole("button", { name: "Login", exact: true }).click();
	// Signing in verifies the password with Argon2, which took 6.7 to 6.9 seconds per
	// request on the Docker test bed (software-emulated VM) on an idle host, against the
	// 10 seconds an expectation gets by default. The next page also has to load.
	await expect(page).toHaveURL(/\/dashboard$/, { timeout: 30_000 });
	await page.context().storageState({ path: SESSION });
});
