<!--
  Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/disk-chart.tsx

  Disk usage chart. Renders a doughnut/radial gauge showing used disk percentage.
  Visually matches Dokploy's RadialBarChart style with center text label.
-->
<script lang="ts">
	import { Doughnut } from "svelte-chartjs";
	import {
		Chart as ChartJS,
		Title,
		Tooltip,
		Legend,
		ArcElement,
		type ChartData,
		type ChartOptions,
	} from "chart.js";
	import {
		Card,
		CardContent,
		CardDescription,
		CardFooter,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { HardDrive } from "lucide-svelte";
	import { cn } from "$lib/utils.js";

	ChartJS.register(Title, Tooltip, Legend, ArcElement);

	export interface DiskChartProps {
		/** Disk usage percentage (0-100) */
		diskUsed: number;
		/** Total disk in GB */
		totalDisk: number;
		/** Optional additional CSS class */
		class?: string;
	}

	let { diskUsed, totalDisk, class: className }: DiskChartProps = $props();

	let usedDiskGB = $derived((totalDisk * diskUsed) / 100);

	let chartData = $derived<ChartData<"doughnut">>({
		labels: ["Used", "Free"],
		datasets: [
			{
				data: [diskUsed, 100 - diskUsed],
				backgroundColor: ["hsl(var(--chart-2))", "hsl(var(--muted))"],
				borderWidth: 0,
				borderRadius: 4,
				spacing: 2,
			},
		],
	});

	let chartOptions = $derived<ChartOptions<"doughnut">>({
		responsive: true,
		maintainAspectRatio: true,
		cutout: "75%",
		plugins: {
			legend: {
				display: false,
			},
			tooltip: {
				enabled: false,
			},
		},
	});
</script>

<Card class={cn("flex flex-col bg-transparent", className)}>
	<CardHeader class="items-center border-b pb-5">
		<CardTitle>Disk</CardTitle>
		<CardDescription>Storage Space</CardDescription>
	</CardHeader>
	<CardContent class="flex-1 pb-0">
		<div class="relative mx-auto aspect-square max-h-[250px] w-full">
			<Doughnut data={chartData} options={chartOptions} />
			<!-- Center label overlay — matches Dokploy's RadialBar center text -->
			<div class="pointer-events-none absolute inset-0 flex flex-col items-center justify-center">
				<span class="text-4xl font-bold text-foreground">
					{diskUsed.toFixed(1)}%
				</span>
				<span class="text-sm text-muted-foreground">Used</span>
			</div>
		</div>
	</CardContent>
	<CardFooter class="flex-col gap-2 text-sm">
		<div class="flex items-center gap-2 font-medium leading-none">
			<HardDrive class="h-4 w-4" />
			{usedDiskGB.toFixed(1)} GB used
		</div>
		<div class="leading-none text-muted-foreground">
			Of {totalDisk.toFixed(1)} GB total
		</div>
	</CardFooter>
</Card>
