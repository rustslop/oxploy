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

	// Queue two deployments of the stack's application: a worker takes the
	// first, so the second waits. The id is the application's, read from the
	// API the page reads.
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as {
		data?: { id: string; name: string }[];
	};
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();

	for (let i = 0; i < 2; i++) {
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

	await open(page, "dashboard/deployments/queue");
	await expect(page.getByRole("heading", { name: "Deployment queue", exact: true })).toBeVisible();
	await expect(
		page.locator("table").getByRole("cell", { name: stack.application, exact: true }).first(),
	).toBeVisible();

	await page
		.getByRole("button", { name: `Clean queues for ${stack.application}` })
		.first()
		.click();

	// Clean queues reports how many it cancelled, and the page shows it.
	await expect(page.getByText(/Cleaned \d+ queued deployment\(s\)/)).toBeVisible();

	// The queued job is cancelled and leaves the table; the running one stays.
	await expect
		.poll(
			async () => {
				const rows = await queueRows();
				return (
					!rows.some((row) => row.status === "queued") &&
					rows.some((row) => row.status === "running")
				);
			},
			{ timeout: 15_000 },
		)
		.toBe(true);
	const table = page.locator("table");
	await expect(table.getByText("running", { exact: true }).first()).toBeVisible();
});
