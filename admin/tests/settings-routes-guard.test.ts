import { describe, it, expect, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

// ---------------------------------------------------------------------------
// Phantom-route guard (judge r32 HIGH): the client has twice shipped calls to
// nonexistent backend routes (/settings/traefik/config). This test extracts
// every route the backend ACTUALLY registers from routers/mod.rs and asserts
// every URL the serverSettingsApi client emits is one of them.
// ---------------------------------------------------------------------------

// vitest runs with cwd = admin/, so resolve relative to process.cwd().
const MOD_RS = resolve(process.cwd(), "../core/crates/oxploy-api/src/routers/mod.rs");

function registeredRoutes(): Set<string> {
	const src = readFileSync(MOD_RS, "utf8");
	const routes = new Set<string>();
	// .route("/path", ...) — possibly inside multi-line .route( calls
	for (const match of src.matchAll(/\.route\(\s*\n?\s*"([^"]+)"/g)) {
		routes.add(match[1]);
	}
	return routes;
}

const mockFetch = vi.fn();
vi.stubGlobal("fetch", mockFetch);

const { serverSettingsApi } = await import("$lib/api/client");

function okJson(body: unknown) {
	return Promise.resolve(
		new Response(JSON.stringify(body), {
			status: 200,
			headers: { "Content-Type": "application/json" },
		}),
	);
}

/** Call every serverSettingsApi method with stubbed fetch and collect the
 * request paths (query strings stripped). */
async function clientEmittedPaths(): Promise<string[]> {
	mockFetch.mockReset();
	mockFetch.mockImplementation(() => okJson({ ok: true, config: "", env: [], files: [], ports: [], enabled: true, active: true, cron: "", buildsConcurrency: 1 }));
	const paths: string[] = [];
	const record = (p: Promise<unknown>) =>
		p.catch(() => {}).then(() => {
			for (const call of mockFetch.mock.calls) {
				const raw = call[0] as string;
				paths.push(raw.replace("/api/v1", "").split("?")[0].split("$")[0]);
			}
			mockFetch.mockClear();
		});

	await record(Promise.resolve(serverSettingsApi.get()));
	await record(Promise.resolve(serverSettingsApi.update({})));
	await record(Promise.resolve(serverSettingsApi.getTraefikConfig()));
	await record(Promise.resolve(serverSettingsApi.updateTraefikConfig("x")));
	await record(Promise.resolve(serverSettingsApi.listTraefikFiles()));
	await record(Promise.resolve(serverSettingsApi.readTraefikFile("a")));
	await record(Promise.resolve(serverSettingsApi.writeTraefikFile("a", "x")));
	await record(Promise.resolve(serverSettingsApi.getBuildsConcurrency()));
	await record(Promise.resolve(serverSettingsApi.updateBuildsConcurrency(2)));
	await record(Promise.resolve(serverSettingsApi.requestsActive()));
	await record(Promise.resolve(serverSettingsApi.toggleRequests(true)));
	await record(Promise.resolve(serverSettingsApi.getLogCleanup()));
	await record(Promise.resolve(serverSettingsApi.updateLogCleanup("0 3 * * *")));
	await record(Promise.resolve(serverSettingsApi.getTraefikEnv()));
	await record(Promise.resolve(serverSettingsApi.updateTraefikEnv({})));
	await record(Promise.resolve(serverSettingsApi.getTraefikPorts()));
	await record(Promise.resolve(serverSettingsApi.updateTraefikPorts([80, 443])));
	await record(Promise.resolve(serverSettingsApi.toggleDashboard(true)));
	await record(Promise.resolve(serverSettingsApi.cleanUnusedImages()));
	await record(Promise.resolve(serverSettingsApi.cleanUnusedVolumes()));
	await record(Promise.resolve(serverSettingsApi.cleanDockerBuilder()));
	await record(Promise.resolve(serverSettingsApi.cleanDockerPrune()));
	await record(Promise.resolve(serverSettingsApi.updateDockerCleanup(true)));
	await record(Promise.resolve(serverSettingsApi.updateWebDomain({})));
	await record(Promise.resolve(serverSettingsApi.reloadTraefik()));
	return paths;
}

describe("phantom-route guard: client /settings paths vs registered backend routes", () => {
	it("mod.rs was found and registers settings routes", () => {
		const routes = registeredRoutes();
		expect(routes.size).toBeGreaterThan(30);
		expect(routes.has("/settings/traefik-config")).toBe(true);
		// The phantom route that slipped through twice must NOT be registered.
		expect(routes.has("/settings/traefik/config")).toBe(false);
	});

	it("every serverSettingsApi URL is a route the backend registers", async () => {
		const routes = registeredRoutes();
		const paths = await clientEmittedPaths();
		expect(paths.length).toBeGreaterThanOrEqual(25);

		const phantoms = paths.filter((p) => !routes.has(p));
		if (phantoms.length > 0) {
			throw new Error(
				`Client calls unregistered backend routes (phantom routes): ${phantoms.join(", ")}. ` +
					"Check routers/mod.rs for the real path.",
			);
		}
	});

	it("specifically: static traefik config uses /settings/traefik-config", async () => {
		mockFetch.mockReset();
		mockFetch.mockImplementation(() => okJson({ config: "" }));
		await serverSettingsApi.getTraefikConfig();
		const raw = mockFetch.mock.calls[0][0] as string;
		expect(raw).toBe("/api/v1/settings/traefik-config");
		expect(raw).not.toContain("traefik/config");
	});
});
