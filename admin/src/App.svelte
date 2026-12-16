<script lang="ts">
	import { router } from "svelte-spa-router";
	import Router from "svelte-spa-router";
	import { wrap } from "svelte-spa-router/wrap";
	import type { AsyncSvelteComponent } from "svelte-spa-router/wrap";
	import { QueryClient, QueryClientProvider } from "@tanstack/svelte-query";
	import { onMount } from "svelte";

	import DashboardLayout from "./lib/layouts/DashboardLayout.svelte";
	import RouteLoading from "./lib/components/shared/RouteLoading.svelte";
	import RouteError from "./lib/components/shared/RouteError.svelte";
	import StepUpPrompt from "./lib/components/shared/StepUpPrompt.svelte";
	import { branding } from "./lib/stores/branding.svelte";

	// Pages are lazy-loaded via dynamic import() so each route gets its own chunk
	// (route-level code splitting); `wrap` is svelte-spa-router's typed helper
	// for async route components. The Router does NOT catch asyncComponent
	// rejections: a failed/stale chunk fetch (e.g. an old hashed chunk after
	// `install.sh update` emptied dist/) would render a permanently blank pane
	// plus an unhandled rejection — so the import is wrapped to fall back to a
	// reload prompt (RouteError) and a loading placeholder is shown while the
	// chunk streams.
	const lazy = (load: AsyncSvelteComponent) =>
		wrap({
			asyncComponent: () => load().catch(() => RouteError),
			loadingComponent: RouteLoading,
		});

	const queryClient = new QueryClient({
		defaultOptions: {
			queries: {
				staleTime: 60_000,
				retry: 1,
			},
		},
	});

	const routes = {
		"/": lazy(() => import("./lib/pages/auth/Login.svelte")),
		"/register": lazy(() => import("./lib/pages/auth/Register.svelte")),
		"/forgot-password": lazy(() => import("./lib/pages/auth/ForgotPassword.svelte")),
		"/reset-password": lazy(() => import("./lib/pages/auth/ResetPassword.svelte")),
		"/dashboard": lazy(() => import("./lib/pages/Dashboard.svelte")),
		"/dashboard/overview": lazy(() => import("./lib/pages/Overview.svelte")),
		"/dashboard/projects": lazy(() => import("./lib/pages/Projects.svelte")),
		"/dashboard/project/:projectId/environment/:envId/application/:serviceId": lazy(() =>
			import("./lib/pages/project/ApplicationDetail.svelte"),
		),
		"/dashboard/project/:projectId/environment/:envId/compose/:serviceId": lazy(() =>
			import("./lib/pages/project/ComposeDetail.svelte"),
		),
		// Every database engine: the page reads the engine from the path (P17.S05). It stands
		// after the application and the compose routes, which the router tries first.
		"/dashboard/project/:projectId/environment/:envId/:engine/:serviceId": lazy(() =>
			import("./lib/pages/project/DatabaseDetail.svelte"),
		),
		"/dashboard/project/:projectId/environment/:envId/templates": lazy(() =>
		import("./lib/pages/project/Templates.svelte"),
		),
		"/dashboard/project/:projectId/environment/:envId/builds": lazy(() =>
			import("./lib/pages/project/Builds.svelte"),
		),
		"/dashboard/project/:projectId/dependencies": lazy(() =>
			import("./lib/pages/project/Dependencies.svelte"),
		),
		"/dashboard/project/:projectId/edge": lazy(() =>
			import("./lib/pages/project/Edge.svelte"),
		),
		"/dashboard/project/:projectId/environment/:envId": lazy(() =>
			import("./lib/pages/project/Environment.svelte"),
		),
		"/dashboard/deployments": lazy(() => import("./lib/pages/Deployments.svelte")),
		"/dashboard/deployments/queue": lazy(() => import("./lib/pages/DeploymentQueue.svelte")),
		"/dashboard/docker": lazy(() => import("./lib/pages/Docker.svelte")),
		"/dashboard/monitoring": lazy(() => import("./lib/pages/Monitoring.svelte")),
		"/dashboard/observability": lazy(() => import("./lib/pages/Observability.svelte")),
		"/dashboard/app-services": lazy(() => import("./lib/pages/AppServices.svelte")),
		"/dashboard/schedules": lazy(() => import("./lib/pages/Schedules.svelte")),
		"/dashboard/automation": lazy(() => import("./lib/pages/Automation.svelte")),
		"/dashboard/swarm": lazy(() => import("./lib/pages/Swarm.svelte")),
		"/dashboard/access-logs": lazy(() => import("./lib/pages/AccessLogs.svelte")),
		"/dashboard/requests": lazy(() => import("./lib/pages/Requests.svelte")),
		"/dashboard/traefik": lazy(() => import("./lib/pages/Traefik.svelte")),
		"/dashboard/settings/server": lazy(() => import("./lib/pages/settings/WebServer.svelte")),
		"/dashboard/settings/proxy": lazy(() => import("./lib/pages/settings/Proxy.svelte")),
		"/dashboard/settings/log-drains": lazy(() =>
			import("./lib/pages/settings/LogDrains.svelte"),
		),
		"/dashboard/settings/telemetry": lazy(() =>
			import("./lib/pages/settings/Telemetry.svelte"),
		),
		"/dashboard/settings/profile": lazy(() => import("./lib/pages/settings/Profile.svelte")),
		"/dashboard/settings/servers": lazy(() => import("./lib/pages/settings/Servers.svelte")),
		"/dashboard/settings/mesh": lazy(() => import("./lib/pages/settings/Mesh.svelte")),
		"/dashboard/settings/users": lazy(() => import("./lib/pages/settings/Users.svelte")),
		"/dashboard/settings/authentication": lazy(() =>
			import("./lib/pages/settings/Authentication.svelte"),
		),
		"/dashboard/settings/ssh-keys": lazy(() => import("./lib/pages/settings/SSHKeys.svelte")),
		"/dashboard/settings/ai": lazy(() => import("./lib/pages/settings/AI.svelte")),
		"/dashboard/settings/tags": lazy(() => import("./lib/pages/settings/Tags.svelte")),
		"/dashboard/settings/git-providers": lazy(() =>
			import("./lib/pages/settings/GitProviders.svelte"),
		),
		"/dashboard/settings/registry": lazy(() => import("./lib/pages/settings/Registry.svelte")),
		"/dashboard/settings/developer-tools": lazy(() => import("./lib/pages/settings/DeveloperTools.svelte")),
		"/dashboard/settings/destinations": lazy(() =>
			import("./lib/pages/settings/Destinations.svelte"),
		),
		"/dashboard/settings/certificates": lazy(() =>
			import("./lib/pages/settings/Certificates.svelte"),
		),
		"/dashboard/settings/cluster": lazy(() => import("./lib/pages/settings/Cluster.svelte")),
		"/dashboard/settings/notifications": lazy(() =>
			import("./lib/pages/settings/Notifications.svelte"),
		),
		"/dashboard/settings/2fa": lazy(() => import("./lib/pages/settings/TwoFactor.svelte")),
		"/dashboard/settings/audit-logs": lazy(() => import("./lib/pages/settings/AuditLogs.svelte")),
		"/dashboard/settings/sessions": lazy(() => import("./lib/pages/settings/Sessions.svelte")),
		"/dashboard/settings/api-keys": lazy(() => import("./lib/pages/settings/ApiKeys.svelte")),
		"/dashboard/settings/deployments": lazy(() =>
			import("./lib/pages/settings/Deployments.svelte"),
		),
		"/dashboard/settings/dns": lazy(() => import("./lib/pages/settings/Dns.svelte")),
		"/dashboard/settings/secrets": lazy(() => import("./lib/pages/settings/Secrets.svelte")),
		"/dashboard/settings/variables": lazy(() =>
			import("./lib/pages/settings/SharedVariables.svelte"),
		),
		"/dashboard/settings/networks": lazy(() => import("./lib/pages/settings/Networks.svelte")),
		"/dashboard/settings/redirects": lazy(() => import("./lib/pages/settings/Redirects.svelte")),
		"/dashboard/settings/instance": lazy(() => import("./lib/pages/settings/Instance.svelte")),
		"/dashboard/settings/updates": lazy(() => import("./lib/pages/settings/Updates.svelte")),
		"/dashboard/settings/groups": lazy(() => import("./lib/pages/settings/Groups.svelte")),
		"/dashboard/settings/terminals": lazy(() => import("./lib/pages/settings/Terminals.svelte")),
		"/dashboard/settings/branding": lazy(() =>
			import("./lib/pages/settings/Branding.svelte"),
		),
		"/accept-invitation": lazy(() => import("./lib/pages/AcceptInvitation.svelte")),
		// Where `oxploy login` sends the person to approve or deny a sign-in of the CLI (IAM-036).
		"/cli-login": lazy(() => import("./lib/pages/CliLogin.svelte")),
		// J-53: unknown routes render a real 404 page (not Login inside the
		// dashboard chrome when signed in).
		"*": lazy(() => import("./lib/pages/NotFound.svelte")),
	};

	onMount(() => void branding.load());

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
		<StepUpPrompt />
	</div>
</QueryClientProvider>
