import { createServer } from "node:net";
import { expect, request, test } from "@playwright/test";
import { SESSION } from "./session";
import { open, stack } from "./stack";

// P17.S09/S24: a user made through the API is listed on the Users page with its lifecycle
// controls; Ban and Unban from the page take effect at sign-in, and a member promoted to
// admin from the page gains the organization-admin powers it had not before.
test("a user made through the API can be banned, unbanned and made an organization admin", async ({
	page,
}) => {
	test.setTimeout(240_000);
	const email = "e2e-user@example.com";
	const password = "E2E-password-12345";
	const created = await page.request.post(`${stack.url}/api/v1/users`, {
		data: { email, password, first_name: "E2E", last_name: "User" },
	});
	expect(created.ok(), await created.text()).toBe(true);

	await open(page, "dashboard/settings/users");
	await expect(page.getByRole("heading", { name: "Users", exact: true })).toBeVisible();
	// The users table comes before the organization members table, which names the same email.
	const row = page.locator("tr", { hasText: email }).first();
	await expect(row).toBeVisible({ timeout: 30_000 });

	const signInAs = async (pw: string) => {
		const context = await request.newContext({ baseURL: stack.url });
		const answer = await context.post("/api/v1/auth/login", { data: { email, password: pw } });
		return { context, ok: answer.ok() };
	};

	// Ban from the page: the dialog asks a reason, and a banned account cannot sign in.
	await row.getByRole("button", { name: "Ban", exact: true }).click();
	await expect(page.getByRole("heading", { name: /Ban E2E User/ })).toBeVisible();
	await page.locator("#ban-reason").fill("e2e ban proof");
	await page.getByRole("button", { name: "Ban user" }).click();
	await expect(page.getByRole("heading", { name: /Ban E2E User/ })).toBeHidden({ timeout: 30_000 });
	const banned = await signInAs(password);
	expect(banned.ok, "a banned user cannot sign in").toBe(false);
	await banned.context.dispose();

	// Unban from the page: the same credentials sign in again.
	await row.getByRole("button", { name: "Unban", exact: true }).click();
	await expect.poll(async () => (await signInAs(password)).ok, { timeout: 30_000 }).toBe(true);

	// Make the user a member of the stack organization by accepting its invitation,
	// then promote it from the page.
	const orgs = await page.request.get(`${stack.url}/api/v1/organizations`);
	const orgList = (await orgs.json()) as { data?: { id: string }[] } | { id: string }[];
	const orgId = (Array.isArray(orgList) ? orgList : (orgList.data ?? []))[0]?.id;
	expect(orgId, "the stack has an organization").toBeTruthy();

	const membersOf = async (who: typeof page.request) => {
		const answer = await who.get(`${stack.url}/api/v1/organizations/${orgId}/members`);
		const body = (await answer.json().catch(() => null)) as unknown;
		const rows = (Array.isArray(body) ? body : ((body as { data?: unknown[] })?.data ?? [])) as {
			id: string;
			user_id: string;
			email?: string | null;
			role: string;
		}[];
		return { ok: answer.ok(), rows };
	};
	let membership = (await membersOf(page.request)).rows.find((m) => m.email === email);
	if (!membership) {
		const invited = await page.request.post(`${stack.url}/api/v1/organizations/${orgId}/invitations`, {
			data: { email, role: "member" },
		});
		expect(invited.ok(), await invited.text()).toBe(true);
		const inviteBody = (await invited.json()) as { invite_url?: string };
		const token = new URL(inviteBody.invite_url ?? "", stack.url).searchParams.get("token");
		expect(token, "the invitation carries a token").toBeTruthy();
		const accepted = await page.request.post(`${stack.url}/api/v1/invitations/${token}/accept`);
		expect(accepted.ok(), await accepted.text()).toBe(true);
		membership = (await membersOf(page.request)).rows.find((m) => m.email === email);
	}
	expect(membership, "the user is a member of the organization").toBeTruthy();

	// As a plain member it cannot change member roles; that is the power promotion adds.
	const asMember = await signInAs(password);
	expect(asMember.ok).toBe(true);
	const demoteAttempt = await asMember.context.patch(
		`/api/v1/organizations/${orgId}/members/${membership!.id}/role`,
		{ data: { role: "admin" } },
	);
	expect(demoteAttempt.ok(), "a plain member cannot promote itself").toBe(false);

	await page.reload();
	await expect(page.getByRole("heading", { name: "Users", exact: true })).toBeVisible();
	const memberRow = page.locator("tr", { hasText: email }).last();
	await memberRow.getByRole("button", { name: "Edit role and reach" }).click();
	await page.getByLabel("Role", { exact: true }).selectOption("admin");
	await page.getByRole("button", { name: "Save member" }).click();
	await expect
		.poll(async () => (await membersOf(page.request)).rows.find((m) => m.email === email)?.role, {
			timeout: 30_000,
		})
		.toBe("admin");

	// The promotion revoked the member's sessions (a role change does), so it signs in again
	// before it uses its new powers.
	await asMember.context.dispose();
	const asAdmin = await signInAs(password);
	expect(asAdmin.ok).toBe(true);
	const promoteAttempt = await asAdmin.context.patch(
		`/api/v1/organizations/${orgId}/members/${membership!.id}/role`,
		{ data: { role: "admin" } },
	);
	expect(promoteAttempt.ok(), await promoteAttempt.text()).toBe(true);
	await asAdmin.context.dispose();


});

