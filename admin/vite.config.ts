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
		// No `manualChunks`: the route pages lazy-load through dynamic import()
		// in App.svelte, and Rollup's own chunking keeps what they share where
		// it is needed. A split by package made four vendor chunks that import
		// each other in a cycle, and the first page died on "Cannot access 'Es'
		// before initialization" and stayed blank (found by P01.S05).
	},
	server: {
		port: 5173,
		proxy: {
			"/api": "http://localhost:3000",
			"/ws": { target: "ws://localhost:3000", ws: true },
		},
	},
});
