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
	import Schedules from "./lib/pages/Schedules.svelte";
	import Swarm from "./lib/pages/Swarm.svelte";
	import WebServer from "./lib/pages/settings/WebServer.svelte";
	import Profile from "./lib/pages/settings/Profile.svelte";
	import Servers from "./lib/pages/settings/Servers.svelte";
	import Users from "./lib/pages/settings/Users.svelte";
	import SSHKeys from "./lib/pages/settings/SSHKeys.svelte";
	import AI from "./lib/pages/settings/AI.svelte";
	import Tags from "./lib/pages/settings/Tags.svelte";
	import GitProviders from "./lib/pages/settings/GitProviders.svelte";
	import Registry from "./lib/pages/settings/Registry.svelte";
	import Destinations from "./lib/pages/settings/Destinations.svelte";
	import Certificates from "./lib/pages/settings/Certificates.svelte";
	import Cluster from "./lib/pages/settings/Cluster.svelte";
	import Notifications from "./lib/pages/settings/Notifications.svelte";
	import Environment from "./lib/pages/project/Environment.svelte";
	import ApplicationDetail from "./lib/pages/project/ApplicationDetail.svelte";
	import ComposeDetail from "./lib/pages/project/ComposeDetail.svelte";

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
		"/dashboard/project/:projectId/environment/:envId/application/:serviceId": ApplicationDetail,
		"/dashboard/project/:projectId/environment/:envId/compose/:serviceId": ComposeDetail,
		"/dashboard/project/:projectId/environment/:envId": Environment,
		"/dashboard/deployments": Deployments,
		"/dashboard/docker": Docker,
		"/dashboard/monitoring": Monitoring,
		"/dashboard/schedules": Schedules,
		"/dashboard/swarm": Swarm,
		"/dashboard/settings/server": WebServer,
		"/dashboard/settings/profile": Profile,
		"/dashboard/settings/servers": Servers,
		"/dashboard/settings/users": Users,
		"/dashboard/settings/ssh-keys": SSHKeys,
		"/dashboard/settings/ai": AI,
		"/dashboard/settings/tags": Tags,
		"/dashboard/settings/git-providers": GitProviders,
		"/dashboard/settings/registry": Registry,
		"/dashboard/settings/destinations": Destinations,
		"/dashboard/settings/certificates": Certificates,
		"/dashboard/settings/cluster": Cluster,
		"/dashboard/settings/notifications": Notifications,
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
