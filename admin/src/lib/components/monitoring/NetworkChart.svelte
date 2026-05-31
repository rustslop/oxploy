<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-network-chart.tsx
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/container-network-chart.tsx
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/network-chart.tsx

  NetworkChart renders an area chart showing network throughput over time
  with Input and Output series. Uses Chart.js with gradient fills matching
  Dokploy's recharts AreaChart appearance.

  Visual parity: matches Dokploy's NetworkChart exactly — same area chart
  with two gradient-filled datasets (chart-3 for input, chart-4 for output),
  same legend at bottom, same tooltip style with KB/s units, same YAxis
  formatting.

  Props:
    data   — array of NetworkMetric data points with timestamp, networkIn, networkOut
    class  — optional additional CSS class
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
	import { cn } from "$lib/utils.js";
	import { formatTimestamp, type NetworkMetric } from "$lib/components/shared/chart-utils.js";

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

	export interface NetworkChartProps {
		/** Array of network metric data points */
		data: NetworkMetric[];
		/** Optional additional CSS class */
		class?: string;
	}

	let { data, class: className }: NetworkChartProps = $props();

	let chart: any = $state(null);

	let latestData = $derived(
		data[data.length - 1] ?? { networkIn: 0, networkOut: 0 },
	);

	let chartData = $derived<ChartData<"line">>({
		labels: data.map((d) => formatTimestamp(d.timestamp)),
		datasets: [
			{
				label: "Network In",
				data: data.map((d) => d.networkIn),
				fill: true,
				borderColor: "hsl(var(--chart-3))",
				backgroundColor: "hsla(var(--chart-3), 0.1)",
				tension: 0.4,
				borderWidth: 2,
				pointRadius: 0,
				pointHoverRadius: 4,
				pointHoverBackgroundColor: "hsl(var(--chart-3))",
			},
			{
				label: "Network Out",
				data: data.map((d) => d.networkOut),
				fill: true,
				borderColor: "hsl(var(--chart-4))",
				backgroundColor: "hsla(var(--chart-4), 0.1)",
				tension: 0.4,
				borderWidth: 2,
				pointRadius: 0,
				pointHoverRadius: 4,
				pointHoverBackgroundColor: "hsl(var(--chart-4))",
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
				position: "bottom",
				align: "center",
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
					label: (ctx) => {
						const label = ctx.dataset.label ?? "";
						return `${label}: ${ctx.parsed.y} KB/s`;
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
				grid: {
					color: "hsl(var(--border) / 0.5)",
				},
				ticks: {
					callback: (value) => `${value} KB/s`,
					font: { size: 11 },
				},
			},
		},
	});

	// Apply gradient fills after chart mounts — matches Dokploy's
	// linearGradient with 5% stop at 0.8 opacity, 95% stop at 0.1 opacity
	onMount(() => {
		if (!chart) return;
		const ctx = chart.ctx;
		const chartArea = chart.chartArea;
		if (!chartArea) return;

		const gradientIn = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
		gradientIn.addColorStop(0.05, "hsla(var(--chart-3), 0.8)");
		gradientIn.addColorStop(0.95, "hsla(var(--chart-3), 0.1)");

		const gradientOut = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
		gradientOut.addColorStop(0.05, "hsla(var(--chart-4), 0.8)");
		gradientOut.addColorStop(0.95, "hsla(var(--chart-4), 0.1)");

		chartData = {
			...chartData,
			datasets: [
				{ ...chartData.datasets[0], backgroundColor: gradientIn },
				{ ...chartData.datasets[1], backgroundColor: gradientOut },
			],
		};
	});
</script>

<!--
  Visual parity: matches Dokploy's ChartContainer/area chart style exactly.
  h-[10rem] w-full for free-tier, aspect-auto h-[250px] for paid-tier.
  Using the paid-tier default (h-[250px]) since it's the more common case.
-->
<div class={cn("aspect-auto h-[250px] w-full", className)}>
	{#if data.length > 0}
		<Line bind:chart data={chartData} options={chartOptions} />
	{:else}
		<p class="text-xs text-muted-foreground mt-4">No network data available.</p>
	{/if}
</div>
