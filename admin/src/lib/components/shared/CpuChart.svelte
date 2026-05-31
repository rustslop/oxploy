<!--
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/container-cpu-chart.tsx
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-cpu-chart.tsx

  CPU usage area chart. Accepts an array of data points with timestamp + cpu %,
  renders a Card with a Chart.js area chart inside.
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
	import { formatTimestamp, type CpuMetric } from "./chart-utils.js";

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

	export interface CpuChartProps {
		/** Array of CPU metric data points */
		data: CpuMetric[];
		/** Optional additional CSS class */
		class?: string;
	}

	let { data, class: className }: CpuChartProps = $props();

	let chart: any = $state(null);

	let chartData = $derived<ChartData<"line">>({
		labels: data.map((d) => formatTimestamp(d.timestamp)),
		datasets: [
			{
				label: "CPU",
				data: data.map((d) => d.cpu),
				fill: true,
				borderColor: "hsl(var(--chart-1))",
				backgroundColor: "hsla(var(--chart-1), 0.1)",
				tension: 0.4,
				borderWidth: 2,
				pointRadius: 0,
				pointHoverRadius: 4,
				pointHoverBackgroundColor: "hsl(var(--chart-1))",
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
					label: (ctx) => `CPU: ${ctx.parsed.y}%`,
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

	let latestData = $derived(data[data.length - 1] ?? { cpu: 0 });

	// Apply gradient fill after chart mounts
	onMount(() => {
		if (!chart) return;
		const ctx = chart.ctx;
		const chartArea = chart.chartArea;
		if (!chartArea) return;

		const gradient = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
		gradient.addColorStop(0, "hsla(var(--chart-1), 0.8)");
		gradient.addColorStop(0.95, "hsla(var(--chart-1), 0.1)");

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
		<CardTitle>CPU</CardTitle>
		<CardDescription>CPU Usage: {latestData.cpu}%</CardDescription>
	</CardHeader>
	<CardContent class="px-2 pt-4 sm:px-6 sm:pt-6">
		<div class="aspect-auto h-[250px] w-full">
			{#if data.length > 0}
				<Line bind:chart data={chartData} options={chartOptions} />
			{:else}
				<p class="text-xs text-muted-foreground mt-4">No CPU data available.</p>
			{/if}
		</div>
	</CardContent>
</Card>
