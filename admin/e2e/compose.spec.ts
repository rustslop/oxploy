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
	await expect(page.getByText(/2 of 354 templates/)).toBeVisible({ timeout: 120_000 });
	await search.fill("no-such-template-xyz");
	await expect(page.getByText(/0 of 354 templates/)).toBeVisible({ timeout: 60_000 });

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

	// Deployed through the catalog deploy form itself (UI-033): the form chooses
	// the second environment and this host as the server, the payload it sends
	// says so, and the compose it makes lands in that environment.
	let deployPayload: { server_id?: string; environment_id?: string } = {};
	let deployment: { composeId: string; deploymentId: string } | null = null;
	page.on("request", (request) => {
		if (request.method() === "POST" && request.url().includes("/compose/templates/deploy")) {
			deployPayload = JSON.parse(request.postData() ?? "{}") as typeof deployPayload;
		}
	});
	page.on("response", async (response) => {
		if (response.request().method() === "POST" && response.url().includes("/compose/templates/deploy")) {
			const body = (await response.json().catch(() => null)) as typeof deployment;
			if (body?.composeId) deployment = body;
		}
	});

	// The catalog page read its environments when it opened, before the second
	// one was made above: reload it so the form offers the new environment (a
	// same-hash goto would not remount the SPA).
	await page.reload();
	await expect(page.getByRole("heading", { name: "Templates", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByLabel("Search templates").fill("meili");
	await expect(page.getByText(/2 of 354 templates/)).toBeVisible({ timeout: 60_000 });
	// The bundled Meilisearch (the other match is the local catalog's blueprint
	// of it): its row is the one whose Source reads Bundled.
	await page
		.locator("tr", { hasText: /meilisearch/i })
		.filter({ hasText: "Bundled" })
		.getByRole("button", { name: /Deploy meilisearch/i })
		.click({ timeout: 30_000 });
	const deployForm = page.locator("form", { hasText: "Deploy Meilisearch" });
	await expect(deployForm).toBeVisible({ timeout: 30_000 });
	await deployForm.getByLabel("Name of the compose").fill("e2e-template");
	await deployForm.getByLabel("Environment").selectOption(secondEnvId!, { timeout: 30_000 });
	await deployForm.getByLabel("Server").selectOption("local", { timeout: 30_000 });
	await deployForm.getByLabel("Variables").fill("SERVICE_PASSWORD_MEILISEARCH=e2e-edited-pass");
	await deployForm.getByRole("button", { name: "Deploy", exact: true }).click();
	await expect(page.getByText(/e2e-template is made and its deploy is queued/)).toBeVisible({
		timeout: 60_000,
	});
	await expect.poll(() => deployment?.composeId ?? "", { timeout: 30_000 }).not.toBe("");
	expect(deployPayload.server_id, "the form chose this host as the server").toBe("local");
	expect(deployPayload.environment_id, "the form chose the second environment").toBe(secondEnvId);

	const composeAnswer = await page.request.get(`${stack.url}/api/v1/compose/${deployment!.composeId}`);
	const composeBody = (await composeAnswer.json()) as {
		environment_id?: string;
		data?: { environment_id?: string };
	};
	expect(composeBody.environment_id ?? composeBody.data?.environment_id).toBe(secondEnvId);

	await expect
		.poll(
			async () => {
				const answer = await page.request.get(
					`${stack.url}/api/v1/compose/${deployment!.composeId}/environment`,
				);
				return JSON.stringify(await answer.json().catch(() => null)).includes("e2e-edited-pass");
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	let lastStatus = "";
	const deadline = Date.now() + 180_000;
	while (Date.now() < deadline) {
		const answer = await page.request.get(`${stack.url}/api/v1/deployments/${deployment!.deploymentId}`);
		const body = (await answer.json().catch(() => null)) as
			| { status?: string; data?: { status?: string } }
			| null;
		lastStatus = body?.status ?? body?.data?.status ?? "";
		if (lastStatus === "done" || lastStatus === "error" || lastStatus === "cancelled") break;
		await page.waitForTimeout(5_000);
	}
	expect(lastStatus, `the template deployment finished (last status ${lastStatus})`).toBe("done");

	const removed = await page.request.delete(`${stack.url}/api/v1/compose/${deployment!.composeId}`);
	expect(removed.ok(), await removed.text()).toBe(true);
});

// P17.S18: the Compose page lists this compose's backups alone: a backup made for
// the stack's application does not appear among them, and its own does.
test("the Compose page lists its own backups alone", async ({ page }) => {
	test.setTimeout(180_000);
	expect(stack.s3, "the stack publishes its S3 stand-in").toBeTruthy();

	const projects = await page.request.get(`${stack.url}/api/v1/projects`, { timeout: 30_000 });
	const projectBody = (await projects.json()) as
		| { data?: { id: string; name: string; organization_id?: string }[] }
		| { id: string; name: string; organization_id?: string }[];
	const projectRows = Array.isArray(projectBody) ? projectBody : (projectBody.data ?? []);
	const project = projectRows.find((entry) => entry.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();

	const bucketAnswer = await page.request.put(`${stack.s3}/e2e-backup`, { timeout: 30_000 });
	expect([200, 201, 204, 409]).toContain(bucketAnswer.status());

	const destinations = await page.request.get(`${stack.url}/api/v1/destinations`, {
		timeout: 30_000,
	});
	const destBody = (await destinations.json().catch(() => null)) as
		| { data?: { id: string; bucket?: string }[] }
		| { id: string; bucket?: string }[]
		| null;
	const destRows = Array.isArray(destBody) ? destBody : (destBody?.data ?? []);
	let destinationId = destRows.find((row) => row.bucket === "e2e-backup")?.id;
	if (!destinationId) {
		const created = await page.request.post(`${stack.url}/api/v1/destinations`, {
			data: {
				name: "e2e-s3",
				access_key: "any",
				secret_access_key: "any",
				bucket: "e2e-backup",
				region: "us-east-1",
				endpoint: stack.s3,
				organization_id: project!.organization_id ?? "",
			},
			timeout: 30_000,
		});
		const createdBody = (await created.json().catch(() => null)) as
			| { id?: string }
			| { data?: { id: string } }
			| null;
		destinationId =
			"id" in (createdBody ?? {}) ? createdBody!.id : createdBody?.data?.id;
		expect(created.ok(), await created.text()).toBe(true);
	}
	expect(destinationId, "the destination is made").toBeTruthy();

	const composes = await page.request.get(`${stack.url}/api/v1/compose`, { timeout: 30_000 });
	const composeBody = (await composes.json()) as
		| { data?: { id: string; name: string; app_name?: string }[] }
		| { id: string; name: string; app_name?: string }[];
	const composeRows = Array.isArray(composeBody) ? composeBody : (composeBody.data ?? []);
	const compose = composeRows.find((row) => row.name === stack.compose);
	expect(compose?.app_name, "the compose has an app_name").toBeTruthy();

	const applications = await page.request.get(`${stack.url}/api/v1/applications`, {
		timeout: 30_000,
	});
	const appList = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (appList.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();

	const makeBackup = async (serviceType: string, serviceId: string, schedule: string) => {
		const answer = await page.request.post(`${stack.url}/api/v1/backups`, {
			data: { service_type: serviceType, service_id: serviceId, schedule, destination_id: destinationId },
			timeout: 30_000,
		});
		const body = (await answer.json().catch(() => null)) as
			| { id?: string }
			| { data?: { id: string } }
			| null;
		const id = "id" in (body ?? {}) ? body!.id : body?.data?.id;
		expect(answer.ok(), await answer.text()).toBe(true);
		return id;
	};
	const composeBackupId = await makeBackup("compose", compose!.id, "0 3 * * *");
	const databases = await page.request.get(`${stack.url}/api/v1/postgres`, { timeout: 30_000 });
	const dbBody = (await databases.json()) as { data?: { id: string; name: string }[] };
	const database = (dbBody.data ?? []).find((entry) => entry.name === stack.database);
	expect(database, "the stack's database is listed").toBeTruthy();
	const applicationBackupId = await makeBackup("postgres", database!.id, "0 4 * * *");

	const listed = await page.request.get(
		`${stack.url}/api/v1/backups?app_name=${encodeURIComponent(compose!.app_name!)}`,
		{ timeout: 30_000 },
	);
	const listedBody = (await listed.json().catch(() => null)) as
		| { data?: { id: string }[] }
		| { id: string }[]
		| null;
	const listedIds = (Array.isArray(listedBody) ? listedBody : (listedBody?.data ?? [])).map(
		(row) => row.id,
	);
	expect(listedIds).toContain(composeBackupId);
	expect(listedIds).not.toContain(applicationBackupId);

	await openService(page, stack.compose);
	await page.getByRole("tab", { name: "Backups", exact: true }).click();
	await expect(page.getByText("0 3 * * *", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("0 4 * * *", { exact: true }).first()).toBeHidden();
});
// P17.S04 (UI-009): the per-service Start, Stop and Restart controls of the
// Services tab run against the deployed stack, and the page says what each of
// them did. The stack compose is deployed first, since a service of a stack
// that was never deployed has nothing to start.
test("the services tab starts, stops and restarts a service of the deployed stack", async ({
	page,
}) => {
	test.setTimeout(300_000);

	const composes = await page.request.get(`${stack.url}/api/v1/compose`, { timeout: 30_000 });
	const composeBody = (await composes.json()) as
		| { data?: { id: string; name: string }[] }
		| { id: string; name: string }[];
	const composeRows = Array.isArray(composeBody) ? composeBody : (composeBody.data ?? []);
	const compose = composeRows.find((row) => row.name === stack.compose);
	expect(compose, "the stack's compose is listed").toBeTruthy();
	const composeId = compose!.id;

	const deployed = await page.request.post(`${stack.url}/api/v1/compose/${composeId}/deploy`, {
		timeout: 30_000,
	});
	expect(deployed.ok(), await deployed.text()).toBe(true);
	const statusOf = async () => {
		const answer = await page.request
			.get(`${stack.url}/api/v1/deployments/compose/${composeId}`, { timeout: 10_000 })
			.catch(() => null);
		const body = (await answer?.json().catch(() => null)) as
			| { status?: string }[]
			| { data?: { status?: string }[] }
			| null;
		const rows = Array.isArray(body) ? body : (body?.data ?? []);
		return rows[0]?.status ?? "";
	};
	await expect.poll(statusOf, { timeout: 180_000 }).toBe("done");

	await openService(page, stack.compose);
	await page.getByRole("tab", { name: "Services", exact: true }).click({ timeout: 30_000 });
	// The table lists the services the compose file names, here the one `web`.
	await expect(page.getByRole("cell", { name: "web", exact: true })).toBeVisible({
		timeout: 30_000,
	});

	// A click that lands while another action is still running is refused; the
	// status of the one that ran is what the page reports.
	const clickUntil = async (label: string, done: RegExp) => {
		await expect
			.poll(
				async () => {
					if (await page.getByText(done).isVisible().catch(() => false)) return true;
					await page
						.getByRole("button", { name: `${label} web`, exact: true })
						.click({ timeout: 5_000 })
						.catch(() => {});
					await page.waitForTimeout(2_000);
					return false;
				},
				{ timeout: 120_000 },
			)
			.toBe(true);
	};
	await clickUntil("Stop", /web stopped\./);
	await clickUntil("Start", /web started\./);
	await clickUntil("Restart", /web restarted\./);
	await expect(page.getByRole("alert")).toHaveCount(0);
});
