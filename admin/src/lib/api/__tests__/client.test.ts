import { describe, it, expect, vi, beforeEach } from "vitest";
import type { Schema } from "../generated";

// ---------------------------------------------------------------------------
// We must mock fetch *before* importing the module under test so that the
// module-level references (API_BASE, etc.) are resolved against our mock.
// ---------------------------------------------------------------------------
const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

// Import after the global stub is in place
const {
	ApiError,
	apiFetch,
	apiFetchRaw,
	authApi,
	usersApi,
	organizationsApi,
	projectsApi,
	applicationsApi,
	parseEnvLines,
	composeApi,
	deploymentsApi,
	serversApi,
	dockerApi,
	monitoringApi,
	notificationsApi,
	registryApi,
	sshKeysApi,
	domainsApi,
	clusterApi,
	aiApi,
	tagsApi,
	destinationsApi,
	previewDeploymentApi,
	serverSettingsApi,
	gitProvidersApi,
	gitSourceApi,
	portsApi,
	securityApi,
	mountsApi,
	volumeBackupApi,
	postgresApi,
	mysqlApi,
} = await import("../client");
const { useMutation } = await import("../use-mutation.svelte");

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------
function okJson(body: unknown, status = 200) {
	return Promise.resolve(
		new Response(JSON.stringify(body), {
			status,
			headers: { "Content-Type": "application/json" },
		}),
	);
}

function errResponse(status: number, detail: string) {
	return Promise.resolve(
		new Response(JSON.stringify({ detail }), {
			status,
			headers: { "Content-Type": "application/json" },
		}),
	);
}

function rawResponse(status: number) {
	return Promise.resolve(new Response(null, { status }));
}

beforeEach(() => {
	mockFetch.mockReset();
});

// ===========================================================================
// apiFetch
// ===========================================================================
describe("apiFetch", () => {
	it("prepends /api/v1 and sends credentials + JSON content-type", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));

		const result = await apiFetch("/test");

		expect(mockFetch).toHaveBeenCalledTimes(1);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/test");
		expect(init.credentials).toBe("include");
		expect(init.headers["Content-Type"]).toBe("application/json");
		expect(result).toEqual({ ok: true });
	});

	it("merges caller-provided options (method, body)", async () => {
		mockFetch.mockReturnValue(okJson({ created: true }));

		const body = { name: "my-app" };
		await apiFetch("/apps", {
			method: "POST",
			body: JSON.stringify(body),
		});

		const [, init] = mockFetch.mock.calls[0];
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual(body);
	});

	it("throws with detail from error response body", async () => {
		mockFetch.mockReturnValue(errResponse(409, "Name already taken"));

		await expect(apiFetch("/apps")).rejects.toThrow("Name already taken");
	});

	it("throws with statusText when response body has no detail", async () => {
		mockFetch.mockReturnValue(
			Promise.resolve(
				new Response(JSON.stringify({}), {
					status: 500,
					statusText: "Internal Server Error",
					headers: { "Content-Type": "application/json" },
				}),
			),
		);

		await expect(apiFetch("/fail")).rejects.toThrow("Internal Server Error");
	});

	it("throws with statusText when error body is not JSON", async () => {
		mockFetch.mockReturnValue(
			Promise.resolve(
				new Response("not json", {
					status: 502,
					statusText: "Bad Gateway",
				}),
			),
		);

		await expect(apiFetch("/fail")).rejects.toThrow("Bad Gateway");
	});

	it("parses the JSON response body", async () => {
		const data = { id: "1", name: "app" };
		mockFetch.mockReturnValue(okJson(data));

		const result = await apiFetch("/apps/1");
		expect(result).toEqual(data);
	});
});

