<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (StatCard inner component)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/containers/summary-cards.tsx (Card pattern)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (Card pattern)
  //! Used in: dashboard home page, swarm overview, deployment stats, server cards

  Individual stat card with icon, value, label, and trend indicator.
  Visual parity: matches Dokploy's StatCard exactly:
    - "simple" variant: "rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between",
      "text-xs uppercase tracking-wider text-muted-foreground" label,
      "text-3xl font-semibold tracking-tight" value,
      "text-xs text-muted-foreground" delta.
    - "card" variant: matches summary-cards.tsx / monitoring-card.tsx Card pattern:
      CardHeader "flex flex-row items-center justify-between space-y-0 pb-2",
      CardTitle "text-sm font-medium",
      icon badge "p-2 bg-emerald-600/20 text-emerald-600 rounded-md",
      CardContent "text-2xl font-bold" value with optional delta.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import type { Component } from "svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** Display variant matching the two Dokploy stat card styles */
	export type StatCardVariant = "simple" | "card";

	/** Trend direction for the indicator */
	export type TrendDirection = "up" | "down" | "neutral";

	export interface StatCardProps {
		/** Label displayed above the value (e.g. "Projects", "Total Applications") */
		label: string;
		/** Primary value displayed (e.g. "12") */
		value: string | number;
		/** Optional secondary text below the value (e.g. "+5% vs prev 7d") */
		delta?: string;
		/** Optional trend direction for visual indicator */
		trend?: TrendDirection;
		/** Optional icon component displayed in the header badge (card variant) */
		icon?: Component;
		/** Display variant: "simple" matches home page StatCard, "card" matches swarm/summary Card pattern */
		variant?: StatCardVariant;
		/** Icon badge background class for card variant (defaults to emerald) */
		iconBgClass?: string;
		/** Whether the card is in a loading state */
		loading?: boolean;
		/** Additional CSS class */
		class?: string;
		/** Custom content snippet rendered below the value */
		children?: Snippet;
	}

	let {
		label,
		value,
		delta,
		trend,
		icon,
		variant = "simple",
		iconBgClass = "bg-emerald-600/20 text-emerald-600",
		loading = false,
		class: className,
		children,
	}: StatCardProps = $props();

	// ── Trend indicator classes (matches Dokploy color conventions) ──────
	let trendColorClass = $derived.by(() => {
		if (!trend) return "";
		switch (trend) {
			case "up":
				return "text-emerald-500";
			case "down":
				return "text-red-500";
			case "neutral":
				return "text-muted-foreground";
		}
	});
</script>

{#if variant === "card"}
	<!--
	  Visual parity: matches Dokploy's swarm summary-cards.tsx and monitoring-card.tsx exactly.
	  Same Card className="bg-background", same CardHeader flex flex-row items-center justify-between space-y-0 pb-2,
	  same CardTitle text-sm font-medium, same p-2 bg-emerald-600/20 text-emerald-600 rounded-md icon badge,
	  same CardContent text-2xl font-bold value.
	-->
	<div class={cn("rounded-xl border bg-background", className)}>
		<div class="flex flex-row items-center justify-between space-y-0 p-6 pb-2">
			<span class="text-sm font-medium">{label}</span>
			{#if icon}
				{@const Icon = icon}
				<div class={cn("p-2 rounded-md", iconBgClass)}>
					<Icon class="size-4" />
				</div>
			{/if}
		</div>
		<div class="p-6 pt-0">
			{#if loading}
				<Skeleton class="h-7 w-16 rounded mb-1" />
				<Skeleton class="h-3 w-24 rounded" />
			{:else}
				<div class="text-2xl font-bold">{value}</div>
				{#if delta}
					<p class={cn("text-xs mt-1", trendColorClass || "text-muted-foreground")}>
						{delta}
					</p>
				{/if}
				{#if children}
					{@render children()}
				{/if}
			{/if}
		</div>
	</div>
{:else}
	<!--
	  Visual parity: matches Dokploy's StatCard in show-home.tsx exactly.
	  Same rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between,
	  same text-xs uppercase tracking-wider text-muted-foreground label,
	  same text-3xl font-semibold tracking-tight value,
	  same text-xs text-muted-foreground delta.
	-->
	<div
		class={cn(
			"rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between",
			className,
		)}
	>
		<span class="text-xs uppercase tracking-wider text-muted-foreground">
			{label}
		</span>
		{#if loading}
			<div class="flex flex-col gap-1">
				<Skeleton class="h-8 w-16 rounded" />
				<Skeleton class="h-3 w-24 rounded" />
			</div>
		{:else}
			<div class="flex flex-col gap-1">
				<span class="text-3xl font-semibold tracking-tight">{value}</span>
				{#if delta}
					<span class={cn("text-xs", trendColorClass || "text-muted-foreground")}>
						{delta}
					</span>
				{/if}
				{#if children}
					{@render children()}
				{/if}
			</div>
		{/if}
	</div>
{/if}
