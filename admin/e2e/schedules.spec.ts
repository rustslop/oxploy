import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S22: a schedule made through the API is listed, fires on its cron for the
// application it names, and its run is then listed in its Runs table.
test("a schedule made through the API runs and lists its run", async ({ page }) => {
	test.setTimeout(300_000);
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();

	const created = await page.request.post(`${stack.url}/api/v1/schedules`, {
		data: {
			name: "E2E schedule",
			cron_expression: "* * * * *",
			schedule_type: "application",
			service_id: application!.id,
		},
	});
	const schedule = (await created.json()) as { id: string };
	expect(created.ok(), "the schedule is made").toBe(true);

	await open(page, "dashboard/schedules");
	await expect(page.getByRole("heading", { name: "Schedules", exact: true })).toBeVisible();
	await expect(page.getByText("E2E schedule", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	// A manual run redeploys without writing a run row; only a fired schedule writes one.

	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					`${stack.url}/api/v1/schedules/${schedule.id}/executions`,
				);
				const body = (await answer.json().catch(() => null)) as { data?: unknown[] } | unknown[] | null;
				const rows = Array.isArray(body) ? body : (body?.data ?? []);
				return rows.length;
			},
			{ timeout: 150_000 },
		)
		.toBeGreaterThan(0);

	await page.getByRole("button", { name: "Runs of E2E schedule" }).click();
	await expect(page.getByRole("heading", { name: "Runs", exact: true })).toBeVisible();
	await expect(page.getByText("This schedule has not run yet.")).toBeHidden({ timeout: 30_000 });

	// Stop the every-minute cron so it does not keep redeploying through the later specs.
	const removed = await page.request.delete(`${stack.url}/api/v1/schedules/${schedule.id}`);
	expect(removed.ok(), await removed.text()).toBe(true);
});