// ===========================================================================
// apiFetchRaw
// ===========================================================================
describe("apiFetchRaw", () => {
	it("returns the raw Response without parsing", async () => {
		mockFetch.mockReturnValue(rawResponse(204));

		const res = await apiFetchRaw("/apps/1", { method: "DELETE" });

		expect(res).toBeInstanceOf(Response);
		expect(res.status).toBe(204);

		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/apps/1");
		expect(init.method).toBe("DELETE");
	});

	it("throws an ApiError with the problem's detail and fields on a refused answer", async () => {
		mockFetch.mockReturnValue(
			Promise.resolve(
				new Response(
					JSON.stringify({ detail: "Name already taken", errors: { name: ["taken"] } }),
					{ status: 409, headers: { "Content-Type": "application/json" } },
				),
			),
		);

		const refused = await apiFetchRaw("/apps/1", { method: "DELETE" }).catch((e: unknown) => e);
		expect(refused).toBeInstanceOf(ApiError);
		expect(refused).toMatchObject({
			message: "Name already taken",
			status: 409,
			fields: { name: ["taken"] },
		});
	});

	it("a refused delete rejects and leaves error and fields set on useMutation", async () => {
		mockFetch.mockReturnValue(
			Promise.resolve(
				new Response(
					JSON.stringify({ detail: "user is in use", errors: { id: ["in use"] } }),
					{ status: 409, headers: { "Content-Type": "application/json" } },
				),
			),
		);

		const mutation = useMutation(() => usersApi.delete("u1"));
		await mutation.mutate();

		expect(mutation.isError).toBe(true);
		expect(mutation.isSuccess).toBe(false);
		expect(mutation.error).toBe("user is in use");
		expect(mutation.fields).toEqual({ id: ["in use"] });
	});
});

// ===========================================================================
// authApi
// ===========================================================================
describe("authApi", () => {
	it("login sends POST with email and password", async () => {
		mockFetch.mockReturnValue(okJson({ mfa_required: false }));

		await authApi.login({ email: "a@b.com", password: "secret" });

		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/login");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({
			email: "a@b.com",
			password: "secret",
		});
	});

	it("register sends POST with user fields", async () => {
		mockFetch.mockReturnValue(okJson({ mfa_required: false }));

		await authApi.register({
			email: "a@b.com",
			password: "pw",
			first_name: "A",
			last_name: "B",
		});

		const [, init] = mockFetch.mock.calls[0];
		expect(JSON.parse(init.body)).toEqual({
			email: "a@b.com",
			password: "pw",
			first_name: "A",
			last_name: "B",
		});
	});

	it("logout sends POST", async () => {
		mockFetch.mockReturnValue(okJson(null));

		await authApi.logout();

		const [, init] = mockFetch.mock.calls[0];
		expect(init.method).toBe("POST");
	});

	it("enroll2FA returns secret and recovery codes", async () => {
		const resp = {
			secret: "JBSWY3DPEHPK3PXP",
			qr_svg_b64: "data:image/svg+xml;base64,...",
			recovery_codes: ["code1", "code2"],
		};
		mockFetch.mockReturnValue(okJson(resp));

		const result = await authApi.enroll2FA({ password: "pw" });
		expect(result).toEqual(resp);
	});

	// J-7: the BE accepts recovery codes at POST /auth/2fa/challenge — there
	// is NO /auth/2fa/challenge/backup route (the old phantom call hit the
	// SPA html-fallback).
	it("recovery-code challenge posts code + email to /auth/2fa/challenge", async () => {
		mockFetch.mockReturnValue(okJson({ mfa_required: false }));

		await authApi.challenge2FA({ code: "recovery-code-1", email: "a@b.com" });

		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/auth/2fa/challenge");
		expect(url).not.toContain("backup");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ code: "recovery-code-1", email: "a@b.com" });
	});
});

// ===========================================================================
// usersApi
// ===========================================================================
describe("usersApi", () => {
	const mockUser = {
		id: "u1",
		email: "user@example.com",
		is_admin: false,
		first_name: "Test",
		last_name: null,
		avatar_url: null,
		two_factor_enabled: false,
		created_at: "2025-01-01T00:00:00Z",
	};

	it("me fetches current user", async () => {
		mockFetch.mockReturnValue(okJson(mockUser));
		const user = await usersApi.me();
		expect(user.email).toBe("user@example.com");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/users/me");
	});

	it("list fetches all users", async () => {
		mockFetch.mockReturnValue(okJson([mockUser]));
		const users = await usersApi.list();
		expect(users).toHaveLength(1);
	});

	it("delete returns the raw Response on success, unread", async () => {
		mockFetch.mockReturnValue(rawResponse(204));
		const res = await usersApi.delete("u1");
		expect(res.status).toBe(204);
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/users/u1");
		expect(init.method).toBe("DELETE");
	});
});

