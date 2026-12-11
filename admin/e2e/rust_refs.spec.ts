import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S11: the Builds page of an environment and the Terminals page open. A build is not run
// here (that needs a source); the pages and their forms are the smoke.
test("the Builds page of the stack environment and the Terminals page open", async ({ page }) => {
	test.setTimeout(120_000);
	const projects = await page.request.get(`${stack.url}/api/v1/projects`);
	const projectList = (await projects.json()) as { data?: { id: string; name: string }[] };
	const project = (projectList.data ?? []).find((entry) => entry.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envs = await page.request.get(`${stack.url}/api/v1/projects/${project!.id}/environments`);
	const envBody = (await envs.json()) as { data?: { id: string }[] } | { id: string }[];
	const envsList = Array.isArray(envBody) ? envBody : (envBody.data ?? []);
	const envId = envsList[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	await open(page, `dashboard/project/${project!.id}/environment/${envId}/builds`);
	await expect(page.getByRole("heading", { name: "Builds", exact: true })).toBeVisible({ timeout: 30_000 });

	await open(page, "dashboard/settings/terminals");
	await expect(page.getByRole("heading", { name: "Terminals", exact: true })).toBeVisible();
});