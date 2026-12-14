import { expect, request, test } from "@playwright/test";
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

	// The Groups page of the organization opens (P17.S11).
	await open(page, "dashboard/settings/groups");
	await expect(page.getByRole("heading", { name: "Groups", exact: true })).toBeVisible({ timeout: 30_000 });
});
