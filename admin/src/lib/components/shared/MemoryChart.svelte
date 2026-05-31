<!--
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/container-memory-chart.tsx
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-memory-chart.tsx

  Memory usage area chart. Shows memory % with used/total in the description.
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
	import { formatMemoryValue, formatTimestamp, type MemoryMetric } from "./chart-utils.js";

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

	export interface MemoryChartProps {
		/** Array of memory metric data points */
		data: MemoryMetric[];
		/** Optional additional CSS class */
		class?: string;
	}

	let { data, class: className }: MemoryChartProps = $props();

	let chart: any = $state(null);

	let latestData = $derived(
		data[data.length - 1] ?? {
			memUsed: 0,
			memUsedGB: 0,
			memTotal: "0",
		},
	);

	let usageLabel = $derived(
		`Memory Usage: ${formatMemoryValue(latestData.memUsedGB)} GB of ${latestData.memTotal} GB (${latestData.memUsed}%)`,
	);

	let chartData = $derived<ChartData<"line">>({
		labels: data.map((d) => formatTimestamp(d.timestamp)),
		datasets: [
			{
				label: "Memory",
				data: data.map((d) => d.memUsed),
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
						const point = data[ctx.dataIndex];
						if (point) {
							return `${ctx.parsed.y}% (${point.memUsedGB} GB)`;
						}
						return `${ctx.parsed.y}%`;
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

	// Apply gradient fill after chart mounts
	onMount(() => {
		if (!chart) return;
		const ctx = chart.ctx;
		const chartArea = chart.chartArea;
		if (!chartArea) return;

		const gradient = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
		gradient.addColorStop(0, "hsla(var(--chart-2), 0.8)");
		gradient.addColorStop(0.95, "hsla(var(--chart-2), 0.1)");

		chartData = {
			...chartData,
			datasets: [
				{
					...chartData.datasets[0],
					backgroundColor: gradient,
				},
			],
		};
	});
</script>

<Card class={cn("bg-transparent", className)}>
	<CardHeader class="border-b py-5">
		<CardTitle>Memory</CardTitle>
		<CardDescription>{usageLabel}</CardDescription>
	</CardHeader>
	<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
		<div class="aspect-auto h-[250px] w-full">
			{#if data.length > 0}
				<Line bind:chart data={chartData} options={chartOptions} />
			{:else}
				<p class="text-xs text-muted-foreground mt-4">No memory data available.</p>
			{/if}
		</div>
	</CardContent>
</Card>
