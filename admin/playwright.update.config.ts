import { defineConfig } from "@playwright/test";

// P17.S10 (UI-020): the Updates page driven against a real panel container
// from scripts/p16-update-proof.sh. No webServer: the panel is the container
// that script started and will replace while this test follows the update.
export default defineConfig({
	testDir: "./e2e-update",
	timeout: 300_000,
	expect: { timeout: 30_000 },
	fullyParallel: false,
	forbidOnly: !!process.env.CI,
	retries: 0,
	workers: 1,
	reporter: [["list"]],
	use: {
		trace: "retain-on-failure",
		screenshot: "only-on-failure",
	},
});
