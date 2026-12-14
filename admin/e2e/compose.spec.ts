import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { open, stack } from "./stack";

test("a compose's page opens with its sections", async ({ page }) => {
	await openService(page, stack.compose);
	await expect(page).toHaveURL(/\/compose\/[^/]+$/);
	await expect(page.getByRole("tablist").first().getByRole("tab")).toHaveText([
		"General",
		"Compose File",
		"Services",
		"Containers",
		"Deployments",
		"Domains",
		"Environment",
		"Logs",
		"Advanced",
		"Terminal",
		"Backups",
		"Vol. Backups",
		"Schedules",
		"Traffic",
	]);
});

// P17.S04/S17: the catalog search narrows the templates, a template name with a
// space is refused, the generated values keep a value the form edited, and a
// template deployed into a chosen environment lands there with the edited
// value in its environment.
test("a template deploys into a chosen environment with its edited value", async ({ page }) => {
	test.setTimeout(300_000);

	const projects = await page.request.get(`${stack.url}/api/v1/projects`);
	const projectBody = (await projects.json()) as
		| { data?: { id: string; name: string }[] }
		| { id: string; name: string }[];
	const projectList = Array.isArray(projectBody) ? projectBody : (projectBody.data ?? []);
	const project = projectList.find((entry) => entry.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envsAnswer = await page.request.get(`${stack.url}/api/v1/projects/${project!.id}/environments`);
	const envBody = (await envsAnswer.json()) as { data?: { id: string }[] } | { id: string }[];
	const envId = (Array.isArray(envBody) ? envBody : (envBody.data ?? []))[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	// Search the catalog page: a word narrows the list, a nonsense word empties it.
	await open(page, `dashboard/project/${project!.id}/environment/${envId}/templates`);
	const search = page.getByLabel("Search templates");
	await search.fill("meili");
	await expect(page.getByText(/354 templates/)).toBeVisible({ timeout: 120_000 });
	await expect(page.getByText(/meilisearch/i).first()).toBeVisible({ timeout: 120_000 });
	await search.fill("no-such-template-xyz");
	await expect(page.getByText("No template matches.")).toBeVisible();

	// A name with a space is refused before anything is made (UI-034).
	const refused = await page.request.post(`${stack.url}/api/v1/compose/templates/deploy`, {
		data: { name: "bad name", project_id: project!.id, template_id: "meilisearch", format: "magic-compose" },
	});
	expect(refused.ok(), "a template name with a space is refused").toBe(false);

	// The generated values keep the value the form edited (UI-033).
	const generated = await page.request.post(`${stack.url}/api/v1/compose/templates/generated-values`, {
		data: {
			template_id: "meilisearch",
			format: "magic-compose",
			name: "e2e-template",
			variables: { SERVICE_PASSWORD_MEILISEARCH: "e2e-edited-pass" },
		},
	});
	expect(generated.ok(), await generated.text()).toBe(true);
	const generatedBody = (await generated.json()) as { values?: Record<string, string> };
	expect(generatedBody.values?.SERVICE_PASSWORD_MEILISEARCH).toBe("e2e-edited-pass");

	// Deploy into a second environment of the project, not the default one.
	const secondEnv = await page.request.post(`${stack.url}/api/v1/projects/${project!.id}/environments`, {
		data: { name: "e2e-second" },
	});
	expect(secondEnv.ok(), await secondEnv.text()).toBe(true);
	const secondBody = (await secondEnv.json()) as { id?: string; data?: { id: string } };
	const secondEnvId = secondBody.id ?? secondBody.data?.id;
	expect(secondEnvId, "the second environment is made").toBeTruthy();

	const deployed = await page.request.post(`${stack.url}/api/v1/compose/templates/deploy`, {
		data: {
			name: "e2e-template",
			project_id: project!.id,
			template_id: "meilisearch",
			format: "magic-compose",
			environment_id: secondEnvId,
			variables: { SERVICE_PASSWORD_MEILISEARCH: "e2e-edited-pass" },
		},
	});
	expect(deployed.ok(), await deployed.text()).toBe(true);
	const deployment = (await deployed.json()) as { composeId: string; deploymentId: string };

	const composeAnswer = await page.request.get(`${stack.url}/api/v1/compose/${deployment.composeId}`);
	const composeBody = (await composeAnswer.json()) as {
		environment_id?: string;
		data?: { environment_id?: string };
	};
	expect(composeBody.environment_id ?? composeBody.data?.environment_id).toBe(secondEnvId);

	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					`${stack.url}/api/v1/compose/${deployment.composeId}/environment`,
				);
				return JSON.stringify(await answer.json().catch(() => null)).includes("e2e-edited-pass");
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	let lastStatus = "";
	const deadline = Date.now() + 180_000;
	while (Date.now() < deadline) {
		const answer = await page.request.get(`${stack.url}/api/v1/deployments/${deployment.deploymentId}`);
		const body = (await answer.json().catch(() => null)) as
			| { status?: string; data?: { status?: string } }
			| null;
		lastStatus = body?.status ?? body?.data?.status ?? "";
		if (lastStatus === "done" || lastStatus === "error" || lastStatus === "cancelled") break;
		await page.waitForTimeout(5_000);
	}
	expect(lastStatus, `the template deployment finished (last status ${lastStatus})`).toBe("done");

	const removed = await page.request.delete(`${stack.url}/api/v1/compose/${deployment.composeId}`);
	expect(removed.ok(), await removed.text()).toBe(true);
});