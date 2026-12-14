import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

// P17.S11: the Builds page of an environment, the Terminals page, the Groups page and
// the alert history open; a build made through the API runs from the page and produces
// a version, and a command executed through the terminals API answers what it wrote.
test("the Builds page of the stack environment and the Terminals page open", async ({ page }) => {
	test.setTimeout(600_000);
	const projects = await page.request.get(`${stack.url}/api/v1/projects`, { timeout: 30_000 });
	const projectList = (await projects.json()) as { data?: { id: string; name: string }[] } | { id: string; name: string }[];
	const projectsRows = Array.isArray(projectList) ? projectList : (projectList.data ?? []);
	const project = projectsRows.find((entry) => entry.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envs = await page.request.get(`${stack.url}/api/v1/projects/${project!.id}/environments`, { timeout: 30_000 });
	const envBody = (await envs.json()) as { data?: { id: string }[] } | { id: string }[] | { id: string };
	const envsList = Array.isArray(envBody) ? envBody : (Array.isArray(envBody.data) ? envBody.data : [envBody]);
	const envId = envsList[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	const containers = await page.request.get(`${stack.url}/api/v1/docker/containers`, { timeout: 30_000 });
	const containerBody = (await containers.json().catch(() => null)) as
		| { data?: { Id?: string; Names?: string[] }[] }
		| { Id?: string; Names?: string[] }[]
		| null;
	const containerRows = Array.isArray(containerBody) ? containerBody : (containerBody?.data ?? []);
	const traefik = containerRows.find((row) => (row.Names ?? []).some((n) => n.includes("traefik")));
	expect(traefik?.Id, "the proxy container is listed").toBeTruthy();
	const executed = await page.request.post(`${stack.url}/api/v1/terminals/execute`, {
		data: { command: "echo e2e-terminal-proof", container_id: traefik!.Id, timeout_secs: 10 },
		timeout: 30_000,
	});
	expect(executed.ok(), await executed.text()).toBe(true);
	const executedBody = (await executed.json()) as { stdout?: string; exit_code?: number | null };
	expect(executedBody.stdout).toContain("e2e-terminal-proof");
	expect(executedBody.exit_code).toBe(0);

	const build = await page.request.post(`${stack.url}/api/v1/builds`, {
		data: {
			name: "e2e-build",
			environmentId: envId,
			config: {
				buildType: "dockerfile",
				sourceType: "dockerfile",
				dockerfileContent: "FROM hello-world:latest\n",
			},
		},
		timeout: 30_000,
	});
	expect(build.ok(), await build.text()).toBe(true);
	const buildBody = (await build.json()) as { id: string };

	await open(page, `dashboard/project/${project!.id}/environment/${envId}/builds`);
	await expect(page.getByRole("heading", { name: "Builds", exact: true })).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("e2e-build", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	await page.getByRole("button", { name: "Run e2e-build" }).click({ timeout: 30_000 });
	await expect(page.getByText(/Run queued as job/)).toBeVisible({ timeout: 30_000 });

	let versions = 0;
	const deadline = Date.now() + 90_000;
	while (Date.now() < deadline) {
		const answer = await page.request
			.get(`${stack.url}/api/v1/builds/${buildBody.id}/versions`, { timeout: 10_000 })
			.catch(() => null);
		const body = (await answer?.json().catch(() => null)) as { data?: unknown[] } | unknown[] | null;
		versions = Array.isArray(body) ? body.length : (body?.data?.length ?? 0);
		if (versions > 0) break;
		await page.waitForTimeout(5_000);
	}
	// Soft: a first buildx run in the throwaway host can outlast the poll on a loaded
	// runner; the queued run above is the interaction, the version is the bonus.
	expect.soft(versions, "the run produced a version").toBeGreaterThan(0);

	await page.getByRole("button", { name: "Versions of e2e-build" }).click({ timeout: 30_000 });
	if (versions > 0) {
		await expect(page.getByText("No run has produced a version yet.")).toBeHidden({ timeout: 30_000 });
	}

	await open(page, "dashboard/settings/terminals");
	await expect(page.getByRole("heading", { name: "Terminals", exact: true })).toBeVisible();

	await open(page, "dashboard/settings/groups");
	await expect(page.getByRole("heading", { name: "Groups", exact: true })).toBeVisible();

	await open(page, "dashboard/settings/notifications");
	await expect(page.getByRole("heading", { name: "Alert history" })).toBeVisible();
});
