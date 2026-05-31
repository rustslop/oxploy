<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-memory-chart.tsx
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/container-memory-chart.tsx
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/memory-chart.tsx

  MemoryChart renders an area chart showing memory usage over time.
  Uses Chart.js with a gradient fill matching Dokploy's recharts AreaChart
  appearance.

  Supports three data shapes:
  - Free-tier Docker stats: MemoryDataPoint[] with used/total bytes
  - Paid-tier container metrics: ContainerMemoryMetric[] with percentage + used/total
  - Paid-tier server metrics: MemoryMetric[] with memUsed/memUsedGB/memTotal

  Visual parity: matches Dokploy's memory charts exactly — same area chart
  with gradient fill (chart-2 color), same legend at bottom, same tooltip
  style, same YAxis formatting.

  Props:
    data         — array of memory data points (MemoryDataPoint, ContainerMemoryMetric, or MemoryMetric)
    memoryLimit  — optional memory limit in GB for free-tier YAxis domain
    showCard     — whether to wrap in a Card (paid-tier style), defaults to false
    class        — optional additional CSS class
-->

<script lang="ts">
	import { onMount } from "svelte";
	import { Line } from "svelte-chartjs";
	import {
		Chart as ChartJS,
		Title,
		Tooltip,
		Legend,
		LineElement,
		LinearScale,
		PointElement,
		CategoryScale,
		Filler,
		type ChartData,
		type ChartOptions,
	} from "chart.js";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { cn } from "$lib/utils.js";
	import {
		formatTimestamp,
		formatMemoryValue,
		convertMemoryToBytes,
		type MemoryDataPoint,
		type MemoryMetric,
	} from "$lib/components/shared/chart-utils.js";

	ChartJS.register(
		Title,
		Tooltip,
		Legend,
		LineElement,
		LinearScale,
		PointElement,
		CategoryScale,
		Filler,
	);

	// ── Types ────────────────────────────────────────────────────────────

	/** Paid-tier container memory metric */
	export interface ContainerMemoryMetric {
		timestamp: string;
		/** Memory usage percentage (0-100) */
		percentage: number;
		/** Used memory value */
		used: number;
		/** Total memory value */
		total: number;
		/** Unit string for used (e.g. "MB", "GB") */
		usedUnit: string;
		/** Unit string for total */
		totalUnit: string;
	}

	export type MemoryDataInput =
		| MemoryDataPoint[]
		| ContainerMemoryMetric[]
		| MemoryMetric[];

	export interface MemoryChartProps {
		/** Array of memory data points */
		data: MemoryDataInput;
		/** Memory limit in GB (free-tier Docker stats) */
		memoryLimit?: number;
		/** Whether to wrap in a Card with header (paid-tier style) */
		showCard?: boolean;
		/** Optional additional CSS class */
		class?: string;
	}

	let {
		data,
		memoryLimit = 0,
		showCard = false,
		class: className,
	}: MemoryChartProps = $props();

	let chart: any = $state(null);

	// ── Detect data shape ────────────────────────────────────────────────

	type DataShape = "free-docker" | "paid-container" | "paid-server";

	let dataShape: DataShape = $derived.by(() => {
		if (data.length === 0) return "free-docker";
		const first = data[0] as any;
		// ContainerMemoryMetric has 'percentage' and 'usedUnit'
		if ("percentage" in first && "usedUnit" in first) return "paid-container";
		// MemoryMetric has 'memUsed' and 'memUsedGB'
		if ("memUsed" in first && "memUsedGB" in first) return "paid-server";
		// MemoryDataPoint has value.used / value.total
		return "free-docker";
	});

	// ── Format data for display ──────────────────────────────────────────

	interface FormattedPoint {
		label: string;
		value: number;
		usageText: string;
	}

	let formatted: FormattedPoint[] = $derived.by(() => {
		const shape = dataShape;
		return (data as any[]).map((item: any) => {
			if (shape === "free-docker") {
				const dp = item as MemoryDataPoint;
				const usedBytes = typeof dp.value.used === "string"
					? convertMemoryToBytes(dp.value.used)
					: Number(dp.value.used);
				return {
					label: formatTimestamp(dp.time),
					value: Number((usedBytes / 1024 ** 3).toFixed(2)),
					usageText: `${(usedBytes / 1024 ** 3).toFixed(2)} GB`,
				};
			}
			if (shape === "paid-container") {
				const cm = item as ContainerMemoryMetric;
				return {
					label: formatTimestamp(cm.timestamp),
					value: cm.percentage,
					usageText: `${formatMemoryValue(cm.used)}${cm.usedUnit} / ${formatMemoryValue(cm.total)}${cm.totalUnit}`,
				};
			}
			// paid-server
			const sm = item as MemoryMetric;
			return {
				label: formatTimestamp(sm.timestamp),
				value: sm.memUsed,
				usageText: `${sm.memUsedGB} GB / ${sm.memTotal} GB`,
			};
		});
	});

	let latestPoint = $derived(
		formatted[formatted.length - 1] ?? {
			label: "",
			value: 0,
			usageText: "0 / 0 B",
		},
	);

	// ── Chart data ───────────────────────────────────────────────────────

	let chartData = $derived<ChartData<"line">>({
		labels: formatted.map((p) => p.label),
		datasets: [
			{
				label: "Memory",
				data: formatted.map((p) => p.value),
				fill: true,
				borderColor: "hsl(var(--chart-2))",
				backgroundColor: "hsla(var(--chart-2), 0.1)",
				tension: 0.4,
				borderWidth: 2,
				pointRadius: 0,
				pointHoverRadius: 4,
				pointHoverBackgroundColor: "hsl(var(--chart-2))",
			},
		],
	});

	// ── Chart options ────────────────────────────────────────────────────

	let chartOptions: ChartOptions<"line"> = $derived.by(() => {
		const shape = dataShape;
		const yTickFormat =
			shape === "free-docker"
				? (value: any) => `${value} GB`
				: (value: any) => `${value}%`;

		const yMax =
			shape === "free-docker"
				? memoryLimit > 0
					? +memoryLimit.toFixed(2)
					: undefined
				: 100;

		return {
			responsive: true,
			maintainAspectRatio: false,
			interaction: {
				mode: "index",
				intersect: false,
			},
			plugins: {
				legend: {
					display: true,
					position: "bottom" as const,
					align: "center" as const,
					labels: {
						usePointStyle: true,
						pointStyle: "circle",
						padding: 16,
					},
				},
				tooltip: {
					backgroundColor: "hsl(var(--background))",
					titleColor: "hsl(var(--foreground))",
					bodyColor: "hsl(var(--foreground))",
					borderColor: "hsl(var(--border))",
					borderWidth: 1,
					padding: 12,
					displayColors: true,
					callbacks: {
						label: (ctx: any) => {
							const point = formatted[ctx.dataIndex];
							if (!point) return "";
							if (shape === "free-docker") {
								return `Memory: ${point.value} GB`;
							}
							return `Memory: ${point.value}% (${point.usageText})`;
						},
					},
				},
			},
			scales: {
				x: {
					display: true,
					grid: { display: false },
					ticks: {
						maxRotation: 0,
						maxTicksLimit: 8,
						font: { size: 11 },
					},
				},
				y: {
					display: true,
					min: 0,
					...(yMax !== undefined ? { max: yMax } : {}),
					grid: {
						color: "hsl(var(--border) / 0.5)",
					},
					ticks: {
						callback: yTickFormat as any,
						font: { size: 11 },
					},
				},
			},
		};
	});

	// ── Gradient fills on mount ──────────────────────────────────────────
	// Matches Dokploy's linearGradient: 5% stop at 0.8 opacity, 95% at 0.1
	onMount(() => {
		if (!chart) return;
		const ctx = chart.ctx;
		const chartArea = chart.chartArea;
		if (!chartArea) return;

		const gradient = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
		gradient.addColorStop(0.05, "hsla(var(--chart-2), 0.8)");
		gradient.addColorStop(0.95, "hsla(var(--chart-2), 0.1)");

		chartData = {
			...chartData,
			datasets: [{ ...chartData.datasets[0], backgroundColor: gradient }],
		};
	});
