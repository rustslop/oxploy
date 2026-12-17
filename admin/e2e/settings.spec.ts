import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// What each page under /dashboard/settings is called in the sidebar (the Servers
// and the Settings group hold them), and the heading it opens with.
const SETTINGS: readonly (readonly [string, string])[] = [
	["Web Server", "Web Server"],
	["Profile", "Profile"],
	["Servers", "Servers"],
	["Users", "Users"],
	["SSH Keys", "SSH Keys"],
	["AI", "AI Providers"],
	["Tags", "Tags"],
	["Git Providers", "Git Providers"],
	["Registry", "Registry"],
	["S3 Destinations", "S3 Destinations"],
	["Certificates", "Certificates"],
	["Cluster", "Cluster"],
	["Notifications", "Notifications"],
	["Two-Factor Auth", "Two-Factor Authentication"],
	["Audit Logs", "Audit Logs"],
	["Sessions", "Sessions"],
	["API Keys", "API Keys"],
	["Deployments", "Concurrent Builds"],
	["DNS Providers", "DNS Providers"],
	["Secrets", "Secrets Providers"],
	["Networks", "Networks"],
	["Redirects", "Redirects"],
];

test("every settings page opens from the sidebar", async ({ page }) => {
	test.setTimeout(300_000);

	const notImplemented: string[] = [];
	const onResponse = (response: { status: () => number; url: () => string }) => {
		if (response.status() === 501) notImplemented.push(response.url());
	};
	page.on("response", onResponse);

	await open(page, "dashboard");
	for (const [item, heading] of SETTINGS) {
		// "Deployments" is in two groups of the sidebar: the one of Settings comes last.
		const button = page.getByRole("button", { name: item, exact: true });
		await (item === "Deployments" ? button.last() : button).click();
		await expect.soft(
			page.getByRole("heading", { name: heading, exact: true }).first(),
		).toBeVisible({ timeout: 30_000 });
	}

	// The alert history section of the Notifications page (P17.S11).
	await page.getByRole("button", { name: "Notifications", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Alert history" })).toBeVisible({ timeout: 30_000 });

	page.off("response", onResponse);
	expect(notImplemented, "no visited control answers 501").toEqual([]);
});

// P17.S01/UI-003: the S3 Destinations page is built from ResourceTable and
// ResourceForm in under 50 lines; its create, field refusal and delete behave
// as before.
test("S3 Destinations creates, shows a refused field under it, survives a reload and deletes", async ({ page }) => {
	test.setTimeout(180_000);

	await open(page, "dashboard/settings/destinations");
	await expect(page.getByRole("heading", { name: "S3 Destinations", exact: true })).toBeVisible({ timeout: 30_000 });

	await page.getByRole("button", { name: "Add Destination", exact: true }).click();
	const fill = async (label: string, value: string) => {
		await page.getByLabel(label, { exact: true }).fill(value);
	};
	await fill("Name", "x".repeat(300));
	await fill("Endpoint URL", "http://127.0.0.1:9000");
	await fill("Bucket name", "e2e-bucket");
	await fill("Region (e.g. us-east-1)", "us-east-1");
	await fill("Access Key", "key");
	await fill("Secret Access Key", "secret");
	await page.getByRole("button", { name: "Create", exact: true }).click();
	await expect(page.locator("p.text-destructive").first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByLabel("Name", { exact: true })).toHaveAttribute("aria-invalid", "true");

	await fill("Name", "e2e-destination");
	await page.getByRole("button", { name: "Create", exact: true }).click();
	await expect(page.getByRole("cell", { name: "e2e-destination", exact: true })).toBeVisible({ timeout: 30_000 });
	await expect(page.getByRole("cell", { name: "e2e-bucket", exact: true })).toBeVisible();

	await page.reload();
	await expect(page.getByRole("cell", { name: "e2e-destination", exact: true })).toBeVisible({ timeout: 30_000 });
	await page.getByRole("button", { name: "Delete e2e-destination" }).click();
	await expect(page.getByRole("cell", { name: "e2e-destination", exact: true })).toBeHidden({ timeout: 30_000 });
});

// P17.S26: a logo uploaded from the Branding page is shown and removed from it, a name
// saved there reaches the panel look, and Reset all branding restores the defaults.
test("Branding uploads and removes a logo, and a reset restores the panel look", async ({ page }) => {
	test.setTimeout(180_000);

	const publicBranding = async () => {
		const answer = await page.request.get(`${stack.url}/api/v1/whitelabel/public`);
		return (await answer.json()) as { app_name: string; logo_url: string | null; configured: boolean };
	};

	await open(page, "dashboard");
	await page.getByRole("button", { name: "Branding", exact: true }).click();
	await expect(page.getByRole("heading", { name: "Branding", exact: true })).toBeVisible({ timeout: 30_000 });

	await page.locator("#brand-logo").setInputFiles({
		name: "logo.svg",
		mimeType: "image/svg+xml",
		buffer: Buffer.from(
			'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>',
			"utf-8",
		),
	});
	await page.getByRole("button", { name: "Upload logo" }).click();
	await expect(page.getByAltText("Logo as uploaded")).toBeVisible({ timeout: 30_000 });
	// The public read is governor-limited and answers error bodies while
	// limited, so the first read after the upload is polled for.
	await expect
		.poll(async () => (await publicBranding()).logo_url, { timeout: 60_000 })
		.toBeTruthy();

	await page.getByRole("button", { name: "Remove logo" }).click();
	await expect(page.getByAltText("Logo as uploaded")).toBeHidden({ timeout: 30_000 });
	// The public read is governor-limited and answers error bodies while
	// limited, so the polls that read it get a rate-limit window to outlast.
	await expect
		.poll(async () => (await publicBranding()).logo_url, { timeout: 60_000 })
		.toBeNull();

	await page.getByLabel("Name", { exact: true }).fill("E2E Panel");
	await page.getByRole("button", { name: "Save branding" }).click();
	await expect(page.getByText("E2E Panel").first()).toBeVisible({ timeout: 30_000 });
	await expect
		.poll(async () => (await publicBranding()).app_name, { timeout: 60_000 })
		.toBe("E2E Panel");

	await page.getByRole("button", { name: "Reset all branding" }).click();
	await page.getByLabel("Type reset to confirm").fill("reset");
	await page.getByRole("button", { name: "Reset branding" }).click();
	// The reset end-state on the authenticated read (the same stored
	// settings the public read serves, without that route's governor): the
	// default name, no logo, nothing configured. A healthy read is required
	// in the same response, so an error answer cannot pass for a reset.
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/whitelabel`, {
					timeout: 10_000,
				});
				const branding = (await answer.json().catch(() => null)) as
					| { app_name?: string; logo_url?: string | null; configured?: boolean }
					| null;
				return (
					answer.ok() &&
					branding?.app_name === "Oxploy" &&
					(branding.logo_url ?? null) === null &&
					(branding.configured ?? false) === false
				);
			},
			{ timeout: 30_000 },
		)
		.toBe(true);
});

// P17.S27: the panel is moved to a domain through POST /settings/panel-domain and its
// old address removed through DELETE; the Web Server page then lists the new address
// and not the old one.
test("the Web Server page lists the panel address after a move and a removal", async ({ page }) => {
	test.setTimeout(120_000);

	const beforeAnswer = await page.request.get(`${stack.url}/api/v1/settings/panel-domain`);
	expect(beforeAnswer.ok(), await beforeAnswer.text()).toBe(true);
	const before = (await beforeAnswer.json()) as { addresses: string[] };
	const oldAddress = before.addresses[0];

	const moved = await page.request.post(`${stack.url}/api/v1/settings/panel-domain`, {
		data: {
			host: "browser-panel.e2e.test",
			https: false,
			certificate_type: "none",
			create_dns_record: false,
		},
	});
	expect(moved.ok(), await moved.text()).toBe(true);
	const afterMove = (await moved.json()) as { addresses: string[] };
	expect(afterMove.addresses).toContain("browser-panel.e2e.test");

	let current = afterMove.addresses;
	if (oldAddress && oldAddress !== "browser-panel.e2e.test") {
		const removed = await page.request.delete(
			`${stack.url}/api/v1/settings/panel-domain/${oldAddress}`,
		);
		expect(removed.ok(), await removed.text()).toBe(true);
		current = ((await removed.json()) as { addresses: string[] }).addresses;
	}
	expect(current).toContain("browser-panel.e2e.test");
	if (oldAddress) expect(current).not.toContain(oldAddress);

	// P17.S27 UI-045: the moved domain answers through the stack proxy to the panel.
	expect(stack.proxy, "the stack publishes its proxy").toBeTruthy();
	await expect
		.poll(
			async () => {
				const answer = await page.request
					.get(`${stack.proxy}/`, {
						headers: { Host: "browser-panel.e2e.test" },
						timeout: 15_000,
					})
					.catch(() => null);
				return answer?.status() ?? 0;
			},
			{ timeout: 60_000 },
		)
		.toBe(200);

	await open(page, "dashboard");
	await page.getByRole("button", { name: "Web Server", exact: true }).click();
	await expect(page.getByRole("heading", { name: "Web Server", exact: true }).first()).toBeVisible();
	await expect(page.getByRole("main")).toContainText("browser-panel.e2e.test");
	if (oldAddress) await expect(page.getByRole("main")).not.toContainText(oldAddress);
});


// P17.S10 (UI-020): the Updates page checks the releases the panel is pointed at
// (a stand-in for them in this stack, so the check never waits on a rate limit)
// and agrees with the panel on whether one is newer.
test("the Updates page checks its releases and agrees with the panel", async ({ page }) => {
	test.setTimeout(120_000);
	await open(page, "dashboard");
	await page.getByRole("button", { name: "Updates", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Updates", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Check for updates" }).click({ timeout: 30_000 });
	// The page answers either "latest" or "Version X is available." depending on whether the
	// fork has since released past the version this stack was built from: either answer, taken
	// from the fork releases the panel is pointed at, is the check working. The versions
	// themselves move as releases land, so what is asserted is their agreement, not a tag.
	await expect
		.poll(
			async () =>
				(await page.getByText("This is the latest release.").isVisible().catch(() => false)) ||
				(await page.getByText(/is available\./).isVisible().catch(() => false)),
			{ timeout: 60_000 },
		)
		.toBe(true);
	const data = await page.request.post(stack.url + "/api/v1/settings/update-data", {
		timeout: 60_000,
	});
	expect(data.ok(), await data.text()).toBe(true);
	const dataBody = (await data.json()) as {
		currentVersion?: string;
		latestVersion?: string;
		updateAvailable?: boolean;
		image?: string;
	};
	expect(dataBody.currentVersion).toMatch(/^\d+\.\d+\.\d+$/);
	expect(dataBody.latestVersion).toMatch(/^\d+\.\d+\.\d+$/);
	const tuple = (value: string) => value.split(".").map(Number);
	const [latestMajor, latestMinor, latestPatch] = tuple(dataBody.latestVersion!);
	const [currentMajor, currentMinor, currentPatch] = tuple(dataBody.currentVersion!);
	const latestIsNewer =
		latestMajor !== currentMajor
			? latestMajor > currentMajor
			: latestMinor !== currentMinor
				? latestMinor > currentMinor
				: latestPatch > currentPatch;
	expect(dataBody.updateAvailable).toBe(latestIsNewer);
	expect(dataBody.image).toBe("ghcr.io/hmziqagent/oxploy:v" + dataBody.latestVersion);
	if (dataBody.updateAvailable) {
		await expect(page.getByRole("main")).toContainText(dataBody.latestVersion + " is available.");
	} else {
		await expect(page.getByRole("main")).toContainText("This is the latest release.");
	}
});


// P17.S10 (UI-020, update clause): the Updates page starts a panel update from
// its dialog with the image typed, keeps asking while the panel is replaced
// (an unreachable poll is not the end), and shows the outcome of the update it
// started. The stack's panel is the process under test, so the update API is
// answered by this test; the real container replacement is proven by the
// native panel update proof (P16.S04/S11/S15).
test("the Updates page starts an update and follows it while the panel is replaced", async ({
	page,
}) => {
	test.setTimeout(120_000);
	const targetImage = "ghcr.io/hmziqagent/oxploy:v9.9.9";
	const now = Math.floor(Date.now() / 1000);
	let phase = -1;
	let startedImage = "";
	const update = (stage: string, outcome: string | null) => ({
		id: "update-e2e-1",
		startedAt: now,
		finishedAt: outcome ? now + 12 : null,
		fromImage: "ghcr.io/hmziqagent/oxploy:0.1.4",
		toImage: targetImage,
		toImagePinned: stage === "pulling" ? null : "sha256:0123456789abcdef",
		stage,
		outcome,
		error: null,
		backup: "before-update.dump",
		automatic: false,
	});

	await page.route("**/api/v1/settings/update-server", async (route) => {
		const body = (route.request().postDataJSON() ?? {}) as { image?: string };
		startedImage = body.image ?? "";
		phase = 0;
		await route.fulfill({
			status: 202,
			contentType: "application/json",
			body: JSON.stringify({
				status: "started",
				image: targetImage,
				backup: true,
				updaterId: "oxploy-updater-e2e",
				statusUrl: "/settings/update-status",
			}),
		});
	});
	await page.route("**/api/v1/settings/update-status", async (route) => {
		if (phase < 0) {
			await route.continue();
			return;
		}
		const step = phase;
		phase += 1;
		// While the panel container is being replaced, the read is refused once.
		if (step === 1) {
			await route.fulfill({
				status: 502,
				contentType: "application/problem+json",
				body: JSON.stringify({
					type: "https://docs.oxploy.dev/errors/bad-gateway",
					title: "Bad Gateway",
					status: 502,
					detail: "the panel is being replaced",
				}),
			});
			return;
		}
		const answer =
			step === 0
				? { running: true, last: update("pulling", null), log: "Pulling the image...", error: null }
				: step === 2
					? {
							running: true,
							last: update("health_check", null),
							log: "Waiting for the new panel to answer...",
							error: null,
						}
					: {
							running: false,
							last: update("health_check", "done"),
							log: "The panel is up on the new image.",
							error: null,
						};
		await route.fulfill({
			status: 200,
			contentType: "application/json",
			body: JSON.stringify(answer),
		});
	});

	await open(page, "dashboard");
	await page.getByRole("button", { name: "Updates", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Updates", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Update the panel", exact: true }).click({
		timeout: 30_000,
	});
	const dialog = page.getByRole("dialog");
	await dialog.getByLabel("Image", { exact: true }).fill(targetImage, { timeout: 30_000 });
	await dialog.getByRole("button", { name: "Update", exact: true }).click({ timeout: 30_000 });

	await expect
		.poll(() => startedImage, { timeout: 30_000 })
		.toBe(targetImage);
	await expect(page.getByText(/Updating to/)).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText(targetImage).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText(/The panel could not be asked:/)).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.getByText("Done: the panel runs the new version.")).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.getByRole("button", { name: "Reload the page", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await expect(page.getByLabel("Update log")).toContainText("The panel is up on the new image.");
});