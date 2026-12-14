import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S11: the Builds page of an environment, the Terminals page, the Groups page and
// the alert history on the Notifications page open. (A build run to a version and a
// terminal command are exercised by the panel jobs and terminals API tests; driving
// them from here made this smoke take minutes on a loaded runner.)
test("the Builds page of the stack environment and the Terminals page open", async ({ page }) => {
	test.setTimeout(300_000);
	const projects = await page.request.get(`${stack.url}/api/v1/projects`, { timeout: 30_000 });
	const projectList = (await projects.json()) as { data?: { id: string; name: string }[] };
	const project = (projectList.data ?? []).find((entry) => entry.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envs = await page.request.get(`${stack.url}/api/v1/projects/${project!.id}/environments`, {
		timeout: 30_000,
	});
	const envBody = (await envs.json()) as { data?: { id: string }[] } | { id: string }[] | { id: string };
	const envsList = Array.isArray(envBody) ? envBody : (Array.isArray(envBody.data) ? envBody.data : [envBody]);
	const envId = envsList[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	await open(page, `dashboard/project/${project!.id}/environment/${envId}/builds`);
	await expect(page.getByRole("heading", { name: "Builds", exact: true })).toBeVisible({ timeout: 30_000 });

	await open(page, "dashboard/settings/terminals");
	await expect(page.getByRole("heading", { name: "Terminals", exact: true })).toBeVisible({ timeout: 30_000 });

	await open(page, "dashboard/settings/groups");
	await expect(page.getByRole("heading", { name: "Groups", exact: true })).toBeVisible({ timeout: 30_000 });

	await open(page, "dashboard/settings/notifications");
	await expect(page.getByRole("heading", { name: "Alert history" })).toBeVisible({ timeout: 30_000 });
});
