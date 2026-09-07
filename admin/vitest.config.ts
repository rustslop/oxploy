/// <reference types="vitest/config" />
import { defineConfig } from "vitest/config";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { resolve } from "path";

export default defineConfig({
	plugins: [svelte()],
	resolve: {
		alias: {
			$lib: resolve(__dirname, "src/lib"),
		},
		// Resolve the BROWSER svelte build so client mount/lifecycle APIs are
		// available to the page render tests (round 29).
		conditions: ["browser"],
	},
	test: {
		globals: true,
		environment: "jsdom",
		// tests/ holds node-env guard tests that svelte-check must not type-check
		// (no DOM lib); excluded from tsconfig but run by vitest.
		include: ["src/**/*.test.{ts,js}", "tests/**/*.test.{ts,js}"],
		environmentMatchGlobs: [["tests/**", "node"]],
	},
});
