import { expect, test } from "@playwright/test";
import { open } from "./stack";

// P16.S14: the header shows the maturity label of the page's feature.
// The AI page is Beta in the registry with a reason; Notifications has
// no feature in the sidebar registry entry, so it shows nothing.

test("a Beta feature shows its label and reason beside the page name", async ({ page }) => {
	await open(page, "dashboard/settings/ai");
	const label = page.locator('[data-maturity="beta"][data-feature="ai"]');
	await expect(label).toBeVisible();
	await expect(label).toContainText("Beta");
	await expect(label).toContainText(
		"AI providers, the analysis of logs and suggestions for a compose are built",
	);
});

test("a page with no Beta or Experimental feature shows no label", async ({ page }) => {
	await open(page, "dashboard/settings/notifications");
	await expect(
		page.getByRole("heading", { name: "Notifications", exact: true }).first(),
	).toBeVisible();
	await expect(page.locator("[data-maturity]")).toHaveCount(0);
});
