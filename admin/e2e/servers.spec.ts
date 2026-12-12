import { expect, test } from "@playwright/test";
import { open } from "./stack";

// P17.S07/S22: the Servers page opens, and picking this host shows its validation and the
// traffic analytics section (the metrics agent itself is for remote servers only).
test("the Servers page opens and this host shows validation and traffic analytics", async ({ page }) => {
	test.setTimeout(120_000);
	await open(page, "dashboard/settings/servers");
	await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
	await page.locator("#server-detail-server").selectOption("local");
	await expect(page.getByRole("heading", { name: "Validation" })).toBeVisible({ timeout: 30_000 });
	await expect(page.locator("#server-traffic")).toHaveText("Traffic analytics");
	await expect(page.locator("#server-traffic")).toBeVisible();
});