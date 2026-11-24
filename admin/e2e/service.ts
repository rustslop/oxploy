import { expect, type Page } from "@playwright/test";
import { open, stack } from "./stack";

/** Open a service's page the way a user does: from the projects page into the stack's project, and from there into the service. */
export async function openService(page: Page, name: string) {
	await open(page, "dashboard/projects");
	await page.getByRole("heading", { name: stack.project, exact: true }).click();
	await expect(page.getByRole("heading", { name: stack.project, exact: true })).toBeVisible();
	await page.getByText(name, { exact: true }).click();
	await expect(page.getByRole("heading", { name, exact: true })).toBeVisible();
}