// ===========================================================================
// organizationsApi
// ===========================================================================
describe("organizationsApi", () => {
	it("get fetches by id", async () => {
		const org = { id: "o1", name: "Org", slug: "org", logo: null, owner_id: "u1" };
		mockFetch.mockReturnValue(okJson(org));

		const result = await organizationsApi.get("o1");
		expect(result).toEqual(org);
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/organizations/o1");
	});

	it("delete returns raw response", async () => {
		mockFetch.mockReturnValue(rawResponse(204));
		const res = await organizationsApi.delete("o1");
		expect(res.status).toBe(204);
	});
});

// ===========================================================================
// projectsApi (uses internal apiFetchList)
// ===========================================================================
describe("projectsApi", () => {
	it("list without orgId fetches /projects", async () => {
		mockFetch.mockReturnValue(okJson({ data: [], page: 1, per_page: 20, total: 0, total_pages: 1 }));

		const result = await projectsApi.list();
		expect(result).toEqual([]);
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/projects");
	});

	it("list with orgId appends query param", async () => {
		mockFetch.mockReturnValue(okJson({ data: [], page: 1, per_page: 20, total: 0, total_pages: 1 }));

		await projectsApi.list("org-123");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/projects?organization_id=org-123");
	});

	it("create sends POST body", async () => {
		const project = { id: "p1", name: "New", description: null, organization_id: "o1", created_at: "", updated_at: "" };
		mockFetch.mockReturnValue(okJson(project));

		await projectsApi.create({ name: "New" });
		const [, init] = mockFetch.mock.calls[0];
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ name: "New" });
	});
});

// ===========================================================================
// applicationsApi
// ===========================================================================
describe("applicationsApi", () => {
	it("deploy sends POST to correct URL", async () => {
		const answer = { deploymentId: "dep-1", job_id: "job-1", job_ids: ["job-1"], status: "queued" };
		mockFetch.mockReturnValue(okJson(answer));

		const result = await applicationsApi.deploy("app-1");
		expect(result).toEqual(answer);
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/applications/app-1/deploy");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
	});

	it("parseEnvLines reads stored lines the way the server does", () => {
		expect(parseEnvLines('A=1\n# note\n\nB=two words\nC="quoted value"\nD=x=y\nE=\nnot a pair')).toEqual({
			A: "1",
			B: "two words",
			C: "quoted value",
			D: "x=y",
			E: "",
		});
		expect(parseEnvLines("")).toEqual({});
	});

	it("getEnvironment reads the application environment route", async () => {
		mockFetch.mockReturnValue(okJson({ env: "A=1" }));

		expect(await applicationsApi.getEnvironment("app-1")).toEqual({ env: "A=1" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/applications/app-1/environment");
	});

	it("saveEnvironment sends env_vars as nested object", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));

		await applicationsApi.saveEnvironment("app-1", { KEY: "val" });
		const [, init] = mockFetch.mock.calls[0];
		expect(JSON.parse(init.body)).toEqual({ env_vars: { KEY: "val" } });
	});
});

// ===========================================================================
// composeApi
// ===========================================================================
describe("composeApi", () => {
	it("list fetches compose list", async () => {
		const compose = { id: "c1", name: "stack", description: null, compose_status: "running", compose_source_type: "compose", environment_id: "e1", project_id: "p1", repo_url: null, branch: null, created_at: "", updated_at: "" };
		mockFetch.mockReturnValue(okJson([compose]));

		const result = await composeApi.list();
		expect(result).toHaveLength(1);
		expect(result[0].name).toBe("stack");
	});
});

// ===========================================================================
// deploymentsApi
// ===========================================================================
describe("deploymentsApi", () => {
	it("listByApp includes application_id query param", async () => {
		mockFetch.mockReturnValue(okJson([]));

		await deploymentsApi.listByApp("app-1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/deployments?application_id=app-1");
	});

	it("listByCompose includes compose_id query param", async () => {
		mockFetch.mockReturnValue(okJson([]));

		await deploymentsApi.listByCompose("c1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/deployments?compose_id=c1");
	});
});

