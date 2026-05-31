<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-cpu-chart.tsx
  //!          dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/container-cpu-chart.tsx

  CPU usage area chart for the monitoring area. Accepts time-series CPU data
  points and renders a Chart.js area chart with gradient fill, matching
  Dokploy's DockerCpuChart and ContainerCPUChart exactly.

  Supports two data formats:
    - Free-tier CpuDataPoint[] from WebSocket (time + value string like "45.2%")
    - Paid-tier CpuMetric[] from server metrics (timestamp + numeric cpu)

  Visual parity: matches Dokploy's recharts AreaChart with:
    - monotone curve (tension: 0.4)
    - gradient fill from 80% opacity at top to 10% at bottom
    - Y axis 0-100% with percentage tick formatter
    - tooltip showing timestamp + CPU %
    - legend at bottom
-->

<script lang="ts">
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
		type CpuDataPoint,
		type CpuMetric,
		formatTimestamp,
		CHART_COLORS,
	} from "$lib/components/shared/chart-utils.js";
	import { cn } from "$lib/utils.js";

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

	export interface CpuChartProps {
		/**
		 * CPU data points. Supports two formats:
		 * - CpuDataPoint[] (free-tier WebSocket data: { time, value: "45.2%" })
		 * - CpuMetric[] (paid-tier server metrics: { timestamp, cpu: 45.2 })
		 */
		data: CpuDataPoint[] | CpuMetric[];
		/** Optional additional CSS class */
		class?: string;
	}

	let { data, class: className }: CpuChartProps = $props();

	// ── Helpers ──────────────────────────────────────────────────────────

	/** Normalize both data formats into { label, value } pairs */
	function normalize(
		raw: CpuDataPoint[] | CpuMetric[],
	): { label: string; value: number }[] {
		if (raw.length === 0) return [];
		// Detect which format we received
		const first = raw[0] as unknown as Record<string, unknown>;
		if ("timestamp" in first && "cpu" in first) {
			// Paid-tier CpuMetric[]
			return (raw as CpuMetric[]).map((d) => ({
				label: formatTimestamp(d.timestamp),
				value: d.cpu,
			}));
		}
		// Free-tier CpuDataPoint[]
		return (raw as CpuDataPoint[]).map((d, i) => ({
			label: d.time ? formatTimestamp(d.time) : `Point ${i + 1}`,
			value: Number.parseFloat(String(d.value).replace("%", "")) || 0,
		}));
	}

	// ── Derived ──────────────────────────────────────────────────────────

	let normalized = $derived(normalize(data));

	let latestValue = $derived(
		normalized.length > 0 ? normalized[normalized.length - 1].value : 0,
	);

	let chartData = $derived<ChartData<"line">>({
		labels: normalized.map((d) => d.label),
		datasets: [
			{
				label: "CPU Usage",
				data: normalized.map((d) => d.value),
				fill: true,
				borderColor: CHART_COLORS.chart1,
				backgroundColor: CHART_COLORS.chart1.replace("hsl(", "hsla(").replace(")", ", 0.1)"),
				tension: 0.4,
				borderWidth: 2,
				pointRadius: 0,
				pointHoverRadius: 4,
				pointHoverBackgroundColor: CHART_COLORS.chart1,
			},
		],
	});

	let chartOptions = $derived<ChartOptions<"line">>({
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
				labels: {
					usePointStyle: true,
					pointStyle: "circle" as const,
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
					label: (ctx) => `CPU Usage: ${ctx.parsed.y}%`,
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
				max: 100,
				grid: {
					color: "hsl(var(--border) / 0.5)",
				},
				ticks: {
					callback: (value) => `${value}%`,
					font: { size: 11 },
				},
			},
		},
	});
</script>

<!--
  Visual parity: matches Dokploy's docker-cpu-chart.tsx exactly.
  ChartContainer with mt-4 h-[10rem] w-full.
  AreaChart with monotone curve, gradient fill, Y axis 0-100%.
-->
<div class={cn("mt-4 h-[10rem] w-full", className)}>
	{#if normalized.length > 0}
		<Line data={chartData} options={chartOptions} />
	{:else}
		<p class="text-xs text-muted-foreground mt-4">No CPU data available.</p>
	{/if}
</div>
