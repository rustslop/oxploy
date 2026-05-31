<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //!          (CPU Usage Card section — lines 216-235)

  CPU usage monitoring panel. Displays:
    - Current CPU usage as text + percentage
    - Progress bar showing current usage
    - Real-time CPU area chart (CpuChart)

  Supports two modes:
    - Free-tier: accumulativeData (CpuDataPoint[]) from WebSocket polling
    - Paid-tier: historicalData (CpuMetric[]) from server metrics API

  Visual parity: matches Dokploy's CPU Usage Card exactly —
    Card with bg-background, CardHeader with "CPU Usage" title,
    CardContent with usage text, Progress bar, and chart below.

  Props:
    currentCpu    — current CPU usage string (e.g. "45.2%") or number
    accumulativeData — time-series CPU data for the chart
    class         — optional additional CSS class
-->

<script lang="ts">
	import {
		Card,
		CardContent,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Progress } from "$lib/components/ui/progress";
	import CpuChart from "./CpuChart.svelte";
	import { cn } from "$lib/utils.js";
	import type { CpuDataPoint, CpuMetric } from "$lib/components/shared/chart-utils.js";

	// ── Types ────────────────────────────────────────────────────────────

	export interface CpuMonitorProps {
		/** Current CPU usage — string like "45.2%" or numeric percentage */
		currentCpu: string | number;
		/**
		 * Accumulative CPU data points for the chart.
		 * Accepts either free-tier CpuDataPoint[] or paid-tier CpuMetric[].
		 */
		accumulativeData: CpuDataPoint[] | CpuMetric[];
		/** Optional additional CSS class */
		class?: string;
	}

	let { currentCpu, accumulativeData, class: className }: CpuMonitorProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	/** Parse the current CPU value into a numeric percentage */
	let cpuPercentage = $derived<number>(
		typeof currentCpu === "number"
			? currentCpu
			: Number.parseInt(String(currentCpu).replace("%", ""), 10) || 0,
	);

	/** Display string for current usage */
	let cpuDisplay = $derived<string>(
		typeof currentCpu === "number" ? `${currentCpu}%` : String(currentCpu),
	);
</script>

<!--
  Visual parity: matches Dokploy's CPU Usage Card exactly.
  Card with bg-background class.
  CardHeader: flex flex-row items-center justify-between space-y-0 pb-2
  CardTitle: text-sm font-medium "CPU Usage"
  CardContent: flex flex-col gap-2 w-full
    - span text-sm text-muted-foreground "Used: {value}"
    - Progress bar w-[100%]
    - CpuChart
-->
<Card class={cn("bg-background", className)}>
	<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
		<CardTitle class="text-sm font-medium">CPU Usage</CardTitle>
	</CardHeader>
	<CardContent>
		<div class="flex flex-col gap-2 w-full">
			<span class="text-sm text-muted-foreground">
				Used: {cpuDisplay}
			</span>
			<Progress value={cpuPercentage} class="w-[100%]" />
			<CpuChart data={accumulativeData} />
		</div>
	</CardContent>
</Card>
