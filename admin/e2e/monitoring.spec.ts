import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test("the monitoring page shows the throwaway host", async ({ page }) => {
	await open(page, "dashboard/monitoring");
	await expect(page.getByRole("heading", { name: "Monitoring", exact: true })).toBeVisible();
	for (const card of ["CPU Usage", "Memory Usage", "Disk Usage", "Container Stats"]) {
		await expect.soft(page.getByText(card, { exact: true }).first()).toBeVisible();
	}
});

// P17.S22: alert thresholds saved from the Monitoring page are kept, and a test alert answers.
test("alert thresholds saved from the page are kept, and a test alert answers", async ({ page }) => {
	test.setTimeout(120_000);
	await open(page, "dashboard/monitoring");
	await expect(page.getByRole("heading", { name: "Monitoring", exact: true })).toBeVisible();

	await page.getByLabel("CPU percent that alerts").fill("87");
	await page.getByRole("button", { name: "Save thresholds" }).click();
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/monitoring/alert-thresholds`);
				const body = (await answer.json().catch(() => null)) as {
					thresholds?: { cpu_percent?: number | null };
				} | null;
				return body?.thresholds?.cpu_percent;
			},
			{ timeout: 30_000 },
		)
		.toBe(87);

	await page.reload();
	await expect(page.getByLabel("CPU percent that alerts")).toHaveValue("87", { timeout: 30_000 });

	const tested = await page.request.post(`${stack.url}/api/v1/monitoring/test-alert`);
	expect(tested.ok(), await tested.text()).toBe(true);
	const testedBody = (await tested.json()) as { success?: unknown };
	expect(typeof testedBody.success).toBe("boolean");
});
