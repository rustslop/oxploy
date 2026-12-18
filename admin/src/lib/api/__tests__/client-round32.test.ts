import { describe, it, expect, vi, beforeEach } from "vitest";

// Round-32 batch-C coverage: onboarding, project duplicate, enforce-SSO,
// invitations, redirects, webserver backup/restore, settings extensions,
// nginx quickstart + the r31 fileRead `content` regression guard.
const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

const {
	onboardingApi,
	projectsApi,
	ssoApi,
	organizationsApi,
	redirectsApi,
	backupApi,
	serverSettingsApi,
	applicationsApi,
	dockerApi,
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

describe("onboarding (task 6)", () => {
	it("status GETs and complete POSTs the onboarding routes", async () => {
		mockFetch.mockReturnValue(okJson({ completed: false, completed_at: null }));
		const status = await onboardingApi.status();
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/projects/onboarding/status");
		expect(status.completed).toBe(false);

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await onboardingApi.complete();
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/projects/onboarding/complete");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
	});

	it("nginxQuickstart POSTs environment_id body", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await applicationsApi.nginxQuickstart("env_1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/applications/nginx-quickstart");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({
			environment_id: "env_1",
			server_id: undefined,
		});
	});
});

describe("projects duplicate (task 10)", () => {
	it("duplicate POSTs the new name", async () => {
		mockFetch.mockReturnValue(okJson({ id: "p2", name: "copy", description: null, organization_id: "o", created_at: "n", updated_at: "n" }));
		await projectsApi.duplicate("p1", "copy");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/projects/p1/duplicate");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ name: "copy" });
	});
});

describe("sso + invitations (task 18)", () => {
	it("enforce-SSO GETs and PUTs enabled", async () => {
		mockFetch.mockReturnValue(okJson({ enabled: true }));
		await ssoApi.getEnforceSso();
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/sso/enforce");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await ssoApi.setEnforceSso(false);
		expect(mockFetch.mock.calls[0][1].method).toBe("PUT");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ enabled: false });
	});

	it("inviteMember POSTs email+role and returns snake_case invite_url", async () => {
		// Real shape (organization.rs:318): {"invitation": {...}, "invite_url": ...}
		mockFetch.mockReturnValue(
			okJson({ invitation: { id: "i1", email: "a@b.c" }, invite_url: "https://x/accept-invitation" }),
		);
		const result = await organizationsApi.inviteMember("org1", { email: "a@b.c", role: "member" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/organizations/org1/invitations");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ email: "a@b.c", role: "member" });
		expect(result.invitation.id).toBe("i1");
		expect(result.invite_url).toContain("accept-invitation");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(Promise.resolve(new Response(null, { status: 200 })));
		await organizationsApi.revokeInvitation("org1", "i1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/organizations/org1/invitations/i1");
		expect(mockFetch.mock.calls[0][1].method).toBe("DELETE");
	});
});

describe("redirectsApi (task 11)", () => {
	it("create carries regex/replacement/permanent/application_id", async () => {
		mockFetch.mockReturnValue(okJson({ id: "r1", regex: "^a", replacement: "b", permanent: true, unique_config_key: null, created_at: "n", application_id: "app1" }));
		await redirectsApi.create({ regex: "^a", replacement: "b", permanent: true, application_id: "app1" });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/redirects");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({
			regex: "^a", replacement: "b", permanent: true, application_id: "app1",
		});
	});

	it("generateConfig POSTs per-redirect config regeneration", async () => {
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await redirectsApi.generateConfig("r1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/redirects/r1/generate-config");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
	});
});

describe("webserver backup/restore (task 9)", () => {
	it("webserver backups round-trip as service_type database + plain-string database_type WebServer (backend-gaps r34 contract)", async () => {
		// Post-cbd2b69 database_type is a PLAIN string (no embedded quotes);
		// the WebServer page filter `b.database_type === "WebServer"` matches.
		mockFetch.mockReturnValue(
			okJson({
				data: [
					{
						id: "b1", app_name: "oxploy", service_type: "database",
						destination_id: "d1", schedule: "0 3 * * *", enabled: true,
						database: "", prefix: "", keep_latest_count: 5,
						database_type: "WebServer",
					},
					{
						id: "b2", app_name: "pg", service_type: "database",
						destination_id: "d1", schedule: null, enabled: true,
						database: "db", prefix: "", keep_latest_count: null,
						database_type: "Postgres",
					},
				],
				page: 1, per_page: 20, total: 2, total_pages: 1,
			}),
		);
		const backups = await backupApi.list();
		const webserver = backups.filter((b) => b.database_type === "WebServer");
		expect(webserver).toHaveLength(1);
		expect(webserver[0].id).toBe("b1");
		expect(webserver[0].database_type).not.toContain('"');
	});

	it("manual + restore POST the webserver-specific routes", async () => {
		mockFetch.mockReturnValue(
			okJson({ ok: true, message: "queued", job_id: "j1", deployment_id: "d1" }),
		);
		await backupApi.manualWebserver("b1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/backups/b1/manual/webserver");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await backupApi.restoreWebserver("b1");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/backups/b1/restore/webserver");
		expect(mockFetch.mock.calls[0][1].method).toBe("POST");
	});
});

describe("settings extensions (tasks 7/16/17)", () => {
	it("requests toggle + log cleanup POST their bodies", async () => {
		// Real shape (settings.rs:805): {"enabled": bool}
		mockFetch.mockReturnValue(okJson({ enabled: true }));
		await serverSettingsApi.requestsActive();
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/settings/requests/active");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await serverSettingsApi.toggleRequests(false);
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ enabled: false });

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ active: true, cron: "0 3 * * *" }));
		await serverSettingsApi.updateLogCleanup("0 4 * * *");
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/settings/log-cleanup");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ cron_expression: "0 4 * * *" });
	});

	it("traefik env + ports + web-domain hit their routes", async () => {
		mockFetch.mockReturnValue(okJson({ env: ["A=1"] }));
		await serverSettingsApi.getTraefikEnv();
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/settings/traefik-env");

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ok: true }));
		await serverSettingsApi.updateTraefikEnv({ A: "1" });
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ env: { A: "1" } });

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ ports: [80, 443] }));
		await serverSettingsApi.updateTraefikPorts([80, 443]);
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/settings/traefik-ports");
		expect(JSON.parse(mockFetch.mock.calls[0][1].body)).toEqual({ ports: [80, 443] });

		mockFetch.mockReset();
		mockFetch.mockReturnValue(okJson({ server_ip: null, host: "x.y", https: true, lets_encrypt_email: "a@b.c", enable_docker_cleanup: false, traefik_dashboard: null, instance_timezone: "UTC", allow_privileged_container_options: false, max_restart_count: 0, max_upload_size_mb: 100, rollback_retention_count: 5, remote_servers_only: false, is_registration_enabled: false, is_passkey_enabled: false, api_allowed_ips: [] }));
		await serverSettingsApi.updateWebDomain({ host: "x.y", https: true });
		expect(mockFetch.mock.calls[0][0]).toBe("/api/v1/settings");
		expect(mockFetch.mock.calls[0][1].method).toBe("PATCH");
	});
});

describe("docker fileRead regression guard (judge r31)", () => {
	it("fileRead response is typed with content, never stdout", async () => {
		mockFetch.mockReturnValue(okJson({ containerId: "c1", path: "/f", exitCode: 0, content: "body" }));
		const read = await dockerApi.fileRead("c1", "/f");
		expect(read.content).toBe("body");
		expect("stdout" in read).toBe(false);
	});
});
