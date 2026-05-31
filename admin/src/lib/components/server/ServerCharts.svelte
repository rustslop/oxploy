<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //! (Charts Grid section — lines 267-273)

  ServerCharts wraps the CPU, Memory, Disk, and Network chart components
  into a 2-column grid layout for a specific server.

  Visual parity: matches Dokploy's "Charts Grid" section exactly --
  grid gap-4 grid-cols-1 md:grid-cols-1 xl:grid-cols-2 with the four
  chart cards: CPUChart, MemoryChart, DiskChart, NetworkChart.

  Props:
    data  — array of SystemMetrics time-series data points
    metrics — the latest single metric snapshot (used for Disk radial chart)
-->

<script lang="ts">
	import type { SystemMetrics } from "$lib/api/queries/monitoring";
	import CpuChart from "$lib/components/shared/CpuChart.svelte";
	import MemoryChart from "$lib/components/shared/MemoryChart.svelte";
	import DiskChart from "$lib/components/shared/DiskChart.svelte";
	import NetworkChart from "$lib/components/shared/NetworkChart.svelte";
	import type { CpuMetric, MemoryMetric, NetworkMetric } from "$lib/components/shared/chart-utils.js";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServerChartsProps {
		/** Array of system metric time-series data points */
		data: SystemMetrics[];
		/** The latest metric snapshot (for disk radial gauge) */
		metrics: SystemMetrics | null;
	}

	let { data, metrics }: ServerChartsProps = $props();

	// ── Derived ──────────────────────────────────────────────────────────

	/** Transform SystemMetrics[] into CpuMetric[] for CpuChart */
	let cpuData = $derived<CpuMetric[]>(
		data.map((d) => ({
			timestamp: d.timestamp,
			cpu: d.cpu,
		})),
	);

	/** Transform SystemMetrics[] into MemoryMetric[] for MemoryChart */
	let memoryData = $derived<MemoryMetric[]>(
		data.map((d) => ({
			timestamp: d.timestamp,
			memUsed: d.mem_used,
			memUsedGB: d.mem_used_gb,
			memTotal: d.mem_total,
		})),
	);

	/** Extract disk values from the latest metrics snapshot */
	let diskUsed = $derived(metrics?.disk_used ?? 0);
	let totalDisk = $derived(metrics?.total_disk ?? 0);

	/** Transform SystemMetrics[] into NetworkMetric[] for NetworkChart */
	let networkData = $derived<NetworkMetric[]>(
		data.map((d) => ({
			timestamp: d.timestamp,
			networkIn: d.network_in,
			networkOut: d.network_out,
		})),
	);
</script>

<!--
  Visual parity: matches Dokploy's Charts Grid section exactly.
  grid gap-4 grid-cols-1 md:grid-cols-1 xl:grid-cols-2
  with CPUChart, MemoryChart, DiskChart, NetworkChart.
-->
<div class="grid gap-4 grid-cols-1 md:grid-cols-1 xl:grid-cols-2">
	<CpuChart data={cpuData} />
	<MemoryChart data={memoryData} />
	<DiskChart {diskUsed} totalDisk={totalDisk} />
	<NetworkChart data={networkData} />
</div>
