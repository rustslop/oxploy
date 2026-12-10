import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

test("a database's page opens with its sections", async ({ page }) => {
	await openService(page, stack.database);
	await expect(page).toHaveURL(/\/postgres\/[^/]+$/);
	await expect(page.getByText("Service Info")).toBeVisible();
	for (const section of [
		"General",
		"Environment",
		"Connection",
		"Logs",
		"Advanced",
		"Import",
		"Databases",
		"Backups",
	]) {
		await expect.soft(
			page.getByRole("main").getByRole("button", { name: section, exact: true }),
		).toBeVisible();
	}
});
