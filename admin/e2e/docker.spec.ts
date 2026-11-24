import { expect, test } from "@playwright/test";
import { open } from "./stack";

test("the Docker and Swarm pages show the throwaway host", async ({ page }) => {
	await open(page, "dashboard/docker");
	const main = page.getByRole("main");
	await expect(main.getByRole("heading", { name: "Docker", exact: true })).toBeVisible();
	for (const tab of ["Containers", "Images", "Networks", "Volumes"]) {
		await expect.soft(main.getByRole("button", { name: tab, exact: true })).toBeVisible();
	}
	// `oxploy setup` started the proxy on this host: it is what the list shows.
	await expect.soft(main.getByRole("cell", { name: /oxploy-traefik/ }).first()).toBeVisible();

	await open(page, "dashboard/swarm");
	await expect(page.getByRole("heading", { name: "Swarm", exact: true })).toBeVisible();
	await expect(page.getByRole("heading", { name: "Nodes" })).toBeVisible();
	await expect(page.getByRole("heading", { name: "Services" })).toBeVisible();
});
