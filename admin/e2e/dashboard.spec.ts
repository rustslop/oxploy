import { expect, test } from "@playwright/test";
import { open } from "./stack";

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
