import { describe, it, expect, vi, beforeEach } from "vitest";

// Round-30 batch-A coverage for the newly wired namespaces
// (schedules run/update, networks, ai models/test, registry test/edit,
// ssh generate, tags bulk-assign, certificates upload, db logs/update/rebuild,
// app monitoring).
const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

const {
	schedulesApi,
	networksApi,
	aiApi,
	registryApi,
	sshKeysApi,
	tagsApi,
	certificatesApi,
	postgresApi,
	applicationsApi,
} = await import("../client");

function okJson(body: unknown) {
	return Promise.resolve(
		new Response(JSON.stringify(body), {
			status: 200,
			headers: { "Content-Type": "application/json" },
		}),
	);
}

beforeEach(() => {
	mockFetch.mockReset();
});

describe("schedulesApi (round 30)", () => {
	it("create carries service_id linkage", async () => {
		mockFetch.mockReturnValue(okJson({ id: "s1", name: "n", description: null, cron_expression: "* * * * *", schedule_type: "application", service_id: "app_1", command: null, enabled: true, created_at: "now" }));
		await schedulesApi.create({ name: "n", cron_expression: "* * * * *", schedule_type: "application", service_id: "app_1" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/schedules");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({
			name: "n", cron_expression: "* * * * *", schedule_type: "application", service_id: "app_1",
		});
	});

	it("run POSTs /schedules/{id}/run", async () => {
		mockFetch.mockReturnValue(okJson({ deploymentId: "d1", logPath: "/tmp/x" }));
		const result = await schedulesApi.run("s1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/schedules/s1/run");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
		expect(result.deploymentId).toBe("d1");
	});

	it("update PATCHes enabled toggle", async () => {
		mockFetch.mockReturnValue(okJson({ id: "s1" }));
		await schedulesApi.update("s1", { enabled: false });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/schedules/s1");
		expect(mockFetch.mock.calls[0][1].method).toBe("PATCH");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ enabled: false });
	});
});

describe("networksApi", () => {
	it("create POSTs driver/internal/attachable", async () => {
		mockFetch.mockReturnValue(okJson({ network_id: "n1", docker_id: null, name: "x", driver: "overlay", internal: false, attachable: true, organization_id: "default", server_id: null, created_at: "now" }));
		await networksApi.create({ name: "x", driver: "overlay", attachable: true, organization_id: "default" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/networks");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({
			name: "x", driver: "overlay", attachable: true, organization_id: "default",
		});
	});

	it("sync + resync POST their endpoints", async () => {
		mockFetch.mockImplementation(() => okJson({ ok: true }));
		await networksApi.sync();
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/networks/sync");
		await networksApi.resync();
		expect(mockFetch.mock.calls[1][0]).toBe("/api/v1/networks/resync");
	});

	it("inspect GETs and remove DELETEs", async () => {
		mockFetch.mockReturnValue(okJson({ Name: "x" }));
		await networksApi.inspect("n1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/networks/n1");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(Promise.resolve(new Response(null, { status: 200 })));
		await networksApi.remove("n1");
		expect(mockFetch.mock.calls[0][1].method).toBe("DELETE");
	});
});

describe("aiApi / registryApi / sshKeysApi (task 19)", () => {
	it("models + testConnection query by ai_id", async () => {
		mockFetch.mockReturnValue(okJson({ models: ["gpt-4o"] }));
		await aiApi.models("a1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/ai/models?ai_id=a1");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await aiApi.testConnection("a1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/ai/test-connection?ai_id=a1");
	});

	it("registry test + update hit their routes", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await registryApi.testConnection("r1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/registry/r1/test-connection");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ id: "r1" }));
		await registryApi.update("r1", { registry_name: "new" });
		expect(mockFetch.mock.calls[0][1].method).toBe("PATCH");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ registry_name: "new" });
	});

	it("sshKeysApi.generate POSTs to /ssh-keys/generate", async () => {
		mockFetch.mockReturnValue(okJson({ id: "k1", name: "gen", description: null, public_key: "ssh-ed25519 AAA", created_at: "now" }));
		await sshKeysApi.generate({ name: "gen" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/ssh-keys/generate");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
	});
});

describe("tagsApi / certificatesApi (task 19)", () => {
	it("bulkAssign POSTs project_ids", async () => {
		mockFetch.mockReturnValue(okJson({ assigned: ["p1"], failed: [] }));
		const result = await tagsApi.bulkAssign("t1", ["p1", "p2"]);
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/tags/t1/bulk-assign");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ project_ids: ["p1", "p2"] });
		expect(result.assigned).toEqual(["p1"]);
	});

	it("certificate upload sends snake_case private_key (J-51 rename)", async () => {
		mockFetch.mockReturnValue(okJson({ id: "c1", name: "x", certificate_type: "custom", expires_at: null, created_at: "now" }));
		await certificatesApi.upload({
			name: "x", certificate_chain: "-----BEGIN CERTIFICATE-----",
			private_key: "-----BEGIN PRIVATE KEY-----", organization_id: "default",
		});
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/certificates");
		const body = JSON.parse(mockFetch.mock.calls[0][1].body);
		expect(body.private_key).toBe("-----BEGIN PRIVATE KEY-----");
		expect(body).not.toHaveProperty("privateKey");
		expect(body.certificate_chain).toContain("BEGIN CERTIFICATE");
	});
});

describe("database api additions (task 13)", () => {
	it("logs passes tail/since/search query params (joined-string contract)", async () => {
		mockFetch.mockReturnValue(okJson({ logs: "line1\nline2\n" }));
		const result = await postgresApi.logs("db1", { tail: 100, since: 1700000000, search: "error" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/postgres/db1/logs?tail=100&since=1700000000&search=error");
		// Real shape: one joined string; the page splits after fetch.
		expect(result.logs).toBe("line1\nline2\n");
		expect(result.logs.split("\n").filter((l) => l.length > 0)).toEqual(["line1", "line2"]);
	});

	it("update POSTs advanced settings + rebuild", async () => {
		mockFetch.mockReturnValue(okJson({ id: "db1" }));
		await postgresApi.update("db1", { docker_image: "postgres:17", args: ["-c", "x"], memory_limit: "1g" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/postgres/db1/update");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({
			docker_image: "postgres:17", args: ["-c", "x"], memory_limit: "1g",
		});

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await postgresApi.rebuild("db1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/postgres/db1/rebuild");
	});
});

describe("applicationsApi.monitoring (task 13)", () => {
	it("GETs /applications/{id}/monitoring", async () => {
		mockFetch.mockReturnValue(okJson([
			{ timestamp: "now", cpu_percent: 3.5, memory_bytes: 1, memory_limit_bytes: 2, network_rx_bytes: 3, network_tx_bytes: 4 },
		]));
		const samples = await applicationsApi.monitoring("a1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/applications/a1/monitoring");
		expect(samples[0].cpu_percent).toBe(3.5);
	});
});
