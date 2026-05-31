<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (stat grid section)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/containers/summary-cards.tsx (SummaryCards)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (stat grid section)
  //! Used in: dashboard home page, swarm overview, server detail pages

  Row of stat cards showing dashboard overview metrics.
  Visual parity: matches Dokploy's stat grid exactly:
    - Home page: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4"
    - Swarm summary-cards: "grid gap-4 md:grid-cols-3"
    - Monitoring-card: "grid gap-6 lg:grid-cols-3"
  Each card uses the Card variant from summary-cards.tsx with:
    - CardHeader with icon badge (p-2 bg-emerald-600/20 rounded-md)
    - CardContent with text-2xl font-bold value + optional delta
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		applicationsApi,
		composeApi,
		deploymentsApi,
		serversApi,
		dockerApi,
		type Application,
		type Compose,
		type Deployment,
		type Server,
		type DockerContainerSummary,
	} from "$lib/api/client";
	import StatCard from "./StatCard.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface StatsCardsProps {
		/** Grid column layout override (defaults to responsive 4-col grid) */
		columns?: number;
		/** Display variant for individual stat cards */
		cardVariant?: "simple" | "card";
		/** Additional CSS class */
		class?: string;
	}

	let {
		columns,
		cardVariant = "card",
		class: className,
	}: StatsCardsProps = $props();

	// ── Data fetching (mirrors Dokploy's tRPC queries) ─────────────────

	const applicationsQuery = useQuery(() => applicationsApi.list());
	const composeQuery = useQuery(() => composeApi.list());
	const deploymentsQuery = useQuery(() => deploymentsApi.list(), 10_000);
	const serversQuery = useQuery(() => serversApi.list());
	const containersQuery = useQuery(() => dockerApi.containers(), 15_000);

	// ── Derived metrics ─────────────────────────────────────────────────

	let totalApps = $derived(
		((applicationsQuery.data as Application[] | null) ?? []).length +
		((composeQuery.data as Compose[] | null) ?? []).length,
	);

	let runningApps = $derived.by(() => {
		const containers = (containersQuery.data as DockerContainerSummary[] | null) ?? [];
		return containers.filter((c) => c.State === "running").length;
	});

	let deploymentsToday = $derived.by(() => {
		const deployments = (deploymentsQuery.data as Deployment[] | null) ?? [];
		if (deployments.length === 0) return 0;
		const todayStart = new Date();
		todayStart.setHours(0, 0, 0, 0);
		const todayMs = todayStart.getTime();
		return deployments.filter((d) => new Date(d.created_at).getTime() >= todayMs).length;
	});

	let activeServers = $derived.by(() => {
		const servers = (serversQuery.data as Server[] | null) ?? [];
		return servers.filter((s) => s.server_status === "connected" || s.server_status === "active").length;
	});

	let totalServers = $derived(
		((serversQuery.data as Server[] | null) ?? []).length,
	);

	let isLoading = $derived(
		applicationsQuery.isLoading ||
		composeQuery.isLoading ||
		deploymentsQuery.isLoading ||
		serversQuery.isLoading,
	);

	// ── Grid class ──────────────────────────────────────────────────────

	let gridClass = $derived.by(() => {
		if (columns === 3) return "grid gap-4 md:grid-cols-3";
		if (columns === 2) return "grid gap-4 md:grid-cols-2";
		// Default: matches Dokploy's home page grid exactly
		return "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4";
	});
</script>

<!--
  Visual parity: matches Dokploy's stat card grid exactly.
  Home page uses "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4".
  Swarm summary-cards uses "grid gap-4 md:grid-cols-3".
  Each card uses the Card variant pattern from summary-cards.tsx with
  icon badge in CardHeader and value in CardContent.
-->
<div class={cn(gridClass, className)}>
	<!-- Total Applications — matches Dokploy's "Services" stat card -->
	<StatCard
		variant={cardVariant}
		label="Total Applications"
		value={totalApps}
		delta="{totalApps} app{totalApps !== 1 ? 's' : ''}"
		loading={isLoading}
		icon={undefined}
	/>

	<!-- Running Applications — matches Dokploy's "Running Containers" stat card -->
	<StatCard
		variant={cardVariant}
		label="Running"
		value={runningApps}
		delta="containers active"
		loading={containersQuery.isLoading}
		icon={undefined}
	/>

	<!-- Deployments Today — matches Dokploy's "Deploys / 7d" stat card -->
	<StatCard
		variant={cardVariant}
		label="Deployments Today"
		value={deploymentsToday}
		loading={deploymentsQuery.isLoading}
		icon={undefined}
	/>

	<!-- Active Servers — matches Dokploy's swarm "Swarm Nodes" / "Active Nodes" pattern -->
	<StatCard
		variant={cardVariant}
		label="Active Servers"
		value={activeServers}
		delta="{activeServers} / {totalServers} total"
		loading={serversQuery.isLoading}
		icon={undefined}
	/>
</div>
