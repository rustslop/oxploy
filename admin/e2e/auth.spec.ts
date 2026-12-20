import { expect, request, test } from "@playwright/test";
import { open, stack } from "./stack";

test.use({ storageState: { cookies: [], origins: [] } });

test("the sign-in page signs the admin in", async ({ page }) => {
	test.setTimeout(60_000);
	await open(page, "");
	await expect(page.getByRole("heading", { name: "Sign in" })).toBeVisible();
	await page.getByLabel("Email").fill(stack.email);
	await page.getByLabel("Password").fill(stack.password);
	await page.getByRole("button", { name: "Login", exact: true }).click();
	// The same wait as setup.ts: the sign-in is an Argon2 verification, and this one
	// runs beside the other specs rather than alone.
	await expect(page).toHaveURL(/\/dashboard$/, { timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Welcome back" })).toBeVisible();
});

// P17.S25: the links the panel mails open their pages, not the sign-in page. The
// invitation is made for a real token; the reset link is opened as mailed (its token
// arrives by email, which this stack does not read, so the page and its form are what
// is asserted here).
test("an invitation link opens the invitation page with the invitation read", async ({ page }) => {
	test.setTimeout(120_000);
	const admin = await request.newContext({ baseURL: stack.url });
	const login = await admin.post("/api/v1/auth/login", {
		data: { email: stack.email, password: stack.password },
	});
	expect(login.ok(), "the admin signs in through the API").toBe(true);
	const orgs = await admin.get("/api/v1/organizations");
	const orgBody = (await orgs.json()) as { data?: { id: string }[] } | { id: string }[];
	const orgId = (Array.isArray(orgBody) ? orgBody : (orgBody.data ?? []))[0]?.id;
	expect(orgId, "the stack has an organization").toBeTruthy();
	const invited = await admin.post(`/api/v1/organizations/${orgId}/invitations`, {
		data: { email: "invited-e2e@example.com", role: "member" },
	});
	expect(invited.ok(), await invited.text()).toBe(true);
	const inviteUrl = ((await invited.json()) as { invite_url?: string }).invite_url;
	expect(inviteUrl, "the invitation answers its link").toBeTruthy();
	await admin.dispose();

	await page.goto(inviteUrl!.startsWith("http") ? inviteUrl! : `${stack.url}${inviteUrl}`);
	await expect(page.getByRole("heading", { name: "Accept Invitation" })).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.getByText("invited-e2e@example.com", { exact: true })).toBeVisible();
	await expect(page.getByRole("button", { name: "Accept Invitation" })).toBeVisible();
});

test("a password-reset link opens the page that sets the password", async ({ page }) => {
	await page.goto(`${stack.url}/reset-password?token=e2e-probe-token`);
	await expect(page.getByRole("heading", { name: "Reset your password" })).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.getByLabel("New password")).toBeVisible();
	await expect(page.getByRole("heading", { name: "Sign in" })).toBeHidden();
});


// P17.S09 (UI-027): a CLI sign-in started through the API is approved in the browser
// (after signing in, which the page asks for first) and the device polls back the key.
test("a CLI sign-in is approved in the browser and polls back approved", async ({ page }) => {
	test.setTimeout(180_000);
	const device = await request.newContext({ baseURL: stack.url });
	const started = await device.post("/api/v1/auth/cli/start", {
		data: { device_name: "E2E CLI" },
		timeout: 30_000,
	});
	expect(started.ok(), await started.text()).toBe(true);
	const start = (await started.json()) as {
		device_code: string;
		user_code: string;
		verification_url: string;
	};
	expect(start.user_code, "the start answers a user code").toBeTruthy();

	await page.goto(
		start.verification_url.startsWith("http")
			? start.verification_url
			: `${stack.url}${start.verification_url}`,
	);
	await expect.poll(
		async () => {
			if (await page.getByText("E2E CLI").first().isVisible().catch(() => false)) return true;
			const tryAgain = page.getByRole("button", { name: "Try again" });
			if (await tryAgain.isVisible().catch(() => false)) {
				await tryAgain.click({ timeout: 5_000 }).catch(() => {});
				await page.waitForTimeout(2_000);
				return false;
			}
			if (
				await page
					.getByRole("heading", { name: "Sign in" })
					.isVisible()
					.catch(() => false)
			) {
				await page.getByLabel("Email").fill(stack.email).catch(() => {});
				await page.getByLabel("Password").fill(stack.password).catch(() => {});
				await page
					.getByRole("button", { name: "Login", exact: true })
					.click({ timeout: 5_000 })
					.catch(() => {});
			}
			await page.waitForTimeout(2_000);
			return false;
		},
		{ timeout: 90_000 },
	).toBe(true);
	// The auth routes share a 5-burst / 1-per-2s limiter; another sign-in in the
	// suite can leave Approve answered 429. A person just clicks Approve again.
	await expect
		.poll(
			async () => {
				const approved = page.getByText(/Approved\. Go back to your terminal/);
				if (await approved.isVisible().catch(() => false)) return true;
				const approve = page.getByRole("button", { name: "Approve", exact: true });
				if (await approve.isVisible().catch(() => false)) {
					await approve.click({ timeout: 30_000 }).catch(() => {});
				}
				await page.waitForTimeout(2_500);
				return approved.isVisible().catch(() => false);
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	let pollKey = "";
	await expect
		.poll(
			async () => {
				const answer = await device
					.post("/api/v1/auth/cli/poll", {
						data: { device_code: start.device_code },
						timeout: 10_000,
					})
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as
					| { status?: string; key?: string }
					| null;
				pollKey = body?.key ?? "";
				return body?.status ?? "";
			},
			{ timeout: 60_000 },
		)
		.toBe("approved");
	expect(pollKey, "the approved key is answered once").toMatch(/^oxploy_/);
	await device.dispose();
});