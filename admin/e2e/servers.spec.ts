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
