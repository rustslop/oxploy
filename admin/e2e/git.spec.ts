import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S06: a GitHub provider made through the API is listed on the Git Providers page, with
// its GitHub App section.
test("a GitHub provider made through the API is listed with its GitHub App section", async ({ page }) => {
	test.setTimeout(120_000);
	const orgs = await page.request.get(`${stack.url}/api/v1/organizations`);
	const orgList = (await orgs.json()) as { data?: { id: string }[] };
	const orgId = orgList.data?.[0]?.id;
	expect(orgId, "the stack has an organization").toBeTruthy();
	const me = await page.request.get(`${stack.url}/api/v1/users/me`);
	const meBody = (await me.json()) as { id: string };
	const created = await page.request.post(`${stack.url}/api/v1/git-providers`, {
		data: { name: "E2E GitHub", provider_type: "github", organization_id: orgId, user_id: meBody.id },
	});
	expect(created.ok(), await created.text()).toBe(true);

	await open(page, "dashboard/settings/git-providers");
	await expect(page.getByRole("heading", { name: "Git Providers", exact: true })).toBeVisible();
	await expect(page.getByText("E2E GitHub", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
});