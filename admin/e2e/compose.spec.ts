import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

test("a compose's page opens with its sections", async ({ page }) => {
	await openService(page, stack.compose);
	await expect(page).toHaveURL(/\/compose\/[^/]+$/);
	await expect(page.getByRole("tablist").first().getByRole("tab")).toHaveText([
		"General",
		"Compose File",
		"Services",
		"Containers",
		"Deployments",
		"Domains",
		"Environment",
		"Logs",
		"Advanced",
		"Terminal",
		"Backups",
		"Vol. Backups",
		"Schedules",
		"Traffic",
	]);
});
