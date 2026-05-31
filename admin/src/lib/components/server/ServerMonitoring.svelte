<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx

  ServerMonitoring is the main server monitoring dashboard with:
  - Header with "System Monitoring" title
  - Data points and refresh interval selectors
  - Stats cards (Uptime, CPU, Memory, Disk)
  - System Information card
  - ServerCharts grid (CPU, Memory, Disk, Network)

  Visual parity: matches Dokploy's ShowPaidMonitoring exactly --
  same layout structure, same Card pattern, same grid classes,
  same Select controls for data points and refresh interval,
  same stat cards with icon + label + value.

  Props:
    serverId — optional server ID; when omitted, monitors the local/web server
-->

<script lang="ts">
	import {
		useServerMetrics,
		type SystemMetrics,
		type DataPointsOption,
	} from "$lib/api/queries/monitoring";
	import { Spinner } from "$lib/components/shared";
	import ServerCharts from "./ServerCharts.svelte";
	import Clock from "@lucide/svelte/icons/clock";
	import Cpu from "@lucide/svelte/icons/cpu";
	import MemoryStick from "@lucide/svelte/icons/memory-stick";
	import HardDrive from "@lucide/svelte/icons/hard-drive";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServerMonitoringProps {
		/** Server ID to monitor. When omitted, monitors the local/web server */
		serverId?: string;
	}

	let { serverId }: ServerMonitoringProps = $props();

	// ── Constants ────────────────────────────────────────────────────────
	// Maps to: dokploy show-paid-monitoring.tsx REFRESH_INTERVALS and DATA_POINTS_OPTIONS

	const REFRESH_INTERVALS: Record<string, string> = {
		"5000": "5 Seconds",
		"10000": "10 Seconds",
		"20000": "20 Seconds",
		"30000": "30 Seconds",
	};

	const DATA_POINTS_OPTIONS: Record<string, string> = {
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

	let dataPoints = $state<string>("50");
	let refreshInterval = $state<string>("5000");

	// ── Derived ──────────────────────────────────────────────────────────

	let refreshMs = $derived(
		dataPoints === "all" ? undefined : Number(refreshInterval),
	);

	// ── Query ────────────────────────────────────────────────────────────

	const query = useServerMetrics(
		{ serverId, dataPoints: dataPoints as DataPointsOption },
		refreshMs,
	);

	let historicalData = $derived<SystemMetrics[]>(query.data ?? []);
	let metrics = $derived<SystemMetrics | null>(
		historicalData.length > 0
			? historicalData[historicalData.length - 1]
			: null,
	);

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatUptime(seconds: number): string {
		const days = Math.floor(seconds / (24 * 60 * 60));
		const hours = Math.floor((seconds % (24 * 60 * 60)) / (60 * 60));
		const minutes = Math.floor((seconds % (60 * 60)) / 60);
		return `${days}d ${hours}h ${minutes}m`;
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowPaidMonitoring exactly.
  Outer div: space-y-4 pt-5 pb-10 w-full md:px-4
  Select controls use native <select> matching HandleServer.svelte pattern
  with the same Tailwind styling for consistent look.
-->
<div class="space-y-4 pt-5 pb-10 w-full md:px-4">
	<!-- Loading state -->
	{#if query.isLoading}
		<div class="flex h-[400px] w-full items-center justify-center">
			<Spinner size="lg" />
		</div>
	{/if}

	<!-- Error state -->
	{#if query.error}
		<div class="flex min-h-[55vh] w-full items-center justify-center p-4">
			<div class="max-w-xl text-center">
				<p class="mb-2 text-base font-medium leading-none text-muted-foreground">
					Error fetching metrics
				</p>
				<p class="whitespace-pre-line text-sm text-destructive">
					{query.error}
				</p>
			</div>
		</div>
	{/if}

	{#if !query.isLoading && !query.error && metrics}
		<!-- Header with controls -->
		<!--
		  Visual parity: matches Dokploy exactly.
		  flex items-center justify-between flex-wrap gap-2
		  h2 text-2xl font-bold tracking-tight
		-->
		<div class="flex items-center justify-between flex-wrap gap-2">
			<h2 class="text-2xl font-bold tracking-tight">System Monitoring</h2>
			<div class="flex items-center gap-4 flex-wrap">
				<div class="flex items-center gap-2">
					<span class="text-sm text-muted-foreground">Data points:</span>
					<select
						class="flex h-9 w-[180px] rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
						bind:value={dataPoints}
					>
						{#each Object.entries(DATA_POINTS_OPTIONS) as [value, label]}
							<option {value}>{label}</option>
						{/each}
					</select>
				</div>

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

		<!-- Stats Cards -->
		<!--
		  Visual parity: matches Dokploy exactly.
		  grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4
		  Each card: rounded-lg border text-card-foreground shadow-sm p-6
		-->
		<div class="grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4">
			<!-- Uptime -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6">
				<div class="flex items-center gap-2">
					<Clock class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Uptime</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{formatUptime(metrics.uptime || 0)}
				</p>
			</div>

			<!-- CPU Usage -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6">
				<div class="flex items-center gap-2">
					<Cpu class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">CPU Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">{metrics.cpu}%</p>
			</div>

			<!-- Memory Usage -->
			<div class="rounded-lg border text-card-foreground bg-transparent shadow-sm p-6">
				<div class="flex items-center gap-2">
					<MemoryStick class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Memory Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{metrics.mem_used_gb} GB / {metrics.mem_total} GB
				</p>
			</div>

			<!-- Disk Usage -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6">
				<div class="flex items-center gap-2">
					<HardDrive class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Disk Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">{metrics.disk_used}%</p>
			</div>
		</div>

		<!-- System Information -->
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
					<p class="mt-1">{metrics.cpu_model}</p>
					<p class="text-sm text-muted-foreground mt-1">
						{metrics.cpu_physical_cores} Physical Cores ({metrics.cpu_cores}
						Threads) @ {metrics.cpu_speed}GHz
					</p>
				</div>
				<div>
					<h4 class="text-sm font-medium text-muted-foreground">
						Operating System
					</h4>
					<p class="mt-1">{metrics.distro}</p>
					<p class="text-sm text-muted-foreground mt-1">
						Kernel: {metrics.kernel} ({metrics.arch})
					</p>
				</div>
			</div>
		</div>

		<!-- Charts Grid -->
		<ServerCharts data={historicalData} {metrics} />
	{/if}
</div>
