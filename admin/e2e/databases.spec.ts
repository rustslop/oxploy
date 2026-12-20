import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { open } from "./stack";
import { stack } from "./stack";

test("a database's page opens with its sections", async ({ page }) => {
	await openService(page, stack.database);
	await expect(page).toHaveURL(/\/postgres\/[^/]+$/);
	await expect(page.getByText("Service Info")).toBeVisible();
	for (const section of [
		"General",
		"Environment",
		"Connection",
		"Logs",
		"Advanced",
		"Import",
		"Databases",
		"Backups",
	]) {
		await expect.soft(
			page.getByRole("main").getByRole("button", { name: section, exact: true }),
		).toBeVisible();
	}
});

// P17.S05/S18: the engine list the environment page reads covers every engine, and a
// KeyDB made from that page's create dialog opens on the one database page.
test("a KeyDB created from the environment page opens on its database page", async ({ page }) => {
	test.setTimeout(120_000);

	const engines = await page.request.get(`${stack.url}/api/v1/database-engines`);
	expect(engines.ok(), await engines.text()).toBe(true);
	const engineBody = (await engines.json()) as { slug: string; label: string }[] | { data?: { slug: string; label: string }[] };
	const slugs = (Array.isArray(engineBody) ? engineBody : (engineBody.data ?? [])).map((e) => e.slug);
	expect(slugs.length).toBeGreaterThanOrEqual(10);
	expect(slugs).toContain("keydb");

	await open(page, "dashboard/projects");
	await page.getByRole("heading", { name: stack.project, exact: true }).click();
	await expect(page).toHaveURL(/\/environment\/[^/]+$/);

	await page.getByRole("button", { name: /Create Service/ }).first().click();
	const databaseMenu = page.getByRole("menuitem", { name: /Database/ }).first();
	await databaseMenu.hover();
	await page.getByRole("menuitem", { name: /KeyDB/ }).click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: "Create KeyDB" })).toBeVisible({ timeout: 30_000 });
	await page.locator("#db-name").fill("e2e-keydb");
	await page.locator("#db-pass").fill("E2eKeydbPass1");
	await page.getByRole("button", { name: "Create Database" }).click();

	await expect(page.getByText("e2e-keydb", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await page.getByText("e2e-keydb", { exact: true }).first().click();
	await expect(page).toHaveURL(/\/keydb\/[^/]+$/);
	await expect(page.getByText("Service Info")).toBeVisible();
});


