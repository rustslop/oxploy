<script lang="ts">
	import { router } from "svelte-spa-router";
	import Router from "svelte-spa-router";
	import { QueryClient, QueryClientProvider } from "@tanstack/svelte-query";

	import DashboardLayout from "./lib/layouts/DashboardLayout.svelte";

	import SearchCommand from "./lib/components/SearchCommand.svelte";

	import Login from "./lib/pages/auth/Login.svelte";
	import Register from "./lib/pages/auth/Register.svelte";
	import ForgotPassword from "./lib/pages/auth/ForgotPassword.svelte";
	import ResetPassword from "./lib/pages/auth/ResetPassword.svelte";
	import Dashboard from "./lib/pages/Dashboard.svelte";
	import Overview from "./lib/pages/Overview.svelte";
	import Projects from "./lib/pages/Projects.svelte";
	import Deployments from "./lib/pages/Deployments.svelte";
	import Docker from "./lib/pages/Docker.svelte";
	import Monitoring from "./lib/pages/Monitoring.svelte";
	import Schedules from "./lib/pages/Schedules.svelte";
	import Swarm from "./lib/pages/Swarm.svelte";
	import AccessLogs from "./lib/pages/AccessLogs.svelte";
	import Requests from "./lib/pages/Requests.svelte";
	import Traefik from "./lib/pages/Traefik.svelte";
	import AcceptInvitation from "./lib/pages/AcceptInvitation.svelte";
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
	import TwoFactor from "./lib/pages/settings/TwoFactor.svelte";
	import AuditLogs from "./lib/pages/settings/AuditLogs.svelte";
	import Sessions from "./lib/pages/settings/Sessions.svelte";
	import ApiKeys from "./lib/pages/settings/ApiKeys.svelte";
	import DeploymentsSettings from "./lib/pages/settings/Deployments.svelte";
	import Dns from "./lib/pages/settings/Dns.svelte";
	import Secrets from "./lib/pages/settings/Secrets.svelte";
	import Networks from "./lib/pages/settings/Networks.svelte";
	import Redirects from "./lib/pages/settings/Redirects.svelte";
	import Environment from "./lib/pages/project/Environment.svelte";
	import ApplicationDetail from "./lib/pages/project/ApplicationDetail.svelte";
	import ComposeDetail from "./lib/pages/project/ComposeDetail.svelte";
	import DatabaseDetail from "./lib/pages/project/DatabaseDetail.svelte";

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
		"/forgot-password": ForgotPassword,
		"/reset-password": ResetPassword,
		"/dashboard": Dashboard,
		"/dashboard/overview": Overview,
		"/dashboard/projects": Projects,
		"/dashboard/project/:projectId/environment/:envId/application/:serviceId": ApplicationDetail,
		"/dashboard/project/:projectId/environment/:envId/compose/:serviceId": ComposeDetail,
		"/dashboard/project/:projectId/environment/:envId/postgres/:serviceId": DatabaseDetail,
		"/dashboard/project/:projectId/environment/:envId/mysql/:serviceId": DatabaseDetail,
		"/dashboard/project/:projectId/environment/:envId/mariadb/:serviceId": DatabaseDetail,
		"/dashboard/project/:projectId/environment/:envId/mongo/:serviceId": DatabaseDetail,
		"/dashboard/project/:projectId/environment/:envId/redis/:serviceId": DatabaseDetail,
		"/dashboard/project/:projectId/environment/:envId/libsql/:serviceId": DatabaseDetail,
		"/dashboard/project/:projectId/environment/:envId": Environment,
		"/dashboard/deployments": Deployments,
		"/dashboard/docker": Docker,
		"/dashboard/monitoring": Monitoring,
		"/dashboard/schedules": Schedules,
		"/dashboard/swarm": Swarm,
		"/dashboard/access-logs": AccessLogs,
		"/dashboard/requests": Requests,
		"/dashboard/traefik": Traefik,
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
		"/dashboard/settings/2fa": TwoFactor,
		"/dashboard/settings/audit-logs": AuditLogs,
		"/dashboard/settings/sessions": Sessions,
		"/dashboard/settings/api-keys": ApiKeys,
		"/dashboard/settings/deployments": DeploymentsSettings,
		"/dashboard/settings/dns": Dns,
		"/dashboard/settings/secrets": Secrets,
		"/dashboard/settings/networks": Networks,
		"/dashboard/settings/redirects": Redirects,
		"/accept-invitation": AcceptInvitation,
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
	<SearchCommand />
</QueryClientProvider>
