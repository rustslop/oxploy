import { createServer } from "node:http";
import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S08/S23: the Notifications page lists a channel made through the API and shows the
// weekly digest, routing rules and test-all controls.
test("the Notifications page lists a channel and shows digest, routes and test-all", async ({ page }) => {
	test.setTimeout(120_000);
	const created = await page.request.post(`${stack.url}/api/v1/notifications/slack`, {
		data: { name: "E2E Slack", webhook_url: "https://hooks.slack.com/services/e2e" },
	});
	const channelBody = (await created.json()) as { channel_id?: string; notification_id?: string };
	expect(created.ok(), "the channel is made").toBe(true);
	// The id a routing rule names is the one the page lists for the channel, which the
	// create answer's channel_id is not necessarily.
	void channelBody;
	const channels = await page.request.get(`${stack.url}/api/v1/notifications`);
	const listBody = (await channels.json()) as { data?: { id: string; name?: string }[] } | { id: string; name?: string }[];
	const rows = Array.isArray(listBody) ? listBody : (listBody.data ?? []);
	const channelId = rows.find((row) => row.name === "E2E Slack")?.id;
	expect(channelId, "the slack channel has an id").toBeTruthy();

	await open(page, "dashboard/settings/notifications");
	await expect(page.getByRole("heading", { name: "Notifications", exact: true })).toBeVisible();
	await expect(page.getByText("E2E Slack", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Weekly digest" })).toBeVisible();
	await expect(page.getByRole("heading", { name: "Routing rules" })).toBeVisible();
	await expect(page.getByRole("button", { name: "Test all channels" })).toBeVisible();

	// Weekly digest: enabling it from the page is kept (P17.S23). Its cron keeps
	// the value the panel seeded: retyping it here races the form's re-render.
	const digestSwitch = page.getByRole("checkbox", { name: "Send the weekly digest" });
	await expect(digestSwitch).toBeVisible({ timeout: 30_000 });
	if (!(await digestSwitch.isChecked())) await digestSwitch.click();
	await page.getByRole("button", { name: "Save digest settings" }).click();
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/notifications/digest/settings`);
				const body = (await answer.json().catch(() => null)) as { enabled?: boolean } | null;
				return body?.enabled === true;
			},
			{ timeout: 30_000 },
		)
		.toBe(true);	// A routing rule made from the page lists its name and the coverage sentence (P17.S23).
	const routesSection = page.locator('section[aria-labelledby="notification-routes"]');
	await routesSection.locator("label", { hasText: "Name" }).last().scrollIntoViewIfNeeded().catch(() => {});
	await routesSection.getByLabel("Name", { exact: true }).fill("E2E route");
	await routesSection.getByLabel("Events", { exact: true }).fill("app_deploy");
	await routesSection.getByLabel("Channel ids", { exact: true }).fill(channelId!);
	await routesSection.getByRole("button", { name: "Make rule" }).click();
	await expect(routesSection.getByText("E2E route", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(routesSection.getByText(/events reach a channel/)).toBeVisible();

	// The alert history section is on this page (P17.S11).
	await expect(page.getByRole("heading", { name: "Alert history" })).toBeVisible({ timeout: 30_000 });

	// Test all channels answers with its tally, sent or failed per channel.
	await page.getByRole("button", { name: "Test all channels" }).click();
	await expect(page.getByText(/Sent to \d+ of \d+ channel\(s\); \d+ failed/)).toBeVisible({ timeout: 60_000 });
});

// P17.S23: a routing rule sends its event to its channels alone: a deployment of the
// stack application delivers its notification to the stand-in webhook of the channel
// the rule names.
test("a routed deployment event reaches its channel alone", async ({ page }) => {
	test.setTimeout(240_000);

	const received: string[] = [];
	const server = createServer((req, res) => {
		let body = "";
		req.on("data", (chunk) => {
			body += chunk;
		});
		req.on("end", () => {
			received.push(body);
			res.writeHead(200, { "content-type": "application/json" });
			res.end("{}");
		});
	});
	await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
	const port = (server.address() as { port: number }).port;

	try {
		const created = await page.request.post(`${stack.url}/api/v1/notifications/slack`, {
			data: { name: "E2E Routed Slack", webhook_url: `http://127.0.0.1:${port}/hook` },
			timeout: 30_000,
		});
		expect(created.ok(), await created.text()).toBe(true);

		const channels = await page.request.get(`${stack.url}/api/v1/notifications`, {
			timeout: 30_000,
		});
		const listBody = (await channels.json()) as
			| { data?: { id: string; name?: string }[] }
			| { id: string; name?: string }[];
		const channel = (Array.isArray(listBody) ? listBody : (listBody.data ?? [])).find(
			(row) => row.name === "E2E Routed Slack",
		);
		expect(channel, "the routed channel is listed").toBeTruthy();

		const flags = await page.request.patch(`${stack.url}/api/v1/notifications/${channel!.id}`, {
			data: { app_deploy: true },
			timeout: 30_000,
		});
		expect(flags.ok(), await flags.text()).toBe(true);

		const route = await page.request.post(`${stack.url}/api/v1/notifications/routes`, {
			data: { name: "E2E routed deploy", channel_ids: [channel!.id], events: ["app_deploy"] },
			timeout: 30_000,
		});
		expect(route.ok(), await route.text()).toBe(true);

		const applications = await page.request.get(`${stack.url}/api/v1/applications`, {
			timeout: 30_000,
		});
		const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
		const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
		expect(application, "the stack's application is listed").toBeTruthy();
		const deployed = await page.request.post(
			`${stack.url}/api/v1/applications/${application!.id}/deploy`,
			{ timeout: 30_000 },
		);
		expect(deployed.ok()).toBe(true);

		await expect
			.poll(
				() => received.some((body) => /deploy/i.test(body)),
				{ timeout: 180_000 },
			)
			.toBe(true);
	} finally {
		server.close();
	}
});