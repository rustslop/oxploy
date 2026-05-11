<script lang="ts">
	import { router } from "svelte-spa-router";
	import Router from "svelte-spa-router";
	import { QueryClient, QueryClientProvider } from "@tanstack/svelte-query";

	import DashboardLayout from "./lib/layouts/DashboardLayout.svelte";

	import Login from "./lib/pages/auth/Login.svelte";
	import Register from "./lib/pages/auth/Register.svelte";
	import Dashboard from "./lib/pages/Dashboard.svelte";
	import Projects from "./lib/pages/Projects.svelte";
	import Deployments from "./lib/pages/Deployments.svelte";
	import Docker from "./lib/pages/Docker.svelte";
	import Monitoring from "./lib/pages/Monitoring.svelte";
	import Profile from "./lib/pages/settings/Profile.svelte";
	import Servers from "./lib/pages/settings/Servers.svelte";
	import Users from "./lib/pages/settings/Users.svelte";
	import SSHKeys from "./lib/pages/settings/SSHKeys.svelte";
	import GitProviders from "./lib/pages/settings/GitProviders.svelte";
	import Registry from "./lib/pages/settings/Registry.svelte";
	import Notifications from "./lib/pages/settings/Notifications.svelte";
	import Certificates from "./lib/pages/settings/Certificates.svelte";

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
		"/register": Register,
		"/dashboard": Dashboard,
		"/dashboard/projects": Projects,
		"/dashboard/deployments": Deployments,
		"/dashboard/docker": Docker,
		"/dashboard/monitoring": Monitoring,
		"/dashboard/settings/profile": Profile,
		"/dashboard/settings/servers": Servers,
		"/dashboard/settings/users": Users,
		"/dashboard/settings/ssh-keys": SSHKeys,
		"/dashboard/settings/git-providers": GitProviders,
		"/dashboard/settings/registry": Registry,
		"/dashboard/settings/notifications": Notifications,
		"/dashboard/settings/certificates": Certificates,
		"*": Login,
	};

	const isDashboard = $derived(router.location.startsWith("/dashboard"));
</script>

<QueryClientProvider client={queryClient}>
	<div class="min-h-screen bg-background text-foreground">
		{#if isDashboard}
			<DashboardLayout>
				<Router {routes} />
			</DashboardLayout>
		{:else}
			<Router {routes} />
		{/if}
	</div>
</QueryClientProvider>
