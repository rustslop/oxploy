import { generateKeyPairSync } from "node:crypto";
import { createServer } from "node:http";
import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S06/S19: a GitHub provider made through the API is listed; a stand-in for GitHub
// on this machine answers the manifest code exchange (with a real RSA key the panel
// can sign with), the install redirect back to the panel, the installation read, the
// permissions read and the repositories listing. The browser goes from the manifest
// callback to the Git Providers page (never JSON), installs the App through the
// stand-in, and the Test button answers from the stand-in.
test("a GitHub provider is listed, its App is made and installed through a stand-in, and its Test button is clicked", async ({
	page,
}) => {
	test.setTimeout(240_000);

	const { privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
	const pem = privateKey.export({ type: "pkcs1", format: "pem" }) as string;
	const conversions: string[] = [];
	const reposRequests: string[] = [];
	let providerId = "";
	const standIn = createServer((req, res) => {
		const url = new URL(req.url ?? "/", "http://127.0.0.1");
		const json = (value: unknown) => {
			res.writeHead(200, { "content-type": "application/json" });
			res.end(JSON.stringify(value));
		};
		if (req.method === "POST" && url.pathname.startsWith("/app-manifests/")) {
			conversions.push(url.pathname);
			json({
				id: 987654321,
				slug: "e2e-stand-in-app",
				name: "E2E Stand-in App",
				client_id: "Iv1.e2eclientid",
				client_secret: "e2e-client-secret",
				pem,
				webhook_secret: "e2e-webhook-secret",
			});
			return;
		}
		if (req.method === "GET" && url.pathname === "/app") {
			json({
				id: 987654321,
				slug: "e2e-stand-in-app",
				name: "E2E Stand-in App",
				permissions: { contents: "read", metadata: "read", pull_requests: "read" },
				events: ["push", "pull_request"],
			});
			return;
		}
		if (req.method === "GET" && /^\/app\/installations\/\d+$/.test(url.pathname)) {
			json({ app_id: 987654321, account_login: "e2e-acct" });
			return;
		}
		if (req.method === "POST" && /^\/app\/installations\/\d+\/access_tokens$/.test(url.pathname)) {
			json({ token: "ghs_e2e_standin", expires_at: "2030-01-01T00:00:00Z" });
			return;
		}
		if (req.method === "GET" && url.pathname === "/user/repos") {
			reposRequests.push(url.pathname);
			json([]);
			return;
		}
		if (req.method === "GET" && url.pathname.endsWith("/installations/new")) {
			const state = url.searchParams.get("state") ?? "";
			res.writeHead(302, {
				location: `${stack.url}/api/v1/github/manifest/${providerId}/installed?installation_id=424242&setup_action=install&state=${encodeURIComponent(state)}`,
			});
			res.end();
			return;
		}
		res.writeHead(404).end();
	});
	await new Promise<void>((resolve) => standIn.listen(0, "127.0.0.1", resolve));
	const standInPort = (standIn.address() as { port: number }).port;
	const standInUrl = `http://127.0.0.1:${standInPort}`;

	try {
		const orgs = await page.request.get(`${stack.url}/api/v1/organizations`, { timeout: 30_000 });
		const orgList = (await orgs.json()) as { data?: { id: string }[] } | { id: string }[];
		const orgId = (Array.isArray(orgList) ? orgList : (orgList.data ?? []))[0]?.id;
		expect(orgId, "the stack has an organization").toBeTruthy();
		const me = await page.request.get(`${stack.url}/api/v1/users/me`, { timeout: 30_000 });
		const meBody = (await me.json()) as { id: string };
		const created = await page.request.post(`${stack.url}/api/v1/git-providers`, {
			data: { name: "E2E GitHub", provider_type: "github", organization_id: orgId, user_id: meBody.id },
			timeout: 30_000,
		});
		const provider = (await created.json()) as { id: string };
		expect(created.ok(), "the provider is made").toBe(true);
		providerId = provider.id;

		await open(page, "dashboard/settings/git-providers");
		await expect(page.getByRole("heading", { name: "Git Providers", exact: true })).toBeVisible();
		await expect(page.getByText("E2E GitHub", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

		const started = await page.request.post(`${stack.url}/api/v1/github/${provider.id}/manifest`, {
			data: { name: "E2E Stand-in App", github_url: standInUrl },
			timeout: 30_000,
		});
		expect(started.ok(), await started.text()).toBe(true);
		const start = (await started.json()) as { state: string };

		await page.goto(
			`${stack.url}/api/v1/github/manifest/${provider.id}/callback?code=e2e-manifest-code&state=${encodeURIComponent(start.state)}`,
		);
		await expect(page.getByRole("heading", { name: "Git Providers", exact: true })).toBeVisible({
			timeout: 30_000,
		});
		expect(conversions).toEqual(["/app-manifests/e2e-manifest-code/conversions"]);

		// Install through the stand-in: it sends the browser back to the panel\u0027s
		// installed callback, which stores the installation and syncs permissions.
		await page.getByRole("button", { name: "Install or update the App on GitHub" }).click({
			timeout: 30_000,
		});
		await expect(page.getByRole("heading", { name: "Git Providers", exact: true })).toBeVisible({
			timeout: 60_000,
		});
		await expect(page.getByText(/what it may do was last read/)).toBeVisible({ timeout: 60_000 });

		const permissions = await page.request.get(`${stack.url}/api/v1/github/${provider.id}/permissions`, {
			timeout: 30_000,
		});
		expect(permissions.ok(), await permissions.text()).toBe(true);
		const permissionsBody = (await permissions.json()) as {
			ok?: boolean;
			app_id?: number | null;
			missing_permissions?: string[] | null;
		};
		expect(permissionsBody.app_id).toBe(987654321);
		expect(permissionsBody.ok).toBe(true);

		// The Test button's answer is what the page shows its user (UI-013): the
		// stand-in holds no repository, so the panel reports finding none - and
		// the request that produced that answer reached the stand-in, which is
		// waited for here, before the stand-in is closed under it.
		const reposBefore = reposRequests.length;
		await page.getByRole("button", { name: "Test connection for E2E GitHub" }).click({
			timeout: 30_000,
		});
		await expect(page.getByText(/E2E GitHub: Found 0 repositories/)).toBeVisible({
			timeout: 60_000,
		});
		expect(reposRequests.length, "the test asked the stand-in for its repositories").toBeGreaterThan(
			reposBefore,
		);
		expect(reposRequests[reposRequests.length - 1]).toBe("/user/repos");
		const tested = await page.request.post(`${stack.url}/api/v1/git-providers/${provider.id}/test`, {
			timeout: 30_000,
		});
		expect(tested.ok(), await tested.text()).toBe(true);
		const testedBody = (await tested.json()) as { ok?: boolean; repositories_count?: number };
		expect(testedBody.ok).toBe(true);
		expect(testedBody.repositories_count).toBe(0);
	} finally {
		standIn.close();
	}
});
