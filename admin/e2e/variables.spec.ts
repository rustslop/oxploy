import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { open, stack } from "./stack";

// P17.S09: variables saved through the API are listed when the Environment tab is reopened,
// editing one from the page leaves the others as they were (UI-023), and pasting a .env
// replaces the set with the rows it names.
test("a saved variable survives an edit of another, and a pasted .env replaces the set", async ({
	page,
}) => {
	test.setTimeout(180_000);
	const applications = await page.request.get(`${stack.url}/api/v1/applications`);
	const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
	const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
	expect(application, "the stack's application is listed").toBeTruthy();

	for (const [key, value] of [
		["E2E_GREETING", "hello"],
		["E2E_OTHER", "keep"],
	] as const) {
		const written = await page.request.post(
			`${stack.url}/api/v1/applications/${application!.id}/env-vars`,
			{ data: { key, value } },
		);
		expect(written.ok(), await written.text()).toBe(true);
	}

	const variablesOf = async () => {
		const answer = await page.request.get(
			`${stack.url}/api/v1/applications/${application!.id}/env-vars?preview=false&order=saved`,
		);
		const body = (await answer.json()) as { variables?: { key: string; value: string }[] };
		return new Map((body.variables ?? []).map((row) => [row.key, row.value]));
	};

	await openService(page, stack.application);
	await page.getByRole("tab", { name: "Environment", exact: true }).click();
	await expect(page.getByText("E2E_GREETING", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("E2E_OTHER", { exact: true }).first()).toBeVisible();

	// Edit one variable in the page; the other keeps its value (UI-023).
	await page.getByRole("button", { name: "Edit E2E_GREETING" }).click();
	await page.getByLabel("Value", { exact: true }).fill("hello-edited");
	await page.getByRole("button", { name: "Save", exact: true }).click();
	await expect(page.getByText("hello-edited", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	let variables = await variablesOf();
	expect(variables.get("E2E_GREETING")).toBe("hello-edited");
	expect(variables.get("E2E_OTHER"), "saving one variable does not wipe another").toBe("keep");

	// Paste a .env: it stands for the whole set, so the pasted rows are the ones listed.
	await page.getByRole("button", { name: "Paste .env" }).click();
	await page.getByLabel(".env text").fill("E2E_PASTED=one\nE2E_GREETING=hello-pasted\n");
	await page.getByRole("button", { name: "Replace the variables" }).click();
	await expect(page.getByText("E2E_PASTED", { exact: true }).first()).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText("hello-pasted", { exact: true }).first()).toBeVisible();
	variables = await variablesOf();
	expect(variables.get("E2E_PASTED")).toBe("one");
	expect(variables.get("E2E_GREETING")).toBe("hello-pasted");

	// The shared variables page (P17.S09) opens on its own heading.
	await open(page, "dashboard/settings/variables");
	await expect(page.getByRole("heading", { name: "Shared Variables", exact: true })).toBeVisible({
		timeout: 30_000,
	});
});
