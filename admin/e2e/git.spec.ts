import { createServer } from "node:http";
import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S06/S19: a GitHub provider made through the API is listed on the Git Providers
// page, and the manifest callback a browser is sent to after GitHub makes the App
// (here a stand-in for GitHub on this machine answers the code exchange) lands back
// on that page - no JSON document in between.
test("a GitHub provider made through the API is listed, and its manifest callback lands on the page", async ({
	page,
}) => {
	test.setTimeout(180_000);

	const conversions: string[] = [];
	const standIn = createServer((req, res) => {
		if (req.method === "POST" && req.url?.startsWith("/app-manifests/")) {
			conversions.push(req.url);
			res.writeHead(200, { "content-type": "application/json" });
			res.end(
				JSON.stringify({
					id: 987654321,
					slug: "e2e-stand-in-app",
					name: "E2E Stand-in App",
					client_id: "Iv1.e2eclientid",
					client_secret: "e2e-client-secret",
					pem: "-----BEGIN RSA PRIVATE KEY-----\ne2e-stand-in-key\n-----END RSA PRIVATE KEY-----",
					webhook_secret: "e2e-webhook-secret",
				}),
			);
			return;
		}
		res.writeHead(404).end();
	});
	await new Promise<void>((resolve) => standIn.listen(0, "127.0.0.1", resolve));
	const standInPort = (standIn.address() as { port: number }).port;
	const standInUrl = `http://127.0.0.1:${standInPort}`;

	try {
		const orgs = await page.request.get(`${stack.url}/api/v1/organizations`);
		const orgList = (await orgs.json()) as { data?: { id: string }[] } | { id: string }[];
		const orgId = (Array.isArray(orgList) ? orgList : (orgList.data ?? []))[0]?.id;
		expect(orgId, "the stack has an organization").toBeTruthy();
		const me = await page.request.get(`${stack.url}/api/v1/users/me`);
		const meBody = (await me.json()) as { id: string };
		const created = await page.request.post(`${stack.url}/api/v1/git-providers`, {
			data: { name: "E2E GitHub", provider_type: "github", organization_id: orgId, user_id: meBody.id },
		});
		const provider = (await created.json()) as { id: string };
		expect(created.ok(), "the provider is made").toBe(true);

		await open(page, "dashboard/settings/git-providers");
		await expect(page.getByRole("heading", { name: "Git Providers", exact: true })).toBeVisible();
		await expect(page.getByText("E2E GitHub", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

		const started = await page.request.post(`${stack.url}/api/v1/github/${provider.id}/manifest`, {
			data: { name: "E2E Stand-in App", github_url: standInUrl },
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
	} finally {
		standIn.close();
	}
});