// ===========================================================================
// serversApi
// ===========================================================================
describe("serversApi", () => {
	// J-44: BE CreateServerRequest has no app_name/docker_path — the FE must
	// not send them (serde silently dropped them before the fix).
	it("create sends only BE CreateServerRequest fields", async () => {
		const body = {
			name: "prod",
			ip_address: "10.0.0.1",
			port: 22,
			username: "root",
			organization_id: "o1",
		};
		mockFetch.mockReturnValue(okJson({ id: "s1", ...body, status: "active", server_type: "remote", created_at: "", updated_at: "" }));

		await serversApi.create(body);
		const [, init] = mockFetch.mock.calls[0];
		const sent = JSON.parse(init.body);
		expect(sent).toEqual(body);
		expect(sent).not.toHaveProperty("app_name");
		expect(sent).not.toHaveProperty("docker_path");
	});

	it("update does not send docker_path", async () => {
		mockFetch.mockReturnValue(okJson({ id: "s1", name: "n" }));

		await serversApi.update("s1", { name: "n", ssh_key_id: null });
		const [, init] = mockFetch.mock.calls[0];
		expect(JSON.parse(init.body)).toEqual({ name: "n", ssh_key_id: null });
	});
});

// ===========================================================================
// dockerApi
// ===========================================================================
describe("dockerApi", () => {
	it("containers returns container summaries", async () => {
		const containers = [{ Id: "abc", Names: ["/web"], Image: "nginx", State: "running", Status: "Up 2h", Created: 1234567890, Ports: [] }];
		mockFetch.mockReturnValue(okJson(containers));

		const result = await dockerApi.containers();
		expect(result).toHaveLength(1);
		expect(result[0].State).toBe("running");
	});

	it("volumes returns volume summaries", async () => {
		const volumes = [{ Name: "data_vol", Driver: "local", Mountpoint: "/var/lib/docker/volumes/data_vol" }];
		mockFetch.mockReturnValue(okJson(volumes));

		const result = await dockerApi.volumes();
		expect(result).toHaveLength(1);
	});
});

// ===========================================================================
// monitoringApi
// ===========================================================================
describe("monitoringApi", () => {
	it("hostStats returns stats object", async () => {
		const stats = { cpu_percent: 42, memory_percent: 68, disk_percent: 55, uptime_seconds: 86400, total_memory_mb: 16384, used_memory_mb: 11141, total_disk_gb: 500, used_disk_gb: 275 };
		mockFetch.mockReturnValue(okJson(stats));

		const result = await monitoringApi.hostStats();
		expect(result.cpu_percent).toBe(42);
	});

	// R-n6: GET /monitoring/containers has no backend route and the producer
	// is a deferred USER-DECISION — the phantom call must stay removed.
	it("exposes no containerStats call", () => {
		expect((monitoringApi as Record<string, unknown>).containerStats).toBeUndefined();
	});
});

