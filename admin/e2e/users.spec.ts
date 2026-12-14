import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S09/S24: a user made through the API is listed on the Users page with its lifecycle
// controls (Ban among them).
test("a user made through the API is listed with a Ban control", async ({ page }) => {
	test.setTimeout(120_000);
	const created = await page.request.post(`${stack.url}/api/v1/users`, {
		data: { email: "e2e-user@example.com", password: "E2E-password-12345", first_name: "E2E", last_name: "User" },
	});
	expect(created.ok(), await created.text()).toBe(true);

	await open(page, "dashboard/settings/users");
	await expect(page.getByRole("heading", { name: "Users", exact: true })).toBeVisible();
	await expect(page.getByText("e2e-user@example.com", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("button", { name: "Ban", exact: true }).first()).toBeVisible();
});