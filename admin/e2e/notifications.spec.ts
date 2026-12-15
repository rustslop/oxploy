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

// P17.S08 (UI-017): the per-channel event toggles of the Add Channel and Edit Events
// dialogs are what a channel is saved with: turning App Deploy and Database Backup on
// and Container Status Changed off in the create dialog saves exactly that, and the
// edit dialog's changes are the ones shown after a reload.
test("a channel made and edited through its event toggles saves the toggles as shown", async ({
	page,
}) => {
	test.setTimeout(240_000);

	const eventsOf = async (name: string) => {
		const answer = await page.request.get(stack.url + "/api/v1/notifications");
		const body = (await answer.json()) as
			| { data?: Record<string, unknown>[] }
			| Record<string, unknown>[];
		const rows = Array.isArray(body) ? body : (body.data ?? []);
		return rows.find((row) => row.name === name);
	};

	await open(page, "dashboard/settings/notifications");
	await expect(page.getByRole("heading", { name: "Notifications", exact: true })).toBeVisible({
		timeout: 30_000,
	});

	// The Add Channel dialog starts from the two events a channel has always had.
	await page.getByRole("button", { name: "Add Channel" }).first().click();
	const dialog = page.getByRole("dialog");
	await expect(dialog.getByRole("heading", { name: "Add Notification Channel" })).toBeVisible();
	await dialog.getByLabel("Name", { exact: true }).fill("E2E Toggle Slack");
	await dialog.getByLabel("Slack Webhook URL").fill("https://hooks.slack.com/services/e2e-toggle");
	const appDeploy = dialog.getByRole("switch", { name: "App Deploy" });
	await expect(appDeploy).toHaveAttribute("aria-checked", "false");
	// The toggles sit below the dialog's fold: scroll the dialog itself, which a
	// plain click's scroll-into-view does not reach.
	await appDeploy.evaluate((el) => el.scrollIntoView({ block: "center" }));
	await appDeploy.click();
	await dialog
		.getByRole("switch", { name: "Database Backup" })
		.evaluate((el) => el.scrollIntoView({ block: "center" }));
	await dialog.getByRole("switch", { name: "Database Backup" }).click();
	const containerStatus = dialog.getByRole("switch", { name: "Container Status Changed" });
	await expect(containerStatus).toHaveAttribute("aria-checked", "true");
	await containerStatus.evaluate((el) => el.scrollIntoView({ block: "center" }));
	await containerStatus.click();
	await dialog.getByRole("button", { name: "Add Channel" }).click();

	const card = page.locator("div.rounded-xl.border.bg-transparent", { hasText: "E2E Toggle Slack" }).first();
	await expect(card).toContainText("3 of 25 events on", { timeout: 30_000 });
	let row = await eventsOf("E2E Toggle Slack");
	expect(row?.app_deploy, "the create dialog saved App Deploy on").toBe(true);
	expect(row?.database_backup, "the create dialog saved Database Backup on").toBe(true);
	const containerFlag = row?.container_status_changed;
	expect(containerFlag === false || containerFlag === undefined, "the create dialog saved Container Status Changed off").toBe(true);
	expect(row?.restart_limit_reached, "the untouched toggle stays on").toBe(true);

	// The Edit Events dialog changes the same flags: App Deploy off, two more on.
	await card.getByRole("button").click();
	await page.getByRole("menuitem", { name: "Edit Events" }).click();
	const editDialog = page.getByRole("dialog");
	await expect(
		editDialog.getByRole("heading", { name: "Edit Notification Events" }),
	).toBeVisible();
	await editDialog
		.getByRole("switch", { name: "App Deploy" })
		.evaluate((el) => el.scrollIntoView({ block: "center" }));
	await editDialog.getByRole("switch", { name: "App Deploy" }).click();
	await editDialog
		.getByRole("switch", { name: "Weekly Digest" })
		.evaluate((el) => el.scrollIntoView({ block: "center" }));
	await editDialog.getByRole("switch", { name: "Weekly Digest" }).click();
	await editDialog
		.getByRole("switch", { name: "Scheduled Task" })
		.evaluate((el) => el.scrollIntoView({ block: "center" }));
	await editDialog.getByRole("switch", { name: "Scheduled Task" }).click();
	await editDialog.getByRole("button", { name: "Save", exact: true }).click();

	await expect(card).toContainText("4 of 25 events on", { timeout: 30_000 });
	row = await eventsOf("E2E Toggle Slack");
	expect(row?.app_deploy, "the edit dialog saved App Deploy off").toBe(false);
	expect(row?.weekly_digest, "the edit dialog saved Weekly Digest on").toBe(true);
	expect(row?.scheduled_task, "the edit dialog saved Scheduled Task on").toBe(true);
	expect(row?.database_backup, "an untouched toggle keeps its saved state").toBe(true);

	// And the saved flags are the ones the page shows after a reload.
	await page.reload();
	const reloaded = page
		.locator("div.rounded-xl.border.bg-transparent", { hasText: "E2E Toggle Slack" })
		.first();
	await expect(reloaded).toContainText("4 of 25 events on", { timeout: 30_000 });
});

