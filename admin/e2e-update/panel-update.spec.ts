import { expect, test } from "@playwright/test";

// P17.S10 (UI-020): the Updates page starts a real panel update from its dialog
// with the image typed, follows it through the panel's replacement and ends on
// the done outcome. The panel container is started by scripts/p16-update-proof.sh.
test("the Updates page updates the panel and follows it to done", async ({ page }) => {
	const base = process.env.OXPLOY_UPDATE_URL;
	const email = process.env.OXPLOY_UPDATE_EMAIL;
	const password = process.env.OXPLOY_UPDATE_PASSWORD;
	const image = process.env.OXPLOY_UPDATE_IMAGE;
	expect(base, "the panel URL is given").toBeTruthy();
	expect(email, "the admin email is given").toBeTruthy();
	expect(password, "the admin password is given").toBeTruthy();
	expect(image, "the target image is given").toBeTruthy();

	await page.goto(base! + "/#/");
	await page.getByLabel("Email").fill(email!);
	await page.getByLabel("Password").fill(password!);
	await page.getByRole("button", { name: "Login", exact: true }).click();
	await expect(page).toHaveURL(/\/dashboard$/, { timeout: 30_000 });

	await page.getByRole("button", { name: "Updates", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Updates", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Update the panel", exact: true }).click({
		timeout: 30_000,
	});
	const dialog = page.getByRole("dialog");
	await dialog.getByLabel("Image", { exact: true }).fill(image!, { timeout: 30_000 });
	await dialog.getByRole("button", { name: "Update", exact: true }).click({ timeout: 30_000 });

	await expect(page.getByText(/Updating to/)).toBeVisible({ timeout: 60_000 });
	// The page keeps asking while the panel container is replaced and stops on
	// the record of this update ending done.
	await expect(page.getByText("Done: the panel runs the new version.")).toBeVisible({
		timeout: 240_000,
	});
	await expect(page.getByLabel("Update log")).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("button", { name: "Reload the page", exact: true })).toBeVisible();
});
