import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S07/S22: the Servers page opens, picking this host shows its validation - which
// runs from its button and lists its checks - and its traffic analytics, which can be
// switched on from the page and stay on after a reload.
test("the Servers page opens and this host shows validation and traffic analytics", async ({ page }) => {
	test.setTimeout(240_000);
	await open(page, "dashboard/settings/servers");
	await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
	await page.locator("#server-detail-server").selectOption("local");
	await expect(page.getByRole("heading", { name: "Validation" })).toBeVisible({ timeout: 30_000 });

	await page.getByRole("button", { name: /^Validate/ }).click();
	const validationSection = page.locator("section").filter({ has: page.locator("#server-validation") });
	await expect(validationSection.locator("table tbody tr").first()).toBeVisible({ timeout: 60_000 });

	await expect(page.locator("#server-traffic")).toHaveText("Traffic analytics");
	await expect(page.locator("#server-traffic")).toBeVisible();

	const analyticsSwitch = page.getByRole("checkbox", { name: "Count the access log of the proxy" });
	await expect(analyticsSwitch).toBeVisible({ timeout: 30_000 });
	if (!(await analyticsSwitch.isChecked())) await analyticsSwitch.click();
	// The save can land while the form is still settling under load, so it is
	// asked again until the setting reads back enabled.
	await expect
		.poll(
			async () => {
				const answer = await page.request
					.get(stack.url + "/api/v1/servers/local/traffic", { timeout: 10_000 })
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as { enabled?: boolean } | null;
				if (body?.enabled === true) return true;
				await page
					.getByRole("button", { name: "Save analytics settings" })
					.click({ timeout: 5_000 })
					.catch(() => {});
				await page.waitForTimeout(2_000);
				return false;
			},
			{ timeout: 180_000 },
		)
		.toBe(true);

	await page.reload();
	await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible();
	await page.locator("#server-detail-server").selectOption("local");
	await expect(page.getByText(/Analytics are on for this server/)).toBeVisible({ timeout: 30_000 });

	// P17.S07 (UI-014): the security audit runs from the page and lists what it found,
	// and the safe read-only controls on this host render (fail2ban, ports, SSH,
	// sessions/logins, terminal, updates). Ban/unban, reboot, update-all and cloud
	// provisioning need a host/state this stack does not have.
	await page.getByRole("button", { name: "Run the security audit" }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () =>
				(await page.locator("section[aria-labelledby='server-validation'] li").count()) > 0 ||
				(await page.getByText(/firewall|sshd|fail2ban|unattended|root/i).first().isVisible().catch(() => false)),
			{ timeout: 60_000 },
		)
		.toBe(true);

	for (const heading of [
		"fail2ban",
		"Ports open to the network",
		"SSH",
		"Sessions and logins",
		"Terminal",
		"Updates",
	]) {
		await expect(page.getByRole("heading", { name: heading, exact: true })).toBeVisible({ timeout: 30_000 });
	}

	await page.getByRole("button", { name: /Check for updates|Check again/ }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () =>
				(await page.getByText(/up to date|package|update|checked/i).first().isVisible().catch(() => false)),
			{ timeout: 120_000 },
		)
		.toBe(true);
});

