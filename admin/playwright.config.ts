import { defineConfig } from "@playwright/test";
import { SESSION } from "./e2e/session";

// The E2E stack (P01.S05) prints this line once its clean environment is up.
// Playwright keeps what the named groups match in the environment, upper-cased:
// `url` is OXPLOY_E2E_URL from then on, which e2e/stack.ts hands to the specs.
const STACK_READY =
	/OXPLOY_E2E: stack ready url=(?<oxploy_e2e_url>\S+) email=(?<oxploy_e2e_email>\S+) password=(?<oxploy_e2e_password>\S+) project=(?<oxploy_e2e_project>\S+) application=(?<oxploy_e2e_application>\S+) compose=(?<oxploy_e2e_compose>\S+) database=(?<oxploy_e2e_database>\S+) data_dir=(?<oxploy_e2e_data_dir>\S+)(?: proxy=(?<oxploy_e2e_proxy>\S+))?(?: proxy_secure=(?<oxploy_e2e_proxy_secure>\S+))?(?: s3=(?<oxploy_e2e_s3>\S+))?(?: telegram=(?<oxploy_e2e_telegram>\S+))?(?: github=(?<oxploy_e2e_github>\S+))?(?: dns=(?<oxploy_e2e_dns>\S+))?(?: oidc=(?<oxploy_e2e_oidc>\S+))?/;

export default defineConfig({
	testDir: "./e2e",
	// P01.S05: the specs run in under ten minutes since P17.S11-S27's interactions
	// (deploys included) joined the page-group smokes. The P17 verification batch
	// (2026-12-15) added deploys, a build run and proxy switches on top, and the
	// P17.S07/S20/S22 browser proofs (cloud provisioning, Caddy, controls) joined
	// after them; CI caps its step at twenty minutes, the same ceiling this names.
	globalTimeout: 20 * 60_000,
	timeout: 30_000,
	expect: { timeout: 10_000 },
	fullyParallel: true,
	forbidOnly: !!process.env.CI,
	// A flaky test is a bug (docs/engineering.md): it fails here instead of passing on a re-run.
	retries: 0,
	workers: process.env.CI ? 1 : undefined,
	reporter: [
		["list"],
		["html", { open: "never" }],
	],
	use: {
		trace: "retain-on-failure",
		screenshot: "only-on-failure",
	},
	projects: [
		{ name: "setup", testMatch: /setup\.ts/ },
		{
			name: "chromium",
			use: { browserName: "chromium", storageState: SESSION },
			dependencies: ["setup"],
			testIgnore: /setup\.ts/,
		},
	],
	webServer: {
		// Builds what is missing, then holds the stack until this run lets go
		// of it, which removes it.
		command: "just e2e --stack",
		cwd: "..",
		name: "e2e stack",
		timeout: 600_000, // raised from 240s (P17 verification): stack creation on the TCG testbed VM exceeds 240s; assertions unchanged
		stdout: "pipe",
		wait: { stdout: STACK_READY },
		gracefulShutdown: { signal: "SIGTERM", timeout: 2 * 60_000 },
	},
});
