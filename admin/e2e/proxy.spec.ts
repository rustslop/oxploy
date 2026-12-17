import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S06/S20/S21: the Proxy page opens on the local host with its sections, the rebuild
// button of PRX-020 and the wildcard domain form of DOM-013; its certificates are asked
// for once (P17.S21), the rebuild and expiry checks answer, and a domain switched off
// answers 404 through the proxy and is refused as primary (P17.S20).
test("the Proxy page opens with the rebuild, wildcard and checks controls", async ({ page }) => {
	test.setTimeout(300_000);

	const certificateRequests: string[] = [];
	page.on("request", (request) => {
		if (request.url().includes("/proxy/acme/certificates")) certificateRequests.push(request.url());
	});

	await open(page, "dashboard/settings/proxy");
	await expect(page.getByRole("heading", { name: "Proxy", exact: true, level: 1 })).toBeVisible();
	await expect(page.getByRole("button", { name: "Rebuild every route" })).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Wildcard domain" })).toBeVisible();
	await expect(page.getByRole("button", { name: "Run the certificate expiry check" })).toBeVisible();
	await expect(page.getByRole("button", { name: "Check proxy versions" })).toBeVisible();

	// P17.S21: the acme certificates are asked for once while the page is open, not again
	// after every answer.
	await expect.poll(() => certificateRequests.length, { timeout: 30_000 }).toBe(1);
	await page.waitForTimeout(2_000);
	expect(certificateRequests.length).toBe(1);

	// A deploy before this spec may still be reconciling the routes, which the
	// rebuild button answers 409 for; click again until ours is the one queued.
	await expect
		.poll(
			async () => {
				if (
					await page
						.getByText(/Writing every route again is queued/)
						.isVisible()
						.catch(() => false)
				)
					return true;
				await page
					.getByRole("button", { name: "Rebuild every route" })
					.click({ timeout: 5_000 })
					.catch(() => {});
				await page.waitForTimeout(2_000);
				return false;
			},
			{ timeout: 120_000 },
		)
		.toBe(true);

	await page.getByRole("button", { name: "Run the certificate expiry check" }).click();
	await expect(page.getByText(/Checked \d+ certificates:/)).toBeVisible({ timeout: 30_000 });

	// P17.S20: a domain of the stack application, switched off through its toggle, is
	// answered 404 by the proxy and refused as primary; switched on, it answers again.
	expect(stack.proxy, "the stack publishes its proxy").toBeTruthy();
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const host = `${stack.application}.e2e.test`;

	const existing = await page.request.get(
		`${stack.url}/api/v1/domains?application_id=${application!.id}`,
	);
	type DomainRow = { id: string; host: string; enabled?: boolean };
	const rowsOf = (body: unknown): DomainRow[] =>
		(Array.isArray(body) ? body : ((body as { data?: DomainRow[] }).data ?? [])) as DomainRow[];
	let domain = rowsOf(await existing.json()).find((entry) => entry.host === host);
	if (!domain) {
		const created = await page.request.post(`${stack.url}/api/v1/domains`, {
			data: { host, https: false, port: 80, certificate_type: "none", application_id: application!.id },
		});
		expect(created.ok(), await created.text()).toBe(true);
		const afterCreate = await page.request.get(
			`${stack.url}/api/v1/domains?application_id=${application!.id}`,
		);
		domain = rowsOf(await afterCreate.json()).find((entry) => entry.host === host);
	}
	expect(domain, "the application has its domain").toBeTruthy();

	const deployed = await page.request.post(
		`${stack.url}/api/v1/applications/${application!.id}/deploy`,
	);
	expect(deployed.ok()).toBe(true);

	const throughProxy = async (): Promise<number> =>
		(await page.request.get(`${stack.proxy}/`, { headers: { Host: host } })).status();

	if (domain!.enabled === false) {
		const turnedOn = await page.request.post(`${stack.url}/api/v1/domains/${domain!.id}/toggle`);
		expect(turnedOn.ok(), await turnedOn.text()).toBe(true);
	}
	await expect.poll(throughProxy, { timeout: 120_000 }).toBe(200);

	const switchedOff = await page.request.post(`${stack.url}/api/v1/domains/${domain!.id}/toggle`);
	expect(switchedOff.ok(), await switchedOff.text()).toBe(true);
	await expect.poll(throughProxy, { timeout: 60_000 }).toBe(404);

	const primaryWhileOff = await page.request.post(`${stack.url}/api/v1/domains/${domain!.id}/primary`);
	expect(primaryWhileOff.ok()).toBe(false);

	const switchedOn = await page.request.post(`${stack.url}/api/v1/domains/${domain!.id}/toggle`);
	expect(switchedOn.ok(), await switchedOn.text()).toBe(true);
	await expect.poll(throughProxy, { timeout: 60_000 }).toBe(200);

	// Leave the stack as it was found: the requests spec makes this domain itself.
	const removed = await page.request.delete(`${stack.url}/api/v1/domains/${domain!.id}`);
	expect(removed.ok(), await removed.text()).toBe(true);
});

