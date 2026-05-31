<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //!          (combined monitoring panel with CPU, Memory, Disk, Network cards)
  //! Also references: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //!          (stats cards grid with CPU Usage, Memory Usage, Disk Usage)
  //!          dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (swarm overview cards)
  //!
  //! Visual parity: matches Dokploy's monitoring panels exactly:
  //!   - Same "grid gap-6 lg:grid-cols-2" layout for resource cards
  //!   - Same Card structure: CardHeader (title + icon), CardContent (label + Progress)
  //!   - Same "text-sm font-medium" card titles
  //!   - Same "text-sm text-muted-foreground" usage labels
  //!   - Same Progress bar with percentage display
  //!
  //! Used in: server detail pages, application monitoring, dashboard overview
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import UsageBar from "./UsageBar.svelte";
	import type { UsageBarVariant } from "./UsageBar.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** A single resource metric entry */
	export interface ResourceMetric {
		/** Unique identifier for the resource (e.g. "cpu", "memory", "disk") */
		id: string;
		/** Display title (e.g. "CPU Usage", "Memory Usage", "Disk Space") */
		title: string;
		/** Optional icon component for the card header */
		icon?: typeof import("@lucide/svelte/icons/cpu")["default"];
		/** Current usage percentage (0-100). undefined/null = loading state */
		value?: number | null;
		/** Human-readable usage label (e.g. "Used: 45%") */
		label?: string;
		/** Secondary label text (e.g. " / Limit: 8 GB") */
		subLabel?: string;
		/** Explicit variant override for the usage bar */
		variant?: UsageBarVariant;
	}

	export interface ResourceUsageProps {
		/** Resource metrics to display as cards */
		metrics: ResourceMetric[];
		/** Grid column count (default 2) */
		columns?: 1 | 2 | 3 | 4;
		/** Optional section heading */
		title?: string;
		/** Optional section description */
		description?: string;
		/** Whether to show the section header */
		showHeader?: boolean;
		/** Additional CSS class */
		class?: string;
	}

	let {
		metrics,
		columns = 2,
		title,
		description,
		showHeader = false,
		class: className,
	}: ResourceUsageProps = $props();

	// ── Computed ─────────────────────────────────────────────────────────

	let gridColsClass = $derived(
		columns === 1
			? "grid-cols-1"
			: columns === 2
				? "grid-cols-1 lg:grid-cols-2"
				: columns === 3
					? "grid-cols-1 sm:grid-cols-2 xl:grid-cols-3"
					: "grid-cols-1 sm:grid-cols-2 xl:grid-cols-4",
	);
</script>

<!--
  Visual parity: matches Dokploy's monitoring panel layout exactly.
  Same grid layout, same Card structure per metric, same Progress usage.
  Referenced from show-free-container-monitoring.tsx and show-paid-monitoring.tsx.
-->
<div class={cn("flex flex-col gap-4", className)}>
	{#if showHeader && (title || description)}
		<header class="space-y-1">
			{#if title}
				<h2 class="text-2xl font-semibold tracking-tight">{title}</h2>
			{/if}
			{#if description}
				<p class="text-sm text-muted-foreground">{description}</p>
			{/if}
		</header>
	{/if}

	<div class={cn("grid gap-6", gridColsClass)}>
		{#each metrics as metric (metric.id)}
			<Card class="bg-background">
				<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
					<CardTitle class="text-sm font-medium">{metric.title}</CardTitle>
					{#if metric.icon}
						{@const Icon = metric.icon}
						<Icon class="h-4 w-4 text-muted-foreground" />
					{/if}
				</CardHeader>
				<CardContent>
					{#if metric.value !== undefined && metric.value !== null}
						<div class="text-2xl font-bold mb-2">
							{Math.round(metric.value)}%
						</div>
						<UsageBar
							value={metric.value}
							label={metric.label}
							subLabel={metric.subLabel}
							variant={metric.variant}
						/>
					{:else}
						<div class="text-2xl font-bold mb-2 text-muted-foreground">
							--%
						</div>
						<UsageBar value={null} />
					{/if}
				</CardContent>
			</Card>
		{/each}
	</div>
</div>