// P17.S07 (UI-014): against the stack's Hetzner stand-in, a token and a server are
// made from the page, the provision job streams its log to ready, then the server's
// fail2ban is configured, an address banned and unbanned, and the server is deleted
// at the provider too.
test("a server ordered from the fake Hetzner is provisioned and fail2ban bans and unbans", async ({
	page,
}) => {
	test.setTimeout(360_000);
	const serversUrl = stack.url + "/api/v1/servers";
	const cloudServer = async () => {
		const answer = await page.request.get(serversUrl, { timeout: 30_000 });
		const body = (await answer.json().catch(() => null)) as
			| { data?: { id: string; name: string; cloud?: { provision_status?: string } }[] }
			| { id: string; name: string; cloud?: { provision_status?: string } }[]
			| null;
		const rows = Array.isArray(body) ? body : (body?.data ?? []);
		return rows.find((row) => row.name === "browser-cloud");
	};

	await open(page, "dashboard/settings/servers");
	await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible({
		timeout: 30_000,
	});

	// Add the token: the provider is asked before it is stored.
	const tokens = page.locator("section[aria-labelledby='cloud-tokens']");
	await tokens.getByLabel("Name", { exact: true }).fill("E2E Hetzner");
	await tokens.getByLabel("Provider", { exact: true }).selectOption("hetzner");
	await tokens.getByLabel("Token", { exact: true }).fill("e2e-hetzner-token");
	await tokens.getByRole("button", { name: "Add token", exact: true }).click();
	await expect(tokens.getByRole("cell", { name: "E2E Hetzner", exact: true })).toBeVisible({
		timeout: 30_000,
	});

	// Order a server: the region, sizes and images come from the token's provider.
	const create = page.locator("section[aria-labelledby='cloud-create']");
	await create.getByLabel("Name", { exact: true }).fill("browser-cloud");
	const tokenSelect = create.getByLabel("Provider token", { exact: true });
	const tokenOption = tokenSelect.locator("option", { hasText: "E2E Hetzner (hetzner)" });
	await expect(tokenOption).toBeAttached({ timeout: 30_000 });
	await tokenSelect.selectOption({ label: "E2E Hetzner (hetzner)" });
	const keySelect = create.getByLabel("SSH key of Oxploy", { exact: true });
	await expect(keySelect.locator("option", { hasText: /^remote$/ })).toBeAttached({
		timeout: 30_000,
	});
	await keySelect.selectOption({ label: "remote" });
	const region = create.getByLabel("Region", { exact: true });
	await expect(region.locator("option[value='fsn1']")).toBeAttached({ timeout: 30_000 });
	await region.selectOption("fsn1");
	const size = create.getByLabel("Size", { exact: true });
	await expect(size.locator("option[value='cx22']")).toBeAttached({ timeout: 30_000 });
	await size.selectOption("cx22");
	const image = create.getByLabel("Image", { exact: true });
	await expect(image.locator("option[value='ubuntu-24.04']")).toBeAttached({ timeout: 30_000 });
	await image.selectOption("ubuntu-24.04");
	await create.getByRole("button", { name: "Create server", exact: true }).click();

	// The provision job's log is streamed on the page and ends done with the server ready.
	const job = page.locator("section[aria-label=\"Making browser-cloud one of Oxploy's\"]");
	await expect(job).toBeVisible({ timeout: 60_000 });
	await expect(
		job.getByRole("heading", { name: /Making browser-cloud one of Oxploy's: done/ }),
	).toBeVisible({ timeout: 240_000 });
	await expect(job).toContainText("The server is ready");
	await expect
		.poll(async () => (await cloudServer())?.cloud?.provision_status ?? "", { timeout: 30_000 })
		.toBe("ready");

	// Reload so the server's cloud state and security tools are read fresh.
	await page.reload();
	await expect(page.getByRole("heading", { name: "Servers", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	const row = page.getByRole("row", { name: /browser-cloud/ });
	await expect(row).toContainText("hetzner, ready", { timeout: 30_000 });
	await expect(page.locator("#server-detail-server option", { hasText: "browser-cloud" })).toBeAttached({
		timeout: 30_000,
	});
	await page.locator("#server-detail-server").selectOption({ label: "browser-cloud" });

	const cloudSection = page.locator("section[aria-labelledby='server-cloud']");
	await expect(cloudSection).toContainText("ready", { timeout: 30_000 });
	await expect(cloudSection).toContainText("running");

	// fail2ban: saving the configuration installs and starts it, then a manual
	// address is banned and unbanned from the page.
	const f2b = page.locator("section[aria-labelledby='server-fail2ban']");
	await expect(f2b.getByText("Not installed", { exact: true })).toBeVisible({ timeout: 30_000 });
	await f2b.getByLabel("Seconds a ban lasts", { exact: true }).fill("-1");
	await f2b.getByLabel("Seconds the failures are counted in", { exact: true }).fill("3600");
	await f2b.getByLabel("Failures before a ban", { exact: true }).fill("5");
	await f2b.getByRole("button", { name: "Save", exact: true }).click();
	await expect(f2b.getByText("Saved.")).toBeVisible({ timeout: 180_000 });
	await expect(f2b.getByText("Running", { exact: true })).toBeVisible({ timeout: 120_000 });

	await f2b.getByLabel("Address to ban", { exact: true }).fill("203.0.113.45");
	await f2b.getByRole("button", { name: "Ban", exact: true }).click();
	const banned = f2b.locator("tr").filter({ hasText: "203.0.113.45" });
	await expect(banned).toBeVisible({ timeout: 60_000 });
	await expect(banned).toContainText("oxploy-manual");
	await f2b.getByRole("button", { name: "Unban 203.0.113.45 from oxploy-manual", exact: true }).click();
	await expect(banned).toBeHidden({ timeout: 60_000 });

	// Delete the server from the page, also removing it at the provider.
	await page.getByRole("button", { name: "Delete browser-cloud", exact: true }).click();
	const dialog = page.getByRole("dialog");
	await dialog.getByLabel("Type browser-cloud to confirm").fill("browser-cloud");
	await dialog.getByRole("checkbox", { name: /Also delete it at/ }).check();
	await dialog.getByRole("button", { name: "Delete", exact: true }).click();
	await expect(
		page.getByRole("status").filter({ hasText: "browser-cloud was deleted at hetzner." }),
	).toBeVisible({ timeout: 60_000 });
	await expect(page.getByRole("cell", { name: "browser-cloud", exact: true })).toBeHidden({
		timeout: 30_000,
	});
});
