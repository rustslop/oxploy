import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// What each page of the Projects group is called in the sidebar, and the heading
// it opens with. The Traefik page has a card title where the others have a
// heading, so a sentence of its own stands in.
const HOME: readonly (readonly [string, string])[] = [
	["Overview", "Overview"],
	["Deployments", "Deployments"],
	["Schedules", "Schedules"],
	["Requests", "Requests"],
	["Access Logs", "Access Logs"],
	["Traefik", "Edit the static traefik.yml"],
];

test("the home pages open from the sidebar", async ({ page }) => {
	await open(page, "dashboard");
	await expect(page.getByRole("heading", { name: "Welcome back" })).toBeVisible();
	for (const [item, shows] of HOME) {
		// "Deployments" is in two groups of the sidebar: the one of Projects comes first.
		await page.getByRole("button", { name: item, exact: true }).first().click();
		const main = page.getByRole("main");
		const heading =
			item === "Traefik" ? main.getByText(shows) : main.getByRole("heading", { name: shows });
		await expect.soft(heading.first()).toBeVisible();
	}
});

// P17.S10: the header search finds the stack application by name and opens it, and the
// home page shows its onboarding list with what is done and what is not.
test("search finds the stack application, and onboarding lists its steps", async ({ page }) => {
	test.setTimeout(120_000);
	await open(page, "dashboard");
	await expect(page.getByRole("heading", { name: "Welcome back" })).toBeVisible();

	await expect(page.getByRole("heading", { name: /Get started with/ })).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText(/1\. Create a project/)).toBeVisible();
	await expect(page.getByText(/Add an S3 destination/)).toBeVisible();

	await page.getByRole("button", { name: "Search", exact: true }).first().click();
	const dialog = page.getByRole("dialog");
	await dialog.getByPlaceholder(/Search pages/).fill(stack.application);
	const result = dialog.getByText(stack.application, { exact: true });
	await expect(result).toBeVisible({ timeout: 30_000 });
	await result.click();
	await expect(page).toHaveURL(/\/application\/[^/]+$/);
	await expect(page.getByRole("heading", { name: stack.application, exact: true })).toBeVisible();
});