import { expect, test } from "@playwright/test";
import { open } from "./stack";

// P17.S06/S20/S21: the Proxy page opens on the local host with its sections, the rebuild
// button of PRX-020 and the wildcard domain form of DOM-013.
test("the Proxy page opens with the rebuild, wildcard and checks controls", async ({ page }) => {
	test.setTimeout(120_000);
	await open(page, "dashboard/settings/proxy");
	await expect(page.getByRole("heading", { name: "Proxy", exact: true, level: 1 })).toBeVisible();
	await expect(page.getByRole("button", { name: "Rebuild every route" })).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Wildcard domain" })).toBeVisible();
	await expect(page.getByRole("button", { name: "Run the certificate expiry check" })).toBeVisible();
	await expect(page.getByRole("button", { name: "Check proxy versions" })).toBeVisible();
});