import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

test("an application's page opens with its sections", async ({ page }) => {
	await openService(page, stack.application);
	await expect(page).toHaveURL(/\/application\/[^/]+$/);
	await expect(page.getByRole("tab")).toHaveText([
		"General",
		"Source",
		"Build",
		"Domains",
		"Environment",
		"Secrets",
		"Mounts",
		"Ports",
		"Security",
		"Resources",
		"Health Check",
		"Health Monitor",
		"Swarm",
		"Hooks",
		"Deployments",
		"Preview",
		"Rollbacks",
		"Vol. Backups",
		"Monitoring",
		"Schedules",
		"Logs",
		"Terminal",
		"Advanced",
	]);
});

// P17.S03/S16/S22: options saved from the application page forms are still shown after a
// reload - the Heroku builder version on Build, a health-check port set and then cleared
// on Health Check (UI-032), the preview settings on Preview, and the health monitor
// policy on Health Monitor. The Swarm stop grace period is cleared through the API and
// shown empty after a reload.
test("options saved from its forms are shown after a reload, and a cleared port stays empty", async ({
	page,
}) => {
	test.setTimeout(180_000);

	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const appId = application!.id;

	const applicationOf = async () => {
		const answer = await page.request.get(`${stack.url}/api/v1/applications/${appId}`);
		return (await answer.json()) as Record<string, unknown> & {
			preview?: { enabled: boolean; limit: number | null };
		};
	};
	const openTab = async (name: string) => {
		await openService(page, stack.application);
		await page.getByRole("tab", { name, exact: true }).click({ timeout: 30_000 });
	};

	// Build: the Heroku builder version saved here is the one shown after a reload.
	await openTab("Build");
	await page.getByLabel("Heroku builder version").fill("26", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Builder" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).heroku_version, { timeout: 30_000 }).toBe("26");
	await openTab("Build");
	await expect(page.getByLabel("Heroku builder version")).toHaveValue("26");

	// Health Check: set the port, then clear it; empty after the second reload (UI-032).
	await openTab("Health Check");
	await page.getByLabel("Port", { exact: true }).fill("8080", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Health Check" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).health_check_port, { timeout: 30_000 }).toBe(8080);
	await page.getByLabel("Port", { exact: true }).fill("", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Health Check" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).health_check_port, { timeout: 30_000 }).toBeNull();
	await openTab("Health Check");
	await expect(page.getByLabel("Port", { exact: true })).toHaveValue("");

	// Swarm: the stop grace period set and cleared through the API (UI-032).
	const setGrace = await page.request.patch(`${stack.url}/api/v1/applications/${appId}`, {
		data: { stop_grace_period_swarm: 30_000_000_000 },
	});
	expect(setGrace.ok(), await setGrace.text()).toBe(true);
	await expect.poll(async () => (await applicationOf()).stop_grace_period_swarm, { timeout: 30_000 })
		.toBe(30_000_000_000);
	const clearGrace = await page.request.patch(`${stack.url}/api/v1/applications/${appId}`, {
		data: { stop_grace_period_swarm: null },
	});
	expect(clearGrace.ok(), await clearGrace.text()).toBe(true);
	await expect.poll(async () => (await applicationOf()).stop_grace_period_swarm, { timeout: 30_000 })
		.toBeNull();
	await openTab("Swarm");
	await expect(page.getByLabel("Stop grace period (nanoseconds)")).toHaveValue("");

});

// P17.S03/S22: the Preview settings and the health monitor policy, saved from their
// tabs, are shown after a reload.
test("preview settings and the health monitor policy are shown after a reload", async ({ page }) => {
	test.setTimeout(180_000);

	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const appId = application!.id;

	const applicationOf = async () => {
		const answer = await page.request.get(`${stack.url}/api/v1/applications/${appId}`);
		return (await answer.json()) as Record<string, unknown> & {
			preview?: { enabled: boolean; limit: number | null };
		};
	};
	const openTab = async (name: string) => {
		await openService(page, stack.application);
		await page.getByRole("tab", { name, exact: true }).click({ timeout: 30_000 });
	};

	// Preview: switch previews on and keep three, shown after a reload.
	await openTab("Preview");
	const previewsSwitch = page.getByRole("checkbox", { name: "Deploy pull requests as previews" });
	await expect(previewsSwitch).toBeVisible({ timeout: 30_000 });
	if (!(await previewsSwitch.isChecked())) await previewsSwitch.click({ timeout: 30_000 });
	await page.getByLabel("Previews to keep").fill("3", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Preview Settings" }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const preview = (await applicationOf()).preview;
				return preview?.enabled === true && preview.limit === 3;
			},
			{ timeout: 30_000 },
		)
		.toBe(true);
	await openTab("Preview");
	await expect(page.getByRole("checkbox", { name: "Deploy pull requests as previews" })).toBeChecked();
	await expect(page.getByLabel("Previews to keep")).toHaveValue("3");

	// Health Monitor: the policy saved here is the one shown after a reload.
	await openTab("Health Monitor");
	const threshold = page.getByLabel("Checks in a row that fail before a restart");
	await threshold.fill("5", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save policy" }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/applications/${appId}/health-monitor`);
				return JSON.stringify(await answer.json().catch(() => null)).includes('"failure_threshold":5');
			},
			{ timeout: 30_000 },
		)
		.toBe(true);
	await openTab("Health Monitor");
	await expect(page.getByLabel("Checks in a row that fail before a restart")).toHaveValue("5");
});


function crc32(bytes: Uint8Array): number {
	let crc = 0xffffffff;
	for (const byte of bytes) {
		crc ^= byte;
		for (let k = 0; k < 8; k++) crc = (crc & 1 ? 0xedb88320 : 0) ^ (crc >>> 1);
	}
	return (crc ^ 0xffffffff) >>> 0;
}

/** One stored (uncompressed) zip entry, the smallest archive the upload accepts. */
function zipStore(name: string, data: Uint8Array): Buffer {
	const nameBytes = new TextEncoder().encode(name);
	const crc = crc32(data);
	const local = Buffer.alloc(30);
	local.writeUInt32LE(0x04034b50, 0);
	local.writeUInt16LE(20, 4);
	local.writeUInt32LE(crc, 14);
	local.writeUInt32LE(data.length, 18);
	local.writeUInt32LE(data.length, 22);
	local.writeUInt16LE(nameBytes.length, 26);
	local.writeUInt16LE(0x21, 12);
	const central = Buffer.alloc(46);
	central.writeUInt32LE(0x02014b50, 0);
	central.writeUInt16LE(20, 4);
	central.writeUInt16LE(20, 6);
	central.writeUInt16LE(0x21, 14);
	central.writeUInt32LE(crc, 16);
	central.writeUInt32LE(data.length, 20);
	central.writeUInt32LE(data.length, 24);
	central.writeUInt16LE(nameBytes.length, 28);
	const end = Buffer.alloc(22);
	end.writeUInt32LE(0x06054b50, 0);
	end.writeUInt16LE(1, 8);
	end.writeUInt16LE(1, 10);
	end.writeUInt32LE(central.length, 12);
	end.writeUInt32LE(local.length + nameBytes.length + data.length, 16);
	return Buffer.concat([local, nameBytes, Buffer.from(data), central, nameBytes, end]);
}

// P17.S16 (UI-031): a zip uploaded for an application deploys it: the archive is the
// build context, its Dockerfile builds, and the application then builds from the drop.
test("an uploaded zip deploys the application made for it", async ({ page }) => {
	test.setTimeout(240_000);

	const projects = await page.request.get(`${stack.url}/api/v1/projects`, { timeout: 30_000 });
	const projectBody = (await projects.json()) as
		| { data?: { id: string; name: string }[] }
		| { id: string; name: string }[];
	const project = (Array.isArray(projectBody) ? projectBody : (projectBody.data ?? [])).find(
		(entry) => entry.name === stack.project,
	);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envs = await page.request.get(
		`${stack.url}/api/v1/projects/${project!.id}/environments`,
		{ timeout: 30_000 },
	);
	const envBody = (await envs.json()) as { data?: { id: string }[] } | { id: string }[];
	const envId = (Array.isArray(envBody) ? envBody : (envBody.data ?? []))[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	const createdApp = await page.request.post(`${stack.url}/api/v1/applications`, {
		data: {
			name: "e2e-upload-app",
			project_id: project!.id,
			environment_id: envId,
			source_type: "docker",
			docker_image: "traefik/whoami:v1.10",
			build_type: "dockerfile",
		},
		timeout: 30_000,
	});
	const appBody = (await createdApp.json().catch(() => null)) as
		| { id?: string; data?: { id: string } }
		| null;
	const appId = appBody?.id ?? appBody?.data?.id;
	expect(createdApp.ok(), "the application is made").toBe(true);
	expect(appId, "the application has an id").toBeTruthy();

	const zip = zipStore("Dockerfile", new TextEncoder().encode("FROM traefik/whoami:v1.10\n"));
	// Uploaded from the browser: the source picker on the application page (it
	// opens on the General tab) takes the zip on its Upload tab, and Upload and
	// deploy sends it, which queues the deployment asserted below.
	await openService(page, "e2e-upload-app");
	await page.getByRole("button", { name: "Upload", exact: true }).click({ timeout: 30_000 });
	await page.locator('input[type="file"][accept=".zip"]').setInputFiles({
		name: "app.zip",
		mimeType: "application/zip",
		buffer: zip,
	});
	await expect(page.getByText("app.zip", { exact: true })).toBeVisible({ timeout: 30_000 });
	await page.getByRole("button", { name: "Upload and deploy" }).click({ timeout: 30_000 });

	let lastStatus = "";
	await expect
		.poll(
			async () => {
				const answer = await page.request
					.get(stack.url + "/api/v1/deployments/application/" + appId!, { timeout: 10_000 })
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as
					| { id?: string; status?: string }[]
					| { data?: { id?: string; status?: string }[] }
					| null;
				const rows = Array.isArray(body) ? body : (body?.data ?? []);
				lastStatus = rows[0]?.status ?? "";
				return lastStatus;
			},
			{ timeout: 180_000 },
		)
		.toBe("done");

	const application = await page.request.get(`${stack.url}/api/v1/applications/${appId}`, {
		timeout: 30_000,
	});
	const appNow = (await application.json()) as
		| { source_type?: string }
		| { data?: { source_type?: string } };
	const sourceType = "source_type" in appNow ? appNow.source_type : appNow.data?.source_type;
	expect(sourceType).toBe("drop");

	await openService(page, "e2e-upload-app");
	await expect(page.getByRole("heading", { name: "e2e-upload-app", exact: true })).toBeVisible();

	const removed = await page.request.delete(`${stack.url}/api/v1/applications/${appId}`, {
		timeout: 30_000,
	});
	expect(removed.ok(), await removed.text()).toBe(true);
});

// P17.S03 (UI-007): the Resources tab forms - Limits, Container Options and GPU - save
// from the page, show the saved values after a reload, and clear again to empty. Each
// form is restored to blank at the end, so the stack application deploys as it did.
test("the Resources forms save limits, container options and GPU and clear again", async ({
	page,
}) => {
	test.setTimeout(300_000);

	const applications = await page.request.get(stack.url + "/api/v1/applications");
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();
	const appId = application!.id;

	const applicationOf = async () => {
		const answer = await page.request.get(stack.url + "/api/v1/applications/" + appId);
		return (await answer.json()) as Record<string, unknown>;
	};
	const openTab = async (name: string) => {
		await openService(page, stack.application);
		await page.getByRole("tab", { name, exact: true }).click({ timeout: 30_000 });
	};

	// Limits: a CPU and a memory limit saved here are shown after a reload.
	await openTab("Resources");
	await page.getByLabel("CPU limit (cores)").fill("0.5", { timeout: 30_000 });
	await page.getByLabel("Memory limit (MB)").fill("512", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Limits" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).cpu_limit, { timeout: 30_000 }).toBe("0.5");
	await expect.poll(async () => (await applicationOf()).memory_limit, { timeout: 30_000 }).toBe("512");
	await openTab("Resources");
	await expect(page.getByLabel("CPU limit (cores)")).toHaveValue("0.5");
	await expect(page.getByLabel("Memory limit (MB)")).toHaveValue("512");

	// Clearing a limit leaves it empty after a reload (a blank clears, as UI-032).
	await page.getByLabel("CPU limit (cores)").fill("");
	await page.getByLabel("Memory limit (MB)").fill("");
	await page.getByRole("button", { name: "Save Limits" }).click({ timeout: 30_000 });
	await expect
		.poll(async () => !(await applicationOf()).cpu_limit, { timeout: 30_000 })
		.toBe(true);
	await openTab("Resources");
	await expect(page.getByLabel("CPU limit (cores)")).toHaveValue("");

	// Container Options: a label and a network alias saved here are shown after a reload.
	await page.getByLabel("Custom labels").fill('{"team": "e2e"}', { timeout: 30_000 });
	await page.getByLabel("Network aliases").fill('["e2eapi"]', { timeout: 30_000 });
	await page.getByRole("button", { name: "Save Container Options" }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => JSON.stringify((await applicationOf()).custom_labels).includes("e2e"),
			{ timeout: 30_000 },
		)
		.toBe(true);
	await openTab("Resources");
	await expect(page.getByLabel("Custom labels")).toHaveValue(/e2e/);
	await expect(page.getByLabel("Network aliases")).toHaveValue(/e2eapi/);

	await page.getByLabel("Custom labels").fill("");
	await page.getByLabel("Network aliases").fill("");
	await page.getByRole("button", { name: "Save Container Options" }).click({ timeout: 30_000 });
	await expect
		.poll(async () => !(await applicationOf()).custom_labels, { timeout: 30_000 })
		.toBe(true);
	await openTab("Resources");
	await expect(page.getByLabel("Custom labels")).toHaveValue("");

	// GPU: the access switch, driver and count saved here are shown after a reload,
	// then switched back off so no later deploy asks this host for a GPU.
	const gpuSwitch = page.getByRole("checkbox", { name: "Give the container GPU access" });
	await gpuSwitch.click({ timeout: 30_000 });
	await page.getByLabel("GPU driver").fill("nvidia", { timeout: 30_000 });
	await page.getByLabel("GPU device IDs").fill('["GPU-e2e"]', { timeout: 30_000 });
	await page.getByRole("button", { name: "Save GPU" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).gpu_enabled, { timeout: 30_000 }).toBe(true);
	await expect
		.poll(
			async () => JSON.stringify((await applicationOf()).gpu_device_ids).includes("GPU-e2e"),
			{ timeout: 30_000 },
		)
		.toBe(true);
	await openTab("Resources");
	await expect(page.getByRole("checkbox", { name: "Give the container GPU access" })).toBeChecked();
	await expect(page.getByLabel("GPU driver")).toHaveValue("nvidia");
	await expect(page.getByLabel("GPU device IDs")).toHaveValue(/GPU-e2e/);

	// A count and device IDs cannot both be set: the count replaces the IDs.
	await page.getByLabel("GPU device IDs").fill("");
	await page.getByLabel("Number of GPUs").fill("1", { timeout: 30_000 });
	await page.getByRole("button", { name: "Save GPU" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).gpu_count, { timeout: 30_000 }).toBe("1");
	await openTab("Resources");
	await expect(page.getByLabel("Number of GPUs")).toHaveValue("1");

	await page.getByRole("checkbox", { name: "Give the container GPU access" }).click({ timeout: 30_000 });
	await page.getByLabel("GPU driver").fill("");
	await page.getByLabel("Number of GPUs").fill("");
	await page.getByRole("button", { name: "Save GPU" }).click({ timeout: 30_000 });
	await expect.poll(async () => (await applicationOf()).gpu_enabled, { timeout: 30_000 }).toBe(false);
	await openTab("Resources");
	await expect(page.getByRole("checkbox", { name: "Give the container GPU access" })).not.toBeChecked();
});

// P17.S03 (UI-006): the source picker's Docker and Git forms, the Source,
// Build, Hooks and Rollbacks forms save from the page of a made application,
// and the saved git source with its pinned commit, the post-deploy command
// and the rollback keeping are applied at the deploy the page starts: the
// fake repository builds and serves, the Logs tab shows the hook's marker,
// and the snapshot the deploy kept restores to a new done deployment.
test("the application forms save and the saved source and hook apply at deploy", async ({
	page,
}) => {
	test.setTimeout(300_000);
	expect(stack.github, "the stack's fake GitHub is published").toBeTruthy();
	expect(stack.proxy, "the stack publishes its proxy").toBeTruthy();

	const projects = await page.request.get(`${stack.url}/api/v1/projects`, { timeout: 30_000 });
	const projectRows = (await projects.json()) as { data?: { id: string; name: string }[] };
	const project = (projectRows.data ?? []).find((row) => row.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envs = await page.request.get(
		`${stack.url}/api/v1/projects/${project!.id}/environments`,
		{ timeout: 30_000 },
	);
	const envRows = (await envs.json()) as { data?: { id: string }[] };
	const envId = (envRows.data ?? [])[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	const createdApp = await page.request.post(`${stack.url}/api/v1/applications`, {
		data: {
			name: "e2e-forms-app",
			project_id: project!.id,
			environment_id: envId,
			source_type: "docker",
			docker_image: "traefik/whoami:v1.10",
			build_type: "dockerfile",
		},
		timeout: 30_000,
	});
	expect(createdApp.ok(), await createdApp.text()).toBe(true);
	const appBody = (await createdApp.json()) as { id?: string; data?: { id: string } };
	const appId = appBody.id ?? appBody.data?.id;
	expect(appId, "the forms application has an id").toBeTruthy();
	let formsDomainId: string | undefined;

	type AppRow = Record<string, unknown> & { data?: Record<string, unknown> };
	const applicationOf = async (): Promise<Record<string, unknown>> => {
		const answer = await page.request.get(`${stack.url}/api/v1/applications/${appId}`, {
			timeout: 10_000,
		});
		const body = (await answer.json().catch(() => null)) as AppRow | null;
		return (body?.data as Record<string, unknown>) ?? (body as Record<string, unknown>) ?? {};
	};
	const openTab = async (name: string) => {
		await openService(page, "e2e-forms-app");
		await page.getByRole("tab", { name, exact: true }).click({ timeout: 30_000 });
	};
	const deploymentsOf = async () => {
		const answer = await page.request
			.get(`${stack.url}/api/v1/deployments/application/${appId}`, { timeout: 10_000 })
			.catch(() => null);
		const body = (await answer?.json().catch(() => null)) as
			| { status?: string }[]
			| { data?: { status?: string }[] }
			| null;
		return Array.isArray(body) ? body : (body?.data ?? []);
	};

	try {
		// The source picker on General: Docker first, then the Git form for the
		// stack's fake repository, saved from the page.
		await openService(page, "e2e-forms-app");
		// Scoped to the General tabpanel: the sidebar has a Docker button too.
		const picker = page.getByRole("tabpanel", { name: "General", exact: true });
		await picker.getByRole("button", { name: "Docker", exact: true }).click({ timeout: 30_000 });
		await page.getByPlaceholder("nginx:latest").fill("traefik/whoami:v1.10", { timeout: 30_000 });
		await page.getByRole("button", { name: "Save Docker Source" }).click({ timeout: 30_000 });
		await expect
			.poll(async () => (await applicationOf()).source_type, { timeout: 30_000 })
			.toBe("docker");

		await picker.getByRole("button", { name: "Git", exact: true }).click({ timeout: 30_000 });
		await page
			.getByPlaceholder("https://github.com/owner/repo.git")
			.fill(stack.github! + "/acme/api.git", { timeout: 30_000 });
		await page.locator('input[placeholder="main"]').first().fill("main", { timeout: 30_000 });
		await page.getByRole("button", { name: "Save Git Source" }).click({ timeout: 30_000 });
		await expect
			.poll(async () => {
				const row = await applicationOf();
				return String(row.custom_git_url ?? row.repo_url ?? "");
			}, { timeout: 30_000 })
			.toContain("acme/api");

		// The Source form pins the commit the fake holds and shallow-clones.
		const pull = await page.request.get(stack.github! + "/repos/acme/api/pulls/7", {
			headers: { Authorization: "Bearer fake-inst-1001" },
			timeout: 30_000,
		});
		expect(pull.ok(), await pull.text()).toBe(true);
		const headSha = ((await pull.json()) as { head: { sha: string } }).head.sha;

		await openTab("Source");
		await page.getByLabel("Pinned commit").fill(headSha, { timeout: 30_000 });
		const shallow = page.getByRole("checkbox", { name: "Shallow clone" });
		if (!(await shallow.isChecked())) await shallow.click({ timeout: 30_000 });
		await page.getByRole("button", { name: "Save Source" }).click({ timeout: 30_000 });
		await expect
			.poll(async () => {
				const row = await applicationOf();
				return row.git_commit_sha === headSha && row.git_shallow_clone_enabled === true;
			}, { timeout: 30_000 })
			.toBe(true);

		// Build: the Dockerfile path on the Builder form, the start command and
		// the source-commit switch on Build Options.
		await openTab("Build");
		await page.getByLabel("Dockerfile path").fill("Dockerfile", { timeout: 30_000 });
		await page.getByRole("button", { name: "Save Builder" }).click({ timeout: 30_000 });
		await expect
			.poll(async () => (await applicationOf()).dockerfile, { timeout: 30_000 })
			.toBe("Dockerfile");
		await page.getByLabel("Start command").fill("/bin/busybox httpd -f -p 80 -h /www", {
			timeout: 30_000,
		});
		const includeCommit = page.getByRole("checkbox", {
			name: "Include the source commit in the build",
		});
		if (!(await includeCommit.isChecked())) await includeCommit.click({ timeout: 30_000 });
		await page.getByRole("button", { name: "Save Build Options" }).click({ timeout: 30_000 });
		await expect
			.poll(async () => {
				const row = await applicationOf();
				return (
					String(row.start_command ?? "").includes("httpd") &&
					row.include_source_commit_in_build === true
				);
			}, { timeout: 30_000 })
			.toBe(true);

		// Hooks: the post-deploy command whose marker the deploy log must carry.
		await openTab("Hooks");
		await page.getByLabel("Post-deploy command").fill("echo e2e-forms-post-deploy-marker", {
			timeout: 30_000,
		});
		await page.getByRole("button", { name: "Save Commands" }).click({ timeout: 30_000 });
		await expect
			.poll(async () => String((await applicationOf()).post_deploy_command ?? ""), {
				timeout: 30_000,
			})
			.toContain("e2e-forms-post-deploy-marker");

		// Rollbacks: keep a snapshot of the deploy about to run.
		await openTab("Rollbacks");
		const keepSnapshots = page.getByRole("checkbox", {
			name: "Keep a rollback snapshot of every deploy",
		});
		if (!(await keepSnapshots.isChecked())) await keepSnapshots.click({ timeout: 30_000 });
		await page.getByRole("button", { name: "Save Rollback Settings" }).click({ timeout: 30_000 });
		await expect
			.poll(async () => (await applicationOf()).rollback_active, { timeout: 30_000 })
			.toBe(true);

		const domain = await page.request.post(stack.url + "/api/v1/domains", {
			data: {
				host: "e2e-forms-app.e2e.test",
				https: false,
				port: 80,
				certificate_type: "none",
				application_id: appId,
			},
			timeout: 30_000,
		});
		expect(domain.ok(), await domain.text()).toBe(true);
		const domainBody = (await domain.json().catch(() => null)) as
			| { id?: string; data?: { id: string } }
			| null;
		formsDomainId = domainBody?.id ?? domainBody?.data?.id;

		// The deploy starts from the page's Deploy button and builds the saved
		// git source at its pinned commit.
		await page.getByRole("button", { name: "Deploy", exact: true }).click({ timeout: 30_000 });
		await expect
			.poll(async () => (await deploymentsOf())[0]?.status ?? "", { timeout: 240_000 })
			.toBe("done");
		await expect
			.poll(
				async () => {
					const answer = await page.request
						.get(stack.proxy! + "/", {
							headers: { Host: "e2e-forms-app.e2e.test" },
							timeout: 15_000,
						})
						.catch(() => null);
					return answer !== null && answer.ok() && (await answer.text()).includes("oxploy-e2e first");
				},
				{ timeout: 120_000 },
			)
			.toBe(true);

		// Logs: the streamed deployment log carries the hook's marker.
		await openTab("Logs");
		await expect(page.getByText(/e2e-forms-post-deploy-marker/).first()).toBeVisible({
			timeout: 60_000,
		});

		// The snapshot the deploy kept stands on Rollbacks, and restoring it
		// runs a new deployment to done with no rebuild.
		const before = (await deploymentsOf()).length;
		await openTab("Rollbacks");
		await expect(page.getByRole("button", { name: "Restore", exact: true }).first()).toBeVisible({
			timeout: 60_000,
		});
		await page.getByRole("button", { name: "Restore", exact: true }).first().click({
			timeout: 30_000,
		});
		await expect
			.poll(
				async () => {
					const rows = await deploymentsOf();
					return rows.length > before && rows[0]?.status === "done";
				},
				{ timeout: 180_000 },
			)
			.toBe(true);

		// Terminal: the tab opens on its terminal (or says no server is assigned).
		await page.getByRole("tab", { name: "Terminal", exact: true }).click({ timeout: 30_000 });
		await expect(page.getByText(/Connected|Connecting|No server assigned/).first()).toBeVisible({
			timeout: 30_000,
		});
	} finally {
		// The domain goes with the application: left standing, a later
		// server-address change would track a record for it (dns.spec.ts
		// names a public address after this spec has run).
		if (formsDomainId) {
			await page.request
				.delete(`${stack.url}/api/v1/domains/${formsDomainId}`, { timeout: 30_000 })
				.catch(() => null);
		}
		await page.request
			.delete(`${stack.url}/api/v1/applications/${appId}`, { timeout: 30_000 })
			.catch(() => null);
	}
});
