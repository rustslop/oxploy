import { defineConfig } from "@playwright/test";

export default defineConfig({
	testDir: "./e2e",
	timeout: 30000,
	expect: { timeout: 10000 },
	fullyParallel: true,
	forbidOnly: !!process.env.CI,
	retries: process.env.CI ? 2 : 0,
	workers: process.env.CI ? 1 : undefined,
	reporter: "html",
	use: {
		baseURL: "http://localhost:5178",
		trace: "on-first-retry",
		screenshot: "only-on-failure",
	},
	webServer: {
		command: "bun run dev",
		port: 5178,
		reuseExistingServer: !process.env.CI,
		timeout: 15000,
	},
	projects: [
		{ name: "chromium", use: { browserName: "chromium" } },
	],
});
