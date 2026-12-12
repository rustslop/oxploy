import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S08/S23: the Notifications page lists a channel made through the API and shows the
// weekly digest, routing rules and test-all controls.
test("the Notifications page lists a channel and shows digest, routes and test-all", async ({ page }) => {
	test.setTimeout(120_000);
	const created = await page.request.post(`${stack.url}/api/v1/notifications/slack`, {
		data: { name: "E2E Slack", webhook_url: "https://hooks.slack.com/services/e2e" },
	});
	expect(created.ok(), await created.text()).toBe(true);

	await open(page, "dashboard/settings/notifications");
	await expect(page.getByRole("heading", { name: "Notifications", exact: true })).toBeVisible();
	await expect(page.getByText("E2E Slack", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Weekly digest" })).toBeVisible();
	await expect(page.getByRole("heading", { name: "Routing rules" })).toBeVisible();
	await expect(page.getByRole("button", { name: "Test all channels" })).toBeVisible();
});