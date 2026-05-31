<!--
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/container-network-chart.tsx
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/network-chart.tsx
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-network-chart.tsx

  Network I/O area chart with Input and Output datasets.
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
	import { formatTimestamp, type NetworkMetric } from "./chart-utils.js";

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

	let description = $derived(
		`Network Traffic: ↑ ${latestData.networkOut} KB/s ↓ ${latestData.networkIn} KB/s`,
	);

	let chartData = $derived<ChartData<"line">>({
		labels: data.map((d) => formatTimestamp(d.timestamp)),
		datasets: [
			{
				label: "Input",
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
				label: "Output",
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

	// Apply gradient fill after chart mounts
	onMount(() => {
		if (!chart) return;
		const ctx = chart.ctx;
		const chartArea = chart.chartArea;
		if (!chartArea) return;

		const gradientIn = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
		gradientIn.addColorStop(0, "hsla(var(--chart-3), 0.8)");
		gradientIn.addColorStop(0.95, "hsla(var(--chart-3), 0.1)");

		const gradientOut = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
		gradientOut.addColorStop(0, "hsla(var(--chart-4), 0.8)");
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

<Card class={cn("bg-transparent", className)}>
	<CardHeader class="border-b py-5">
		<CardTitle>Network I/O</CardTitle>
		<CardDescription>{description}</CardDescription>
	</CardHeader>
	<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
		<div class="aspect-auto h-[250px] w-full">
			{#if data.length > 0}
				<Line bind:chart data={chartData} options={chartOptions} />
			{:else}
				<p class="text-xs text-muted-foreground mt-4">No network data available.</p>
			{/if}
		</div>
	</CardContent>
</Card>
