import { afterEach, describe, it, expect, vi } from "vitest";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import config from "../playwright.config";

// ---------------------------------------------------------------------------
// The seam between the E2E stack and the browser suite (P01.S05). The runner
// prints one line when its clean environment is up, the regex in
// playwright.config.ts reads that line, and e2e/stack.ts hands the values to
// the specs. The runner's own test fixes that line in
// core/crates/oxploy-e2e/src/stack.rs; this file keeps the TypeScript side to it.
// ---------------------------------------------------------------------------

/** The regex the config waits for on the stack's stdout. */
function readyLine(): RegExp {
	const ready = [config.webServer].flat()[0]?.wait?.stdout;
	if (!ready) {
		throw new Error("playwright.config.ts starts no E2E stack that announces itself on stdout");
	}
	return ready;
}

/** The ready line as the runner's test fixes it, read from the Rust source. */
function lineFromTheRunner(): string {
	const rust = readFileSync(
		resolve(process.cwd(), "../core/crates/oxploy-e2e/src/stack.rs"),
		"utf8",
	);
	const literal = rust.split('const LINE: &str = "')[1]?.split('";')[0];
	if (literal === undefined) {
		throw new Error("stack.rs no longer has a `const LINE` that fixes its ready line");
	}
	// A backslash at the end of a line continues a Rust string, leaving the next line's indentation out.
	return literal.replace(/\\\n\s*/g, "");
}

const FIELDS = {
	oxploy_e2e_url: "http://127.0.0.1:3000",
	oxploy_e2e_email: "admin@example.com",
	// No stack's password: the runner makes one up for each run and prints it in this line alone.
	oxploy_e2e_password: "made-up-for-this-line",
	oxploy_e2e_project: "browser",
	oxploy_e2e_application: "browser-app",
	oxploy_e2e_compose: "browser-compose",
	oxploy_e2e_database: "browser-db",
	oxploy_e2e_data_dir: "/tmp/oxploy-e2e-data",
	oxploy_e2e_proxy: "http://127.0.0.1:8080",
	oxploy_e2e_proxy_secure: "https://127.0.0.1:8443",
	oxploy_e2e_s3: "http://127.0.0.1:8333",
	oxploy_e2e_telegram: "http://127.0.0.1:8443",
	oxploy_e2e_github: "http://127.0.0.1:9001",
	oxploy_e2e_dns: "http://127.0.0.1:9002",
	oxploy_e2e_oidc: "http://172.17.0.1:9003",
};

/** Shaped like the password of a real run, which the runner makes up as 64 hex characters (`Env::new` in env.rs). */
const MADE_UP = "3f9a0c1d7e2b4059".repeat(4);

describe("the E2E stack's ready line (admin suite vs oxploy-e2e --stack)", () => {
	afterEach(() => {
		vi.unstubAllEnvs();
	});

	it("is read field by field, and whole, by the config's regex", () => {
		const line = lineFromTheRunner();
		const groups = readyLine().exec(line)?.groups;
		expect(groups).toEqual(FIELDS);
		// Every field of the line is one of them: nothing is left for a spec to miss later.
		const fields = line.match(/\S+=\S+/g) ?? [];
		expect(fields).toHaveLength(Object.keys(FIELDS).length);
		// Playwright matches against everything the stack printed, before and after.
		expect(readyLine().test(`run 01jw: oxploy ./oxploy\n${line}\nPASS   the SPA's entry script is served\n`)).toBe(true);
	});

	it("reads whole the password a run made up, which is what a real line carries", () => {
		const line = lineFromTheRunner().replace(`password=${FIELDS.oxploy_e2e_password}`, `password=${MADE_UP}`);
		expect(readyLine().exec(line)?.groups?.oxploy_e2e_password).toBe(MADE_UP);
	});

	it("reaches the specs from the environment Playwright keeps the groups in", async () => {
		// Playwright upper-cases each group's name for the environment. The password is never the
		// fixture's, since each run makes up its own: the specs have the environment alone to learn it from.
		const kept = { ...FIELDS, oxploy_e2e_password: MADE_UP };
		for (const [group, value] of Object.entries(kept)) {
			vi.stubEnv(group.toUpperCase(), value);
		}
		vi.resetModules();
		const { stack } = await import("../e2e/stack");
		expect(stack).toEqual({
			url: "http://127.0.0.1:3000",
			email: "admin@example.com",
			password: MADE_UP,
			project: "browser",
			application: "browser-app",
			compose: "browser-compose",
			database: "browser-db",
			dataDir: "/tmp/oxploy-e2e-data",
			proxy: "http://127.0.0.1:8080",
			proxySecure: "https://127.0.0.1:8443",
			s3: "http://127.0.0.1:8333",
			telegram: "http://127.0.0.1:8443",
			github: "http://127.0.0.1:9001",
			dns: "http://127.0.0.1:9002",
			oidc: "http://172.17.0.1:9003",
		});
	});

	it("is refused, with how to get a stack, when a spec is run without one", async () => {
		for (const group of Object.keys(FIELDS)) {
			vi.stubEnv(group.toUpperCase(), "");
		}
		vi.resetModules();
		await expect(import("../e2e/stack")).rejects.toThrow(/bunx playwright test/);
	});
});