// ===========================================================================
// settings creates — wire contract (J-5 / J-13 / J-14 / J-43 / J-26)
// ===========================================================================
describe("settings create wire contracts", () => {
	// J-5: BE CreateTagRequest requires organization_id.
	it("tagsApi.create sends organization_id", async () => {
		mockFetch.mockReturnValue(okJson({ id: "t1", name: "prod", color: null }));

		await tagsApi.create({ name: "prod", organization_id: "default" });
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/tags");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ name: "prod", organization_id: "default" });
	});

	// J-13: BE CreateAiRequest requires api_url/api_key/model + organization_id
	// and has no provider_type field.
	it("aiApi.create sends api_url + organization_id and no provider_type", async () => {
		mockFetch.mockReturnValue(okJson({ id: "a1", name: "n", api_url: "https://api.openai.com/v1", model: "gpt-4o", is_enabled: true }));

		await aiApi.create({
			name: "n",
			api_url: "https://api.openai.com/v1",
			api_key: "sk-test",
			model: "gpt-4o",
			organization_id: "default",
		});
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/ai");
		expect(init.method).toBe("POST");
		const sent = JSON.parse(init.body);
		expect(sent.api_url).toBe("https://api.openai.com/v1");
		expect(sent.organization_id).toBe("default");
		expect(sent).not.toHaveProperty("provider_type");
	});

	// J-14: BE CreateDestinationRequest requires access_key/secret_access_key/
	// bucket/region/endpoint + organization_id; no `type`, no `secret_key`.
	it("destinationsApi.create sends secret_access_key/bucket/region/organization_id", async () => {
		mockFetch.mockReturnValue(okJson({ id: "d1", name: "s3", provider: null, bucket: "b", region: "us-east-1", endpoint: "https://s3.example.com", organization_id: "default", created_at: "" }));

		await destinationsApi.create({
			name: "s3",
			access_key: "AKIA",
			secret_access_key: "secret",
			bucket: "b",
			region: "us-east-1",
			endpoint: "https://s3.example.com",
			organization_id: "default",
		});
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/destinations");
		expect(init.method).toBe("POST");
		const sent = JSON.parse(init.body);
		expect(sent).toEqual({
			name: "s3",
			access_key: "AKIA",
			secret_access_key: "secret",
			bucket: "b",
			region: "us-east-1",
			endpoint: "https://s3.example.com",
			organization_id: "default",
		});
		expect(sent).not.toHaveProperty("type");
		expect(sent).not.toHaveProperty("secret_key");
	});

	// J-43: BE CreatePreviewDeploymentRequest requires pull_request_comment_id.
	it("previewDeploymentApi.create sends pull_request_comment_id", async () => {
		mockFetch.mockReturnValue(okJson({ id: "p1", branch: "b", status: "created", created_at: "" }));

		await previewDeploymentApi.create({
			branch: "feature",
			pull_request_id: "pr-1",
			pull_request_number: "42",
			pull_request_url: "https://github.com/x/y/pull/42",
			pull_request_title: "PR",
			pull_request_comment_id: "c-1",
			application_id: "app-1",
			app_name: "x-pr-42",
		});
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/preview-deployments");
		expect(init.method).toBe("POST");
		const sent = JSON.parse(init.body);
		expect(sent.pull_request_comment_id).toBe("c-1");
	});

	// J-26 companion: compose env vars go to POST /compose/{id}/save-environment
	// (BE UpdateComposeRequest has no env_vars).
	it("composeApi.saveEnvironment posts to /compose/{id}/save-environment", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));

		await composeApi.saveEnvironment("c1", { FOO: "bar" });
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/compose/c1/save-environment");
		expect(init.method).toBe("POST");
		expect(JSON.parse(init.body)).toEqual({ env_vars: { FOO: "bar" } });
	});
});

