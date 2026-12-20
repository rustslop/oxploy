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

// P17.S11 (UI-022): the Dependencies page adds an edge between two services of the
// project from its form, lists it, and removes it again.
test("the Dependencies page adds and removes an edge between the stack services", async ({
	page,
}) => {
	test.setTimeout(240_000);

	const projects = await page.request.get(stack.url + "/api/v1/projects");
	const projectBody = (await projects.json()) as
		| { data?: { id: string; name: string }[] }
		| { id: string; name: string }[];
	const project = (Array.isArray(projectBody) ? projectBody : (projectBody.data ?? [])).find(
		(entry) => entry.name === stack.project,
	);
	expect(project, "the stack's project is listed").toBeTruthy();

	// Pre-flight: every list the page's form reads, timed one by one from here,
	// so a source that never answers names itself in the failure, not the form.
	const slow: string[] = [];
	const timedList = async (what: string, url: string) => {
		const started = Date.now();
		try {
			const answer = await page.request.get(url, { timeout: 15_000 });
			const ms = Date.now() - started;
			if (!answer.ok()) slow.push(what + " answered " + answer.status());
			else if (ms > 5_000) slow.push(what + " took " + ms + "ms");
		} catch (error) {
			slow.push(what + " failed: " + String(error).split("\n")[0]);
		}
	};
	const enginesAnswer = await page.request.get(stack.url + "/api/v1/database-engines", {
		timeout: 15_000,
	});
	const enginesBody = (await enginesAnswer.json()) as
		| { slug?: string }[]
		| { data?: { slug?: string }[] };
	const engineSlugs = (Array.isArray(enginesBody) ? enginesBody : (enginesBody.data ?? []))
		.map((entry) => entry.slug)
		.filter((slug): slug is string => Boolean(slug));
	const envsAnswer = await page.request.get(
		stack.url + "/api/v1/projects/" + project!.id + "/environments",
		{ timeout: 15_000 },
	);
	const envsBody = (await envsAnswer.json()) as { data?: { id: string }[] } | { id: string }[];
	const envIds = (Array.isArray(envsBody) ? envsBody : (envsBody.data ?? [])).map((entry) => entry.id);
	for (const envId of envIds) {
		await timedList("applications of " + envId, stack.url + "/api/v1/applications?environment_id=" + envId);
		await timedList("composes of " + envId, stack.url + "/api/v1/compose?environment_id=" + envId);
		for (const slug of engineSlugs) {
			await timedList(slug + " of " + envId, stack.url + "/api/v1/" + slug + "?environment_id=" + envId);
		}
	}
	expect(slow, "every list the Dependencies form reads answers promptly").toEqual([]);

	const pickByText = async (select: ReturnType<typeof page.getByLabel>, includes: string) => {
		// The options are read from every service of the project and arrive after
		// the form opens: wait for the one naming this service to be offered.
		let label = "";
		await expect
			.poll(
				async () => {
					const texts = (await select.locator("option").allTextContents()).map((text) =>
						text.trim(),
					);
					label = texts.find((text) => text.includes(includes)) ?? "";
					return label;
				},
				{ timeout: 60_000 },
			)
			.not.toBe("");
		await select.selectOption({ label });
	};

	await open(page, "dashboard/project/" + project!.id + "/dependencies");
	await expect(
		page.getByRole("heading", { name: "Service Dependencies", exact: true }),
	).toBeVisible({ timeout: 30_000 });
	await page.getByRole("button", { name: "Add Dependency" }).click();

	const addSection = page.locator('section[aria-label="Add a dependency"]');
	const serviceSelect = addSection.getByLabel("The service that depends on another");
	const dependsSelect = addSection.getByLabel("It depends on");
	await pickByText(serviceSelect, stack.application);
	await pickByText(dependsSelect, stack.database);
	await addSection.getByRole("button", { name: "Add", exact: true }).click();

	const row = page.locator("tr", {
		hasText: stack.application,
	});
	await expect(row).toBeVisible({ timeout: 30_000 });
	await expect(row).toContainText(stack.database);

	const edges = await page.request.get(
		stack.url + "/api/v1/projects/" + project!.id + "/dependencies",
	);
	expect(edges.ok(), await edges.text()).toBe(true);

	await page
		.getByRole("button", {
			name: "Remove the dependency of " + stack.application + " on " + stack.database,
		})
		.click({ timeout: 30_000 });
	await expect(row).toBeHidden({ timeout: 30_000 });
});

