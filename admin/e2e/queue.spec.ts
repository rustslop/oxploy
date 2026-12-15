import { expect, test } from "@playwright/test";
import { open, stack } from "./stack";

type QueueRow = {
	id: string;
	status: string;
	application_id?: string | null;
	compose_id?: string | null;
};

test("a queued deployment leaves the queue page after Clean queues, and a running one stays", async ({
	page,
}) => {
	test.setTimeout(120_000);

	// Queue several deployments of the stack's application: a worker takes
	// the first, so the rest wait. The id is the application's, read from
	// the API the page reads.
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as {
		data?: { id: string; name: string }[];
	};
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();

	for (let i = 0; i < 5; i++) {
		const deployed = await page.request.post(
			`${stack.url}/api/v1/applications/${application!.id}/deploy`,
		);
		expect(deployed.ok()).toBe(true);
	}

	const queueRows = async (): Promise<QueueRow[]> => {
		const answer = await page.request.get(
			`${stack.url}/api/v1/deployments/queue?application_id=${application!.id}`,
		);
		const body = (await answer.json()) as { data?: QueueRow[] };
		return body.data ?? [];
	};
	// Wait for one queued and one running job of the application.
	await expect
		.poll(
			async () => {
				const rows = await queueRows();
				return rows.some((row) => row.status === "queued") &&
					rows.some((row) => row.status === "running");
			},
			{ timeout: 60_000 },
		)
		.toBe(true);

	const before = await queueRows();
	const queued = before.filter((row) => row.status === "queued");
	const running = before.find((row) => row.status === "running");
	expect(queued.length, "queued deployments are listed").toBeGreaterThan(0);
	expect(running?.deployment_id, "the running row names its deployment").toBeTruthy();
	for (const row of queued) expect(row.deployment_id, "each queued row names its deployment").toBeTruthy();

	const deploymentStatus = async (id: string): Promise<string | null | undefined> => {
		const answer = await page.request.get(
			`${stack.url}/api/v1/deployments/application/${application!.id}`,
		);
		const rows = (await answer.json()) as { id: string; status?: string | null }[];
		return rows.find((row) => row.id === id)?.status;
	};

	await open(page, "dashboard/deployments/queue");
	await expect(page.getByRole("heading", { name: "Deployment queue", exact: true })).toBeVisible();
	const table = page.locator("table");
	await expect(
		table.getByRole("cell", { name: stack.application, exact: true }).first(),
	).toBeVisible();

	await page
		.getByRole("button", { name: `Clean queues for ${stack.application}` })
		.first()
		.click();

	// Clean queues reports how many it cancelled, and the page shows it. A
	// running deploy can finish during this spec, so wait on counts not on
	// one particular row still showing running.
	const note = page.getByText(/Cleaned \d+ queued deployment\(s\)/);
	await expect(note).toBeVisible();
	const cleaned = Number((await note.textContent())?.match(/Cleaned (\d+)/)?.[1] ?? "0");
	expect(cleaned, "at least one queued deployment was cancelled").toBeGreaterThan(0);

	// A queued deployment is cancelled and leaves the queue; the running one
	// is never cancelled. Compare by id and accept that a running deploy can
	// finish normally during the check.
	await expect
		.poll(
			async () => {
				const statuses = await Promise.all(
					queued.map((row) => deploymentStatus(row.deployment_id!)),
				);
				return statuses.some((status) => status === "cancelled");
			},
			{ timeout: 15_000 },
		)
		.toBe(true);
	const runningStatus = await deploymentStatus(running!.deployment_id!);
	expect(runningStatus, "clean queues leaves the running deployment alone").not.toBe("cancelled");
	await expect
		.poll(async () => !(await queueRows()).some((row) => row.status === "queued"), {
			timeout: 15_000,
		})
		.toBe(true);
	await page.getByRole("button", { name: "Refresh", exact: true }).click();
	await expect.poll(async () => table.getByText("queued", { exact: true }).count(), {
		timeout: 15_000,
	}).toBe(0);
	const stillRunning = (await queueRows()).find((row) => row.id === running!.id);
	if (stillRunning) {
		await expect(table.getByText(running!.deployment_id!, { exact: true }).first()).toBeVisible();
		await expect(table.getByText("running", { exact: true }).first()).toBeVisible();
	}
});
