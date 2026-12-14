import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S08/S23: the Notifications page lists a channel made through the API and shows the
// weekly digest, routing rules and test-all controls.
test("the Notifications page lists a channel and shows digest, routes and test-all", async ({ page }) => {
	test.setTimeout(120_000);
	const created = await page.request.post(`${stack.url}/api/v1/notifications/slack`, {
		data: { name: "E2E Slack", webhook_url: "https://hooks.slack.com/services/e2e" },
	});
	const channelBody = (await created.json()) as { channel_id?: string; notification_id?: string };
	expect(created.ok(), "the channel is made").toBe(true);
	let channelId = channelBody.channel_id;
	if (!channelId) {
		const channels = await page.request.get(`${stack.url}/api/v1/notifications`);
		const listBody = (await channels.json()) as { data?: { id: string; name?: string }[] } | { id: string; name?: string }[];
		const rows = Array.isArray(listBody) ? listBody : (listBody.data ?? []);
		channelId = rows.find((row) => row.name === "E2E Slack")?.id;
	}
	expect(channelId, "the slack channel has an id").toBeTruthy();

	await open(page, "dashboard/settings/notifications");
	await expect(page.getByRole("heading", { name: "Notifications", exact: true })).toBeVisible();
	await expect(page.getByText("E2E Slack", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Weekly digest" })).toBeVisible();
	await expect(page.getByRole("heading", { name: "Routing rules" })).toBeVisible();
	await expect(page.getByRole("button", { name: "Test all channels" })).toBeVisible();

	// Weekly digest: enabling it and setting its cron from the page is kept (P17.S23).
	const digestSwitch = page.getByRole("checkbox", { name: "Send the weekly digest" });
	await expect(digestSwitch).toBeVisible({ timeout: 30_000 });
	if (!(await digestSwitch.isChecked())) await digestSwitch.click();
	// Fill, then re-fill until the input holds it: a re-render between focus and
	// typing can splice the text into the value that was there.
	const cronInput = page.getByLabel("Cron expression");
	await cronInput.fill("15 3 * * 1", { timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const value = await cronInput.inputValue();
				if (value !== "15 3 * * 1")
					await cronInput.fill("15 3 * * 1", { timeout: 5_000 }).catch(() => {});
				return value;
			},
			{ timeout: 30_000 },
		)
		.toBe("15 3 * * 1");
	await page.getByRole("button", { name: "Save digest settings" }).click();
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/notifications/digest/settings`);
				const body = (await answer.json().catch(() => null)) as { enabled?: boolean; cron_expression?: string } | null;
				return body?.enabled === true && body?.cron_expression === "15 3 * * 1";
			},
			{ timeout: 30_000 },
		)
		.toBe(true);

	// A routing rule made from the page lists its name and the coverage sentence (P17.S23).
	const routesSection = page.locator('section[aria-labelledby="notification-routes"]');
	await routesSection.locator("label", { hasText: "Name" }).last().scrollIntoViewIfNeeded().catch(() => {});
	await routesSection.getByLabel("Name", { exact: true }).fill("E2E route");
	await routesSection.getByLabel("Events", { exact: true }).fill("app_deploy");
	await routesSection.getByLabel("Channel ids", { exact: true }).fill(channelId!);
	await routesSection.getByRole("button", { name: "Make rule" }).click();
	await expect(routesSection.getByText("E2E route", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(routesSection.getByText(/events reach a channel/)).toBeVisible();

	// Test all channels answers with its tally, sent or failed per channel.
	await page.getByRole("button", { name: "Test all channels" }).click();
	await expect(page.getByText(/Sent to \d+ of \d+ channel\(s\); \d+ failed/)).toBeVisible({ timeout: 60_000 });
});