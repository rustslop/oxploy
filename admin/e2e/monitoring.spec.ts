import { createServer } from "node:http";
import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

test("the monitoring page shows the throwaway host", async ({ page }) => {
	await open(page, "dashboard/monitoring");
	await expect(page.getByRole("heading", { name: "Monitoring", exact: true })).toBeVisible();
	for (const card of ["CPU Usage", "Memory Usage", "Disk Usage", "Container Stats"]) {
		await expect.soft(page.getByText(card, { exact: true }).first()).toBeVisible();
	}
});

// P17.S22: alert thresholds saved from the Monitoring page are kept, and a test alert answers.
test("alert thresholds saved from the page are kept, and a test alert answers", async ({ page }) => {
	test.setTimeout(120_000);
	await open(page, "dashboard/monitoring");
	await expect(page.getByRole("heading", { name: "Monitoring", exact: true })).toBeVisible();

	await page.getByLabel("CPU percent that alerts").fill("87");
	await page.getByRole("button", { name: "Save thresholds" }).click();
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/monitoring/alert-thresholds`);
				const body = (await answer.json().catch(() => null)) as {
					thresholds?: { cpu_percent?: number | null };
				} | null;
				return body?.thresholds?.cpu_percent;
			},
			{ timeout: 30_000 },
		)
		.toBe(87);

	await page.reload();
	await expect(page.getByLabel("CPU percent that alerts")).toHaveValue("87", { timeout: 30_000 });

	const tested = await page.request.post(`${stack.url}/api/v1/monitoring/test-alert`);
	expect(tested.ok(), await tested.text()).toBe(true);
	const testedBody = (await tested.json()) as { success?: unknown };
	expect(typeof testedBody.success).toBe("boolean");
});

// P17.S08 (UI-016): a telemetry provider made from the Telemetry page is tested
// against a sink on this machine before and after it is saved: the test sends a
// real metrics point and log line, and the sink is what answers them.
test("a telemetry provider made and tested from the page reaches its sink", async ({ page }) => {
	test.setTimeout(240_000);

	const hits: { path: string; body: string }[] = [];
	const sink = createServer((req, res) => {
		let body = "";
		req.on("data", (chunk) => {
			body += chunk;
		});
		req.on("end", () => {
			hits.push({ path: req.url ?? "", body });
			res.writeHead(200, { "content-type": "application/json" });
			res.end("{}");
		});
	});
	await new Promise<void>((resolve) => sink.listen(0, "127.0.0.1", resolve));
	const sinkUrl = "http://127.0.0.1:" + (sink.address() as { port: number }).port;

	try {
		await open(page, "dashboard/settings/telemetry");
		await expect(page.getByRole("heading", { name: "Telemetry", exact: true })).toBeVisible({
			timeout: 30_000,
		});
		await page.getByRole("button", { name: "Add Provider" }).click();
		await page.getByLabel("Name", { exact: true }).fill("E2E Telemetry");
		await page.getByLabel("Backend").selectOption("otlp");
		await page
			.getByLabel("Endpoint, where OTLP/HTTP is taken")
			.fill(sinkUrl, { timeout: 30_000 });

		// Tested before it is saved: the sink answers the point and the log line.
		await page.getByRole("button", { name: "Test these settings" }).click();
		await expect(page.getByText(/took the test/)).toBeVisible({ timeout: 60_000 });
		await expect.poll(() => hits.some((hit) => hit.path === "/v1/metrics" && hit.body.includes("oxploy.test")), { timeout: 30_000 }).toBe(true);
		await expect.poll(() => hits.some((hit) => hit.path === "/v1/logs" && hit.body.includes("oxploy-connection-test")), { timeout: 30_000 }).toBe(true);

		// Saved, listed, and tested again from what is saved.
		await page.getByRole("button", { name: "Save", exact: true }).click();
		await expect(page.getByText("E2E Telemetry", { exact: true }).first()).toBeVisible({
			timeout: 30_000,
		});
		const providers = await page.request.get(stack.url + "/api/v1/telemetry/providers");
		expect(providers.ok(), await providers.text()).toBe(true);
		const providerBody = (await providers.json()) as
			| { data?: { id: string; name?: string }[] }
			| { id: string; name?: string }[];
		const provider = (Array.isArray(providerBody) ? providerBody : (providerBody.data ?? [])).find(
			(row) => row.name === "E2E Telemetry",
		);
		expect(provider, "the API lists the provider made from the page").toBeTruthy();

		const before = hits.length;
		await page
			.locator("tr", { hasText: "E2E Telemetry" })
			.getByRole("button", { name: "Test", exact: true })
			.click({ timeout: 30_000 });
		await expect(page.getByText(/E2E Telemetry: .*took the test/)).toBeVisible({ timeout: 60_000 });
		await expect.poll(() => hits.length, { timeout: 30_000 }).toBeGreaterThan(before);

		const removed = await page.request.delete(stack.url + "/api/v1/telemetry/providers/" + provider!.id);
		expect(removed.ok(), await removed.text()).toBe(true);
	} finally {
		sink.close();
	}
});

// P17.S02 (UI-004, UI-021): a backend whose test route answers 501 shows its
// test control disabled and says why instead of sending the request.
test("an AWS CloudWatch telemetry backend shows its test control as unavailable", async ({
	page,
}) => {
	await open(page, "dashboard/settings/telemetry");
	await expect(page.getByRole("heading", { name: "Telemetry", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Add Provider" }).click();
	await page.getByLabel("Backend").selectOption("aws_cloudwatch");
	const testButton = page.getByRole("button", { name: "Test these settings", exact: true });
	await expect(testButton).toBeDisabled({ timeout: 30_000 });
	await expect(testButton).toHaveAttribute(
		"title",
		"AWS CloudWatch cannot be tested from the panel yet",
	);
	await page.getByRole("button", { name: "Close", exact: true }).click();
});