// P17.S11 (UI-022): a terminal session started from the Terminals page on this host
// (in the stack database's container, which has a shell) runs a command, and a
// later attach to the same session reads what it kept of its past.
test("a terminal session started from the page attaches again with its past", async ({
	page,
}) => {
	test.setTimeout(300_000);

	const containers = await page.request.get(stack.url + "/api/v1/docker/containers", {
		timeout: 30_000,
	});
	expect(containers.ok(), await containers.text()).toBe(true);
	const containersBody = (await containers.json()) as
		| { data?: { Id: string; Names?: string[]; Image?: string }[] }
		| { Id: string; Names?: string[]; Image?: string }[];
	const containerRows = Array.isArray(containersBody)
		? containersBody
		: (containersBody.data ?? []);
	const target = containerRows.find((row) =>
		(row.Names ?? []).join(" ").includes(stack.database),
	);
	expect(
		target,
		"a container of the stack database is listed: " +
			containerRows.map((row) => (row.Names ?? []).join(",")).join(" | "),
	).toBeTruthy();

	await open(page, "dashboard/settings/terminals");
	await expect(page.getByRole("heading", { name: "Terminals", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Start Session" }).click();
	await page.getByLabel("Name", { exact: true }).first().fill("e2e-term");
	await page.getByLabel("Server").first().selectOption("local");
	await page.getByLabel("Container").first().fill(target!.Id);
	await page.getByRole("button", { name: "Start", exact: true }).click();

	const sessionSection = page.locator('section[aria-label="Session e2e-term"]');
	await expect(sessionSection).toBeVisible({ timeout: 30_000 });

	// A command typed into the attached terminal.
	await page.locator(".xterm").first().click({ timeout: 30_000 });
	await page.keyboard.type("echo E2E_TERMINAL_PAST_42\n");
	await page.waitForTimeout(3_000);

	// Leave the view and attach again from the table: the session kept its past.
	await page.getByRole("button", { name: "Close this view" }).click();
	await page.getByRole("button", { name: "Attach to e2e-term" }).click({ timeout: 30_000 });
	await expect(sessionSection).toBeVisible({ timeout: 30_000 });

	const sessions = await page.request.get(stack.url + "/api/v1/terminals", { timeout: 30_000 });
	const sessionsBody = (await sessions.json()) as
		| { data?: { id: string; name?: string }[] }
		| { id: string; name?: string }[];
	const session = (Array.isArray(sessionsBody) ? sessionsBody : (sessionsBody.data ?? [])).find(
		(row) => row.name === "e2e-term",
	);
	expect(session, "the session is listed").toBeTruthy();

	const past = await page.evaluate(async (sessionId: string) => {
		const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
		const ws = new WebSocket(proto + "//" + window.location.host + "/ws/terminals/" + sessionId);
		ws.binaryType = "arraybuffer";
		const chunks: string[] = [];
		ws.onmessage = (event) => {
			chunks.push(
				event.data instanceof ArrayBuffer
					? new TextDecoder().decode(event.data)
					: String(event.data),
			);
		};
		ws.onerror = () => {};
		await new Promise((resolve) => setTimeout(resolve, 4_000));
		ws.close();
		return chunks.join("");
	}, session!.id);
	expect(past, "attaching reads what the session kept of its past").toContain(
		"E2E_TERMINAL_PAST_42",
	);

	// Ended from the page behind its typed confirm.
	await page.getByRole("button", { name: "End e2e-term" }).click({ timeout: 30_000 });
	await page.getByLabel("Type e2e-term to confirm").fill("e2e-term");
	await page.getByRole("button", { name: "End", exact: true }).click();
	await expect(page.locator("tr", { hasText: "e2e-term" })).toBeHidden({ timeout: 30_000 });
});

// P17.S11 (UI-022): a build made on the Builds page runs from its Run button to a
// first version, whose log is read from the versions table.
test("a build made on the page runs to a version with its log", async ({ page }) => {
	test.setTimeout(600_000);

	const projects = await page.request.get(stack.url + "/api/v1/projects");
	const projectList = (await projects.json()) as { data?: { id: string; name: string }[] };
	const project = (projectList.data ?? []).find((entry) => entry.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envs = await page.request.get(stack.url + "/api/v1/projects/" + project!.id + "/environments");
	const envBody = (await envs.json()) as { data?: { id: string }[] } | { id: string }[];
	const envId = (Array.isArray(envBody) ? envBody : (envBody.data ?? []))[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	await open(
		page,
		"dashboard/project/" + project!.id + "/environment/" + envId + "/builds",
	);
	await expect(page.getByRole("heading", { name: "Builds", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Create Build" }).click();
	const section = page.locator('section[aria-label="Create a build"]');
	await section.getByLabel("Name", { exact: true }).fill("e2e-build");
	await section.getByLabel("Builder", { exact: true }).selectOption("dockerfile");
	await section.getByLabel("Source", { exact: true }).selectOption("dockerfile");
	await section.locator('textarea[placeholder="FROM \u2026"]').fill("FROM traefik/whoami:v1.10\n");
	await section.getByRole("button", { name: "Create", exact: true }).click();

	const row = page.locator("tr", { hasText: "e2e-build" });
	await expect(row).toBeVisible({ timeout: 30_000 });

	let buildId = "";
	let version = "";
	let jobId = "";
	await expect
		.poll(
			async () => {
				const listed = await page.request.get(
					stack.url + "/api/v1/builds?environment_id=" + envId,
					{ timeout: 30_000 },
				);
				const body = (await listed.json().catch(() => null)) as
					| { data?: { id: string; name?: string }[] }
					| { id: string; name?: string }[]
					| null;
				const rows = Array.isArray(body) ? body : (body?.data ?? []);
				buildId = rows.find((entry) => entry.name === "e2e-build")?.id ?? "";
				return buildId.length > 0;
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	await page.getByRole("button", { name: "Run e2e-build" }).click({ timeout: 30_000 });
	await expect(page.getByText(/Run queued as job/)).toBeVisible({ timeout: 60_000 });

	await expect
		.poll(
			async () => {
				const versions = await page.request.get(
					stack.url + "/api/v1/builds/" + buildId + "/versions",
					{ timeout: 30_000 },
				);
				const body = (await versions.json().catch(() => null)) as
					| { data?: { version?: string; job_id?: string; jobId?: string }[] }
					| { version?: string; job_id?: string; jobId?: string }[]
					| null;
				const rows = Array.isArray(body) ? body : (body?.data ?? []);
				version = rows[0]?.version ?? "";
				jobId = rows[0]?.job_id ?? rows[0]?.jobId ?? "";
				return version.length > 0;
			},
			{ timeout: 300_000 },
		)
		.toBe(true);

	// The version is in the versions table of the page, refreshed there.
	await page.getByRole("button", { name: "Versions of e2e-build" }).click({ timeout: 30_000 });
	const versionsSection = page.locator('section[aria-label="Versions of e2e-build"]');
	await versionsSection.getByRole("button", { name: "Refresh" }).click();
	await expect(versionsSection.getByText(version, { exact: true }).first()).toBeVisible({
		timeout: 60_000,
	});

	// And its log is read from the page's log button.
	if (jobId) {
		await versionsSection
			.getByRole("button", { name: "Log of version " + version })
			.click({ timeout: 30_000 });
		await expect(
			versionsSection.getByRole("heading", { name: "Log of version " + version }),
		).toBeVisible({ timeout: 30_000 });
		const logs = await page.request.get(
			stack.url + "/api/v1/builds/" + buildId + "/runs/" + jobId + "/logs",
			{ timeout: 30_000 },
		);
		expect(logs.ok(), await logs.text()).toBe(true);
		const logBody = (await logs.json()) as { logs?: string };
		expect((logBody.logs ?? "").length, "the run left a log").toBeGreaterThan(0);
	}

	const removed = await page.request.delete(stack.url + "/api/v1/builds/" + buildId, {
		timeout: 30_000,
	});
	expect(removed.ok(), await removed.text()).toBe(true);
});
