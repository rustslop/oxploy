import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S08/S22 (UI-016): the Log Drains page now has the remote node, saves a
// custom Fluent Bit drain through the shared form, shows its container running
// after a reload, and removes it.
test("the Log Drains page runs and removes a custom drain on the remote server", async ({ page }) => {
	test.setTimeout(300_000);
	const servers = await page.request.get(`${stack.url}/api/v1/servers`);
	const listed = (await servers.json()) as
		| { id: string; name: string }[]
		| { data?: { id: string; name: string }[] };
	const rows = Array.isArray(listed) ? listed : (listed.data ?? []);
	const remote = rows.find((row) => row.name === "remote");
	expect(remote, "the stack has its remote server").toBeTruthy();
	const statusOf = async () => {
		const answer = await page.request.get(
			`${stack.url}/api/v1/servers/${remote!.id}/log-drain`,
			{ timeout: 30_000 },
		);
		return (await answer.json()) as {
			kind?: string;
			container?: { running?: boolean; name?: string } | null;
		};
	};

	await open(page, "dashboard/settings/log-drains");
	await expect(page.getByRole("heading", { name: "Log Drains", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.locator("#drain-server")).toHaveValue(remote!.id, { timeout: 30_000 });
	await expect(page.getByText("No log drain is saved for this server.")).toBeVisible({
		timeout: 30_000,
	});

	const config = [
		"[SERVICE]",
		"    Flush 2",
		"    Parsers_File /parsers.conf",
		"[INPUT]",
		"    Name forward",
		"    Listen 127.0.0.1",
		"    Port 24224",
		"[OUTPUT]",
		"    Name http",
		"    Match *",
		"    Host 127.0.0.1",
		"    Port 1",
		"    URI /custom",
		"    format json",
		"",
	].join("\n");
	await page.getByLabel("Drain", { exact: true }).selectOption("custom");
	await page.getByLabel("Fluent Bit configuration", { exact: true }).fill(config);
	await page.getByRole("button", { name: "Save and run the drain", exact: true }).click();
	await expect
		.poll(
			async () => {
				const status = await statusOf();
				return status.kind === "custom" && status.container?.running === true;
			},
			{ timeout: 180_000 },
		)
		.toBe(true);
	await expect(page.getByText("Running", { exact: true })).toBeVisible({ timeout: 60_000 });
	await expect(page.getByRole("cell", { name: "Fluent Bit configuration", exact: true })).toBeVisible({
		timeout: 30_000,
	});

	await page.reload();
	await expect(page.getByRole("heading", { name: "Log Drains", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.locator("#drain-server")).toHaveValue(remote!.id, { timeout: 30_000 });
	await expect(page.getByText("Running", { exact: true })).toBeVisible({ timeout: 60_000 });
	await expect(page.getByRole("cell", { name: "Fluent Bit configuration", exact: true })).toBeVisible({
		timeout: 30_000,
	});

	await page.getByRole("button", { name: "Remove the drain", exact: true }).click();
	await page.getByRole("dialog").getByRole("button", { name: "Remove", exact: true }).click();
	await expect
		.poll(
			async () => {
				const status = await statusOf();
				return status.kind === "none" && !status.container;
			},
			{ timeout: 60_000 },
		)
		.toBe(true);
	await expect(page.getByText("No log drain is saved for this server.")).toBeVisible({
		timeout: 30_000,
	});
});
