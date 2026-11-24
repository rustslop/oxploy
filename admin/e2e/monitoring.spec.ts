import { expect, test } from "@playwright/test";
import { open } from "./stack";

test("the monitoring page shows the throwaway host", async ({ page }) => {
	await open(page, "dashboard/monitoring");
	await expect(page.getByRole("heading", { name: "Monitoring", exact: true })).toBeVisible();
	for (const card of ["CPU Usage", "Memory Usage", "Disk Usage", "Container Stats"]) {
		await expect.soft(page.getByText(card, { exact: true }).first()).toBeVisible();
	}
});
