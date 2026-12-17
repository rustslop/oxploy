import { expect, test } from "@playwright/test";
import { appendFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { openService } from "./service";
import { open, stack } from "./stack";

async function rowsOf<T>(page: import("@playwright/test").Page, path: string): Promise<T[]> {
	const answer = await page.request.get(`${stack.url}${path}`, { timeout: 30_000 });
	const body = (await answer.json().catch(() => null)) as T[] | { data?: T[] } | null;
	return Array.isArray(body) ? body : (body?.data ?? []);
}

// P17.S22 (UI-040): the Health Monitor tab saves a policy from the browser,
// the failing application restarts at its threshold, and the checks are listed.
test("a health monitor policy saved from the page restarts a failing application and lists its checks", async ({
	page,
}) => {
	test.setTimeout(300_000);
	const projects = await rowsOf<{ id: string; name: string }>(page, "/api/v1/projects");
	const project = projects.find((row) => row.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const environments = await rowsOf<{ id: string }>(
		page,
		`/api/v1/projects/${project!.id}/environments`,
	);
	const environment = environments[0]?.id;
	expect(environment, "the project has an environment").toBeTruthy();

	const created = await page.request.post(`${stack.url}/api/v1/applications`, {
		data: {
			name: "browser-sick",
			project_id: project!.id,
			environment_id: environment,
			source_type: "docker",
			docker_image: "nginx:alpine",
			build_type: "dockerfile",
		},
		timeout: 30_000,
	});
	expect(created.ok(), await created.text()).toBe(true);
	const body = (await created.json()) as { id?: string; data?: { id: string } };
	const appId = body.id ?? body.data?.id;
	expect(appId, "the failing application has an id").toBeTruthy();
	const patched = await page.request.patch(`${stack.url}/api/v1/applications/${appId}`, {
		data: {
			health_check_enabled: false,
			health_check_type: "http",
			health_check_method: "GET",
			health_check_scheme: "http",
			health_check_host: "127.0.0.1",
			health_check_port: 80,
			health_check_path: "/definitely-missing",
			health_check_return_code: 200,
		},
	});
	expect(patched.ok(), await patched.text()).toBe(true);
	const deployed = await page.request.post(
		`${stack.url}/api/v1/applications/${appId}/deploy`,
		{ timeout: 30_000 },
	);
	expect(deployed.ok(), await deployed.text()).toBe(true);
	await expect
		.poll(
			async () => {
				const rows = await rowsOf<{ status?: string }>(
					page,
					`/api/v1/deployments/application/${appId}`,
				);
				return rows[0]?.status ?? "";
			},
			{ timeout: 180_000 },
		)
		.toBe("done");

	await openService(page, "browser-sick");
	await page.getByRole("tab", { name: "Health Monitor", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Checks", exact: true })).toBeVisible({ timeout: 30_000 });
	await page.getByLabel("Checks in a row that fail before a restart").fill("1", { timeout: 30_000 });
	await page.getByLabel("Restarts before the monitor stops").fill("1", { timeout: 30_000 });
	await page.getByLabel("Seconds between checks").fill("15", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save policy", exact: true }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					`${stack.url}/api/v1/applications/${appId}/health-monitor`,
				);
				const policy = (await answer.json()) as {
					failure_threshold?: number;
					max_restarts?: number;
					interval_secs?: number;
				};
				return `${policy.failure_threshold}/${policy.max_restarts}/${policy.interval_secs}`;
			},
			{ timeout: 30_000 },
		)
		.toBe("1/1/15");
	await expect
		.poll(
			async () => {
				const results = await rowsOf<{ restarted?: boolean; status?: string }>(
					page,
					`/api/v1/applications/${appId}/health-monitor/results?limit=50`,
				);
				return results.some((row) => row.restarted === true);
			},
			{ timeout: 120_000 },
		)
		.toBe(true);

	await page.reload();
	await page.getByRole("tab", { name: "Health Monitor", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Checks", exact: true })).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("cell", { name: "Yes", exact: true }).first()).toBeVisible({
		timeout: 60_000,
	});
});

// P17.S22 (UI-040): the remote node's metrics agent token is rotated and
// revoked from the Servers page.
test("the remote server's metrics agent token is rotated and revoked from the page", async ({
	page,
}) => {
	test.setTimeout(180_000);
	const servers = await rowsOf<{ id: string; name: string }>(page, "/api/v1/servers");
	const remote = servers.find((row) => row.name === "remote");
	expect(remote, "the stack has its remote server").toBeTruthy();
	const statusOf = async () => {
		const answer = await page.request.get(`${stack.url}/api/v1/servers/${remote!.id}/agent`);
		return (await answer.json()) as { token_issued?: boolean };
	};
	await open(page, "dashboard/settings/servers");
	await page.locator("#server-detail-server").selectOption(remote!.id);
	const section = page.locator("section[aria-labelledby='server-agent']");
	await expect(section.getByRole("heading", { name: "Metrics agent", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await section.getByRole("button", { name: "Rotate token", exact: true }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const status = await statusOf();
				return status.token_issued === true;
			},
			{ timeout: 30_000 },
		)
		.toBe(true);
	await expect(section.getByText(/The new agent token \(shown once, now\)/)).toBeVisible({
		timeout: 30_000,
	});
	await expect(section.locator("code")).toContainText("oag_");

	await section.getByRole("button", { name: "Revoke token", exact: true }).click({ timeout: 30_000 });
	const dialog = page.getByRole("dialog");
	await dialog.getByLabel("Type revoke to confirm").fill("revoke", { timeout: 30_000 });
	await dialog.getByRole("button", { name: "Revoke token", exact: true }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const status = await statusOf();
				return status.token_issued === false;
			},
			{ timeout: 30_000 },
		)
		.toBe(true);
	await expect(section.getByText("Token issued: no.", { exact: false })).toBeVisible({
		timeout: 30_000,
	});
});

// P17.S22 (UI-040): with analytics on for the server, a generated closed-hour
// request to an application is counted and shown on its Monitoring tab.
test("traffic analytics turned on for the server show an application's request on its Monitoring tab", async ({
	page,
}) => {
	test.setTimeout(300_000);
	expect(stack.dataDir, "the stack names its data directory").toBeTruthy();
	const applications = await rowsOf<{ id: string; name: string }>(page, "/api/v1/applications");
	const application = applications.find((row) => row.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const appId = application!.id;
	const host = "browser-analytics.e2e.test";

	const domains = await rowsOf<{ id: string; host: string; enabled?: boolean }>(
		page,
		`/api/v1/domains?application_id=${appId}`,
	);
	let domain = domains.find((row) => row.host === host);
	if (!domain) {
		const created = await page.request.post(`${stack.url}/api/v1/domains`, {
			data: { host, https: false, port: 80, certificate_type: "none", application_id: appId },
			timeout: 30_000,
		});
		expect(created.ok(), await created.text()).toBe(true);
		const after = await rowsOf<{ id: string; host: string }>(
			page,
			`/api/v1/domains?application_id=${appId}`,
		);
		domain = after.find((row) => row.host === host);
	}
	expect(domain, "the application has the analytics domain").toBeTruthy();

	const deployments = await rowsOf<{ status?: string }>(
		page,
		`/api/v1/deployments/application/${appId}`,
	);
	if (deployments[0]?.status !== "done") {
		const deployed = await page.request.post(
			`${stack.url}/api/v1/applications/${appId}/deploy`,
			{ timeout: 30_000 },
		);
		expect(deployed.ok(), await deployed.text()).toBe(true);
		await expect
			.poll(
				async () => {
					const rows = await rowsOf<{ status?: string }>(
						page,
						`/api/v1/deployments/application/${appId}`,
					);
					return rows[0]?.status ?? "";
				},
				{ timeout: 180_000 },
			)
			.toBe("done");
	}

	const enabled = await page.request.put(`${stack.url}/api/v1/servers/local/traffic`, {
		data: { enabled: true },
		timeout: 60_000,
	});
	expect(enabled.ok(), await enabled.text()).toBe(true);
	const logPath = join(stack.dataDir!, "traefik", "dynamic", "access.log");
	mkdirSync(dirname(logPath), { recursive: true });
	const now = Math.floor(Date.now() / 1000);
	const hour = now - (now % 3600);
	const at = hour - 7200 + 300;
	const line = JSON.stringify({
		StartUTC: new Date(at * 1000).toISOString().replace(/\.\d{3}Z$/, "Z"),
		ClientHost: "203.0.113.7",
		RequestHost: host,
		RequestPath: "/browser-analytics",
		DownstreamStatus: 200,
		RequestContentSize: 10,
		DownstreamContentSize: 100,
		Duration: 1_000_000,
	});
	appendFileSync(logPath, line + "\n");

	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					`${stack.url}/api/v1/applications/${appId}/traffic?grain=hourly&limit=100`,
				);
				const traffic = (await answer.json()) as {
					top_paths?: { value: string; requests: number }[];
				};
				return (
					traffic.top_paths?.find((entry) => entry.value === "/browser-analytics")?.requests ?? 0
				);
			},
			{ timeout: 120_000 },
		)
		.toBeGreaterThanOrEqual(1);

	await openService(page, stack.application);
	await page.getByRole("tab", { name: "Monitoring", exact: true }).click({ timeout: 30_000 });
	const row = page.locator("tr").filter({ hasText: "/browser-analytics" });
	await expect(row).toBeVisible({ timeout: 60_000 });
	await expect(row).toContainText("1");

	const disabled = await page.request.put(`${stack.url}/api/v1/servers/local/traffic`, {
		data: { enabled: false },
		timeout: 60_000,
	});
	expect(disabled.ok(), await disabled.text()).toBe(true);

	// Leave no domain under the stack's zone behind: a later spec that makes a
	// DNS provider would see it as a tracked record and refuse to delete the
	// provider.
	const removed = await page.request.delete(`${stack.url}/api/v1/domains/${domain!.id}`);
	expect(removed.ok(), await removed.text()).toBe(true);
});