// ===========================================================================
// app-scoped wire contracts (J-10 / J-11 / J-12 / J-15 / J-16 / J-23 / J-25)
// ===========================================================================
describe("app detail wire contracts", () => {
	// J-10: BE CreatePortRequest requires published_port/target_port.
	it("portsApi.create sends published_port/target_port, not internal/external", async () => {
		mockFetch.mockReturnValue(okJson({ id: "p1", application_id: "a1", published_port: 3000, target_port: 80, protocol: "tcp", publish_mode: "ingress" }));

		await portsApi.create({ application_id: "a1", published_port: 3000, target_port: 80, protocol: "tcp" });
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/ports");
		expect(init.method).toBe("POST");
		const sent = JSON.parse(init.body);
		expect(sent).toEqual({ application_id: "a1", published_port: 3000, target_port: 80, protocol: "tcp" });
		expect(sent).not.toHaveProperty("internal_port");
		expect(sent).not.toHaveProperty("external_port");
	});

	// J-25: the port list model uses the BE response field names.
	it("portsApi.list parses published_port/target_port rows", async () => {
		mockFetch.mockReturnValue(okJson([{ id: "p1", application_id: "a1", published_port: 3000, target_port: 80, protocol: "tcp", publish_mode: "ingress" }]));

		const rows = await portsApi.list("a1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/ports?application_id=a1");
		expect(rows[0].published_port).toBe(3000);
		expect(rows[0].target_port).toBe(80);
		expect(rows[0].publish_mode).toBe("ingress");
	});

	// J-11: BE CreateSecurityRequest requires username + password.
	it("securityApi.create sends username/password, not rule_type/value", async () => {
		mockFetch.mockReturnValue(okJson({ id: "s1", application_id: "a1", username: "admin", created_at: "2026-01-01T00:00:00Z" }));

		await securityApi.create({ application_id: "a1", username: "admin", password: "secret" });
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/security");
		expect(init.method).toBe("POST");
		const sent = JSON.parse(init.body);
		expect(sent).toEqual({ application_id: "a1", username: "admin", password: "secret" });
		expect(sent).not.toHaveProperty("rule_type");
		expect(sent).not.toHaveProperty("value");
	});

	// J-12: BE CreateMountRequest requires service_type.
	it("mountsApi.create sends service_type", async () => {
		mockFetch.mockReturnValue(okJson({ id: "m1", mount_type: "bind", host_path: "/data", volume_name: null, file_path: null, content: null, service_type: "application", mount_path: "/app/data", application_id: "a1", compose_id: null }));

		await mountsApi.create({ application_id: "a1", mount_type: "bind", service_type: "application", mount_path: "/app/data", host_path: "/data" });
		const [, init] = mockFetch.mock.calls[0];
		const sent = JSON.parse(init.body);
		expect(sent.service_type).toBe("application");
	});

	// J-15: BE CreateVolumeBackupRequest requires prefix/app_name/destination_id.
	it("volumeBackupApi.create sends prefix/app_name/destination_id", async () => {
		mockFetch.mockReturnValue(okJson({ id: "v1", name: "n", volume_name: "vol", prefix: "pre", service_type: "application", app_name: "my-app", cron_expression: "0 3 * * *", turn_off: false, enabled: null, application_id: "a1", destination_id: "d1", created_at: "" }));

		await volumeBackupApi.create({
			name: "n",
			volume_name: "vol",
			prefix: "pre",
			service_type: "application",
			app_name: "my-app",
			cron_expression: "0 3 * * *",
			destination_id: "d1",
			application_id: "a1",
		});
		const [, init] = mockFetch.mock.calls[0];
		const sent = JSON.parse(init.body);
		expect(sent.prefix).toBe("pre");
		expect(sent.app_name).toBe("my-app");
		expect(sent.destination_id).toBe("d1");
	});

	// J-16: UpdateApplicationRequest carries limits as Option<String>.
	it("applicationsApi.update sends limits as strings, never numbers", async () => {
		mockFetch.mockReturnValue(okJson({ id: "a1", cpu_limit: "0.5", memory_limit: "512" }));

		await applicationsApi.update("a1", { cpu_limit: "0.5", memory_limit: "512" });
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/applications/a1");
		expect(init.method).toBe("PATCH");
		const sent = JSON.parse(init.body);
		expect(sent.cpu_limit).toBe("0.5");
		expect(sent.memory_limit).toBe("512");
		expect(typeof sent.cpu_limit).toBe("string");
		expect(typeof sent.memory_limit).toBe("string");
	});

	// J-23: a failed exec read (non-zero exitCode) must error, never render
	// the exec output as the file body.
	it("dockerApi.fileRead throws on non-zero exitCode", async () => {
		mockFetch.mockReturnValue(okJson({ containerId: "c1", path: "/etc/missing", exitCode: 1, content: "" }));

		await expect(dockerApi.fileRead("c1", "/etc/missing")).rejects.toThrow("exit code 1");
	});

	it("dockerApi.fileRead returns content on exitCode 0", async () => {
		mockFetch.mockReturnValue(okJson({ containerId: "c1", path: "/etc/hostname", exitCode: 0, content: "abc\n" }));

		const result = await dockerApi.fileRead("c1", "/etc/hostname");
		expect(result.content).toBe("abc\n");
	});
});

// ===========================================================================
// notificationsApi
// ===========================================================================
describe("notificationsApi", () => {
	it("test sends POST to test endpoint", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));

		await notificationsApi.test("n1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/notifications/n1/test");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
	});
});

// ===========================================================================
// domainsApi (uses apiFetchList)
// ===========================================================================
describe("domainsApi", () => {
	it("listByApp passes application_id query param", async () => {
		mockFetch.mockReturnValue(okJson({ data: [], page: 1, per_page: 20, total: 0, total_pages: 1 }));

		const result = await domainsApi.listByApp("app-1");
		expect(result).toEqual([]);
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/domains?application_id=app-1");
	});
});

