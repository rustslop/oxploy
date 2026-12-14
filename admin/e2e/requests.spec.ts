import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test("with the access log on, a request to an application is listed", async ({ page }) => {
	test.setTimeout(240_000);

	await open(page, "dashboard/requests");
	await expect(page.getByRole("heading", { name: "Requests", exact: true })).toBeVisible();

	// The access log must be on for a request to be recorded.
	const tracking = page.getByRole("switch", { name: "Toggle request tracking" });
	// Clicking the switch can land while its setting is still loading or its
	// save still in flight under load, so the turn-on is retried until it holds.
	await expect
		.poll(
			async () => {
				if ((await tracking.getAttribute("aria-checked").catch(() => null)) === "true")
					return true;
				await tracking.click({ timeout: 5_000 }).catch(() => {});
				await page.waitForTimeout(1_500);
				return (await tracking.getAttribute("aria-checked").catch(() => null)) === "true";
			},
			{ timeout: 120_000 },
		)
		.toBe(true);

	expect(stack.proxy, "the stack publishes its proxy, where a request can reach the application").toBeTruthy();

	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as {
		data?: { id: string; name: string; app_name?: string }[];
	};
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const host = `${stack.application}.e2e.test`;
	const service = application!.app_name ?? stack.application;

	// The access log is the proxy's, so the request that must be listed is one
	// that goes through the proxy to the application, as in the stack's own
	// scenarios: give the application its domain, deploy it, and ask for it at
	// the proxy with its Host header. A request to the panel's API directly
	// never reaches the proxy, and nothing writes it to the log.
	const existingDomains = await page.request.get(
		`${stack.url}/api/v1/domains?application_id=${application!.id}`,
	);
	const existingBody = (await existingDomains.json().catch(() => null)) as unknown;
	const existingRows = (Array.isArray(existingBody)
		? existingBody
		: ((existingBody as { data?: unknown[] } | null)?.data ?? [])) as { host?: string }[];
	if (!existingRows.some((row) => row.host === host)) {
		const domain = await page.request.post(`${stack.url}/api/v1/domains`, {
			data: { host, https: false, port: 80, certificate_type: "none", application_id: application!.id },
		});
		expect(domain.ok(), await domain.text()).toBe(true);
	}
	const deployed = await page.request.post(
		`${stack.url}/api/v1/applications/${application!.id}/deploy`,
	);
	expect(deployed.ok()).toBe(true);

	await expect
		.poll(
			async () => {
				// The proxy can reset a connection while it reloads its configuration
				return page
					.request.get(`${stack.proxy}/`, { headers: { Host: host } })
					.then((answer) => answer.status() === 200)
					.catch(() => false);
			},
			{ timeout: 120_000 },
		)
		.toBe(true);

	const probe = await page.request.get(`${stack.proxy}/requests-probe`, {
		headers: { Host: host },
	});
	expect(probe.ok()).toBe(true);

	// The access log answers with that request to the application.
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					`${stack.url}/api/v1/monitoring/access-logs?pageSize=50`,
				);
				const body = (await answer.json()) as {
					data?: { request_path: string; request_host: string; service_name: string | null }[];
				};
				return (body.data ?? []).some(
					(row) =>
						row.request_path === "/requests-probe" &&
						(row.request_host === host || (row.service_name?.includes(service) ?? false)),
				);
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	// The page was loaded before the probe and its log is paused until Live is on:
	// a goto to the same hash route does not remount it, so re-read the log the
	// way a user does, with its Refresh button.
	await page.getByRole("button", { name: "Refresh", exact: true }).click();
	await expect(page.locator("table tbody tr").first()).toBeVisible();
	await expect(page.locator("table")).toContainText(service);
	await expect(page.locator("table")).toContainText("/requests-probe");
});
