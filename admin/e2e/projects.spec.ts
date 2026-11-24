import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test("projects lists the stack's project, which lists what it holds, and a project can be made", async ({
	page,
}) => {
	await open(page, "dashboard/projects");
	await expect(page.getByRole("heading", { name: "Projects" })).toBeVisible();
	await expect(page.getByRole("heading", { name: stack.project, exact: true })).toBeVisible();

	await page.getByRole("heading", { name: stack.project, exact: true }).click();
	await expect(page).toHaveURL(/\/environment\/[^/]+$/);
	await expect(page.getByRole("heading", { name: stack.project, exact: true })).toBeVisible();
	for (const service of [stack.application, stack.compose, stack.database]) {
		await expect.soft(page.getByText(service, { exact: true })).toBeVisible();
	}

	// Named for this run, so that the page shows the one that was made and no other.
	const made = `made-${Date.now()}`;
	await open(page, "dashboard/projects");
	await page.getByRole("button", { name: "New Project" }).first().click();
	await page.locator("#create-name").fill(made);
	await page.getByRole("button", { name: "Create", exact: true }).click();
	await expect(page.getByRole("heading", { name: made, exact: true })).toBeVisible();
});