// ===========================================================================
// clusterApi
// ===========================================================================
describe("clusterApi", () => {
	it("join sends POST with remote_address and join_token", async () => {
		mockFetch.mockReturnValue(okJson(null));

		await clusterApi.join({ remote_address: "10.0.0.2", join_token: "SWMTKN-xxx" });
		const [, init] = mockFetch.mock.calls[0];
		expect(JSON.parse(init.body)).toEqual({
			remote_address: "10.0.0.2",
			join_token: "SWMTKN-xxx",
		});
	});

	it("leave sends POST", async () => {
		mockFetch.mockReturnValue(okJson(null));

		await clusterApi.leave();
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/cluster/leave");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
	});

	// J-28: BE route is DELETE /cluster/nodes/{node_id} (cluster::remove_node)
	// — the old /cluster/nodes/{id}/leave route never existed.
	it("removeNode sends DELETE /cluster/nodes/{id}", async () => {
		mockFetch.mockReturnValue(okJson({ status: "ok" }));

		await clusterApi.removeNode("node-7");
		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/cluster/nodes/node-7");
		expect(init.method).toBe("DELETE");
	});
});

// ===========================================================================
// gitProvidersApi (J-6)
// ===========================================================================
describe("gitProvidersApi", () => {
	it("create sends name + provider_type + organization_id + user_id (BE CreateGitProviderRequest)", async () => {
		mockFetch.mockReturnValue(okJson({
			id: "gp1", name: "my-git", provider_type: "github",
			organization_id: "default", user_id: "u1",
			shared_with_organization: false, created_at: "",
		}));

		await gitProvidersApi.create({
			name: "my-git",
			provider_type: "github",
			organization_id: "default",
			user_id: "u1",
		});

		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/git-providers");
		expect(init.method).toBe("POST");
		const body = JSON.parse(init.body);
		expect(body.provider_type).toBe("github");
		expect(body.user_id).toBe("u1");
		expect(body.name).toBe("my-git");
		expect(body.organization_id).toBe("default");
		// The old wire had `type`/`url` — neither exists on the BE struct.
		expect(body.type).toBeUndefined();
		expect(body.url).toBeUndefined();
	});

	it("listByType filters the unfiltered BE list client-side", async () => {
		mockFetch.mockReturnValue(okJson({
			data: [
				{ id: "1", name: "gh", provider_type: "github" },
				{ id: "2", name: "gl", provider_type: "gitlab" },
			],
			page: 1, per_page: 20, total: 2, total_pages: 1,
		}));

		const result = await gitProvidersApi.listByType("gitlab");
		// The BE GET /git-providers route has no `type` filter param — the
		// call must hit the bare route and filter locally.
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/git-providers");
		expect(result).toHaveLength(1);
		expect(result[0].provider_type).toBe("gitlab");
	});
});

