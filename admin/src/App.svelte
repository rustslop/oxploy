<script lang="ts">
	import Router from "svelte-spa-router";
	import { QueryClient, QueryClientProvider } from "@tanstack/svelte-query";

	import Login from "./lib/pages/auth/Login.svelte";
	import Dashboard from "./lib/pages/Dashboard.svelte";

	const queryClient = new QueryClient({
		defaultOptions: {
			queries: {
				staleTime: 60_000,
				retry: 1,
			},
		},
	});

	const routes = {
		"/": Login,
		"/dashboard": Dashboard,
		"*": Login,
	};
</script>

<QueryClientProvider client={queryClient}>
	<div class="min-h-screen bg-background text-foreground">
		<Router {routes} />
	</div>
</QueryClientProvider>
