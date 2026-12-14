import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

// P17.S09: a variable saved through the API is listed when the Environment tab is reopened.
test("a saved variable is still listed after the Environment tab is reopened", async ({ page }) => {
	test.setTimeout(120_000);
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();

	const written = await page.request.post(
		`${stack.url}/api/v1/applications/${application!.id}/env-vars`,
		{ data: { key: "E2E_GREETING", value: "hello" } },
	);
	expect(written.ok(), await written.text()).toBe(true);

	await openService(page, stack.application);
	await page.getByRole("tab", { name: "Environment", exact: true }).click();
	await expect(page.getByText("E2E_GREETING", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
});