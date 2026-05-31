<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (recent deployments section)
  //! Also references: dokploy/apps/dokploy/components/dashboard/deployments/show-deployments-table.tsx
  //! Used in: dashboard home page, deployments overview page

  Recent deployments list showing the most recent deployment entries with status,
  time, and app name. Fetches centralized deployments via useCentralizedDeployments()
  and renders a filtered, sorted list of DeploymentCard entries.
  Visual parity: matches Dokploy's home page "Recent deployments" section exactly —
  same rounded-xl border container, same header with Rocket icon and "Recent deployments" title,
  same "view all →" link, same divide-y list with status dots, same empty state with Rocket icon
  and "No deployments yet." message, same permission-denied state.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import Rocket from "@lucide/svelte/icons/rocket";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import DeploymentCard, {
		type DeploymentServiceInfo,
	} from "./DeploymentCard.svelte";
	import {
		useCentralizedDeployments,
		type DeploymentWithService,
	} from "$lib/api/queries/dashboard";

	// ── Types ────────────────────────────────────────────────────────────

	export interface RecentDeploymentsProps {
		/** Maximum number of deployments to display (default 10, matches Dokploy) */
		limit?: number;
		/** Whether the user has permission to read deployments (default true) */
		canReadDeployments?: boolean;
		/** Navigate to "view all" deployments page */
		onViewAll?: () => void;
		/** Navigate to a specific service's deployment page */
		onNavigateService?: (href: string) => void;
		/** Additional CSS class */
		class?: string;
	}

	let {
		limit = 10,
		canReadDeployments = true,
		onViewAll,
		onNavigateService,
		class: className,
	}: RecentDeploymentsProps = $props();

	// ── Data fetching ────────────────────────────────────────────────────

	const deployments = useCentralizedDeployments();

	// ── Derived sorted list ──────────────────────────────────────────────

	/**
	 * Sort deployments by createdAt descending and take the first `limit` items.
	 * Matches Dokploy's useMemo pattern in show-home.tsx exactly.
	 */
	let recentDeployments = $derived.by(() => {
		if (!deployments.data) return [];
		return [...deployments.data]
			.sort(
				(a, b) =>
					new Date(b.created_at).getTime() - new Date(a.created_at).getTime(),
			)
			.slice(0, limit);
	});

	// ── Service info resolver ────────────────────────────────────────────

	/**
	 * Extracts display info from a deployment row (application or compose).
	 * Mirrors Dokploy's getServiceInfo() in show-home.tsx exactly —
	 * resolves service name, project, environment, server, and navigation href.
	 */
	function getServiceInfo(d: DeploymentWithService): DeploymentServiceInfo | null {
		const app = d.application;
		const comp = d.compose;
		const serverName: string =
			d.server?.name ??
			app?.server?.name ??
			comp?.server?.name ??
			"Oxploy";

		if (app?.environment) {
			return {
				type: "Application",
				name: app.name,
				projectId: app.environment.project?.projectId ?? "",
				environmentId: app.environment.environmentId,
				projectName: app.environment.project?.name ?? "",
				environmentName: app.environment.name,
				serverName,
				href: `/dashboard/project/${app.environment.project?.projectId ?? ""}/environment/${app.environment.environmentId}/services/application/${app.id}`,
				branch: app.branch ?? null,
				commitHash: d.description ?? null,
			};
		}
		if (comp?.environment) {
			return {
				type: "Compose",
				name: comp.name,
				projectId: comp.environment.project?.projectId ?? "",
				environmentId: comp.environment.environmentId,
				projectName: comp.environment.project?.name ?? "",
				environmentName: comp.environment.name,
				serverName,
				href: `/dashboard/project/${comp.environment.project?.projectId ?? ""}/environment/${comp.environment.environmentId}/services/compose/${comp.id}`,
				branch: comp.branch ?? null,
				commitHash: d.description ?? null,
			};
		}
		return null;
	}
</script>

<!--
  Visual parity: matches Dokploy's show-home.tsx recent deployments section exactly.
  Same rounded-xl border bg-background container, same px-5 py-4 border-b header,
  same Rocket icon + "Recent deployments" title, same "view all →" link,
  same divide-y list, same empty state with Rocket icon, same permission-denied state.
-->
<div class={cn("rounded-xl border bg-background", className)}>
	<!-- Header -->
	<div class="flex items-center justify-between px-5 py-4 border-b">
		<div class="flex items-center gap-2">
			<Rocket class="size-4 text-muted-foreground" />
			<h2 class="text-sm font-semibold">Recent deployments</h2>
		</div>
		{#if canReadDeployments}
			<button
				type="button"
				class="text-xs text-muted-foreground hover:text-foreground transition-colors"
				onclick={onViewAll}
			>
				view all &rarr;
			</button>
		{/if}
	</div>

	<!-- Content -->
	{#if !canReadDeployments}
		<!--
		  Permission denied state: matches Dokploy's permission-denied empty state exactly.
		  Same min-h-[400px] flex flex-col items-center justify-center gap-3 pattern.
		-->
		<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
			<Rocket class="size-8 opacity-40" />
			<span>You do not have permission to view deployments.</span>
		</div>
	{:else if deployments.isLoading}
		<!--
		  Loading state: matches Dokploy's deployment loading pattern exactly.
		  Same flex items-center justify-center min-h pattern with Loader2 animate-spin.
		-->
		<div class="flex gap-4 w-full items-center justify-center min-h-[45vh] text-muted-foreground">
			<Loader2 class="size-4 animate-spin" />
			<span>Loading deployments...</span>
		</div>
	{:else if recentDeployments.length === 0}
		<!--
		  Empty state: matches Dokploy's "No deployments yet" state exactly.
		  Same min-h-[400px] flex flex-col items-center justify-center gap-3 pattern,
		  same Rocket size-8 opacity-40 icon, same "No deployments yet." text.
		-->
		<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
			<Rocket class="size-8 opacity-40" />
			<span>No deployments yet.</span>
		</div>
	{:else}
		<!--
		  Deployment list: matches Dokploy's recentDeployments.map() list exactly.
		  Same divide-y <ul> wrapping each deployment entry.
		-->
		<ul class="divide-y">
			{#each recentDeployments as deployment, i (deployment.id)}
				{@const info = getServiceInfo(deployment)}
				{#if info}
					<DeploymentCard
						{deployment}
						serviceInfo={info}
						index={i + 1}
						onNavigate={onNavigateService}
					/>
				{/if}
			{/each}
		</ul>
	{/if}
</div>
