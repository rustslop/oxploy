<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //!          (Disk Space and Docker Disk Usage cards — lines 266-299)

  DiskMonitor is the full disk usage monitoring panel that combines:
  1. A Disk Space card with progress bar and area chart (time-series disk usage)
  2. A Docker Disk Usage card with pie/donut chart breakdown

  Visual parity: matches Dokploy's monitoring disk section exactly --
  same Card structure, same grid layout, same Progress bar,
  same "Used: X GB / Limit: Y GB" text, same chart placement.

  Props:
    currentData     — current disk data point (diskUsage, diskTotal, diskUsedPercentage, diskFree)
    accumulativeData — array of historical disk data points for the area chart
    appName         — the application name (disk cards only shown for "dokploy" in Dokploy)
    showDockerUsage — whether to show the Docker Disk Usage pie chart (defaults to true)
-->
<script lang="ts">
	import {
		Card,
		CardContent,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Progress } from "$lib/components/ui/progress";
	import type { DiskDataPoint } from "$lib/components/shared/chart-utils";
	import UsageGraph from "$lib/components/server/UsageGraph.svelte";
	import DockerDiskUsageChart from "./DockerDiskUsageChart.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DiskMonitorProps {
		/** Current disk data snapshot */
		currentData: DiskDataPoint["value"] | null;
		/** Historical disk data points for the area chart */
		accumulativeData: DiskDataPoint[];
		/** Application name */
		appName?: string;
		/** Whether to show the Docker Disk Usage pie chart */
		showDockerUsage?: boolean;
		/** Optional server ID for Docker disk usage query */
		serverId?: string;
	}

	let {
		currentData,
		accumulativeData,
		appName,
		showDockerUsage = true,
		serverId,
	}: DiskMonitorProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	/** Disk usage value from current data */
	let diskUsage = $derived(currentData?.diskUsage ?? 0);
	let diskTotal = $derived(currentData?.diskTotal ?? 0);
	let diskUsedPercentage = $derived(currentData?.diskUsedPercentage ?? 0);

	/** Transform accumulative disk data into UsageGraph-compatible data points */
	let diskGraphData = $derived(
		accumulativeData.map((item) => ({
			timestamp: item.time,
			value: Number(item.value.diskUsage),
		})),
	);
</script>

<!--
  Visual parity: matches Dokploy's Disk Space and Docker Disk Usage cards exactly.
  grid gap-6 lg:grid-cols-2
  Card bg-background
  CardHeader flex flex-row items-center justify-between space-y-0 pb-2
  CardTitle text-sm font-medium
  CardContent: flex flex-col gap-2 w-full
-->
<div class="grid gap-6 lg:grid-cols-2">
	<!-- Disk Space Card -->
	<!--
	  Visual parity: matches Dokploy's "Disk Space" Card exactly.
	  Card bg-background
	  CardHeader flex flex-row items-center justify-between space-y-0 pb-2
	  CardTitle text-sm font-medium "Disk Space"
	  span text-sm text-muted-foreground "Used: X GB / Limit: Y GB"
	  Progress with diskUsedPercentage value
	  DockerDiskChart area chart
	-->
	<Card class="bg-background">
		<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
			<CardTitle class="text-sm font-medium">Disk Space</CardTitle>
		</CardHeader>
		<CardContent>
			<div class="flex flex-col gap-2 w-full">
				<span class="text-sm text-muted-foreground">
					Used: {diskUsage} GB / Limit: {diskTotal} GB
				</span>
				<Progress value={diskUsedPercentage} class="w-[100%]" />
				<UsageGraph
					title="Disk Usage"
					dataLabel="Used"
					unit=" GB"
					data={diskGraphData}
					color="hsl(var(--chart-3))"
					yDomain={[0, diskTotal]}
					minHeight={160}
				/>
			</div>
		</CardContent>
	</Card>

	<!-- Docker Disk Usage Card -->
	{#if showDockerUsage}
		<!--
		  Visual parity: matches Dokploy's "Docker Disk Usage" Card exactly.
		  Card bg-background
		  CardHeader flex flex-row items-center justify-between space-y-0 pb-2
		  CardTitle text-sm font-medium "Docker Disk Usage"
		  CardContent: DockerDiskUsageChart
		-->
		<Card class="bg-background">
			<CardHeader
				class="flex flex-row items-center justify-between space-y-0 pb-2"
			>
				<CardTitle class="text-sm font-medium">
					Docker Disk Usage
				</CardTitle>
			</CardHeader>
			<CardContent>
				<DockerDiskUsageChart {serverId} />
			</CardContent>
		</Card>
	{/if}
</div>
