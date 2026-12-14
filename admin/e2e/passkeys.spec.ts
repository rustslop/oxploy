import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P14.S08 / IAM-021: register a passkey with a virtual authenticator, sign
// back in with it, and remove it. Sign-in is by email (the registration asks
// for no resident key), so the login page's email is typed first.

test("register and sign in with a virtual passkey", async ({ page }) => {
	test.setTimeout(120_000);

	// A virtual authenticator with user verification and automatic presence,
	// the way Playwright's CDP WebAuthn domain offers one.
	const failures: string[] = [];
	page.on("response", async (response) => {
		if (response.url().includes("/auth/passkey/register/")) {
			let body = "";
			try {
				body = await response.text();
			} catch {}
			failures.push(`${response.status()} ${response.url()} ${body.slice(0, 400)}`);
		}
	});
	page.on("console", (message) => {
		if (message.type() === "error") failures.push(`console: ${message.text()}`);
	});
	page.on("pageerror", (error) => failures.push(`pageerror: ${error.message}`));

	const cdp = await page.context().newCDPSession(page);
	await cdp.send("WebAuthn.enable");
	const authenticator = await cdp.send("WebAuthn.addVirtualAuthenticator", {
		options: {
			protocol: "ctap2",
			transport: "usb",
			hasResidentKey: true,
			hasUserVerification: true,
			isUserVerified: true,
			automaticPresenceSimulation: true,
		},
	});

	// Passkeys on for the instance (the Authentication settings switch).
	await open(page, "dashboard/settings/authentication");
	await page.getByRole("tab", { name: "Settings" }).click();
	const passkeysSwitch = page.getByRole("switch", { name: "Passkeys" });
	await expect(passkeysSwitch).toBeVisible();
	if ((await passkeysSwitch.getAttribute("aria-checked")) !== "true") {
		await passkeysSwitch.click();
		await expect(passkeysSwitch).toHaveAttribute("aria-checked", "true");
	}

	// Register on the Profile page.
	await open(page, "dashboard/settings/profile");
	await page.getByRole("button", { name: "Add a passkey" }).click();
	await page.getByLabel("Name", { exact: true }).fill("Virtual key");
	await page.getByRole("button", { name: "Continue" }).click();
	await page.waitForTimeout(5_000);
	const alert = page.getByRole("alert").first();
	if (await alert.isVisible().catch(() => false)) {
		throw new Error(
			`passkey registration failed: ${await alert.innerText()}\nnetwork:\n${failures.join("\n")}`,
		);
	}
	await expect(page.getByText("Virtual key")).toBeVisible({ timeout: 30_000 });

	// Sign out by clearing the session, then sign in with the passkey: type
	// the email, choose the passkey, land on the dashboard.
	await page.context().clearCookies();
	await open(page, "");
	await page.getByLabel("Email").fill(stack.email);
	await page.getByRole("button", { name: "Sign in with a passkey" }).click();
	await expect(page).toHaveURL(/\/dashboard$/, { timeout: 30_000 });

	// The passkey is listed for the account again.
	await open(page, "dashboard/settings/profile");
	await expect(page.getByText("Virtual key")).toBeVisible();

	await cdp.send("WebAuthn.removeVirtualAuthenticator", {
		authenticatorId: authenticator.authenticatorId,
	});
});