// P17.S05: this database deploys, a backup to the stack's S3 stand-in runs from its
// Backups tab, is listed with its file and a download link, and restores from the page.
test("a backup of this database runs, downloads and restores from its page", async ({ page }) => {
	test.setTimeout(400_000);
	expect(stack.s3, "the stack publishes its S3 stand-in").toBeTruthy();

	const projects = await page.request.get(`${stack.url}/api/v1/projects`, { timeout: 30_000 });
	const projectBody = (await projects.json()) as
		| { data?: { id: string; name: string; organization_id?: string }[] }
		| { id: string; name: string; organization_id?: string }[];
	const projectRows = Array.isArray(projectBody) ? projectBody : (projectBody.data ?? []);
	const project = projectRows.find((entry) => entry.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();

	const databases = await page.request.get(`${stack.url}/api/v1/postgres`, { timeout: 30_000 });
	const dbBody = (await databases.json()) as
		| { data?: { id: string; name: string }[] }
		| { id: string; name: string }[];
	const database = (Array.isArray(dbBody) ? dbBody : (dbBody.data ?? [])).find(
		(entry) => entry.name === stack.database,
	);
	expect(database, "the stack's database is listed").toBeTruthy();

	const deployed = await page.request.post(`${stack.url}/api/v1/postgres/${database!.id}/deploy`, {
		timeout: 30_000,
	});
	expect(deployed.ok(), await deployed.text()).toBe(true);

	const statusOf = async () => {
		const answer = await page.request
			.get(`${stack.url}/api/v1/postgres/${database!.id}`, { timeout: 10_000 })
			.catch(() => null);
		const body = (await answer?.json().catch(() => null)) as
			| { application_status?: string; data?: { application_status?: string } }
			| null;
		return body?.application_status ?? body?.data?.application_status ?? "";
	};
	await expect.poll(statusOf, { timeout: 180_000 }).toBe("done");

	const bucket = await page.request.put(`${stack.s3}/e2e-backup`, { timeout: 30_000 });
	expect([200, 201, 204, 409]).toContain(bucket.status());

	const destination = await page.request.post(`${stack.url}/api/v1/destinations`, {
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
	const destinationBody = (await destination.json().catch(() => null)) as
		| { id?: string }
		| { data?: { id: string } }
		| null;
	const destinationId =
		"id" in (destinationBody ?? {}) ? destinationBody!.id : destinationBody?.data?.id;
	expect(destination.ok(), await destination.text()).toBe(true);
	expect(destinationId, "the destination is made").toBeTruthy();
	const tested = await page.request.post(
		`${stack.url}/api/v1/destinations/${destinationId}/test`,
		{ data: {}, timeout: 30_000 },
	);
	expect(tested.ok(), await tested.text()).toBe(true);

	// A second destination, in a second bucket of the same stand-in, as the replica.
	const replicaBucket = await page.request.put(stack.s3 + "/e2e-backup-replica", { timeout: 30_000 });
	expect([200, 201, 204, 409]).toContain(replicaBucket.status());
	const replica = await page.request.post(stack.url + "/api/v1/destinations", {
		data: {
			name: "e2e-s3-replica",
			access_key: "any",
			secret_access_key: "any",
			bucket: "e2e-backup-replica",
			region: "us-east-1",
			endpoint: stack.s3,
			organization_id: project!.organization_id ?? "",
		},
		timeout: 30_000,
	});
	const replicaBody = (await replica.json().catch(() => null)) as
		| { id?: string }
		| { data?: { id: string } }
		| null;
	const replicaId =
		"id" in (replicaBody ?? {}) ? replicaBody!.id : replicaBody?.data?.id;
	expect(replica.ok(), await replica.text()).toBe(true);
	expect(replicaId, "the replica destination is made").toBeTruthy();

	// One backup per app_name is unique in the schema: clear any an earlier spec
	// (compose.spec.ts) made for this database before making this spec's own.
	const existing = await page.request.get(`${stack.url}/api/v1/backups?app_name=browser-db`, {
		timeout: 30_000,
	});
	const existingBody = (await existing.json().catch(() => null)) as
		| { data?: { id: string }[] }
		| { id: string }[]
		| null;
	for (const row of Array.isArray(existingBody) ? existingBody : (existingBody?.data ?? [])) {
		await page.request.delete(`${stack.url}/api/v1/backups/${row.id}`, { timeout: 30_000 });
	}
	let backup = await page.request.post(`${stack.url}/api/v1/backups`, {
		data: {
			service_type: "postgres",
			service_id: database!.id,
			database: "app",
			schedule: "0 3 * * *",
			retention: 3,
			destination_id: destinationId,
			replica_destination_id: replicaId,
		},
		timeout: 30_000,
	});
	if (!backup.ok()) {
		// One retry: the create runs in a transaction beside the scheduler registration.
		await page.waitForTimeout(2_000);
		backup = await page.request.post(`${stack.url}/api/v1/backups`, {
			data: {
				service_type: "postgres",
				service_id: database!.id,
				database: "app",
				schedule: "0 3 * * *",
				retention: 3,
				destination_id: destinationId,
				replica_destination_id: replicaId,
			},
			timeout: 30_000,
		});
	}
	const backupBody = (await backup.json().catch(() => null)) as
		| { id?: string }
		| { data?: { id: string } }
		| null;
	const backupId = "id" in (backupBody ?? {}) ? backupBody!.id : backupBody?.data?.id;
	expect(backup.ok(), await backup.text()).toBe(true);
	expect(backupId, "the backup is made").toBeTruthy();

	await openService(page, stack.database);
	await page.getByRole("button", { name: "Backups", exact: true }).click();
	await expect(page.getByText("0 3 * * *", { exact: true }).first()).toBeVisible({ timeout: 30_000 });

	await page.getByRole("button", { name: "Run now" }).click({ timeout: 30_000 });

	let fileKey = "";
	await expect
		.poll(
			async () => {
				const answer = await page.request
					.get(`${stack.url}/api/v1/backups/${backupId}/files`, { timeout: 10_000 })
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as
					| { total?: number; files?: { key?: string; s3_key?: string }[] }
					| { data?: { total?: number; files?: { key?: string; s3_key?: string }[] } }
					| null;
				const files = body && "files" in body ? body.files : body?.data?.files;
				const total = body && "total" in body ? body.total : body?.data?.total;
				fileKey = files?.[0]?.path ?? files?.[0]?.key ?? files?.[0]?.s3_key ?? "";
				return total && total >= 1 ? total : files?.length ?? 0;
			},
			{ timeout: 180_000 },
		)
		.toBeGreaterThan(0);
	expect(fileKey, "the backup file is named").toBeTruthy();

	// The run also copies the dump to the replica destination.
	await expect
		.poll(
			async () => {
				const answer = await page.request
					.get(stack.url + "/api/v1/backups/" + backupId! + "/executions", { timeout: 10_000 })
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as
					| { replica_uploaded?: boolean | null }[]
					| { data?: { replica_uploaded?: boolean | null }[] }
					| null;
				const rows = Array.isArray(body) ? body : (body?.data ?? []);
				return rows.some((row) => row.replica_uploaded === true);
			},
			{ timeout: 180_000 },
		)
		.toBe(true);

	const downloadAnswer = await page.request.get(
		`${stack.url}/api/v1/backups/${backupId}/download-url?s3_key=${encodeURIComponent(fileKey)}`,
		{ timeout: 30_000 },
	);
	expect(downloadAnswer.ok(), await downloadAnswer.text()).toBe(true);
	const downloadBody = (await downloadAnswer.json()) as { url?: string; data?: { url?: string } };
	const downloadUrl = downloadBody.url ?? downloadBody.data?.url;
	expect(downloadUrl, "the download link is answered").toBeTruthy();
	const downloaded = await page.request.get(downloadUrl!, { timeout: 30_000 });
	expect(downloaded.ok(), "the backup file downloads").toBe(true);

	await page.getByRole("button", { name: "History", exact: true }).first().click();
	await expect(page.getByRole("button", { name: /Download/ }).first()).toBeVisible({ timeout: 60_000 });
	await expect(page.getByText("Copied", { exact: true }).first()).toBeVisible({ timeout: 60_000 });

	await page.getByRole("button", { name: "Restore", exact: true }).first().click();
	await expect(page.getByRole("heading", { name: /Restore/ }).first()).toBeVisible({ timeout: 30_000 });
	await page
		.getByRole("dialog")
		.getByRole("button", { name: "Restore", exact: true })
		.click({ timeout: 30_000 });
	await expect(page.getByRole("heading", { name: /Restore/ }).first()).toBeHidden({ timeout: 60_000 });
	await expect(page.getByRole("heading", { name: "Log", exact: true })).toBeVisible({ timeout: 60_000 });
	await expect.poll(statusOf, { timeout: 180_000 }).toBe("done");
});

// P17.S05/S07 (UI-010): against the running database, the Advanced tab saves a
// custom config and the TLS switch, the Databases tab makes a logical database
// and a user and grants the user on it, the Import tab imports a dump whose
// statements pg_stat_statements then lists as the top queries, and the typed
// confirms drop both again.
test("a running database takes a config, TLS, logical databases, users, an import and query statistics", async ({
	page,
}) => {
	test.setTimeout(600_000);
	expect(stack.s3, "the stack publishes its S3 stand-in").toBeTruthy();

	const databases = await page.request.get(`${stack.url}/api/v1/postgres`, { timeout: 30_000 });
	const dbBody = (await databases.json()) as {
		data?: { id: string; name: string; app_name?: string }[];
	};
	const database = (dbBody.data ?? []).find((entry) => entry.name === stack.database);
	expect(database, "the stack's database is listed").toBeTruthy();
	const dbId = database!.id;

	type DeploymentRow = {
		id: string;
		title?: string;
		status?: string | null;
		error_message?: string | null;
		created_at?: string;
	};
	const deploymentsOf = async (): Promise<DeploymentRow[]> => {
		const answer = await page.request
			.get(`${stack.url}/api/v1/deployments?per_page=200`, { timeout: 15_000 })
			.catch(() => null);
		const body = (await answer?.json().catch(() => null)) as
			| { data?: DeploymentRow[] }
			| DeploymentRow[]
			| null;
		const rows = Array.isArray(body) ? body : (body?.data ?? []);
		const title = `postgres-deploy-${database.app_name ?? database.name}`;
		return rows.filter((row) => row.title === title);
	};
	const newestDeployment = async () =>
		(await deploymentsOf()).reduce<DeploymentRow | null>(
			(best, row) => (!best || (row.created_at ?? "") > (best.created_at ?? "") ? row : best),
			null,
		);
	// Wait on the NEW deployment, never on the previous one's stale status:
	// record the newest row, click, then follow the row that replaces it to
	// done, naming its error when it ends any other way.
	const deployAndWait = async (click: () => Promise<void>) => {
		const before = await newestDeployment();
		await click();
		const deadline = Date.now() + 300_000;
		let last = "no new deployment read yet";
		while (Date.now() < deadline) {
			const newest = await newestDeployment();
			if (newest && newest.id !== before?.id) {
				const answer = await page.request
					.get(`${stack.url}/api/v1/deployments/${newest.id}`, { timeout: 15_000 })
					.catch(() => null);
				const body = (await answer?.json().catch(() => null)) as
					| (DeploymentRow & { data?: DeploymentRow })
					| null;
				const row = body?.data ?? body;
				last = `${row?.status ?? "?"}: ${row?.error_message ?? ""}`;
				if (row?.status === "done") return;
				if (row?.status === "error" || row?.status === "cancelled") break;
			}
			await page.waitForTimeout(3_000);
		}
		expect(false, `the new postgres deployment finished done; last read: ${last}`).toBe(true);
	};

	await deployAndWait(async () => {
		const deployed = await page.request.post(`${stack.url}/api/v1/postgres/${dbId}/deploy`, {
			timeout: 30_000,
		});
		expect(deployed.ok(), await deployed.text()).toBe(true);
	});

	await openService(page, stack.database);
	await page.getByRole("button", { name: "Advanced", exact: true }).click({ timeout: 30_000 });
	// The preload library makes the server keep what its statements cost, and
	// the TLS switch makes it speak TLS with the certificate the server's CA
	// issues; both take effect on this redeploy.
	await page
		.getByLabel("Custom config")
		.fill("shared_preload_libraries = 'pg_stat_statements'", { timeout: 30_000 });
	const tlsSwitch = page.getByRole("checkbox", { name: "Speak TLS" });
	if (!(await tlsSwitch.isChecked())) await tlsSwitch.click({ timeout: 30_000 });
	await page.getByLabel("What a client is told to ask of the connection").selectOption("require", {
		timeout: 30_000,
	});
	await page.getByRole("button", { name: "Save", exact: true }).click({ timeout: 30_000 });
	await expect
		.poll(
			async () => {
				const answer = await page.request.get(`${stack.url}/api/v1/postgres/${dbId}`, {
					timeout: 10_000,
				});
				const body = (await answer.json().catch(() => null)) as
					| { config?: string; enable_ssl?: boolean; ssl_mode?: string }
					| { data?: { config?: string; enable_ssl?: boolean; ssl_mode?: string } }
					| null;
				const row = "data" in (body ?? {}) ? body!.data : body;
				return (
					(row?.config ?? "").includes("pg_stat_statements") &&
					row?.enable_ssl === true &&
					row?.ssl_mode === "require"
				);
			},
			{ timeout: 60_000 },
		)
		.toBe(true);
	await deployAndWait(async () => {
		await page.getByRole("button", { name: "Deploy", exact: true }).click({ timeout: 30_000 });
	});

	// A full reload: the connection query is read once at page mount and
	// the SPA cache serves it stale across in-app navigation, so only a
	// reload sees the saved TLS settings. The TLS line and the connection
	// strings stand on the General tab it lands on.
	await page.reload();
	await expect(page.getByText(/TLS: require\./)).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText(/sslmode=require/).first()).toBeVisible({ timeout: 30_000 });
	await page.getByRole("button", { name: "Advanced", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByLabel("Custom config")).toHaveValue(/pg_stat_statements/, {
		timeout: 30_000,
	});

	// A logical database and a user of it, made from the Databases tab.
	await page.getByRole("button", { name: "Databases", exact: true }).click({ timeout: 30_000 });
	await page.getByLabel("Database name").fill("e2e_shop", { timeout: 30_000 });
	await page.getByRole("button", { name: "Create", exact: true }).first().click({ timeout: 30_000 });
	await expect(page.getByRole("cell", { name: "e2e_shop", exact: true })).toBeVisible({
		timeout: 60_000,
	});
	await page.getByLabel("Username", { exact: true }).fill("e2e_reader", { timeout: 30_000 });
	await page.getByLabel("Password", { exact: true }).fill("E2eReaderPass1", { timeout: 30_000 });
	await page
		.getByLabel("Database it may reach", { exact: true })
		.selectOption("e2e_shop", { timeout: 30_000 });
	await page.getByRole("button", { name: "Create", exact: true }).nth(1).click({ timeout: 30_000 });
	await expect(page.getByRole("cell", { name: "e2e_reader", exact: true })).toBeVisible({
		timeout: 60_000,
	});
	// The grant dialog lets the user make tables in the database too: the
	// Grant button of the user's own row opens it.
	await page
		.locator("tr", { hasText: "e2e_reader" })
		.getByRole("button", { name: "Grant", exact: true })
		.click({ timeout: 30_000 });
	await page.getByRole("dialog").getByLabel("Database", { exact: true }).selectOption("e2e_shop", {
		timeout: 30_000,
	});
	await page
		.getByRole("dialog")
		.getByLabel("What it may do there", { exact: true })
		.selectOption("ddl", { timeout: 30_000 });
	await page.getByRole("dialog").getByRole("button", { name: "Grant", exact: true }).click({
		timeout: 30_000,
	});
	await expect(page.getByRole("dialog")).toBeHidden({ timeout: 30_000 });

	// A dump imported from the page: its statements load the extension, make a
	// table and query it, which pg_stat_statements then lists.
	// The tab strip only: the wrapper also holds the sections, whose
	// logical-database rows carry Import buttons of their own.
	await page
		.locator(".tabs-wrapper > div.border-b")
		.getByRole("button", { name: "Import", exact: true })
		.click({ timeout: 30_000 });
	const dump = [
		"CREATE EXTENSION IF NOT EXISTS pg_stat_statements;",
		"CREATE TABLE e2e_items (id integer);",
		"INSERT INTO e2e_items SELECT generate_series(1, 5);",
		"SELECT count(*) FROM e2e_items;",
	].join("\n");
	await page.locator("#db-import-file").setInputFiles({
		name: "e2e-dump.sql",
		mimeType: "application/sql",
		buffer: Buffer.from(dump, "utf-8"),
	});
	await page.getByRole("checkbox", { name: "Replace what the database holds" }).check({
		timeout: 30_000,
	});
	await page
		.locator(".tabs-wrapper")
		.getByRole("button", { name: "Import", exact: true })
		.last()
		.click({ timeout: 30_000 });
	await expect(page.getByText("Import queued. Its log:")).toBeVisible({ timeout: 60_000 });
	// The import is a queued job on the stack's shared queue, behind the
	// deploys of the specs around it: wait for its own completion line
	// first, and only then for the statements it made to stand in
	// pg_stat_statements, which is what keeps the statistics read honest.
	await expect(page.getByText(/Import completed/).first()).toBeVisible({ timeout: 240_000 });
	// Polled by hand so a failure names what the statistics read actually
	// answered (enabled, and the queries it listed), not just that the
	// import's statements never stood in it.
	let lastStats = "no read yet";
	let statsSeen = false;
	const statsDeadline = Date.now() + 180_000;
	while (Date.now() < statsDeadline && !statsSeen) {
		const answer = await page.request
			.get(`${stack.url}/api/v1/postgres/${dbId}/query-stats?order=calls&limit=200`, {
				timeout: 10_000,
			})
			.catch(() => null);
		const body = (await answer?.json().catch(() => null)) as
			| { enabled?: boolean; items?: { query?: string }[] }
			| null;
		lastStats = JSON.stringify(body)?.slice(0, 600) ?? "no body";
		statsSeen =
			body?.enabled === true &&
			(body?.items ?? []).some((item) => (item.query ?? "").includes("e2e_items"));
		if (!statsSeen) await page.waitForTimeout(5_000);
	}
	expect(statsSeen, `query-stats after the import: ${lastStats}`).toBe(true);
	await page.getByRole("button", { name: "Databases", exact: true }).click({ timeout: 30_000 });
	await page.locator("#db-query-order").selectOption("calls", { timeout: 30_000 });
	// The import's statements ran once each, under the default top-20 cut.
	await page.locator("#db-query-limit").fill("200", { timeout: 30_000 });
	await page.getByRole("button", { name: "Refresh", exact: true }).click({ timeout: 30_000 });
	await expect(page.getByText(/e2e_items/).first()).toBeVisible({ timeout: 60_000 });
	const stats = await page.request.get(`${stack.url}/api/v1/postgres/${dbId}/query-stats`, {
		timeout: 30_000,
	});
	const statsBody = (await stats.json().catch(() => null)) as
		| { enabled?: boolean; items?: { query?: string }[] }
		| null;
	expect(statsBody?.enabled).toBe(true);
	expect(statsBody?.items?.length).toBeGreaterThan(0);

	// Both are dropped again, behind their typed confirms: each Drop button
	// is the one in its own row.
	await page
		.locator("tr", { hasText: "e2e_reader" })
		.getByRole("button", { name: "Drop", exact: true })
		.click({ timeout: 30_000 });
	await page.getByPlaceholder("Type the name to confirm").fill("e2e_reader", { timeout: 30_000 });
	await page.getByRole("button", { name: "Drop", exact: true }).last().click({ timeout: 30_000 });
	await expect(page.getByRole("dialog")).toBeHidden({ timeout: 60_000 });
	await expect(page.getByRole("cell", { name: "e2e_reader", exact: true })).toBeHidden({
		timeout: 60_000,
	});
	await page
		.locator("tr", { hasText: "e2e_shop" })
		.getByRole("button", { name: "Drop", exact: true })
		.click({ timeout: 30_000 });
	await page.getByPlaceholder("Type the name to confirm").fill("e2e_shop", { timeout: 30_000 });
	await page.getByRole("button", { name: "Drop", exact: true }).last().click({ timeout: 30_000 });
	await expect(page.getByRole("dialog")).toBeHidden({ timeout: 60_000 });
	await expect(page.getByRole("cell", { name: "e2e_shop", exact: true })).toBeHidden({
		timeout: 60_000,
	});
});
