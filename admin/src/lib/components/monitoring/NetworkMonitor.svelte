<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //! (Network I/O Card section — lines 314-327)
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/show-paid-container-monitoring.tsx
  //! (Network I/O Stats Card — lines 209-218)
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //! (Network stat in the stats cards grid)

  NetworkMonitor is a self-contained network I/O monitoring panel that combines:
  - A Card with current network stats (Input/Output throughput)
  - An embedded NetworkChart showing the throughput over time
  - Support for both Docker container stats (free-tier, MB) and
    server metrics (paid-tier, KB/s)

  Visual parity: matches Dokploy's Network I/O card in the monitoring grid
  exactly — same Card layout, same "In MB / Out MB" text, same chart placement.

  Props:
    currentInput    — current network input value
    currentOutput   — current network output value
    inputUnit       — unit label for input (e.g. "MB", "KB/s")
    outputUnit      — unit label for output (e.g. "MB", "KB/s")
    chartData       — array of NetworkMetric time-series data for the chart
    class           — optional additional CSS class
-->

<script lang="ts">
	import {
		Card,
		CardContent,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import NetworkChart from "./NetworkChart.svelte";
	import { cn } from "$lib/utils.js";
	import Network from "@lucide/svelte/icons/network";
	import type { NetworkMetric } from "$lib/components/shared/chart-utils.js";

	// ── Types ────────────────────────────────────────────────────────────

	export interface NetworkMonitorProps {
		/** Current network input value */
		currentInput: number;
		/** Current network output value */
		currentOutput: number;
		/** Unit label for input (e.g. "MB", "KB/s") */
		inputUnit?: string;
		/** Unit label for output (e.g. "MB", "KB/s") */
		outputUnit?: string;
		/** Array of network metric time-series data for the chart */
		chartData: NetworkMetric[];
		/** Optional additional CSS class */
		class?: string;
	}

	let {
		currentInput,
		currentOutput,
		inputUnit = "MB",
		outputUnit = "MB",
		chartData,
		class: className,
	}: NetworkMonitorProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's Network I/O card exactly.
  Card bg-background with:
  - CardHeader: flex flex-row items-center justify-between space-y-0 pb-2
  - CardTitle: text-sm font-medium
  - CardContent with stats text and chart
-->
<Card class={cn("bg-background", className)}>
	<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
		<CardTitle class="text-sm font-medium">Network I/O</CardTitle>
		<Network class="h-4 w-4 text-muted-foreground" />
	</CardHeader>
	<CardContent>
		<div class="flex flex-col gap-2 w-full">
			<!--
			  Visual parity: matches Dokploy exactly.
			  text-sm text-muted-foreground for the stats line
			-->
			<span class="text-sm text-muted-foreground">
				In {currentInput} {inputUnit} / Out {currentOutput} {outputUnit}
			</span>
			<NetworkChart data={chartData} class="mt-2" />
		</div>
	</CardContent>
</Card>
