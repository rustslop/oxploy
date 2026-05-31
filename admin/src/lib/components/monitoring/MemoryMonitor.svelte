<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //! (Memory Usage Card section — lines 236-265)
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/show-paid-container-monitoring.tsx
  //! (Memory Usage Stats Card — lines 195-207)
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //! (Memory stat in the stats cards grid — lines 223-230)

  MemoryMonitor is a self-contained memory monitoring panel that combines:
  - A Card with current memory stats (Used / Limit with progress bar)
  - An embedded MemoryChart showing memory usage over time
  - Support for both Docker container stats (free-tier, MiB/GiB strings)
    and server metrics (paid-tier, percentage + GB values)

  Visual parity: matches Dokploy's Memory Usage card in the monitoring grid
  exactly — same Card layout, same "Used: X / Limit: Y" text, same Progress
  bar, same chart placement.

  Props:
    usedValue        — current used memory (string for free-tier like "512MiB", or number for paid-tier)
    totalValue       — total memory limit (string for free-tier like "1GiB", or number for paid-tier)
    usedGB           — used memory in GB (for paid-tier server metrics display)
    totalGB          — total memory in GB (for paid-tier server metrics display)
    percentage       — memory usage percentage (0-100), for progress bar
    chartData        — array of memory time-series data for the chart
    memoryLimitGB    — memory limit in GB for free-tier chart YAxis domain
    class            — optional additional CSS class
-->

<script lang="ts">
	import {
		Card,
		CardContent,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Progress } from "$lib/components/ui/progress";
	import MemoryChart from "./MemoryChart.svelte";
	import { cn } from "$lib/utils.js";
	import MemoryStick from "@lucide/svelte/icons/memory-stick";
	import {
		convertMemoryToBytes,
		type MemoryDataPoint,
		type MemoryMetric,
	} from "$lib/components/shared/chart-utils.js";
	import type { ContainerMemoryMetric } from "./MemoryChart.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface MemoryMonitorProps {
		/** Current used memory — string (e.g. "512MiB") for free-tier, or number for paid-tier */
		usedValue: string | number;
		/** Total memory limit — string (e.g. "1GiB") for free-tier, or number for paid-tier */
		totalValue: string | number;
		/** Used memory in GB (paid-tier display) */
		usedGB?: number;
		/** Total memory in GB (paid-tier display) */
		totalGB?: number;
		/** Memory usage percentage (0-100) for progress bar */
		percentage?: number;
		/** Array of memory metric time-series data for the chart */
		chartData: MemoryDataPoint[] | ContainerMemoryMetric[] | MemoryMetric[];
		/** Memory limit in GB for free-tier chart YAxis */
		memoryLimitGB?: number;
		/** Optional additional CSS class */
		class?: string;
	}

	let {
		usedValue,
		totalValue,
		usedGB,
		totalGB,
		percentage,
		chartData,
		memoryLimitGB = 0,
		class: className,
	}: MemoryMonitorProps = $props();

	// ── Derived display values ───────────────────────────────────────────

	/** Computed percentage from used/total if not explicitly provided */
	let computedPercentage: number = $derived.by(() => {
		if (percentage !== undefined) return percentage;
		const usedBytes =
			typeof usedValue === "string"
				? convertMemoryToBytes(usedValue)
				: Number(usedValue);
		const totalBytes =
			typeof totalValue === "string"
				? convertMemoryToBytes(totalValue)
				: Number(totalValue);
		if (totalBytes === 0) return 0;
		return Math.round((usedBytes / totalBytes) * 100);
	});

	/** Memory limit in GB, derived from totalValue if not explicitly provided */
	let effectiveMemoryLimitGB: number = $derived.by(() => {
		if (memoryLimitGB > 0) return memoryLimitGB;
		if (totalGB !== undefined) return totalGB;
		const totalBytes =
			typeof totalValue === "string"
				? convertMemoryToBytes(totalValue)
				: Number(totalValue);
		return totalBytes / 1024 ** 3;
	});

	/** Display text for the stats line */
	let statsText: string = $derived.by(() => {
		if (usedGB !== undefined && totalGB !== undefined) {
			// Paid-tier server metrics: "Used: X GB / Limit: Y GB"
			return `Used: ${usedGB} GB / Limit: ${totalGB} GB`;
		}
		// Free-tier Docker stats: "Used: 512MiB / Limit: 1GiB"
		return `Used: ${usedValue} / Limit: ${totalValue}`;
	});
</script>

<!--
  Visual parity: matches Dokploy's Memory Usage card exactly.
  Card bg-background with:
  - CardHeader: flex flex-row items-center justify-between space-y-0 pb-2
  - CardTitle: text-sm font-medium "Memory Usage"
  - CardContent with stats text, Progress bar, and MemoryChart
-->
<Card class={cn("bg-background", className)}>
	<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
		<CardTitle class="text-sm font-medium">Memory Usage</CardTitle>
		<MemoryStick class="h-4 w-4 text-muted-foreground" />
	</CardHeader>
	<CardContent>
		<div class="flex flex-col gap-2 w-full">
			<!--
			  Visual parity: matches Dokploy exactly.
			  text-sm text-muted-foreground for the stats line
			-->
			<span class="text-sm text-muted-foreground">
				{statsText}
			</span>
			<!--
			  Visual parity: matches Dokploy's Progress bar exactly.
			  w-[100%] to span the full card width
			-->
			<Progress value={computedPercentage} class="w-[100%]" />
			<MemoryChart
				data={chartData}
				memoryLimit={effectiveMemoryLimitGB}
			/>
		</div>
	</CardContent>
</Card>