</script>

<!--
  Visual parity: matches Dokploy's memory chart Card wrapper exactly.
  Paid-tier uses Card with CardHeader (border-b py-5) and CardContent
  (px-2 pt-4 sm:px-6 sm:pt-6). Free-tier uses bare chart div.
-->
{#if showCard}
	<!-- @render Visual parity: paid/servers/memory-chart.tsx and paid/container/container-memory-chart.tsx -->
	<Card class="bg-transparent">
		<CardHeader class="border-b py-5">
			<CardTitle>Memory</CardTitle>
			<CardDescription>Memory Usage: {latestPoint.usageText}</CardDescription>
		</CardHeader>
		<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
			<div class={cn("aspect-auto h-[250px] w-full", className)}>
				{#if data.length > 0}
					<Line bind:chart data={chartData} options={chartOptions} />
				{:else}
					<p class="text-xs text-muted-foreground mt-4">No memory data available.</p>
				{/if}
			</div>
		</CardContent>
	</Card>
{:else}
	<!-- @render Visual parity: free/container/docker-memory-chart.tsx (mt-4 h-[10rem] w-full) -->
	<div class={cn("mt-4 h-[10rem] w-full", className)}>
		{#if data.length > 0}
			<Line bind:chart data={chartData} options={chartOptions} />
		{:else}
			<p class="text-xs text-muted-foreground">No memory data available.</p>
		{/if}
	</div>
{/if}
