import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test("with the access log on, a request to an application is listed", async ({ page }) => {
	test.setTimeout(120_000);

	await open(page, "dashboard/requests");
	await expect(page.getByRole("heading", { name: "Requests", exact: true })).toBeVisible();

	// The access log must be on for a request to be recorded.
	const tracking = page.getByRole("switch", { name: "Toggle request tracking" });
	if ((await tracking.getAttribute("aria-checked")) !== "true") {
		await tracking.click();
		await expect(tracking).toHaveAttribute("aria-checked", "true");
	}

	// A request to the stack's application: deploy it through the API the
	// page reads, which is a request to the panel on its behalf.
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as {
		data?: { id: string; name: string }[];
	};
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const deployed = await page.request.post(
		`${stack.url}/api/v1/applications/${application!.id}/deploy`,
	);
	expect(deployed.ok()).toBe(true);

	// The access log answers with at least that request.
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					`${stack.url}/api/v1/monitoring/access-logs?pageSize=50`,
				);
				const body = (await answer.json()) as { data?: { request_path: string }[] };
				return (body.data ?? []).some((row) =>
					row.request_path.includes(application!.id),
				);
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	await open(page, "dashboard/requests");
	await expect(page.getByRole("heading", { name: "Requests", exact: true })).toBeVisible();
	await expect(page.locator("table tbody tr").first()).toBeVisible();
	await expect(page.locator("table")).toContainText(application!.id);
});
