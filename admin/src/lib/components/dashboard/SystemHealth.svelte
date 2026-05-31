<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/validate-server.tsx (ValidateServer)
  //! Also references: dokploy/apps/dokploy/components/dashboard/settings/servers/gpu-support.tsx (StatusRow grid)
  //! Also references: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (card layout patterns)
  //! Also references: dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (header + grid)
  //! Used in: dashboard overview, settings page, server detail pages

  Overall system health indicator showing aggregate health across all core services.
  Visual parity: matches Dokploy's validation/monitoring card patterns exactly:
    - Card wrapper: "rounded-xl border bg-background" matching StatCard/ResourceUsage
    - Section header: icon + title + description matching monitoring-card.tsx
    - Health summary: aggregate status badge + healthy count "X / Y services healthy"
    - Individual indicators: StatusRow-style grid matching validate-server.tsx
    - Refresh button: matches gpu-support.tsx RefreshCw pattern
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { apiFetch } from "$lib/api/client";
	import {
		Activity,
		RefreshCw,
	} from "lucide-svelte";
	import HealthIndicator, {
		type HealthStatus,
	} from "./HealthIndicator.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** Health status of an individual system service */
	export interface ServiceHealth {
		/** Unique identifier (e.g. "api", "database", "docker", "traefik") */
		id: string;
		/** Human-readable label (e.g. "API Server", "PostgreSQL") */
		label: string;
		/** Current health status */
		status: HealthStatus;
		/** Optional description (e.g. "Response: 12ms", "Version: 24.0.7") */
		description?: string;
	}

	/** Overall system health response from the API */
	export interface SystemHealthResponse {
		/** Overall system status */
		status: HealthStatus;
		/** Individual service health checks */
		services: ServiceHealth[];
		/** Timestamp of last check (ISO 8601) */
		checked_at: string;
	}

	export interface SystemHealthProps {
		/** Whether to show the section header (default true) */
		showHeader?: boolean;
		/** Whether to show the refresh button (default true) */
		showRefresh?: boolean;
		/** Additional CSS class */
		class?: string;
	}

	let {
		showHeader = true,
		showRefresh = true,
		class: className,
	}: SystemHealthProps = $props();

	// ── Data fetching ───────────────────────────────────────────────────

	let healthQuery = useQuery<SystemHealthResponse>(
		() => apiFetch<SystemHealthResponse>("/monitoring/health"),
		30_000,
	);

	// ── Computed ─────────────────────────────────────────────────────────

	let services = $derived(
		(healthQuery.data as SystemHealthResponse | null)?.services ?? [],
	);

	let overallStatus = $derived(
		(healthQuery.data as SystemHealthResponse | null)?.status ?? "loading",
	);

	let healthyCount = $derived(
		services.filter((s) => s.status === "healthy").length,
	);

	let isLoading = $derived(healthQuery.isLoading);

	let isRefreshing = $state(false);

	let hasCheckedAt = $derived(
		Boolean((healthQuery.data as SystemHealthResponse | null)?.checked_at),
	);

	let checkedAtTime = $derived(
		(healthQuery.data as SystemHealthResponse | null)?.checked_at
			? new Date((healthQuery.data as SystemHealthResponse).checked_at).toLocaleTimeString()
			: "--",
	);

	// ── Computed: overall status badge config ──────────────────────────────

	type OverallBadgeConfig = {
		variant: "default" | "secondary" | "destructive" | "outline" | "green" | "yellow" | "red" | "blue" | "orange" | "blank";
		label: string;
	};

	const overallBadgeMap: Record<HealthStatus, OverallBadgeConfig> = {
		healthy: { variant: "green", label: "Healthy" },
		unhealthy: { variant: "red", label: "Unhealthy" },
		degraded: { variant: "yellow", label: "Degraded" },
		loading: { variant: "secondary", label: "Checking" },
		unknown: { variant: "secondary", label: "Unknown" },
	};

	let badgeConfig = $derived(overallBadgeMap[overallStatus]);

	// ── Handlers ──────────────────────────────────────────────────────────

	async function handleRefresh() {
		isRefreshing = true;
		await healthQuery.refetch();
		isRefreshing = false;
	}
</script>

<!--
  Visual parity: matches Dokploy's validate-server.tsx card pattern and
  monitoring-card.tsx header pattern exactly.
  Same Card structure with rounded border, same header with icon + title + description,
  same grid of StatusRow-style indicators, same RefreshCw button pattern.
-->
<div class={cn("rounded-xl border bg-background", className)}>
	{#if showHeader}
		<!--
		  Visual parity: matches Dokploy's monitoring-card.tsx header layout.
		  Same "flex flex-row items-center justify-between space-y-0 p-6 pb-2" pattern
		  from swarm monitoring and validate-server card headers.
		-->
		<div class="flex flex-row items-center justify-between space-y-0 p-6 pb-4">
			<div class="flex flex-col gap-1">
				<div class="flex items-center gap-2">
					<Activity class="size-5 text-muted-foreground" />
					<h3 class="text-sm font-semibold">System Health</h3>
				</div>
				<p class="text-xs text-muted-foreground">
					Status of core services
				</p>
			</div>
			<div class="flex items-center gap-2">
				<Badge variant={badgeConfig.variant}>
					{badgeConfig.label}
				</Badge>
				{#if showRefresh}
					<Button
						variant="outline"
						size="icon"
						class="size-8"
						onclick={handleRefresh}
						disabled={isRefreshing || isLoading}
					>
						<RefreshCw class={cn("size-4", (isRefreshing || isLoading) && "animate-spin")} />
					</Button>
				{/if}
			</div>
		</div>
	{/if}

	<!--
	  Visual parity: matches Dokploy's validate-server.tsx indicator grid.
	  Same "grid gap-2.5" layout for StatusRow items.
	-->
	<div class="p-6 pt-0">
		{#if isLoading && services.length === 0}
			<div class="flex flex-col gap-3">
				{#each Array(4) as _}
					<div class="flex items-center justify-between">
						<Skeleton class="h-4 w-24 rounded" />
						<Skeleton class="h-4 w-16 rounded" />
					</div>
				{/each}
			</div>
		{:else if services.length > 0}
			<div class="grid gap-2.5">
				{#each services as service (service.id)}
					<HealthIndicator
						label={service.label}
						status={service.status}
						description={service.description}
					/>
				{/each}
			</div>

			<!-- Summary row: matches Dokploy monitoring-card.tsx "X / Y Active Nodes" pattern -->
			<div class="flex items-center justify-between pt-2 border-t mt-1">
				<span class="text-xs text-muted-foreground">
					{healthyCount} / {services.length} services healthy
				</span>
				<span class="text-xs text-muted-foreground">
					{checkedAtTime}
				</span>
			</div>
		{:else}
			<div class="flex items-center justify-center text-sm text-muted-foreground py-4">
				<span>No health data available</span>
			</div>
		{/if}
	</div>
</div>
