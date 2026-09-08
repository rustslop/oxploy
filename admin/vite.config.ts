import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";
import { resolve } from "path";

export default defineConfig({
	plugins: [svelte(), tailwindcss()],
	resolve: {
		alias: {
			$lib: resolve(__dirname, "src/lib"),
		},
	},
	build: {
		outDir: "dist",
		emptyOutDir: true,
		assetsDir: "assets",
		sourcemap: false,
		rollupOptions: {
			output: {
				// Vendor code-splitting (defer V-bundle-split): route pages
				// already lazy-load via dynamic import() in App.svelte; this
				// splits the heavy vendor libs out of the entry chunk so the
				// first paint only pulls the runtime + current route.
				manualChunks(id) {
					if (!id.includes("/node_modules/")) return undefined;
					if (id.includes("/node_modules/svelte/") || id.includes("/node_modules/@svelte/")) {
						return "vendor-svelte";
					}
					if (
						id.includes("/node_modules/@tanstack/") ||
						id.includes("/node_modules/svelte-spa-router/")
					) {
						return "vendor-query";
					}
					if (
						id.includes("/node_modules/lucide-svelte/") ||
						id.includes("/node_modules/@lucide/") ||
						id.includes("/node_modules/tailwindcss/") ||
						id.includes("/node_modules/@tailwindcss/") ||
						id.includes("/node_modules/clsx/") ||
						id.includes("/node_modules/tailwind-merge/") ||
						id.includes("/node_modules/class-variance-authority/")
					) {
						return "vendor-ui";
					}
					return "vendor-misc";
				},
			},
		},
	},
	server: {
		port: 5173,
		proxy: {
			"/api": "http://localhost:3000",
			"/ws": { target: "ws://localhost:3000", ws: true },
		},
	},
});
