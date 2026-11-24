import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

test("an application's page opens with its sections", async ({ page }) => {
	await openService(page, stack.application);
	await expect(page).toHaveURL(/\/application\/[^/]+$/);
	await expect(page.getByRole("tab")).toHaveText([
		"General",
		"Domains",
		"Environment",
		"Secrets",
		"Mounts",
		"Ports",
		"Security",
		"Resources",
		"Deployments",
		"Preview",
		"Rollbacks",
		"Vol. Backups",
		"Monitoring",
		"Schedules",
		"Logs",
		"Terminal",
		"Advanced",
	]);
});
