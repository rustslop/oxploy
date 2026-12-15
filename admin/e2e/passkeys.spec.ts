import { expect, test } from "@playwright/test";
import { stack } from "./stack";

// P14.S08 / IAM-021: register a passkey with a virtual authenticator, sign
// back in with it, and remove it. Sign-in is by email (the registration asks
// for no resident key), so the login page's email is typed first.
//
// The stack URL is on 127.0.0.1, but the server's WebAuthn RP ID comes from
// its admin_url (http://localhost:3000 by default), and credentials.create
// refuses an RP ID that is not a suffix of the origin host. So this spec
// signs in on the same server through its localhost name: same port, same
// app, and an origin the RP ID matches (found on CI, 2026-12-14).

const localUrl = stack.url.replace("127.0.0.1", "localhost");

test("register and sign in with a virtual passkey", async ({ page }) => {
	test.setTimeout(180_000);
	const openLocal = (route: string) => page.goto(`${localUrl}/#/${route}`);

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

	// Sign in on the localhost origin (the stored session is for 127.0.0.1
	// and does not carry over, as cookies are host-only).
	await page.context().clearCookies();
	await openLocal("");
	await page.getByLabel("Email").fill(stack.email);
	await page.getByLabel("Password").fill(stack.password);
	await page.getByRole("button", { name: "Login", exact: true }).click();
	await expect(page).toHaveURL(/\/dashboard$/, { timeout: 30_000 });

	// Passkeys on for the instance (the Authentication settings switch).
	await openLocal("dashboard/settings/authentication");
	await page.getByRole("tab", { name: "Settings" }).click();
	const passkeysSwitch = page.getByRole("switch", { name: "Passkeys" });
	await expect(passkeysSwitch).toBeVisible();
	if ((await passkeysSwitch.getAttribute("aria-checked")) !== "true") {
		await passkeysSwitch.click();
		await expect(passkeysSwitch).toHaveAttribute("aria-checked", "true");
	}

	// Register on the Profile page.
	await openLocal("dashboard/settings/profile");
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
	await openLocal("");
	await page.getByLabel("Email").fill(stack.email);
	await page.getByRole("button", { name: "Sign in with a passkey" }).click();
	await expect(page).toHaveURL(/\/dashboard$/, { timeout: 30_000 });

	// The passkey is listed for the account again.
	await openLocal("dashboard/settings/profile");
	await expect(page.getByText("Virtual key")).toBeVisible();

	await cdp.send("WebAuthn.removeVirtualAuthenticator", {
		authenticatorId: authenticator.authenticatorId,
	});
});