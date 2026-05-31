<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //!          (Stats Cards section + Charts Grid + System Information — full panel)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //!          (free-tier monitoring with CPU, Memory, Disk, Network cards)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx
  //!          (home page stats overview)

  ServerStats is a complete server statistics panel that aggregates:
  1. Stat cards grid (Uptime, CPU, Memory, Disk) using the StatCard component
  2. System Information card with CPU and OS details
  3. UsageGraph charts grid (CPU, Memory, Network usage over time)

  Visual parity: matches Dokploy's ShowPaidMonitoring layout exactly:
    - Header with title + data point/refresh interval selectors
    - Stats cards in "grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4"
    - System Information in "rounded-lg border text-card-foreground shadow-sm p-6"
    - Charts in "grid gap-4 grid-cols-1 md:grid-cols-1 xl:grid-cols-2"

  Props:
    serverId — optional server ID; when omitted, monitors the local/web server
-->

<script lang="ts">
	import {
		useServerMetrics,
		useHostMetrics,
		type SystemMetrics,
		type DataPointsOption,
		type RefreshIntervalOption,
		type HostMetrics,
	} from "$lib/api/queries/monitoring";
	import { Spinner } from "$lib/components/shared";
	import StatCard from "./StatCard.svelte";
	import UsageGraph from "./UsageGraph.svelte";
	import type { DataPoint } from "./UsageGraph.svelte";
	import Clock from "@lucide/svelte/icons/clock";
	import Cpu from "@lucide/svelte/icons/cpu";
	import MemoryStick from "@lucide/svelte/icons/memory-stick";
	import HardDrive from "@lucide/svelte/icons/hard-drive";
	import { CHART_COLORS } from "$lib/components/shared/chart-utils";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServerStatsProps {
		/** Server ID to monitor. When omitted, monitors the local/web server */
		serverId?: string;
		/** Whether to show the system information card (default true) */
		showSystemInfo?: boolean;
		/** Whether to show the usage graphs section (default true) */
		showGraphs?: boolean;
		/** Whether to show the data point and refresh interval controls (default true) */
		showControls?: boolean;
		/** Additional CSS class */
		class?: string;
	}

	let {
		serverId,
		showSystemInfo = true,
		showGraphs = true,
		showControls = true,
		class: className,
	}: ServerStatsProps = $props();

	// ── Constants ────────────────────────────────────────────────────────

	const REFRESH_INTERVALS: Record<RefreshIntervalOption, string> = {
		"5000": "5 Seconds",
		"10000": "10 Seconds",
		"20000": "20 Seconds",
		"30000": "30 Seconds",
	};

	const DATA_POINTS_OPTIONS: Record<DataPointsOption, string> = {
		"50": "50 points",
		"200": "200 points",
		"500": "500 points",
		"800": "800 points",
		"1200": "1200 points",
		"1600": "1600 points",
		"2000": "2000 points",
		all: "All points",
	};

	// ── State ────────────────────────────────────────────────────────────

	let dataPoints = $state<DataPointsOption>("50");
	let refreshInterval = $state<RefreshIntervalOption>("5000");

	// ── Derived ──────────────────────────────────────────────────────────

	let refreshMs = $derived(
		dataPoints === "all" ? undefined : Number(refreshInterval),
	);

	// ── Queries ──────────────────────────────────────────────────────────

	/** Historical time-series metrics for charts */
	const metricsQuery = useServerMetrics(
		{ serverId, dataPoints },
		refreshMs,
	);

	/** Current host snapshot for quick stat display */
	const hostQuery = useHostMetrics();

	// ── Derived data ─────────────────────────────────────────────────────

	let historicalData = $derived<SystemMetrics[]>(
		metricsQuery.data ?? [],
	);

	let latestMetrics = $derived<SystemMetrics | null>(
		historicalData.length > 0
			? historicalData[historicalData.length - 1]
			: null,
	);

	let host = $derived<HostMetrics | null>(hostQuery.data ?? null);

	// ── Chart data transformations ───────────────────────────────────────

	let cpuChartData = $derived<DataPoint[]>(
		historicalData.map((d) => ({
			timestamp: d.timestamp,
			value: d.cpu,
		})),
	);

	let memoryChartData = $derived<DataPoint[]>(
		historicalData.map((d) => ({
			timestamp: d.timestamp,
			value: d.mem_used,
		})),
	);

	let networkChartData = $derived<DataPoint[]>(
		historicalData.map((d) => ({
			timestamp: d.timestamp,
			value: d.network_in,
			secondaryValue: d.network_out,
		})),
	);

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatUptime(seconds: number): string {
		const days = Math.floor(seconds / (24 * 60 * 60));
		const hours = Math.floor((seconds % (24 * 60 * 60)) / (60 * 60));
		const minutes = Math.floor((seconds % (60 * 60)) / 60);
		return `${days}d ${hours}h ${minutes}m`;
	}

	/** Resolve CPU percent from either time-series or host snapshot */
	let cpuPercent = $derived(
		latestMetrics?.cpu ?? host?.cpu_percent ?? 0,
	);

	/** Resolve memory used GB string */
	let memUsedGb = $derived(
		latestMetrics?.mem_used_gb ??
			(host ? (host.memory_used_bytes / (1024 ** 3)).toFixed(1) : "0"),
	);

	/** Resolve memory total GB string */
	let memTotalGb = $derived(
		latestMetrics?.mem_total ??
			(host ? (host.memory_total_bytes / (1024 ** 3)).toFixed(1) : "0"),
	);

	/** Resolve disk used percent */
	let diskPercent = $derived(
		latestMetrics?.disk_used ??
			(host && host.disk_total_bytes > 0
				? Math.round((host.disk_used_bytes / host.disk_total_bytes) * 100)
				: 0),
	);

	/** Resolve uptime seconds */
	let uptimeSeconds = $derived(
		latestMetrics?.uptime ?? host?.uptime_secs ?? 0,
	);
