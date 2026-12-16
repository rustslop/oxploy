import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { open, stack } from "./stack";

// P17.S06 (UI-012): a Cloudflare DNS provider made from the DNS Providers page tests
// against the stack's Cloudflare stand-in, syncs its zone, holds a record made and
// changed from the page, and a domain added from the application page under that
// zone gets its record made at the provider (auto DNS), which the page's DNS note
// and the tracked records both say.
test("a domain added from the page gets its record made at the fake provider", async ({ page }) => {
	test.setTimeout(240_000);
	expect(stack.dns, "the stack points the panel at its Cloudflare stand-in").toBeTruthy();

	await open(page, "dashboard/settings/dns");
	await expect(page.getByRole("heading", { name: "DNS Providers", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Add Provider", exact: true }).click();
	await page.getByLabel("Name", { exact: true }).fill("E2E Cloudflare", { timeout: 30_000 });
	await page.getByLabel("API token", { exact: true }).fill("e2e-dns-token", { timeout: 30_000 });
	await page.getByRole("button", { name: "Add Provider", exact: true }).last().click();
	await expect(page.getByText("E2E Cloudflare", { exact: true }).first()).toBeVisible({
		timeout: 30_000,
	});

	await page.getByRole("button", { name: "Test connection for E2E Cloudflare" }).click({
		timeout: 30_000,
	});
	await expect(
		page.getByText("E2E Cloudflare: Connected: the token reaches the provider."),
	).toBeVisible({ timeout: 60_000 });

	await page.getByRole("button", { name: "Zones and records for E2E Cloudflare" }).click();
	await page.getByRole("button", { name: "Sync zones" }).click({ timeout: 30_000 });
	await expect(page.getByText(/Stored 1 zones\./)).toBeVisible({ timeout: 60_000 });
	await expect(page.getByRole("cell", { name: "e2e.test", exact: true })).toBeVisible({
		timeout: 30_000,
	});

	// A record made by hand at the provider, changed, and left for no later spec.
	await page.getByRole("button", { name: "Records of e2e.test" }).click({ timeout: 30_000 });
	await page.getByLabel("Name", { exact: true }).fill("manual.e2e.test", { timeout: 30_000 });
	await page.getByLabel("Points at").fill("203.0.113.7", { timeout: 30_000 });
	await page.getByRole("button", { name: "Add record" }).click({ timeout: 30_000 });
	await expect(page.getByRole("cell", { name: "manual.e2e.test", exact: true })).toBeVisible({
		timeout: 60_000,
	});
	await expect(page.getByRole("cell", { name: "203.0.113.7", exact: true })).toBeVisible();
	await page.getByRole("button", { name: "Change manual.e2e.test" }).click({ timeout: 30_000 });
	await page.getByRole("dialog").getByLabel("Points at").fill("203.0.113.9", { timeout: 30_000 });
	await page.getByRole("dialog").getByRole("button", { name: "Save", exact: true }).click();
	await expect(page.getByRole("cell", { name: "203.0.113.9", exact: true })).toBeVisible({
		timeout: 60_000,
	});

	// Auto DNS needs a public address for the record to point at: the
	// stack's server has none configured, so one is named for this test
	// (and the original restored after the domain is removed below).
	const ipAnswer = await page.request.get(stack.url + "/api/v1/settings/server-ip", {
		timeout: 30_000,
	});
	const originalIp =
		((await ipAnswer.json().catch(() => null)) as { server_ip?: string | null } | null)
			?.server_ip ?? "";
	const namedIp = await page.request.post(stack.url + "/api/v1/settings/server-ip", {
		data: { server_ip: "93.184.216.34" },
		timeout: 30_000,
	});
	expect(namedIp.ok(), await namedIp.text()).toBe(true);

	// Auto DNS: the domain is added from the application page, and the note the form
	// keeps open says its record was made (DNS-004), not left to the user.
	await openService(page, stack.application);
	await page.getByRole("tab", { name: "Domains", exact: true }).click({ timeout: 30_000 });
	await page.getByRole("button", { name: "Add Domain", exact: true }).first().click({
		timeout: 30_000,
	});
	// Scoped to the dialog: the application's page has a health-check Host too.
	await page.getByRole("dialog").getByLabel("Host").fill("autodns.e2e.test", { timeout: 30_000 });
	await page.getByRole("dialog").getByRole("button", { name: "Add Domain", exact: true }).click();
	await expect(page.getByText(/DNS record:/).first()).toBeVisible({ timeout: 60_000 });
	await expect(page.getByText(/No DNS provider has a zone/)).toHaveCount(0);
	await page.keyboard.press("Escape");

	const providers = await page.request.get(stack.url + "/api/v1/dns-providers", {
		timeout: 30_000,
	});
	const providerBody = (await providers.json()) as
		| { id: string; name: string }[]
		| { data?: { id: string; name: string }[] };
	const providerRows = Array.isArray(providerBody) ? providerBody : (providerBody.data ?? []);
	const provider = providerRows.find((row) => row.name === "E2E Cloudflare");
	expect(provider, "the provider is listed").toBeTruthy();
	// The tracked record stands once the provider's list is read back: the
	// make is queued behind the domain's own save, so it is polled for.
	await expect
		.poll(
			async () => {
				const overview = await page.request.get(
					stack.url + "/api/v1/dns-providers/" + provider!.id + "/managed-dns",
					{ timeout: 10_000 },
				);
				const overviewBody = (await overview.json().catch(() => null)) as
					| { records?: { name?: string }[] }
					| null;
				return (overviewBody?.records ?? []).some((row) =>
					(row.name ?? "").includes("autodns"),
				);
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	// Leave the stack as it was found: the domain and its tracked record go, the
	// hand-made record is deleted from the page, and the provider with it.
	const applications = await page.request.get(stack.url + "/api/v1/applications", {
		timeout: 30_000,
	});
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	const domains = await page.request.get(
		stack.url + "/api/v1/domains?application_id=" + application!.id,
		{ timeout: 30_000 },
	);
	const domainRows = (await domains.json()) as { data?: { id: string; host: string }[] };
	const domain = (domainRows.data ?? []).find((row) => row.host === "autodns.e2e.test");
	expect(domain, "the auto-DNS domain stands").toBeTruthy();
	const removedDomain = await page.request.delete(
		stack.url + "/api/v1/domains/" + domain!.id,
		{ timeout: 30_000 },
	);
	expect(removedDomain.ok(), await removedDomain.text()).toBe(true);

	await open(page, "dashboard/settings/dns");
	await expect(page.getByRole("heading", { name: "DNS Providers", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Zones and records for E2E Cloudflare" }).click({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Records of e2e.test" }).click({ timeout: 30_000 });
	await expect(page.getByRole("cell", { name: "manual.e2e.test", exact: true })).toBeVisible({
		timeout: 60_000,
	});
	await page.request.post(stack.url + "/api/v1/settings/server-ip", {
		data: { server_ip: originalIp },
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Delete manual.e2e.test" }).click({ timeout: 30_000 });
	await page.getByRole("dialog").getByRole("button", { name: "Delete", exact: true }).click();
	await expect(page.getByRole("cell", { name: "manual.e2e.test", exact: true })).toBeHidden({
		timeout: 60_000,
	});
	// The provider goes once nothing it tracks still stands; the tracked
	// record's own removal trails the domain's, so the delete is retried
	// until the row is gone.
	await expect
		.poll(
			async () => {
				if (
					await page
						.getByText("E2E Cloudflare", { exact: true })
						.first()
						.isHidden()
						.catch(() => false)
				) {
					return true;
				}
				await page
					.getByRole("button", { name: "Delete E2E Cloudflare" })
					.click({ timeout: 5_000 })
					.catch(() => {});
				await page
					.getByRole("dialog")
					.getByRole("button", { name: "Delete", exact: true })
					.click({ timeout: 5_000 })
					.catch(() => {});
				await page.waitForTimeout(2_000);
				return false;
			},
			{ timeout: 120_000 },
		)
		.toBe(true);
});

// P17.S06 (UI-012): the forward-auth form of the Proxy page deploys the auth
// service on this host against an SSO provider whose issuer is the stack's OIDC
// stand-in; a domain protected with it then refuses an unauthenticated request
// through the proxy, and the service is removed from the page again.
test("the forward-auth form deploys the auth service and protects a domain", async ({ page }) => {
	test.setTimeout(300_000);
	expect(stack.oidc, "the stack carries its OIDC stand-in's issuer").toBeTruthy();
	expect(stack.proxy, "the stack publishes its proxy").toBeTruthy();

	const provider = await page.request.post(stack.url + "/api/v1/sso/providers", {
		data: {
			provider_id: "e2e-forward-idp",
			issuer: stack.oidc,
			domain: "example.com",
			oidc: {
				client_id: "e2e-client",
				client_secret: "e2e-secret",
				authorization_url: stack.oidc + "/authorize",
				token_url: stack.oidc + "/token",
				userinfo_url: stack.oidc + "/userinfo",
				scopes: "openid email profile",
			},
		},
		timeout: 30_000,
	});
	expect(provider.ok(), await provider.text()).toBe(true);
	let protectedDomainId: string | undefined;

	try {
		await open(page, "dashboard/settings/proxy");
		await expect(page.getByRole("heading", { name: "Proxy", exact: true, level: 1 })).toBeVisible({
			timeout: 30_000,
		});
		// Exact labels: the HTTPS switch's label contains "auth domain" too.
		await page.getByLabel("Auth domain", { exact: true }).fill("auth.e2e.test", { timeout: 30_000 });
		await page.getByLabel("Base domain", { exact: true }).fill("e2e.test", { timeout: 30_000 });
		const httpsSwitch = page.getByRole("checkbox", {
			name: "Serve the auth domain over HTTPS",
		});
		if (await httpsSwitch.isChecked()) await httpsSwitch.click({ timeout: 30_000 });
		await page.getByLabel("Sign-in provider").selectOption("e2e-forward-idp", { timeout: 30_000 });
		await page.getByLabel("Certificate", { exact: true }).selectOption("none", { timeout: 30_000 });
		await page.getByRole("button", { name: "Deploy", exact: true }).click({ timeout: 30_000 });

		const authStatus = async () => {
			const answer = await page.request.get(stack.url + "/api/v1/servers/local/forward-auth", {
				timeout: 10_000,
			});
			return (await answer.json().catch(() => null)) as {
				configured?: boolean;
				container_status?: string | null;
				error?: string | null;
			} | null;
		};
		await expect
			.poll(async () => (await authStatus())?.configured, { timeout: 180_000 })
			.toBe(true);
		await expect
			.poll(async () => (await authStatus())?.container_status, { timeout: 180_000 })
			.toBe("running");

		const applications = await page.request.get(stack.url + "/api/v1/applications", {
			timeout: 30_000,
		});
		const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
		const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
		expect(application, "the stack's application is listed").toBeTruthy();
		const protectedHost = "protected.e2e.test";
		const created = await page.request.post(stack.url + "/api/v1/domains", {
			data: {
				host: protectedHost,
				https: false,
				port: 80,
				certificate_type: "none",
				application_id: application!.id,
				forward_auth_enabled: true,
			},
			timeout: 30_000,
		});
		expect(created.ok(), await created.text()).toBe(true);
		const protectedBody = (await created.json().catch(() => null)) as
			| { id?: string; data?: { id: string } }
			| null;
		protectedDomainId = protectedBody?.id ?? protectedBody?.data?.id;

		// An unauthenticated request to the protected domain is turned away to sign
		// in at the auth domain, not served by the application.
		const refused = async () => {
			const answer = await page.request
				.get(stack.proxy! + "/", {
					headers: { Host: protectedHost },
					maxRedirects: 0,
					timeout: 15_000,
				})
				.catch(() => null);
			return answer;
		};
		const answer = await (async () => {
			let last = await refused();
			await expect
				.poll(
					async () => {
						last = await refused();
						return last !== null && [301, 302, 401].includes(last.status());
					},
					{ timeout: 120_000 },
				)
				.toBe(true);
			return last!;
		})();
		const location = answer.headers().location ?? "";
		if (answer.status() !== 401) {
			expect(location).toContain("auth.e2e.test");
		}
	} finally {
		if (protectedDomainId) {
			await page.request
				.delete(stack.url + "/api/v1/domains/" + protectedDomainId, { timeout: 30_000 })
				.catch(() => null);
		}
		// Soft: a cleanup refusal must not mask the failure that brought us here.
		const removed = await page.request.delete(stack.url + "/api/v1/servers/local/forward-auth", {
			data: { confirm: true },
			timeout: 60_000,
		});
		expect.soft(removed.ok(), await removed.text()).toBe(true);
		const deletedProvider = await page.request.delete(
			stack.url + "/api/v1/sso/providers/e2e-forward-idp",
			{ timeout: 30_000 },
		);
		expect.soft(deletedProvider.ok(), await deletedProvider.text()).toBe(true);
	}
});