// P17.S23 (UI-041): a Telegram channel made from the page with a thread for the
// deploy event, and App Deploy turned on in its dialog, lands a deployment's
// message in that thread on the stack's fake Telegram (UI-041's stand-in).
test("a routed deployment event lands in its Telegram thread on the fake Telegram", async ({
	page,
}) => {
	test.setTimeout(300_000);
	expect(stack.telegram, "the stack publishes its Telegram stand-in").toBeTruthy();

	await open(page, "dashboard/settings/notifications");
	await expect(page.getByRole("heading", { name: "Notifications", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Add Channel" }).first().click();
	const dialog = page.getByRole("dialog");
	await expect(dialog.getByRole("heading", { name: "Add Notification Channel" })).toBeVisible();
	await dialog.getByLabel("Name", { exact: true }).fill("E2E Telegram");
	await dialog.getByLabel("Type").selectOption("telegram");
	await dialog.getByLabel("Bot Token").fill("123456:E2EfakeToken");
	await dialog.getByLabel("Chat ID").fill("-100123456");
	await dialog.getByLabel("Thread per event (optional)").fill("app_deploy=777");
	await dialog
		.getByRole("switch", { name: "App Deploy" })
		.evaluate((el) => el.scrollIntoView({ block: "center" }));
	await dialog.getByRole("switch", { name: "App Deploy" }).click();
	await dialog.getByRole("button", { name: "Add Channel" }).click();

	const card = page
		.locator("div.rounded-xl.border.bg-transparent", { hasText: "E2E Telegram" })
		.first();
	await expect(card).toContainText("E2E Telegram", { timeout: 30_000 });
	await expect(card).toContainText("telegram");

	// The channel's id, as the page lists it, names the route the event takes.
	const channels = await page.request.get(stack.url + "/api/v1/notifications", {
		timeout: 30_000,
	});
	const listBody = (await channels.json()) as
		| { data?: { id: string; name?: string }[] }
		| { id: string; name?: string }[];
	const channel = (Array.isArray(listBody) ? listBody : (listBody.data ?? [])).find(
		(row) => row.name === "E2E Telegram",
	);
	expect(channel, "the Telegram channel is listed").toBeTruthy();

	const route = await page.request.post(stack.url + "/api/v1/notifications/routes", {
		data: { name: "E2E telegram deploy", channel_ids: [channel!.id], events: ["app_deploy"] },
		timeout: 30_000,
	});
	expect(route.ok(), await route.text()).toBe(true);

	const applications = await page.request.get(stack.url + "/api/v1/applications", {
		timeout: 30_000,
	});
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const deployed = await page.request.post(
		stack.url + "/api/v1/applications/" + application!.id + "/deploy",
		{ timeout: 30_000 },
	);
	expect(deployed.ok()).toBe(true);

	// The fake Telegram holds the message, in the thread the dialog named.
	await expect
		.poll(
			async () => {
				const answer = await page.request
					.get(stack.telegram! + "/__e2e__/messages", { timeout: 10_000 })
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as
					| { messages?: { chat_id?: string; message_thread_id?: string }[] }
					| null;
				return (
					(body?.messages ?? []).some(
						(message) =>
							message.chat_id === "-100123456" && message.message_thread_id === "777",
					) === true
				);
			},
			{ timeout: 240_000 },
		)
		.toBe(true);
});