// ===========================================================================
// gitSourceApi (J-8 / J-9)
// ===========================================================================
describe("gitSourceApi", () => {
	it("getRepositories targets GET /{type}/repositories and normalizes github items", async () => {
		mockFetch.mockReturnValue(okJson({
			repositories: [{
				full_name: "octo/app", private: true, default_branch: "main",
				description: null, clone_url: "https://github.com/octo/app.git",
				ssh_url: "git@github.com:octo/app.git",
			}],
			total: 1,
		} satisfies Schema<"GithubRepositoriesResponse">));

		const repos = await gitSourceApi.getRepositories("github");

		const [url] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/github/repositories?per_page=100");
		expect(repos).toHaveLength(1);
		expect(repos[0]).toEqual({
			name: "app",
			full_name: "octo/app",
			url: "https://github.com/octo/app.git",
			private: true,
			default_branch: "main",
		});
	});

	it("getRepositories normalizes gitlab path_with_namespace items", async () => {
		mockFetch.mockReturnValue(okJson({
			repositories: [{
				path_with_namespace: "group/proj", visibility: "private",
				default_branch: "trunk", description: null,
				http_url_to_repo: "https://gitlab.example.com/group/proj.git",
				ssh_url_to_repo: "git@gitlab.example.com:group/proj.git",
			}],
			total: 1,
		} satisfies Schema<"GitlabRepositoriesResponse">));

		const repos = await gitSourceApi.getRepositories("gitlab");

		const [url] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/gitlab/repositories?per_page=100");
		expect(repos[0].full_name).toBe("group/proj");
		expect(repos[0].url).toBe("https://gitlab.example.com/group/proj.git");
		expect(repos[0].private).toBe(true);
		expect(repos[0].default_branch).toBe("trunk");
	});

	it("getBranches targets GET /{type}/{providerId}/branches?repo=…", async () => {
		mockFetch.mockReturnValue(okJson({
			branches: [{ name: "main", commit_sha: "abc" }, { name: "dev", commit_sha: "def" }],
			total: 2, provider_id: "gp1", repo: "group/proj",
		}));

		const branches = await gitSourceApi.getBranches("gp1", "gitlab", "group/proj");

		const [url] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/gitlab/gp1/branches?repo=group%2Fproj");
		expect(branches.map((b) => b.name)).toEqual(["main", "dev"]);
	});

	it("saveGitProvider posts custom_git_* fields to save-git-provider (J-9)", async () => {
		mockFetch.mockReturnValue(okJson({ id: "app1", source_type: "Git" }));

		await gitSourceApi.saveGitProvider("app1", {
			custom_git_url: "https://github.com/octo/app.git",
			custom_git_branch: "main",
			custom_git_build_path: "/",
			enable_submodules: false,
		});

		const [url, init] = mockFetch.mock.calls[0];
		expect(url).toBe("/api/v1/applications/app1/save-git-provider");
		expect(init.method).toBe("POST");
		const body = JSON.parse(init.body);
		expect(body.custom_git_url).toBe("https://github.com/octo/app.git");
		expect(body.custom_git_branch).toBe("main");
		expect(body.custom_git_build_path).toBe("/");
		expect(body.enable_submodules).toBe(false);
		// The old phantom PUT /applications/{id}/source/git wire is gone.
		expect(body.repo_url).toBeUndefined();
	});
});

// ===========================================================================
// Database APIs (postgres, mysql, etc.)
// ===========================================================================
describe("database APIs", () => {
	it("postgresApi.list uses apiFetchList", async () => {
		mockFetch.mockReturnValue(okJson({ data: [{ id: "db1" }], page: 1, per_page: 20, total: 1, total_pages: 1 }));

		const result = await postgresApi.list();
		expect(result).toEqual([{ id: "db1" }]);
	});

	it("mysqlApi.list uses apiFetchList", async () => {
		mockFetch.mockReturnValue(okJson({ data: [], page: 1, per_page: 20, total: 0, total_pages: 1 }));

		const result = await mysqlApi.list();
		expect(result).toEqual([]);
	});

	it("postgresApi.deploy sends POST", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));

		const result = await postgresApi.deploy("db1");
		expect(result).toEqual({ ok: true });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/postgres/db1/deploy");
	});
});

// ===========================================================================
// serverSettingsApi
// ===========================================================================
describe("serverSettingsApi", () => {
	it("update sends PATCH with partial body", async () => {
		const updated = { server_ip: "1.2.3.4", host: "x.y", https: true, lets_encrypt_email: "a@b.c", enable_docker_cleanup: false, traefik_dashboard: false, instance_timezone: "UTC", allow_privileged_container_options: false, max_restart_count: 0, max_upload_size_mb: 100, rollback_retention_count: 5, remote_servers_only: false, is_registration_enabled: false, is_passkey_enabled: false, api_allowed_ips: [] };
		mockFetch.mockReturnValue(okJson(updated));

		const result = await serverSettingsApi.update({ https: true });
		expect(result.https).toBe(true);
		const [, init] = mockFetch.mock.calls[0];
		expect(init.method).toBe("PATCH");
		expect(JSON.parse(init.body)).toEqual({ https: true });
	});
});

// ===========================================================================
// apiFetchList (indirectly tested through projectsApi, but also directly)
// ===========================================================================
describe("apiFetchList behavior", () => {
	it("unwraps paginated response into data array", async () => {
		const paginated = {
			data: [{ id: "1" }, { id: "2" }],
			page: 1,
			per_page: 20,
			total: 2,
			total_pages: 1,
		};
		mockFetch.mockReturnValue(okJson(paginated));

		// Use projectsApi.list which calls apiFetchList internally
		const result = await projectsApi.list();
		expect(result).toHaveLength(2);
		expect(result[0].id).toBe("1");
	});
});
