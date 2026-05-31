<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //!          (Stats Cards section — lines 204-239)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //!          (CPU Usage / Memory Usage / Disk Space / Network I/O cards)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (StatCard)

  Individual stat card for server metrics with icon, label, primary value,
  and optional secondary detail text.

  Visual parity: matches Dokploy's stat cards exactly:
    - "simple" variant: "rounded-lg border text-card-foreground shadow-sm p-6",
      icon + label in "flex items-center gap-2" row,
      "h-4 w-4 text-muted-foreground" icon,
      "text-sm font-medium" label,
      "mt-2 text-2xl font-bold" value.
    - "detailed" variant: same as simple but with an extra detail line
      "text-sm text-muted-foreground mt-1" for secondary info.
    - "card" variant: Card wrapper with CardHeader/CardContent, matches
      show-free-container-monitoring.tsx monitoring cards:
      CardHeader "flex flex-row items-center justify-between space-y-0 pb-2",
      CardTitle "text-sm font-medium", icon badge, CardContent with value + Progress.

  Props:
    label   — card title text (e.g. "CPU Usage", "Uptime")
    value   — primary display value (e.g. "45%", "12d 3h 20m")
    icon    — optional Lucide icon component
    detail  — optional secondary text (e.g. "4 Physical Cores (8 Threads)")
    variant — "simple" (default monitoring stat), "detailed" (with detail line),
              "card" (Card wrapper with progress bar)
    progressValue — optional 0-100 value for progress bar (card variant only)
    loading — whether the card is in a loading state
    class   — additional CSS classes
-->

<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Progress } from "$lib/components/ui/progress";
	import type { Component } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** Display variant matching Dokploy's stat card styles */
	export type StatCardVariant = "simple" | "detailed" | "card";

	export interface StatCardProps {
		/** Label displayed above the value (e.g. "CPU Usage", "Uptime") */
		label: string;
		/** Primary value displayed (e.g. "45%", "12d 3h 20m") */
		value: string | number;
		/** Optional icon component displayed next to the label */
		icon?: Component;
		/** Optional secondary detail text below the value */
		detail?: string;
		/** Display variant: "simple" (default stat), "detailed" (with detail line), "card" (Card wrapper with Progress) */
		variant?: StatCardVariant;
		/** Optional 0-100 progress value for the card variant's Progress bar */
		progressValue?: number | null;
		/** Whether the card is in a loading state */
		loading?: boolean;
		/** Additional CSS class */
		class?: string;
	}

	let {
		label,
		value,
		icon,
		detail,
		variant = "simple",
		progressValue,
		loading = false,
		class: className,
	}: StatCardProps = $props();
</script>

{#if variant === "card"}
	<!--
	  Visual parity: matches Dokploy's monitoring cards in
	  show-free-container-monitoring.tsx exactly.
	  Card className="bg-background", same CardHeader flex layout,
	  same text-sm font-medium CardTitle, same CardContent with Progress.
	-->
	<Card class={cn("bg-background", className)}>
		<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
			<CardTitle class="text-sm font-medium">{label}</CardTitle>
			{#if icon}
				{@const Icon = icon}
				<Icon class="h-4 w-4 text-muted-foreground" />
			{/if}
		</CardHeader>
		<CardContent>
			{#if loading}
				<Skeleton class="h-7 w-20 rounded mb-2" />
				<Skeleton class="h-2 w-full rounded" />
			{:else}
				<div class="flex flex-col gap-2 w-full">
					<span class="text-sm text-muted-foreground">
						{value}
					</span>
					{#if progressValue !== undefined && progressValue !== null}
						<Progress value={progressValue} class="w-full" />
					{/if}
					{#if detail}
						<span class="text-sm text-muted-foreground">{detail}</span>
					{/if}
				</div>
			{/if}
		</CardContent>
	</Card>
{:else if variant === "detailed"}
	<!--
	  Visual parity: matches Dokploy's System Information card stat rows.
	  Same rounded-lg border text-card-foreground shadow-sm p-6 container,
	  same flex items-center gap-2 header row,
	  same text-2xl font-bold value, same text-sm text-muted-foreground detail.
	-->
	<div class={cn("rounded-lg border text-card-foreground shadow-sm p-6", className)}>
		<div class="flex items-center gap-2">
			{#if icon}
				{@const Icon = icon}
				<Icon class="h-4 w-4 text-muted-foreground" />
			{/if}
			<h3 class="text-sm font-medium">{label}</h3>
		</div>
		{#if loading}
			<div class="mt-2">
				<Skeleton class="h-7 w-24 rounded" />
				<Skeleton class="h-4 w-40 rounded mt-1" />
			</div>
		{:else}
			<p class="mt-2 text-2xl font-bold">{value}</p>
			{#if detail}
				<p class="text-sm text-muted-foreground mt-1">{detail}</p>
			{/if}
		{/if}
	</div>
{:else}
	<!--
	  Visual parity: matches Dokploy's Stats Cards in show-paid-monitoring.tsx exactly.
	  Same rounded-lg border text-card-foreground shadow-sm p-6,
	  same flex items-center gap-2 header with h-4 w-4 icon,
	  same text-sm font-medium label,
	  same mt-2 text-2xl font-bold value.
	-->
	<div
		class={cn(
			"rounded-lg border text-card-foreground shadow-sm p-6",
			className,
		)}
	>
		<div class="flex items-center gap-2">
			{#if icon}
				{@const Icon = icon}
				<Icon class="h-4 w-4 text-muted-foreground" />
			{/if}
			<h3 class="text-sm font-medium">{label}</h3>
		</div>
		{#if loading}
			<div class="mt-2">
				<Skeleton class="h-7 w-24 rounded" />
			</div>
		{:else}
			<p class="mt-2 text-2xl font-bold">{value}</p>
		{/if}
	</div>
{/if}
