<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //! (Full monitoring dashboard with charts grid — the historical view)
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/show-paid-container-monitoring.tsx
  //! (Container monitoring with stats cards and charts)
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //! (Free-tier container monitoring with accumulative data and charts)
  //!
  //! Oxploy extension: StatsHistory combines Dokploy's monitoring dashboard
  //! with a time-range picker (1h, 6h, 24h, 7d, 30d) for selecting the
  //! historical window. This provides a unified view that works across both
  //! free-tier (Docker stats) and paid-tier (server metrics) data sources.

  StatsHistory is the main historical stats viewer that shows:
  - A TimeRangePicker for selecting the time window (1h, 6h, 24h, 7d, 30d)
  - A grid of stat cards showing current values (CPU, Memory, Network, Block I/O)
  - A grid of charts showing historical trends for each metric
  - A refresh interval selector matching Dokploy's pattern
  - System Information section (for server-level monitoring)

  Visual parity: matches Dokploy's ShowPaidMonitoring and ContainerFreeMonitoring
  layouts exactly — same grid layout, same Card structure, same stats cards,
  same chart placement, same header with controls.

  Props:
    appName       — application name to monitor (for container-level stats)
    serverId      — optional server ID (for server-level monitoring)
    mode          — "container" for Docker stats, "server" for server metrics
-->

