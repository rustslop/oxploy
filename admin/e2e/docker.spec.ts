import { expect, test } from "@playwright/test";
import { open } from "./stack";

test("the Docker and Swarm pages show the throwaway host", async ({ page }) => {
	await open(page, "dashboard/docker");
	const main = page.getByRole("main");
	await expect(main.getByRole("heading", { name: "Docker", exact: true })).toBeVisible();
	for (const tab of ["Containers", "Images", "Networks", "Volumes"]) {
		await expect.soft(main.getByRole("button", { name: tab, exact: true })).toBeVisible();
	}

	// Switching tabs lists what the throwaway host holds: the proxy container and its
	// image, and the shared network swarm and every deploy attach to.
	await main.getByRole("button", { name: "Images", exact: true }).click();
	await expect(main.getByRole("cell", { name: /traefik/ }).first()).toBeVisible({ timeout: 30_000 });

	await main.getByRole("button", { name: "Networks", exact: true }).click();
	await expect(main.getByRole("cell", { name: "oxploy-network", exact: true }).first()).toBeVisible({
		timeout: 30_000,
	});

	await main.getByRole("button", { name: "Volumes", exact: true }).click();
	await expect
		.poll(
			async () =>
				(await main.getByText("No volumes found.").isVisible().catch(() => false)) ||
				(await main.getByRole("columnheader", { name: "Name", exact: true }).first().isVisible().catch(() => false)),
			{ timeout: 30_000 },
		)
		.toBe(true);

	await main.getByRole("button", { name: "Containers", exact: true }).click();
	// `oxploy setup` started the proxy on this host: it is what the list shows.
	await expect(main.getByRole("cell", { name: /oxploy-traefik/ }).first()).toBeVisible({ timeout: 30_000 });

	await open(page, "dashboard/swarm");
	await expect(page.getByRole("heading", { name: "Swarm", exact: true })).toBeVisible();
	await expect(page.getByRole("heading", { name: "Nodes" })).toBeVisible();
	await expect(page.getByRole("heading", { name: "Services" })).toBeVisible();
});
