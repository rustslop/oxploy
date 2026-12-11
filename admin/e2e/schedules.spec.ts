import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S22: a schedule made through the API is listed, and its Runs table opens (empty until
// it fires).
test("a schedule made through the API lists its runs table", async ({ page }) => {
	test.setTimeout(120_000);
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();

	const created = await page.request.post(`${stack.url}/api/v1/schedules`, {
		data: {
			name: "E2E schedule",
			cron_expression: "0 0 * * *",
			schedule_type: "application",
			service_id: application!.id,
		},
	});
	expect(created.ok(), await created.text()).toBe(true);

	await open(page, "dashboard/schedules");
	await expect(page.getByRole("heading", { name: "Schedules", exact: true })).toBeVisible();
	await expect(page.getByText("E2E schedule", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await page.getByRole("button", { name: "Runs of E2E schedule" }).click();
	await expect(page.getByRole("heading", { name: "Runs", exact: true })).toBeVisible();
	await expect(page.getByText("This schedule has not run yet.")).toBeVisible();
});