// P17.S20 (UI-038, snapshot clause): a snapshot of acme.json made and restored
// from the Proxy page, behind its typed confirm.
test("a snapshot of acme.json is made and restored from the page", async ({ page }) => {
	test.setTimeout(180_000);

	await open(page, "dashboard/settings/proxy");
	await expect(page.getByRole("heading", { name: "Proxy", exact: true, level: 1 })).toBeVisible();
	await page.getByRole("button", { name: "Snapshot now" }).click();
	let snapshotName = "";
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					stack.url + "/api/v1/servers/local/proxy/acme/snapshots",
					{ timeout: 30_000 },
				);
				const body = (await answer.json().catch(() => null)) as
					| { snapshots?: { name?: string }[] }
					| { name?: string }[]
					| null;
				const rows = Array.isArray(body) ? body : (body?.snapshots ?? []);
				snapshotName = rows[rows.length - 1]?.name ?? "";
				return snapshotName;
			},
			{ timeout: 60_000 },
		)
		.not.toBe("");
	await expect(page.getByText(snapshotName, { exact: true }).first()).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Restore snapshot " + snapshotName }).click();
	await page.getByLabel("Type " + snapshotName + " to confirm").fill(snapshotName);
	await page.getByRole("button", { name: "Restore snapshot", exact: true }).click();
	await expect(page.getByRole("heading", { name: "Snapshots of acme.json" })).toBeVisible();
	await expect(page.getByText(snapshotName, { exact: true }).first()).toBeVisible({
		timeout: 30_000,
	});
});

