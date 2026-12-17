import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test("observability page shows an ingested trace, metrics and logs", async ({ page }) => {
	test.setTimeout(180_000);

	// The ready line carries the project's name; resolve its id through the API.
	const projects = await page.request.get(`${stack.url}/api/v1/projects`);
	const projectBody = (await projects.json()) as
		| { data?: { id: string; name: string }[] }
		| { id: string; name: string }[];
	const project = (Array.isArray(projectBody) ? projectBody : (projectBody.data ?? [])).find(
		(entry) => entry.name === stack.project,
	);
	expect(project, "the stack's project is listed").toBeTruthy();
	const projectId = project!.id;

	// Enable observability on the stack project and ingest a real OTLP-shaped trace.
	const settings = await page.request.get(
		`${stack.url}/api/v1/projects/${projectId}/observability`,
	);
	expect(settings.ok(), await settings.text()).toBe(true);
	const enabled = await page.request.put(
		`${stack.url}/api/v1/projects/${projectId}/observability`,
		{
			data: {
				enabled: true,
				otel_enabled: true,
				log_search_enabled: true,
				rotate_key: true,
			},
		},
	);
	expect(enabled.ok(), await enabled.text()).toBe(true);
	const body = (await enabled.json()) as { ingest_key?: string; id?: string };
	const key = body.ingest_key;
	const sid = body.id;
	expect(key, "ingest key returned").toBeTruthy();
	expect(sid, "settings id returned").toBeTruthy();

	const now = String(Date.now() * 1_000_000);
	const trace = {
		resourceSpans: [
			{
				resource: { attributes: [{ key: "service.name", value: { stringValue: "shop-api" } }] },
				scopeSpans: [
					{
						spans: [
							{
								traceId: "0af7651916cd43dd8448eb211c80319c",
								spanId: "b7ad6b7169203331",
								name: "GET /checkout",
								kind: 2,
								startTimeUnixNano: now,
								endTimeUnixNano: String(Number(now) + 5_000_000),
								status: { code: 1 },
							},
							{
								traceId: "0af7651916cd43dd8448eb211c80319c",
								spanId: "c7ad6b7169203332",
								parentSpanId: "b7ad6b7169203331",
								name: "ai.chat",
								kind: 3,
								startTimeUnixNano: String(Number(now) + 1_000_000),
								endTimeUnixNano: String(Number(now) + 4_000_000),
								attributes: [
									{ key: "gen_ai.system", value: { stringValue: "openai" } },
									{ key: "gen_ai.request.model", value: { stringValue: "gpt-4.1" } },
									{ key: "gen_ai.usage.input_tokens", value: { intValue: "120" } },
									{ key: "gen_ai.usage.output_tokens", value: { intValue: "30" } },
									{ key: "gen_ai.usage.cost", value: { doubleValue: 0.0042 } },
								],
								status: { code: 1 },
							},
						],
					},
				],
			},
		],
	};
	const ingest = await page.request.post(stack.url + "/api/v1/ingest/" + sid + "/v1/traces", {
		headers: { authorization: "Bearer " + key, "content-type": "application/json" },
		data: trace,
	});
	expect(ingest.ok(), await ingest.text()).toBe(true);

	const logs = await page.request.post(stack.url + "/api/v1/ingest/" + sid + "/logs", {
		headers: { authorization: "Bearer " + key, "content-type": "application/json" },
		data: { logs: [{ body: "checkout started", severity: "INFO", service: "shop-api" }] },
	});
	expect(logs.ok(), await logs.text()).toBe(true);

	await open(page, "dashboard/observability");
	await expect(page.getByRole("heading", { name: "Observability", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	// The page defaults to its first project; pick the stack project whose data was ingested above.
	await page.getByLabel("Project").selectOption(projectId);

	// Traces explorer shows the ingested trace and its GenAI flag.
	await expect(page.getByText("GET /checkout", { exact: true }).first()).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.getByText("gen_ai", { exact: true }).first()).toBeVisible();
	await expect(page.getByText("gpt-4.1", { exact: true }).first()).toBeVisible();
	await expect(page.getByText("150", { exact: true }).first()).toBeVisible();
	await expect(page.getByText("0.0042", { exact: true }).first()).toBeVisible();

	// Logs are searchable in the UI.
	const logSearch = page.getByPlaceholder("Search log bodies…");
	await logSearch.fill("checkout");
	await logSearch.locator("..").getByRole("button", { name: "Search" }).click();
	await expect(page.getByText("checkout started").first()).toBeVisible({ timeout: 30_000 });

	// Saved dashboards: create, list, load (definition visible).
	await page.locator('#obs-dash-name').fill("AI overview");
	await page.locator('#obs-dash-def').fill('{ "panels": [{"kind":"traces"}] }');
	await page.getByRole("button", { name: "Save dashboard" }).click();
	await expect(page.getByText("Dashboard saved.")).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("AI overview", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await page.getByRole("button", { name: "Load" }).first().click();
	await expect(page.getByTestId("loaded-dashboard-definition")).toContainText("traces");
	await expect(page.getByText("Loaded: AI overview")).toBeVisible();
});
