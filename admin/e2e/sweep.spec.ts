import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

// P17 (UI-004/UI-021): every sidebar page opens without a 501 answer, and the
// tabs of the application page do too. This widens the settings-only sweep to
// the pages outside Settings and to controls inside a service page.
const ROUTES = [
	"dashboard",
	"dashboard/overview",
	"dashboard/projects",
	"dashboard/deployments",
	"dashboard/deployments/queue",
	"dashboard/schedules",
	"dashboard/automation",
	"dashboard/settings/servers",
	"dashboard/settings/server",
	"dashboard/settings/proxy",
	"dashboard/docker",
	"dashboard/monitoring",
	"dashboard/settings/log-drains",
	"dashboard/settings/telemetry",
	"dashboard/observability",
	"dashboard/app-services",
	"dashboard/settings/terminals",
	"dashboard/swarm",
	"dashboard/traefik",
	"dashboard/requests",
	"dashboard/access-logs",
	"dashboard/settings/cluster",
	"dashboard/settings/mesh",
	"dashboard/settings/ssh-keys",
	"dashboard/settings/networks",
	"dashboard/settings/certificates",
	"dashboard/settings/dns",
	"dashboard/settings/redirects",
	"dashboard/settings/profile",
	"dashboard/settings/users",
	"dashboard/settings/groups",
	"dashboard/settings/api-keys",
	"dashboard/settings/authentication",
	"dashboard/settings/2fa",
	"dashboard/settings/sessions",
	"dashboard/settings/audit-logs",
	"dashboard/settings/instance",
	"dashboard/settings/updates",
	"dashboard/settings/branding",
	"dashboard/settings/notifications",
	"dashboard/settings/git-providers",
	"dashboard/settings/secrets",
	"dashboard/settings/variables",
	"dashboard/settings/ai",
	"dashboard/settings/tags",
	"dashboard/settings/registry",
	"dashboard/settings/developer-tools",
	"dashboard/settings/destinations",
	"dashboard/settings/deployments",
];

test("every sidebar page opens with no 501 answer", async ({ page }) => {
	test.setTimeout(300_000);
	const notImplemented: string[] = [];
	const hung: string[] = [];
	const onResponse = (response: { status: () => number; url: () => string }) => {
		if (response.status() === 501) notImplemented.push(response.url());
	};
	page.on("response", onResponse);

	await page.goto(`${stack.url}/#/dashboard`, { waitUntil: "domcontentloaded", timeout: 30_000 });
	for (const route of ROUTES) {
		try {
			await page.goto(`${stack.url}/#/${route}`, { waitUntil: "domcontentloaded", timeout: 15_000 });
			// Let the page's own requests fire so a 501 is observed.
			await page.waitForTimeout(500);
		} catch (error) {
			hung.push(`${route}: ${String(error).split("\n")[0]}`);
			// Recover so one stuck page does not poison the rest of the sweep.
			await page.goto("about:blank").catch(() => {});
			await page.goto(`${stack.url}/#/dashboard`, { waitUntil: "domcontentloaded", timeout: 15_000 }).catch(() => {});
		}
	}

	page.off("response", onResponse);
	expect(notImplemented, "no page answers 501").toEqual([]);
	expect(hung, "no page hung while opening").toEqual([]);
});

test("every application tab opens with no 501 answer", async ({ page }) => {
	test.setTimeout(180_000);
	const notImplemented: string[] = [];
	const onResponse = (response: { status: () => number; url: () => string }) => {
		if (response.status() === 501) notImplemented.push(response.url());
	};
	page.on("response", onResponse);

	await openService(page, stack.application);
	const tabs = [
		"General", "Source", "Build", "Domains", "Environment", "Secrets", "Mounts", "Ports",
		"Security", "Resources", "Health Check", "Health Monitor", "Swarm", "Hooks",
		"Deployments", "Preview", "Rollbacks", "Vol. Backups", "Monitoring", "Schedules",
		"Logs", "Terminal", "Advanced",
	];
	for (const name of tabs) {
		const tab = page.getByRole("tab", { name, exact: true });
		await expect(tab).toBeVisible({ timeout: 30_000 });
		await tab.click();
		await page.waitForTimeout(200);
	}

	page.off("response", onResponse);
	expect(notImplemented, "no application tab answers 501").toEqual([]);
});
