import { expect, test } from "@playwright/test";
import { open } from "./stack";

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
	await open(page, "dashboard");
	for (const [item, heading] of SETTINGS) {
		// "Deployments" is in two groups of the sidebar: the one of Settings comes last.
		const button = page.getByRole("button", { name: item, exact: true });
		await (item === "Deployments" ? button.last() : button).click();
		await expect.soft(
			page.getByRole("heading", { name: heading, exact: true }).first(),
		).toBeVisible();
	}
});