// P17.S24 (UI-042): a service user made from the Users page form is listed with its
// address, and removing it through its typed confirm takes it from the list.
test("a service user made from the page is listed and can be removed", async ({ page }) => {
	test.setTimeout(240_000);

	const orgs = await page.request.get(stack.url + "/api/v1/organizations");
	const orgList = (await orgs.json()) as { data?: { id: string }[] } | { id: string }[];
	const orgId = (Array.isArray(orgList) ? orgList : (orgList.data ?? []))[0]?.id;
	expect(orgId, "the stack has an organization").toBeTruthy();

	await open(page, "dashboard/settings/users");
	await expect(page.getByRole("heading", { name: "Users", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.getByText("Service users", { exact: true })).toBeVisible({ timeout: 30_000 });

	const form = page.locator("form", { hasText: "New service user" });
	await form.getByLabel("Name", { exact: true }).fill("e2e-service");
	await form.getByLabel("What it is for").fill("E2E service user");
	await page.getByRole("button", { name: "Make service user" }).click();

	const row = page.locator("tr", { hasText: "e2e-service" });
	await expect(row).toBeVisible({ timeout: 30_000 });

	const listed = await page.request.get(stack.url + "/api/v1/organizations/" + orgId! + "/service-users");
	expect(listed.ok(), await listed.text()).toBe(true);
	const listedBody = (await listed.json()) as
		| { data?: { name?: string }[] }
		| { name?: string }[];
	const rows = Array.isArray(listedBody) ? listedBody : (listedBody.data ?? []);
	expect(rows.some((entry) => entry.name === "e2e-service"), "the API lists the service user").toBe(true);

	await row.getByRole("button", { name: "Delete", exact: true }).click();
	await expect(page.getByRole("heading", { name: "Delete this service user?" })).toBeVisible();
	await page.getByLabel("Type e2e-service to confirm").fill("e2e-service");
	await page.getByRole("button", { name: "Delete service user" }).click();
	await expect(row).toBeHidden({ timeout: 30_000 });
});

// P17.S24 (UI-042): an account with no organization to be sole owner of is removed
// from the Profile page with the code emailed to it: a fake SMTP inbox on this
// machine (the panel is opted into plain SMTP for the harness) receives the code,
// and afterwards the account can neither sign in nor be read by the admin.
test("an account removed from Profile with its emailed code is gone", async ({ page }) => {
	test.setTimeout(300_000);

	const received: string[] = [];
	let authStage = 0;
	const smtp = createServer((socket) => {
		let dataMode = false;
		let buffer = "";
		socket.write("220 fake.local ESMTP ready\r\n");
		socket.on("data", (chunk) => {
			const text = chunk.toString();
			if (dataMode) {
				buffer += text;
				if (buffer.includes("\r\n.\r\n")) {
					received.push(buffer);
					buffer = "";
					dataMode = false;
					socket.write("250 OK: message queued\r\n");
				}
				return;
			}
			for (const line of text.split("\r\n").filter(Boolean)) {
				const parts = line.split(" ");
				const command = (parts[0] ?? "").toUpperCase();
				if (authStage === 1) {
					authStage = 2;
					socket.write("334 " + Buffer.from("Password:").toString("base64") + "\r\n");
				} else if (authStage === 2) {
					authStage = 0;
					socket.write("235 Authentication successful\r\n");
				} else if (command === "EHLO" || command === "HELO") {
					socket.write("250-fake.local\r\n250 AUTH LOGIN PLAIN\r\n");
				} else if (command === "AUTH") {
					if ((parts[1] ?? "").toUpperCase() === "PLAIN" && parts[2]) {
						socket.write("235 Authentication successful\r\n");
					} else if ((parts[1] ?? "").toUpperCase() === "PLAIN") {
						socket.write("334 \r\n");
						authStage = 2;
					} else {
						socket.write("334 " + Buffer.from("Username:").toString("base64") + "\r\n");
						authStage = 1;
					}
				} else if (command === "DATA") {
					dataMode = true;
					buffer = "";
					socket.write("354 End data with <CR><LF>.<CR><LF>\r\n");
				} else if (command === "QUIT") {
					socket.write("221 Bye\r\n");
					socket.end();
				} else {
					socket.write("250 OK\r\n");
				}
			}
		});
	});
	await new Promise<void>((resolve) => smtp.listen(0, "127.0.0.1", resolve));
	const smtpPort = (smtp.address() as { port: number }).port;

	const email = "e2e-delete@example.com";
	const password = "E2E-delete-pass-12345";
	try {
		const mailed = await page.request.post(stack.url + "/api/v1/notifications/email", {
			data: {
				name: "E2E Mail",
				smtp_server: "127.0.0.1",
				smtp_port: smtpPort,
				username: "e2e",
				password: "e2e-pass",
				from_address: "oxploy@example.com",
				to_addresses: [email],
			},
			timeout: 30_000,
		});
		expect(mailed.ok(), await mailed.text()).toBe(true);

		const created = await page.request.post(stack.url + "/api/v1/users", {
			data: { email, password, first_name: "E2E", last_name: "Delete" },
			timeout: 30_000,
		});
		expect(created.ok(), await created.text()).toBe(true);
		const createdBody = (await created.json()) as { id?: string; data?: { id: string } };
		const userId = createdBody.id ?? createdBody.data?.id;
		expect(userId, "the throwaway user has an id").toBeTruthy();

		// Sign in as the throwaway user and remove the account from Profile.
		await page.context().clearCookies();
		await open(page, "");
		await page.getByLabel("Email").fill(email);
		await page.getByLabel("Password").fill(password);
		await page.getByRole("button", { name: "Login", exact: true }).click();
		// The suite signs in often enough that the login rate limit answers
		// "Too Many Requests" at this point (seen in CI): ask again until it lets
		// this one through, as the page's own message tells a person to wait.
		await expect
			.poll(
				async () => {
					if (page.url().endsWith("/dashboard")) return true;
					await page
						.getByRole("button", { name: "Login", exact: true })
						.click({ timeout: 5_000 })
						.catch(() => {});
					await page.waitForTimeout(2_000);
					return page.url().endsWith("/dashboard");
				},
				{ timeout: 90_000 },
			)
			.toBe(true);

		await open(page, "dashboard/settings/profile");
		const check = page.getByRole("button", { name: "Check whether I can delete my account" });
		await check.scrollIntoViewIfNeeded();
		await check.click();
		await expect(page.getByText("You can delete your account")).toBeVisible({ timeout: 30_000 });
		await page.getByRole("button", { name: "Email me a confirmation code" }).click();
		await expect(
			page.getByText("A confirmation code has been sent to your email address."),
		).toBeVisible({ timeout: 30_000 });

		// The mail itself reaches the fake inbox first...
		await expect
			.poll(() => received.join("\n").includes(email), { timeout: 60_000 })
			.toBe(true);
		// ...and the code is read from it, quoted-printable soft breaks and a
		// base64 part notwithstanding.
		const rawMail = received.join("\n");
		const unfolded = rawMail.replace(/=\r?\n/g, "");
		const plain = unfolded.replace(/<[^>]+>/g, " ");
		let code = plain.match(/account:\s*([0-9A-Za-z]{6,})/)?.[1] ?? "";
		if (!code) {
			const decoded = Buffer.from(unfolded.replace(/[^A-Za-z0-9+/=\r\n]/g, ""), "base64")
				.toString("utf8")
				.replace(/<[^>]+>/g, " ");
			code = decoded.match(/account:\s*([0-9A-Za-z]{6,})/)?.[1] ?? "";
		}
		if (!code) code = plain.match(/(?<![0-9A-Za-z])([0-9A-Za-z]{12})(?![0-9A-Za-z])/)?.[1] ?? "";
		expect(code, "the emailed code is readable in: " + plain.slice(0, 400)).toHaveLength(12);

		await page.locator("#delete-code").fill(code);
		await page.getByRole("button", { name: "Delete my account", exact: true }).first().click();
		const confirm = page.getByRole("dialog");
		await expect(confirm.getByRole("heading", { name: "Delete your account?" })).toBeVisible({
			timeout: 30_000,
		});
		await confirm.getByLabel("Type " + email + " to confirm").fill(email);
		await confirm.getByRole("button", { name: "Delete my account" }).click();

		// Back at sign-in, and the account is gone for sign-in and for the admin.
		// Wait for the Login button, not the Email label: the Profile page has an
		// Email label of its own and would match before the delete response lands.
		await expect(page.getByRole("button", { name: "Login", exact: true })).toBeVisible({
			timeout: 30_000,
		});
		const denied = await request.newContext({ baseURL: stack.url });
		await expect
			.poll(
				async () => (await denied.post("/api/v1/auth/login", { data: { email, password } })).ok(),
				{ timeout: 30_000 },
			)
			.toBe(false);

		// The admin as the suite signed in (setup.ts), without typing its password again.
		const admin = await request.newContext({ baseURL: stack.url, storageState: SESSION });
		const read = await admin.get("/api/v1/users/" + userId);
		expect(read.ok(), "the admin can no longer read the deleted account").toBe(false);
		await denied.dispose();
		await admin.dispose();
	} finally {
		smtp.close();
	}
});

