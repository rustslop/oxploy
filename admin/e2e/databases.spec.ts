import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { open } from "./stack";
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

// P17.S05/S18: the engine list the environment page reads covers every engine, and a
// KeyDB made from that page's create dialog opens on the one database page.
test("a KeyDB created from the environment page opens on its database page", async ({ page }) => {
	test.setTimeout(120_000);

	const engines = await page.request.get(`${stack.url}/api/v1/database-engines`);
	expect(engines.ok(), await engines.text()).toBe(true);
	const engineBody = (await engines.json()) as { slug: string; label: string }[] | { data?: { slug: string; label: string }[] };
	const slugs = (Array.isArray(engineBody) ? engineBody : (engineBody.data ?? [])).map((e) => e.slug);
	expect(slugs.length).toBeGreaterThanOrEqual(10);
	expect(slugs).toContain("keydb");

	await open(page, "dashboard/projects");
	await page.getByRole("heading", { name: stack.project, exact: true }).click();
	await expect(page).toHaveURL(/\/environment\/[^/]+$/);

	await page.getByRole("button", { name: /Create Service/ }).first().click();
	const databaseMenu = page.getByRole("menuitem", { name: /Database/ }).first();
	await databaseMenu.hover();
	await page.getByRole("menuitem", { name: /KeyDB/ }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Create KeyDB" })).toBeVisible({ timeout: 30_000 });
	await page.locator("#db-name").fill("e2e-keydb");
	await page.locator("#db-pass").fill("E2eKeydbPass1");
	await page.getByRole("button", { name: "Create Database" }).click();

	await expect(page.getByText("e2e-keydb", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await page.getByText("e2e-keydb", { exact: true }).first().click();
	await expect(page).toHaveURL(/\/keydb\/[^/]+$/);
	await expect(page.getByText("Service Info")).toBeVisible();
});