<script lang="ts">
	import {
		useServerMetrics,
		useContainerMetrics,
		type SystemMetrics,
		type ContainerMetrics,
		type DataPointsOption,
	} from "$lib/api/queries/monitoring";
	import {
		Spinner,
	} from "$lib/components/shared";
	import type { CpuMetric, MemoryMetric, NetworkMetric } from "$lib/components/shared/chart-utils.js";
	import {
		Card,
		CardContent,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { cn } from "$lib/utils.js";
	import TimeRangePicker, {
		type TimeRange,
	} from "./TimeRangePicker.svelte";
	import CpuChart from "./CpuChart.svelte";
	import MemoryChart from "./MemoryChart.svelte";
	import NetworkChart from "./NetworkChart.svelte";
	import Cpu from "@lucide/svelte/icons/cpu";
	import MemoryStick from "@lucide/svelte/icons/memory-stick";
	import HardDrive from "@lucide/svelte/icons/hard-drive";
	import Network from "@lucide/svelte/icons/network";
	import Clock from "@lucide/svelte/icons/clock";
	import Activity from "@lucide/svelte/icons/activity";

	// ── Types ────────────────────────────────────────────────────────────

	/** Monitoring mode: container-level (Docker stats) or server-level */
	export type MonitoringMode = "container" | "server";

	export interface StatsHistoryProps {
		/** Application name to monitor (for container-level stats) */
		appName?: string;
		/** Server ID for server-level monitoring */
		serverId?: string;
		/** Monitoring mode */
		mode?: MonitoringMode;
		/** Optional additional CSS class */
		class?: string;
	}

	let {
		appName,
		serverId,
		mode = "server",
		class: className,
	}: StatsHistoryProps = $props();

	// ── Constants ────────────────────────────────────────────────────────
	// Maps to: Dokploy show-paid-monitoring.tsx REFRESH_INTERVALS

	const REFRESH_INTERVALS: Record<string, string> = {
		"5000": "5 Seconds",
		"10000": "10 Seconds",
		"20000": "20 Seconds",
		"30000": "30 Seconds",
	};

	/**
	 * Maps time ranges to data-points values for the API.
	 * Longer time ranges request more data points for appropriate resolution.
	 */
	const TIME_RANGE_TO_DATA_POINTS: Record<TimeRange, DataPointsOption> = {
		"1h": "200",
		"6h": "500",
		"24h": "800",
		"7d": "1600",
		"30d": "all",
	};

	// ── State ────────────────────────────────────────────────────────────

	let selectedRange = $state<TimeRange>("1h");
	let refreshInterval = $state<string>("10000");

	// ── Derived ──────────────────────────────────────────────────────────

	let dataPoints = $derived<DataPointsOption>(
		TIME_RANGE_TO_DATA_POINTS[selectedRange],
	);

	let refreshMs = $derived(Number(refreshInterval));

	// ── Queries ──────────────────────────────────────────────────────────

	const serverQuery = useServerMetrics(
		{ serverId, dataPoints },
		refreshMs,
	);

	// Server-level derived data
	let serverData = $derived<SystemMetrics[]>(serverQuery.data ?? []);
	let latestServer = $derived<SystemMetrics | null>(
		serverData.length > 0 ? serverData[serverData.length - 1] : null,
	);

	// Map SystemMetrics[] to chart-specific data types for the monitoring-area charts
	let cpuChartData = $derived<CpuMetric[]>(
		serverData.map((m) => ({ timestamp: m.timestamp, cpu: m.cpu })),
	);

	let memoryChartData = $derived<MemoryMetric[]>(
		serverData.map((m) => ({
			timestamp: m.timestamp,
			memUsed: m.mem_used,
			memUsedGB: m.mem_used_gb,
			memTotal: m.mem_total,
		})),
	);

	let networkChartData = $derived<NetworkMetric[]>(
		serverData.map((m) => ({
			timestamp: m.timestamp,
			networkIn: m.network_in,
			networkOut: m.network_out,
		})),
	);

	// Container-level derived data
	const containerQuery = useContainerMetrics();
	let containerData = $derived<ContainerMetrics[]>(
		containerQuery.data ?? [],
	);

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatUptime(seconds: number): string {
		const days = Math.floor(seconds / (24 * 60 * 60));
		const hours = Math.floor((seconds % (24 * 60 * 60)) / (60 * 60));
		const minutes = Math.floor((seconds % (60 * 60)) / 60);
		return `${days}d ${hours}h ${minutes}m`;
	}

	/** Convert bytes to GB with 1 decimal place */
	function bytesToGB(bytes: number): string {
		return (bytes / 1024 ** 3).toFixed(1);
	}

	function handleRangeChange(range: TimeRange): void {
		selectedRange = range;
	}
</script>

<!--
  Visual parity: matches Dokploy's monitoring dashboard layout exactly.
  Outer div: space-y-4 pb-10
  Header: flex items-center justify-between flex-wrap gap-2
  h2: text-2xl font-bold tracking-tight
  Stats grid: grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4
  Charts grid: grid gap-4 grid-cols-1 xl:grid-cols-2
-->
<div class={cn("space-y-4 pb-10 w-full md:px-4", className)}>
	{#if mode === "server" && serverQuery.isLoading}
		<div class="flex h-[400px] w-full items-center justify-center">
			<Spinner size="lg" />
		</div>
	{/if}

	{#if mode === "server" && serverQuery.error}
		<div class="flex min-h-[55vh] w-full items-center justify-center p-4">
			<div class="max-w-xl text-center">
				<p class="mb-2 text-base font-medium leading-none text-muted-foreground">
					Error fetching metrics
				</p>
				<p class="whitespace-pre-line text-sm text-destructive">
					{serverQuery.error}
				</p>
			</div>
		</div>
	{/if}

	{#if mode === "server" && !serverQuery.isLoading && !serverQuery.error && latestServer}
		<!-- Header with TimeRangePicker and refresh interval -->
		<!--
		  Visual parity: matches Dokploy's ShowPaidMonitoring header exactly.
		  flex items-center justify-between flex-wrap gap-2
		  h2 text-2xl font-bold tracking-tight
		  Controls: flex items-center gap-4 flex-wrap
		-->
		<div class="flex items-center justify-between flex-wrap gap-2">
			<h2 class="text-2xl font-bold tracking-tight">
				{mode === "server" ? "System Monitoring" : "Container Monitoring"}
			</h2>
			<div class="flex items-center gap-4 flex-wrap">
				<TimeRangePicker value={selectedRange} onChange={handleRangeChange} />

				<div class="flex items-center gap-2">
					<span class="text-sm text-muted-foreground">Refresh interval:</span>
					<select
						class="flex h-9 w-[180px] rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
						bind:value={refreshInterval}
					>
						{#each Object.entries(REFRESH_INTERVALS) as [value, label]}
							<option {value}>{label}</option>
						{/each}
					</select>
				</div>
			</div>
		</div>

		<!-- Server Stats Cards -->
		<!--
		  Visual parity: matches Dokploy's stats cards grid exactly.
		  grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4
		  Each card: rounded-lg border text-card-foreground shadow-sm p-6
		  Icon: h-4 w-4 text-muted-foreground
		  Label: text-sm font-medium
		  Value: mt-2 text-2xl font-bold
		-->
		<div class="grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4">
			<!-- Uptime -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6">
				<div class="flex items-center gap-2">
					<Clock class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Uptime</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{formatUptime(latestServer.uptime || 0)}
				</p>
			</div>

			<!-- CPU Usage -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6">
				<div class="flex items-center gap-2">
					<Cpu class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">CPU Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">{latestServer.cpu}%</p>
			</div>

			<!-- Memory Usage -->
			<div class="rounded-lg border text-card-foreground bg-transparent shadow-sm p-6">
				<div class="flex items-center gap-2">
					<MemoryStick class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Memory Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{latestServer.mem_used_gb} GB / {latestServer.mem_total} GB
				</p>
			</div>

			<!-- Disk Usage -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6">
				<div class="flex items-center gap-2">
					<HardDrive class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Disk Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">{latestServer.disk_used}%</p>
			</div>
		</div>

		<!-- System Information -->
		<!--
		  Visual parity: matches Dokploy's System Information card exactly.
		  rounded-lg border text-card-foreground shadow-sm p-6
		  h3 text-lg font-medium mb-4
		  grid gap-4 md:grid-cols-2
		-->
		<div class="rounded-lg border text-card-foreground shadow-sm p-6">
			<h3 class="text-lg font-medium mb-4">System Information</h3>
			<div class="grid gap-4 md:grid-cols-2">
				<div>
					<h4 class="text-sm font-medium text-muted-foreground">CPU</h4>
					<p class="mt-1">{latestServer.cpu_model}</p>
					<p class="text-sm text-muted-foreground mt-1">
						{latestServer.cpu_physical_cores} Physical Cores ({latestServer.cpu_cores}
						Threads) @ {latestServer.cpu_speed}GHz
					</p>
				</div>
				<div>
					<h4 class="text-sm font-medium text-muted-foreground">
						Operating System
					</h4>
					<p class="mt-1">{latestServer.distro}</p>
					<p class="text-sm text-muted-foreground mt-1">
						Kernel: {latestServer.kernel} ({latestServer.arch})
					</p>
				</div>
			</div>
		</div>

		<!-- Server Charts Grid -->
		<!--
		  Visual parity: matches Dokploy's chart grid exactly.
		  grid gap-4 grid-cols-1 xl:grid-cols-2
		  Each chart wrapped in Card with:
		    CardHeader border-b py-5, CardTitle + CardDescription
		    CardContent px-2 pt-4 sm:px-6 sm:pt-6
		    ChartContainer aspect-auto h-[250px] w-full
		-->
		<div class="grid gap-4 grid-cols-1 xl:grid-cols-2">
			<!-- CPU Chart -->
			<Card class="bg-transparent">
				<CardHeader class="border-b py-5">
					<CardTitle>CPU</CardTitle>
					<p class="text-sm text-muted-foreground">
						CPU Usage: {latestServer.cpu}%
					</p>
				</CardHeader>
				<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
					<CpuChart
						data={serverData}
						class="aspect-auto h-[250px] w-full"
					/>
				</CardContent>
			</Card>

			<!-- Memory Chart -->
			<Card class="bg-transparent">
				<CardHeader class="border-b py-5">
					<CardTitle>Memory</CardTitle>
					<p class="text-sm text-muted-foreground">
						Memory Usage: {latestServer.mem_used_gb} GB of {latestServer.mem_total} GB ({latestServer.mem_used}%)
					</p>
				</CardHeader>
				<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
					<MemoryChart
						chartData={serverData}
						class="aspect-auto h-[250px] w-full"
					/>
				</CardContent>
			</Card>

			<!-- Network Chart -->
			<Card class="bg-transparent">
				<CardHeader class="border-b py-5">
					<CardTitle>Network</CardTitle>
					<p class="text-sm text-muted-foreground">
						Network Traffic: ↑ {latestServer.network_out} KB/s ↓ {latestServer.network_in} KB/s
					</p>
				</CardHeader>
				<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
					<NetworkChart
						data={serverData}
						class="aspect-auto h-[250px] w-full"
					/>
				</CardContent>
			</Card>

			<!-- Disk Chart (radial) -->
			<Card class="bg-transparent">
				<CardHeader class="border-b py-5">
					<CardTitle>Disk</CardTitle>
					<p class="text-sm text-muted-foreground">Storage Space</p>
				</CardHeader>
				<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
					<div class="flex flex-col items-center gap-2">
						<div class="text-4xl font-bold">
							{latestServer.disk_used.toFixed(1)}%
						</div>
						<div class="flex items-center gap-2 text-sm">
							<HardDrive class="h-4 w-4" />
							<span class="font-medium">
								{((latestServer.total_disk * latestServer.disk_used) / 100).toFixed(1)} GB used
							</span>
						</div>
						<span class="text-sm text-muted-foreground">
							Of {latestServer.total_disk.toFixed(1)} GB total
						</span>
					</div>
				</CardContent>
			</Card>
		</div>
	{/if}

	{#if mode === "container"}
		<!-- Container Stats Cards -->
		<!--
		  Visual parity: matches Dokploy's ContainerPaidMonitoring exactly.
		  Header: flex items-center justify-between flex-wrap gap-2
		  h2 text-2xl font-bold tracking-tight
		  Stats grid: grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4
		  Each card: rounded-lg border p-6 bg-transparent
		-->
		<div class="flex items-center justify-between flex-wrap gap-2">
			<h2 class="text-2xl font-bold tracking-tight">Container Monitoring</h2>
			<TimeRangePicker value={selectedRange} onChange={handleRangeChange} />
		</div>

		{#if containerData.length > 0}
			{@const latest = containerData[containerData.length - 1]}
			<div class="grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4">
				<!-- CPU -->
				<div class="rounded-lg border p-6 bg-transparent">
					<div class="flex items-center gap-2">
						<Cpu class="h-4 w-4 text-muted-foreground" />
						<h3 class="text-sm font-medium">CPU Usage</h3>
					</div>
					<p class="mt-2 text-2xl font-bold">
						{latest.cpu_percent.toFixed(1)}%
					</p>
				</div>

				<!-- Memory -->
				<div class="rounded-lg border p-6 bg-transparent">
					<div class="flex items-center gap-2">
						<MemoryStick class="h-4 w-4 text-muted-foreground" />
						<h3 class="text-sm font-medium">Memory Usage</h3>
					</div>
					<p class="mt-2 text-2xl font-bold">
						{latest.memory_limit_bytes > 0
							? ((latest.memory_bytes / latest.memory_limit_bytes) * 100).toFixed(1)
							: "0"}%
					</p>
					<p class="mt-1 text-sm text-muted-foreground">
						{bytesToGB(latest.memory_bytes)} GB / {bytesToGB(latest.memory_limit_bytes)} GB
					</p>
				</div>

				<!-- Network -->
				<div class="rounded-lg border p-6 bg-transparent">
					<div class="flex items-center gap-2">
						<Network class="h-4 w-4 text-muted-foreground" />
						<h3 class="text-sm font-medium">Network I/O</h3>
					</div>
					<p class="mt-2 text-2xl font-bold">
						{bytesToGB(latest.network_rx_bytes)} GB / {bytesToGB(latest.network_tx_bytes)} GB
					</p>
				</div>

				<!-- Container Info -->
				<div class="rounded-lg border p-6 bg-transparent">
					<div class="flex items-center gap-2">
						<Activity class="h-4 w-4 text-muted-foreground" />
						<h3 class="text-sm font-medium">Container</h3>
					</div>
					<p class="mt-2 text-2xl font-bold truncate" title={latest.name}>
						{latest.name || latest.container_id.substring(0, 12)}
					</p>
				</div>
			</div>
		{:else if containerQuery.isLoading}
			<div class="flex h-[200px] w-full items-center justify-center">
				<Spinner size="lg" />
			</div>
		{:else}
			<div class="flex h-[200px] w-full items-center justify-center text-muted-foreground">
				No container metrics available.
			</div>
		{/if}
	{/if}
</div>
