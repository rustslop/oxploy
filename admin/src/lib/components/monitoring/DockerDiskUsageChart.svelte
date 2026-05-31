<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-disk-usage-chart.tsx

  DockerDiskUsageChart renders a donut/pie chart showing Docker disk usage
  breakdown by category: Images, Containers, Volumes, Build Cache.

  Visual parity: matches Dokploy's DockerDiskUsageChart exactly --
  same donut chart with center label showing total size,
  same tooltip with size/active/total/reclaimable details,
  same legend below chart, same refresh button.

  Props:
    serverId — optional server ID to fetch disk usage for a specific server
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
	import { Button } from "$lib/components/ui/button";
	import { Spinner } from "$lib/components/shared";
	import { useDockerDiskUsage } from "$lib/api/queries/docker";
	import type { DockerDiskUsageItem } from "$lib/api/client";
	import { formatSize, CHART_COLORS } from "$lib/components/shared/chart-utils";
	import RefreshCw from "@lucide/svelte/icons/refresh-cw";
	import { cn } from "$lib/utils.js";

	ChartJS.register(Title, Tooltip, Legend, ArcElement);

	// ── Types ────────────────────────────────────────────────────────────

	export interface DockerDiskUsageChartProps {
		/** Optional server ID to fetch disk usage for a specific server */
		serverId?: string;
	}

	let { serverId }: DockerDiskUsageChartProps = $props();

	// ── Constants ────────────────────────────────────────────────────────
	// Maps to: dokploy docker-disk-usage-chart.tsx TYPE_TO_KEY

	const TYPE_TO_KEY: Record<string, string> = {
		Images: "images",
		Containers: "containers",
		"Local Volumes": "volumes",
		"Build Cache": "buildCache",
	};

	// Maps to: dokploy docker-disk-usage-chart.tsx chartConfig
	const CHART_CONFIG: Record<string, { label: string; color: string }> = {
		images: {
			label: "Images",
			color: CHART_COLORS.chart1,
		},
		containers: {
			label: "Containers",
			color: CHART_COLORS.chart2,
		},
		volumes: {
			label: "Volumes",
			color: CHART_COLORS.chart3,
		},
		buildCache: {
			label: "Build Cache",
			color: CHART_COLORS.chart4,
		},
	};

	// ── Query ────────────────────────────────────────────────────────────

	const query = useDockerDiskUsage(serverId);

	// ── Derived ──────────────────────────────────────────────────────────

	/** Transform API data into chart data, filtering out zero-size entries */
	let chartData = $derived.by(() => {
		const items =
			query.data
				?.filter((item) => item.sizeBytes > 0)
				.map((item) => {
					const key = TYPE_TO_KEY[item.type] ?? item.type;
					return {
						name: key,
						value: item.sizeBytes,
						size: item.size,
						active: item.active,
						totalCount: item.totalCount,
						reclaimable: item.reclaimable,
						fill:
							CHART_CONFIG[key]?.color ?? CHART_COLORS.chart5,
					};
				}) ?? [];
		return items;
	});

	let totalBytes = $derived(
		chartData.reduce((sum, item) => sum + item.value, 0),
	);

	let chartJsData = $derived<ChartData<"doughnut">>({
		labels: chartData.map((d) => CHART_CONFIG[d.name]?.label ?? d.name),
		datasets: [
			{
				data: chartData.map((d) => d.value),
				backgroundColor: chartData.map((d) => d.fill),
				borderWidth: 3,
				borderColor: "hsl(var(--background))",
				hoverOffset: 4,
				spacing: 2,
			},
		],
	});

	let chartOptions = $derived<ChartOptions<"doughnut">>({
		responsive: true,
		maintainAspectRatio: true,
		cutout: "70%",
		plugins: {
			legend: {
				display: true,
				position: "bottom",
				labels: {
					usePointStyle: true,
					pointStyle: "circle",
					padding: 16,
					font: { size: 12 },
				},
			},
			tooltip: {
				callbacks: {
					label: (context) => {
						const index = context.dataIndex;
						const item = chartData[index];
						if (!item) return "";
						const cfg = CHART_CONFIG[item.name];
						const label = cfg?.label ?? item.name;
						return [
							`${label}: ${item.size}`,
							`${item.active} active / ${item.totalCount} total`,
							`Reclaimable: ${item.reclaimable}`,
						];
					},
				},
			},
		},
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleRefresh(): void {
		query.refetch();
	}
</script>

<!--
  Visual parity: matches Dokploy's DockerDiskUsageChart exactly.
  flex flex-col gap-2 w-full
  Total label: text-sm text-muted-foreground
  Button: variant="ghost" size="icon" h-7 w-7
  ChartContainer: mx-auto w-full max-h-[250px]
-->
<div class="flex flex-col gap-2 w-full">
	{#if query.isLoading}
		<div class="flex items-center justify-center h-[16rem]">
			<Spinner size="md" />
		</div>
	{:else if chartData.length === 0}
		<p class="text-xs text-muted-foreground mt-4">
			No Docker disk usage data available.
		</p>
	{:else}
		<!-- Header with total and refresh button -->
		<div class="flex items-center justify-between">
			<span class="text-sm text-muted-foreground">
				Total: {formatSize(totalBytes)}
			</span>
			<Button
				variant="ghost"
				size="icon"
				class="h-7 w-7"
				onclick={handleRefresh}
				disabled={query.isLoading}
			>
				<RefreshCw class={cn("size-3.5", query.isLoading && "animate-spin")} />
			</Button>
		</div>

		<!-- Donut chart with center label -->
		<!--
		  Visual parity: matches Dokploy exactly.
		  mx-auto w-full max-h-[250px]
		  Chart with inner radius for donut effect.
		  Center label overlay: pointer-events-none absolute inset-0
		-->
		<div class="relative mx-auto w-full max-h-[250px]">
			<Doughnut data={chartJsData} options={chartOptions} />
			<!-- Center label overlay — matches Dokploy's Pie center Label -->
			<div
				class="pointer-events-none absolute inset-0 flex flex-col items-center justify-center"
			>
				<span class="text-2xl font-bold text-foreground">
					{formatSize(totalBytes)}
				</span>
				<span class="text-xs text-muted-foreground">
					Docker Usage
				</span>
			</div>
		</div>
	{/if}
</div>
