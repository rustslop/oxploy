import { createServer } from "node:http";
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

// P17.S09 (UI-019): a variable shared by the team from the Shared Variables page is
// taken up by the stack application: the page lists the application under the shared
// table as taking a variable from there, marked for a redeploy.
test("a shared team variable is taken up by the stack application", async ({ page }) => {
	test.setTimeout(240_000);

	const orgs = await page.request.get(stack.url + "/api/v1/organizations");
	const orgList = (await orgs.json()) as { data?: { id: string }[] } | { id: string }[];
	const orgId = (Array.isArray(orgList) ? orgList : (orgList.data ?? []))[0]?.id;
	expect(orgId, "the stack has an organization").toBeTruthy();

	await open(page, "dashboard/settings/variables");
	await expect(page.getByRole("heading", { name: "Shared Variables", exact: true })).toBeVisible({
		timeout: 30_000,
	});
	await page.getByLabel("Team or server").selectOption("organizations:" + orgId!);

	await page.getByRole("button", { name: "Add a variable" }).click({ timeout: 30_000 });
	const addForm = page.locator("form", { hasText: "Add a variable" });
	await addForm.getByLabel("Name", { exact: true }).fill("E2E_SHARED");
	await addForm.getByLabel("Value", { exact: true }).fill("from-team");
	await addForm.getByRole("button", { name: "Add", exact: true }).click();

	await expect(page.getByText("E2E_SHARED", { exact: true }).first()).toBeVisible({
		timeout: 30_000,
	});
	await expect(
		page.getByRole("heading", { name: "Applications that take a variable from here" }),
	).toBeVisible({ timeout: 30_000 });
	await expect(page.getByText(stack.application, { exact: true }).first()).toBeVisible();
	await expect(page.getByText("· marked for a redeploy", { exact: true }).first()).toBeVisible();

	const rows = await page.request.get(stack.url + "/api/v1/organizations/" + orgId! + "/env-vars");
	expect(rows.ok(), await rows.text()).toBe(true);
	const body = (await rows.json()) as {
		variables?: { key: string; value: string }[];
	};
	expect(
		(body.variables ?? []).some((row) => row.key === "E2E_SHARED" && row.value === "from-team"),
		"the shared scope holds the variable",
	).toBe(true);
});

// P17.S09 (UI-019): a secret manager made on the Secrets page (a stand-in for Vault
// answers on this machine) tests connected, links to the stack application from its
// Environment tab, lists its secret names, and imports a reference variable for each.
test("a secret manager is made, linked and imported into the stack application", async ({
	page,
}) => {
	test.setTimeout(300_000);

	const vault = createServer((req, res) => {
		const url = new URL(req.url ?? "/", "http://127.0.0.1");
		const json = (value: unknown) => {
			res.writeHead(200, { "content-type": "application/json" });
			res.end(JSON.stringify(value));
		};
		if (url.pathname === "/v1/auth/token/lookup-self") {
			json({ data: { id: "e2e-token", policies: ["default"] } });
			return;
		}
		if (url.pathname === "/v1/secret/metadata") {
			json({ data: { keys: ["e2eapp/"] } });
			return;
		}
		if (url.pathname === "/v1/secret/metadata/e2eapp") {
			json({ data: { keys: ["db"] } });
			return;
		}
		if (url.pathname === "/v1/secret/data/e2eapp/db") {
			json({ data: { data: { password: "e2e-secret-value", user: "e2e" } } });
			return;
		}
		res.writeHead(404).end();
	});
	await new Promise<void>((resolve) => vault.listen(0, "127.0.0.1", resolve));
	const vaultUrl = "http://127.0.0.1:" + (vault.address() as { port: number }).port;

	try {
		// Made on the Secrets page, against the stand-in.
		await open(page, "dashboard/settings/secrets");
		await expect(
			page.getByRole("heading", { name: "Secrets Providers", exact: true }),
		).toBeVisible({ timeout: 30_000 });
		await page.getByRole("button", { name: "Add Provider" }).first().click();
		const dialog = page.getByRole("dialog");
		await expect(dialog.getByRole("heading", { name: "Add Vault Provider" })).toBeVisible();
		await dialog.locator("#vault-name").fill("E2E Vault");
		await dialog.locator("#vault-type").selectOption("hashicorp");
		await dialog.getByLabel("Credential key").first().fill("url");
		await dialog.locator('input[type="password"]').nth(0).fill(vaultUrl);
		await dialog.getByLabel("Credential key").nth(1).fill("token");
		await dialog.locator('input[type="password"]').nth(1).fill("e2e-token");
		await dialog.getByRole("button", { name: "Add Provider" }).click();
		await expect(page.getByText("E2E Vault", { exact: true }).first()).toBeVisible({
			timeout: 30_000,
		});

		await page.getByRole("button", { name: "Test connection for E2E Vault" }).click({
			timeout: 30_000,
		});
		await expect(page.getByText("Connected", { exact: true })).toBeVisible({ timeout: 30_000 });

		// Linked from the application's Environment tab, where its names are listed
		// and imported as reference variables.
		const applications = await page.request.get(stack.url + "/api/v1/applications");
		const listed = (await applications.json()) as { data?: { id: string; name: string }[] };
		const application = (listed.data ?? []).find((entry) => entry.name === stack.application);
		expect(application, "the stack's application is listed").toBeTruthy();

		await openService(page, stack.application);
		await page.getByRole("tab", { name: "Environment", exact: true }).click({ timeout: 30_000 });
		await page
			.getByLabel("Secret manager")
			.selectOption({ label: "E2E Vault (hashicorp)" }, { timeout: 30_000 });
		await page.getByRole("button", { name: "Link", exact: true }).click();
		await expect(page.getByText(/Linked to E2E Vault/)).toBeVisible({ timeout: 30_000 });

		await page.getByRole("button", { name: "Secret names" }).click();
		await expect(page.getByText(/e2eapp\/db:password/)).toBeVisible({ timeout: 30_000 });

		await page.getByRole("button", { name: "Import a reference for each secret" }).click();
		await expect(page.getByText(/Imported:.*password/)).toBeVisible({ timeout: 30_000 });

		const variables = await page.request.get(
			stack.url + "/api/v1/applications/" + application!.id + "/env-vars?preview=false&order=saved",
		);
		const varBody = (await variables.json()) as {
			variables?: { key: string; value: string }[];
		};
		const importedRow = (varBody.variables ?? []).find((row) => row.key === "password");
		expect(importedRow, "the import saved a password variable").toBeTruthy();
		expect(importedRow!.value).toContain("e2eapp/db:password");
		expect(importedRow!.value).toContain("vault.");

		// Unlinked again, and the provider forgotten through the API.
		await page.getByRole("button", { name: "Unlink" }).click();
		await expect(page.getByText("No secret manager is linked.")).toBeVisible({
			timeout: 30_000,
		});
		const providers = await page.request.get(stack.url + "/api/v1/vault-providers");
		const providerRows = (await providers.json()) as
			| { data?: { id: string; name?: string }[] }
			| { id: string; name?: string }[];
		const provider = (Array.isArray(providerRows) ? providerRows : (providerRows.data ?? [])).find(
			(row) => row.name === "E2E Vault",
		);
		expect(provider, "the provider is listed").toBeTruthy();
		const removed = await page.request.delete(
			stack.url + "/api/v1/vault-providers/" + provider!.id,
		);
		expect(removed.ok(), await removed.text()).toBe(true);
	} finally {
		vault.close();
	}
});

