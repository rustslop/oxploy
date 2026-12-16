import { createHmac, generateKeyPairSync } from "node:crypto";
import { expect, test } from "@playwright/test";
import { openService } from "./service";
import { stack } from "./stack";

// P17.S03 (UI-008): a pull request on the stack's fake GitHub makes a preview
// deployment of an application whose previews are switched on from its Preview
// tab: the webhook builds PR 7's head, the preview serves through the proxy,
// and the preview's Redeploy button builds it again to running.
test("a pull request preview is created by its webhook and redeployed from the page", async ({
	page,
}) => {
	test.setTimeout(300_000);
	expect(stack.github, "the stack's fake GitHub is published").toBeTruthy();
	expect(stack.proxy, "the stack publishes its proxy").toBeTruthy();

	const { privateKey } = generateKeyPairSync("rsa", { modulusLength: 2048 });
	const pem = privateKey.export({ type: "pkcs1", format: "pem" }) as string;
	const webhookSecret = "e2e-preview-webhook-secret";

	const orgs = await page.request.get(stack.url + "/api/v1/organizations", { timeout: 30_000 });
	const orgRows = (await orgs.json()) as { data?: { id: string }[] } | { id: string }[];
	const orgId = (Array.isArray(orgRows) ? orgRows : (orgRows.data ?? []))[0]?.id;
	expect(orgId, "the stack has an organization").toBeTruthy();
	const me = await page.request.get(stack.url + "/api/v1/users/me", { timeout: 30_000 });
	const meId = ((await me.json()) as { id: string }).id;

	const provider = await page.request.post(stack.url + "/api/v1/git-providers", {
		data: { name: "E2E preview GitHub", provider_type: "github", organization_id: orgId, user_id: meId },
		timeout: 30_000,
	});
	expect(provider.ok(), await provider.text()).toBe(true);
	const providerId = ((await provider.json()) as { id: string }).id;

	const account = await page.request.post(stack.url + "/api/v1/github/" + providerId + "/account", {
		data: {
			github_app_id: 424242,
			github_installation_id: "1001",
			github_url: stack.github,
			github_private_key: pem,
			github_webhook_secret: webhookSecret,
		},
		timeout: 30_000,
	});
	expect(account.ok(), await account.text()).toBe(true);
	const githubId = ((await account.json()) as { github_id: string }).github_id;
	expect(githubId, "the App account is answered with its id").toBeTruthy();

	const projects = await page.request.get(stack.url + "/api/v1/projects", { timeout: 30_000 });
	const projectBody = (await projects.json()) as { data?: { id: string; name: string }[] };
	const project = (projectBody.data ?? []).find((row) => row.name === stack.project);
	expect(project, "the stack's project is listed").toBeTruthy();
	const envs = await page.request.get(
		stack.url + "/api/v1/projects/" + project!.id + "/environments",
		{ timeout: 30_000 },
	);
	const envRows = (await envs.json()) as { data?: { id: string }[] };
	const envId = (envRows.data ?? [])[0]?.id;
	expect(envId, "the project has an environment").toBeTruthy();

	const createdApp = await page.request.post(stack.url + "/api/v1/applications", {
		data: {
			name: "browser-preview",
			project_id: project!.id,
			environment_id: envId,
			build_type: "dockerfile",
			source_type: "github",
		},
		timeout: 30_000,
	});
	expect(createdApp.ok(), await createdApp.text()).toBe(true);
	const appBody = (await createdApp.json()) as { id?: string; data?: { id: string } };
	const appId = appBody.id ?? appBody.data?.id;
	expect(appId, "the preview application has an id").toBeTruthy();

	let previewId = "";
	try {
		const saved = await page.request.post(
			stack.url + "/api/v1/applications/" + appId + "/save-github-provider",
			{
				data: {
					owner: "acme",
					repository: "api",
					branch: "main",
					build_path: "/",
					github_id: githubId,
				},
				timeout: 30_000,
			},
		);
		expect(saved.ok(), await saved.text()).toBe(true);

		const domain = await page.request.post(stack.url + "/api/v1/domains", {
			data: {
				host: "browser-preview.e2e.test",
				https: false,
				port: 80,
				certificate_type: "none",
				application_id: appId,
			},
			timeout: 30_000,
		});
		expect(domain.ok(), await domain.text()).toBe(true);

		// Previews on, from the Preview tab of the new application's page.
		await openService(page, "browser-preview");
		await page.getByRole("tab", { name: "Preview", exact: true }).click({ timeout: 30_000 });
		const previewsSwitch = page.getByRole("checkbox", {
			name: "Deploy pull requests as previews",
		});
		if (!(await previewsSwitch.isChecked())) await previewsSwitch.click({ timeout: 30_000 });
		await page.getByRole("button", { name: "Save Preview Settings" }).click({ timeout: 30_000 });
		await expect
			.poll(
				async () => {
					const answer = await page.request.get(stack.url + "/api/v1/applications/" + appId, {
						timeout: 10_000,
					});
					const body = (await answer.json().catch(() => null)) as
						| { preview?: { enabled?: boolean } }
						| { data?: { preview?: { enabled?: boolean } } }
						| null;
					return "preview" in (body ?? {}) ? body!.preview?.enabled : body?.data?.preview?.enabled;
				},
				{ timeout: 60_000 },
			)
			.toBe(true);

		// The head the fake GitHub holds for pull request 7, as the panel reads it.
		const pull = await page.request.get(stack.github + "/repos/acme/api/pulls/7", {
			headers: { Authorization: "Bearer fake-inst-1001" },
			timeout: 30_000,
		});
		expect(pull.ok(), await pull.text()).toBe(true);
		const pullBody = (await pull.json()) as { head: { sha: string; ref: string } };

		const payload = JSON.stringify({
			action: "opened",
			number: 7,
			repository: {
				full_name: "acme/api",
				id: 111,
				html_url: stack.github + "/acme/api",
				owner: { login: "acme" },
			},
			pull_request: {
				number: 7,
				title: "Preview change",
				html_url: "http://127.0.0.1/acme/api/pull/7",
				head: {
					ref: pullBody.head.ref,
					sha: pullBody.head.sha,
					repo: { full_name: "acme/api", id: 111, fork: false },
				},
				base: { ref: "main", repo: { full_name: "acme/api", id: 111, fork: false } },
				user: { login: "dev1" },
			},
		});
		const signature = createHmac("sha256", webhookSecret).update(payload).digest("hex");
		const webhook = await page.request.post(stack.url + "/api/v1/github/webhook", {
			data: payload,
			headers: {
				"X-GitHub-Event": "pull_request",
				"X-Hub-Signature-256": "sha256=" + signature,
				"Content-Type": "application/json",
			},
			timeout: 30_000,
		});
		expect(webhook.ok(), await webhook.text()).toBe(true);

		const previewStatus = async () => {
			const answer = await page.request
				.get(stack.url + "/api/v1/preview-deployments?application_id=" + appId, {
					timeout: 10_000,
				})
				.catch(() => null);
			const body = (await answer?.json().catch(() => null)) as
					| { data?: { id: string; status?: string; pull_request_number?: string | number }[] }
					| null;
			// The API writes the number as a string.
			const row = (body?.data ?? []).find((entry) => String(entry.pull_request_number) === "7");
			if (row?.id) previewId = row.id;
			return row?.status ?? "";
		};
		await expect.poll(previewStatus, { timeout: 180_000 }).toBe("running");
		expect(previewId, "the preview row stands").toBeTruthy();

		// Through the proxy the preview answers once its route stands.
		await expect
			.poll(
				async () => {
					const answer = await page.request
						.get(stack.proxy! + "/", {
							headers: { Host: "7.browser-preview.e2e.test" },
							timeout: 15_000,
						})
						.catch(() => null);
					if (!answer || !answer.ok()) return false;
					return (await answer.text()).includes("oxploy-e2e first");
				},
				{ timeout: 120_000 },
			)
		.toBe(true);

		// The Preview tab lists the preview, and its Redeploy button builds it again.
		// Reopened: the list was read at page mount, before the webhook came in.
		await openService(page, "browser-preview");
		await page.getByRole("tab", { name: "Preview", exact: true }).click({ timeout: 30_000 });
		await expect(page.getByText(/PR #7: Preview change/)).toBeVisible({ timeout: 30_000 });
		await page.getByRole("button", { name: "Redeploy", exact: true }).click({ timeout: 30_000 });
		await expect(page.getByRole("alert")).toHaveCount(0);
		await expect
			.poll(async () => previewStatus() !== "running", { timeout: 60_000 })
			.toBe(true);
		await expect.poll(previewStatus, { timeout: 240_000 }).toBe("running");
	} finally {
		if (previewId) {
			await page.request
				.delete(stack.url + "/api/v1/preview-deployments/" + previewId, { timeout: 30_000 })
				.catch(() => null);
		}
		await page.request.delete(stack.url + "/api/v1/applications/" + appId, { timeout: 30_000 }).catch(() => null);
	}
});