</script>

<!--
  Visual parity: matches Dokploy's ShowPaidMonitoring layout exactly.
  Outer div: space-y-4 w-full
-->
<div class="space-y-4 w-full {className}">
	<!-- Loading state -->
	{#if metricsQuery.isLoading && hostQuery.isLoading}
		<div class="flex h-[400px] w-full items-center justify-center">
			<Spinner size="lg" />
		</div>
	{/if}

	<!-- Error state -->
	{#if metricsQuery.error && hostQuery.error}
		<div class="flex min-h-[55vh] w-full items-center justify-center p-4">
			<div class="max-w-xl text-center">
				<p class="mb-2 text-base font-medium leading-none text-muted-foreground">
					Error fetching metrics
				</p>
				<p class="whitespace-pre-line text-sm text-destructive">
					{metricsQuery.error}
				</p>
			</div>
		</div>
	{/if}

	{#if !(metricsQuery.isLoading && hostQuery.isLoading) && !(metricsQuery.error && hostQuery.error)}
		<!-- Header with controls -->
		{#if showControls}
			<!--
			  Visual parity: matches Dokploy exactly.
			  flex items-center justify-between flex-wrap gap-2
			  h2 text-2xl font-bold tracking-tight
			-->
			<div class="flex items-center justify-between flex-wrap gap-2">
				<h2 class="text-2xl font-bold tracking-tight">Server Statistics</h2>
				<div class="flex items-center gap-4 flex-wrap">
					<div>
						<span class="text-sm text-muted-foreground">Data points:</span>
						<select
							class="ml-1 h-8 w-[180px] rounded-lg border border-input bg-transparent px-2.5 py-1 text-sm shadow-xs focus-visible:ring-3 focus-visible:outline-none"
							value={dataPoints}
							onchange={(e) => {
								dataPoints = (e.target as HTMLSelectElement).value as DataPointsOption;
							}}
						>
							{#each Object.entries(DATA_POINTS_OPTIONS) as [val, label]}
								<option value={val}>{label}</option>
							{/each}
						</select>
					</div>

					<div>
						<span class="text-sm text-muted-foreground">Refresh interval:</span>
						<select
							class="ml-1 h-8 w-[180px] rounded-lg border border-input bg-transparent px-2.5 py-1 text-sm shadow-xs focus-visible:ring-3 focus-visible:outline-none"
							value={refreshInterval}
							onchange={(e) => {
								refreshInterval = (e.target as HTMLSelectElement).value as RefreshIntervalOption;
							}}
						>
							{#each Object.entries(REFRESH_INTERVALS) as [val, label]}
								<option value={val}>{label}</option>
							{/each}
						</select>
					</div>
				</div>
			</div>
		{/if}

		<!-- Stats Cards Grid -->
		<!--
		  Visual parity: matches Dokploy exactly.
		  grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4
		  Each card: rounded-lg border text-card-foreground shadow-sm p-6
		-->
		<div class="grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4">
			<!-- Uptime -->
			<StatCard
				label="Uptime"
				value={formatUptime(uptimeSeconds)}
				icon={Clock}
				loading={metricsQuery.isLoading}
			/>

			<!-- CPU Usage -->
			<StatCard
				label="CPU Usage"
				value={`${cpuPercent}%`}
				icon={Cpu}
				loading={metricsQuery.isLoading}
			/>

			<!-- Memory Usage -->
			<StatCard
				label="Memory Usage"
				value="{memUsedGb} GB / {memTotalGb} GB"
				icon={MemoryStick}
				loading={metricsQuery.isLoading}
				class="bg-transparent"
			/>

			<!-- Disk Usage -->
			<StatCard
				label="Disk Usage"
				value={`${diskPercent}%`}
				icon={HardDrive}
				loading={metricsQuery.isLoading}
			/>
		</div>

		<!-- System Information -->
		{#if showSystemInfo && latestMetrics}
			<!--
			  Visual parity: matches Dokploy exactly.
			  rounded-lg border text-card-foreground shadow-sm p-6
			  h3 text-lg font-medium mb-4
			  grid gap-4 md:grid-cols-2
			-->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6">
				<h3 class="text-lg font-medium mb-4">System Information</h3>
				<div class="grid gap-4 md:grid-cols-2">
					<div>
						<h4 class="text-sm font-medium text-muted-foreground">CPU</h4>
						<p class="mt-1">{latestMetrics.cpu_model}</p>
						<p class="text-sm text-muted-foreground mt-1">
							{latestMetrics.cpu_physical_cores} Physical Cores ({latestMetrics.cpu_cores}
							Threads) @ {latestMetrics.cpu_speed}GHz
						</p>
					</div>
					<div>
						<h4 class="text-sm font-medium text-muted-foreground">
							Operating System
						</h4>
						<p class="mt-1">{latestMetrics.distro}</p>
						<p class="text-sm text-muted-foreground mt-1">
							Kernel: {latestMetrics.kernel} ({latestMetrics.arch})
						</p>
					</div>
				</div>
			</div>
		{/if}

		<!-- Usage Graphs Grid -->
		{#if showGraphs}
			<!--
			  Visual parity: matches Dokploy's Charts Grid section exactly.
			  grid gap-4 grid-cols-1 md:grid-cols-1 xl:grid-cols-2
			  with CPU, Memory, Network charts.
			-->
			<div class="grid gap-4 grid-cols-1 md:grid-cols-1 xl:grid-cols-2">
				<!-- CPU Chart -->
				<UsageGraph
					title="CPU"
					dataLabel="CPU"
					data={cpuChartData}
					color={CHART_COLORS.chart1}
					unit="%"
					yDomain={[0, 100]}
					loading={metricsQuery.isLoading}
				/>

				<!-- Memory Chart -->
				<UsageGraph
					title="Memory"
					dataLabel="Memory"
					data={memoryChartData}
					color={CHART_COLORS.chart2}
					unit="%"
					yDomain={[0, 100]}
					loading={metricsQuery.isLoading}
				/>

				<!-- Network Chart (dual series: in + out) -->
				<UsageGraph
					title="Network"
					dataLabel="Network In"
					secondaryDataLabel="Network Out"
					data={networkChartData}
					color={CHART_COLORS.chart3}
					secondaryColor={CHART_COLORS.chart4}
					unit=" KB/s"
					loading={metricsQuery.isLoading}
				/>
			</div>
		{/if}
	{/if}
</div>
