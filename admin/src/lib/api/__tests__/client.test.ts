import { describe, it, expect, vi, beforeEach } from "vitest";

// ---------------------------------------------------------------------------
// We must mock fetch *before* importing the module under test so that the
// module-level references (API_BASE, etc.) are resolved against our mock.
// ---------------------------------------------------------------------------
const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

// Import after the global stub is in place
const {
	apiFetch,
	apiFetchRaw,
	authApi,
	usersApi,
	organizationsApi,
	projectsApi,
	applicationsApi,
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
	serverSettingsApi,
	postgresApi,
	mysqlApi,
} = await import("../client");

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

	it("does not throw on non-2xx responses", async () => {
		mockFetch.mockReturnValue(rawResponse(404));

		const res = await apiFetchRaw("/missing");
		expect(res.status).toBe(404);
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

	it("delete uses apiFetchRaw (does not parse body)", async () => {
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
		mockFetch.mockReturnValue(okJson({ ok: true }));

		const result = await applicationsApi.deploy("app-1");
		expect(result).toEqual({ ok: true });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/applications/app-1/deploy");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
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
	it("create sends full server body", async () => {
		const body = {
			name: "prod",
			ip_address: "10.0.0.1",
			port: 22,
			username: "root",
			app_name: "prod-server",
			organization_id: "o1",
		};
		mockFetch.mockReturnValue(okJson({ id: "s1", ...body, description: null, server_status: "active", server_type: "remote", created_at: "" }));

		await serversApi.create(body);
		const [, init] = mockFetch.mock.calls[0];
		expect(JSON.parse(init.body)).toEqual(body);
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
		const updated = { server_ip: "1.2.3.4", host: "x.y", https: true, lets_encrypt_email: "a@b.c", enable_docker_cleanup: false, traefik_dashboard: false };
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
