// Present so svelte-check 4.5+ finds the Svelte configuration without
// parsing vite.config.ts. svelte-check used to detect the plugin in
// vite.config.ts; newer language-tools prefer a svelte.config.js and error
// with "No Svelte configuration found in vite config" without one. The
// options here are empty on purpose: vite-plugin-svelte reads this file too,
// and the real build options live in vite.config.ts.
export default {
	vitePlugin: {},
};