// P17.S21 (UI-039): the certificates are asked for exactly once more after the
// proxy is switched away and back, and the page shows the new proxy after each
// switch. The switch goes through None - no proxy container to pull or start on
// the way out - and back to Traefik, whose image the stack already holds.
// P17.S06/S09 (UI-012): on the remote node the Proxy page holds a Cloudflare
// Tunnel: enable it by token, replace the connector, and disable it.
test("the Cloudflare Tunnel of the remote server is enabled, updated and disabled from the page", async ({
	page,
}) => {
	test.setTimeout(180_000);
	const servers = await page.request.get(`${stack.url}/api/v1/servers`);
	const listed = (await servers.json()) as
		| { id: string; name: string }[]
		| { data?: { id: string; name: string }[] };
	const rows = Array.isArray(listed) ? listed : (listed.data ?? []);
	const remote = rows.find((row) => row.name === "remote");
	expect(remote, "the stack has its remote server").toBeTruthy();
	const tunnelOf = async () => {
		const answer = await page.request.get(
			`${stack.url}/api/v1/servers/${remote!.id}/cloudflare-tunnel`,
		);
		return (await answer.json()) as {
			enabled?: boolean;
			container?: { name?: string; status?: string } | null;
		};
	};

	await open(page, "dashboard/settings/proxy");
	await page.locator("#proxy-server").selectOption(remote!.id);
	const section = page.locator("section[aria-labelledby='cloudflare-tunnel']");
	await expect(section.getByRole("heading", { name: "Cloudflare Tunnel", exact: true })).toBeVisible();
	await expect(section.getByText("Not enabled")).toBeVisible({ timeout: 30_000 });
	await section.getByLabel("Token", { exact: true }).fill("browser-tunnel-token-1");
	await section.getByRole("button", { name: "Enable", exact: true }).click();
	await expect
		.poll(
			async () => {
				const tunnel = await tunnelOf();
				return tunnel.enabled === true && tunnel.container?.status === "running";
			},
			{ timeout: 60_000 },
		)
		.toBe(true);
	await expect(section.getByText("Enabled", { exact: true })).toBeVisible({ timeout: 30_000 });
	await expect(section).toContainText("oxploy-cloudflared");

	await section.getByRole("button", { name: "Pull the image and replace the connector" }).click();
	await expect
		.poll(
			async () => {
				const tunnel = await tunnelOf();
				return tunnel.enabled === true && tunnel.container?.status === "running";
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	await section.getByRole("button", { name: "Disable the tunnel" }).click();
	await page.getByRole("dialog").getByRole("button", { name: "Disable", exact: true }).click();
	await expect
		.poll(
			async () => {
				const tunnel = await tunnelOf();
				return tunnel.enabled === false && !tunnel.container;
			},
			{ timeout: 60_000 },
		)
		.toBe(true);
	await expect(section.getByText("Not enabled")).toBeVisible({ timeout: 30_000 });
	const status = await page.request.get(
		`${stack.url}/api/v1/servers/${remote!.id}/cloudflare-tunnel`,
	);
	expect(await status.text()).not.toContain("browser-tunnel-token-1");
});

test("one more certificates request after the proxy is switched away and back", async ({
	page,
}) => {
	test.setTimeout(300_000);
	expect(stack.proxy, "the stack publishes its proxy").toBeTruthy();

	const certificateRequests: string[] = [];
	page.on("request", (request) => {
		if (request.url().includes("/proxy/acme/certificates")) certificateRequests.push(request.url());
	});

	await open(page, "dashboard/settings/proxy");
	await expect(page.getByRole("heading", { name: "Proxy", exact: true, level: 1 })).toBeVisible();
	await expect.poll(() => certificateRequests.length, { timeout: 30_000 }).toBe(1);
	await page.waitForTimeout(2_000);
	const baseline = certificateRequests.length;

	const applications = await page.request.get(stack.url + "/api/v1/applications");
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const host = stack.application + "-switched.e2e.test";
	const created = await page.request.post(stack.url + "/api/v1/domains", {
		data: { host, https: false, port: 80, certificate_type: "none", application_id: application!.id },
		timeout: 30_000,
	});
	expect(created.ok(), await created.text()).toBe(true);
	const domainBody = (await created.json()) as { id?: string; data?: { id: string } };
	const domainId = domainBody.id ?? domainBody.data?.id;
	expect(domainId, "the switched domain has an id").toBeTruthy();

	// A refused or reset connection while the proxy container is replaced
	// reads as not-yet-200, never as a thrown poll.
	const throughProxy = async (): Promise<number> => {
		try {
			return (
				await page.request.get(stack.proxy! + "/", {
					headers: { Host: host },
					timeout: 15_000,
				})
			).status();
		} catch {
			return -1;
		}
	};

	try {
		const deployed = await page.request.post(
			stack.url + "/api/v1/applications/" + application!.id + "/deploy",
			{ timeout: 30_000 },
		);
		expect(deployed.ok()).toBe(true);
		await expect.poll(throughProxy, { timeout: 120_000 }).toBe(200);

		const proxyRegion = page.getByRole("region", { name: "Proxy" });
		const confirm = page.getByRole("dialog");
		await proxyRegion.getByLabel("Proxy", { exact: true }).selectOption("none", { timeout: 30_000 });
		await proxyRegion.getByRole("button", { name: "Switch", exact: true }).click();
		await expect(
			confirm.getByRole("heading", { name: /Switch this server to/ }),
		).toBeVisible({ timeout: 30_000 });
		await confirm.getByRole("button", { name: "Switch", exact: true }).click();
		await expect(page.getByText(/Switched from Traefik to/)).toBeVisible({ timeout: 90_000 });
		// The stored choice is what the page shows from then on (UI-049): the
		// OXPLOY_PROXY env of the install no longer shadows it on every read.
		await expect(page.getByText(/routes through no proxy of ours/)).toBeVisible({
			timeout: 30_000,
		});

		await proxyRegion.getByLabel("Proxy", { exact: true }).selectOption("traefik", { timeout: 30_000 });
		await proxyRegion.getByRole("button", { name: "Switch", exact: true }).click();
		await expect(
			confirm.getByRole("heading", { name: /Switch this server to/ }),
		).toBeVisible({ timeout: 30_000 });
		await confirm.getByRole("button", { name: "Switch", exact: true }).click();
		await expect(page.getByText(/Switched from .* to Traefik/)).toBeVisible({ timeout: 90_000 });
		await expect(page.getByText(/routes through Traefik/)).toBeVisible({ timeout: 30_000 });
		await expect.poll(() => certificateRequests.length, { timeout: 60_000 }).toBe(baseline + 1);
		await page.waitForTimeout(2_000);
		expect(certificateRequests.length, "settled at one more request after the switch").toBe(
			baseline + 1,
		);
		await expect.poll(throughProxy, { timeout: 120_000 }).toBe(200);
	} finally {
		// The panel is reached directly, not through the proxy, so the removal
		// works whatever the switch left behind; it is retried while the
		// switch's route rewrite still holds the lock.
		await expect
			.poll(
				async () => {
					try {
						return (
							await page.request.delete(stack.url + "/api/v1/domains/" + domainId, {
								timeout: 15_000,
							})
						).ok();
					} catch {
						return false;
					}
				},
				{ timeout: 60_000 },
			)
			.toBe(true);
	}
});
