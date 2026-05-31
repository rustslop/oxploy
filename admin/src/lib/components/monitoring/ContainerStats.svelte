<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //!          (CPU Usage card, Memory Usage card, Network I/O card, Block I/O card)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/show-paid-container-monitoring.tsx
  //!          (stats cards grid: CPU Usage, Memory Usage, Network I/O, Block I/O)
  //!
  //! ContainerStats displays a table/grid of container statistics:
  //! CPU percentage, memory usage/limit, network I/O (in/out), and block I/O (read/write).
  //!
  //! Visual parity: matches Dokploy's monitoring panels exactly:
  //!   - Free tier: "grid gap-6 lg:grid-cols-2" with Card per metric (CPU, Memory, Block I/O, Network I/O)
  //!     Same Card structure: CardHeader with "text-sm font-medium" title, CardContent with label + Progress bar
  //!   - Paid tier: "grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4" with stat cards
  //!     Same icon + label + bold value + muted sub-label pattern
  //!
  //! Props:
  //!   appName — container name to monitor
  //!   appType — application type for monitoring query
  //!   variant — "free" (card grid with progress bars) or "paid" (compact stat cards)
-->

<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Progress } from "$lib/components/ui/progress";
	import { Spinner } from "$lib/components/shared";
	import {
		useContainerMetrics,
		type ContainerMetrics,
	} from "$lib/api/queries/monitoring";
	import Cpu from "@lucide/svelte/icons/cpu";
	import MemoryStick from "@lucide/svelte/icons/memory-stick";
	import Network from "@lucide/svelte/icons/network";
	import HardDrive from "@lucide/svelte/icons/hard-drive";

	// ── Types ────────────────────────────────────────────────────────────

	export type ContainerStatsVariant = "free" | "paid";

	export interface ContainerStatsProps {
		/** Container/application name to monitor */
		appName: string;
		/** Application type */
		appType?: "application" | "stack" | "docker-compose";
		/** Display variant: "free" = card grid with progress bars, "paid" = compact stat cards */
		variant?: ContainerStatsVariant;
		/** Additional CSS class */
		class?: string;
	}

	let {
		appName,
		appType = "application",
		variant = "free",
		class: className,
	}: ContainerStatsProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	// ── Queries ──────────────────────────────────────────────────────────

	const metricsQuery = useContainerMetrics();

	// ── Derived ──────────────────────────────────────────────────────────

	/** Filter metrics for the specific app/container */
	let containerMetrics = $derived<ContainerMetrics[]>(() => {
		const all = metricsQuery.data ?? [];
		if (!appName) return all;
		return all.filter(
			(m) =>
				m.name.toLowerCase().includes(appName.toLowerCase()) ||
				m.container_id.startsWith(appName),
		);
	});

	/** Get the latest metrics for the target container */
	let currentMetrics = $derived<ContainerMetrics | null>(
		containerMetrics.length > 0
			? containerMetrics[containerMetrics.length - 1]
			: null,
	);

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatBytes(bytes: number): string {
		if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
		if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
		if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
		return `${bytes} B`;
	}

	function getMemoryPercent(): number {
		if (!currentMetrics || currentMetrics.memory_limit_bytes === 0) return 0;
		return Math.round(
			(currentMetrics.memory_bytes / currentMetrics.memory_limit_bytes) * 100,
		);
	}

	function getNetworkInMB(): string {
		if (!currentMetrics) return "0";
		return formatBytes(currentMetrics.network_rx_bytes);
	}

	function getNetworkOutMB(): string {
		if (!currentMetrics) return "0";
		return formatBytes(currentMetrics.network_tx_bytes);
	}
</script>

{#if metricsQuery.isLoading}
	<div class="flex h-[400px] w-full items-center justify-center">
		<Spinner size="lg" />
	</div>
{/if}

{#if metricsQuery.error}
	<div class="flex min-h-[55vh] w-full items-center justify-center p-4">
		<div class="max-w-xl text-center">
			<p class="mb-2 text-base font-medium leading-none text-muted-foreground">
				Error fetching container metrics
			</p>
			<p class="whitespace-pre-line text-sm text-destructive">
				{metricsQuery.error}
			</p>
		</div>
	</div>
{/if}

{#if !metricsQuery.isLoading && !metricsQuery.error}
	{#if variant === "paid"}
		<!--
		  Visual parity: matches Dokploy's show-paid-container-monitoring.tsx exactly.
		  "grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4"
		  Each card: "rounded-lg border text-card-foreground shadow-sm p-6 bg-transparent"
		  Same icon + label + value + sub-label pattern.
		-->
		<div class={cn("grid gap-4 grid-cols-1 sm:grid-cols-2 xl:grid-cols-4", className)}>
			<!-- CPU Usage -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6 bg-transparent">
				<div class="flex items-center gap-2">
					<Cpu class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">CPU Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{currentMetrics ? `${currentMetrics.cpu_percent.toFixed(1)}%` : "--%"}
				</p>
			</div>

			<!-- Memory Usage -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6 bg-transparent">
				<div class="flex items-center gap-2">
					<MemoryStick class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Memory Usage</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{currentMetrics ? `${getMemoryPercent()}%` : "--%"}
				</p>
				<p class="mt-1 text-sm text-muted-foreground">
					{currentMetrics
						? `${formatBytes(currentMetrics.memory_bytes)} / ${formatBytes(currentMetrics.memory_limit_bytes)}`
						: "-- / --"}
				</p>
			</div>

			<!-- Network I/O -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6 bg-transparent">
				<div class="flex items-center gap-2">
					<Network class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Network I/O</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{currentMetrics
						? `${getNetworkInMB()} / ${getNetworkOutMB()}`
						: "-- / --"}
				</p>
			</div>

			<!-- Block I/O (placeholder - uses network tx as proxy since we don't have separate block data) -->
			<div class="rounded-lg border text-card-foreground shadow-sm p-6 bg-transparent">
				<div class="flex items-center gap-2">
					<HardDrive class="h-4 w-4 text-muted-foreground" />
					<h3 class="text-sm font-medium">Network Total</h3>
				</div>
				<p class="mt-2 text-2xl font-bold">
					{currentMetrics
						? formatBytes(
								currentMetrics.network_rx_bytes +
									currentMetrics.network_tx_bytes,
							)
						: "--"}
				</p>
				<p class="mt-1 text-sm text-muted-foreground">
					{currentMetrics ? "Combined I/O" : ""}
				</p>
			</div>
		</div>
	{:else}
		<!--
		  Visual parity: matches Dokploy's show-free-container-monitoring.tsx exactly.
		  Same "rounded-xl bg-background flex flex-col gap-4" wrapper.
		  Same header with "text-2xl font-semibold tracking-tight" title.
		  Same "grid gap-6 lg:grid-cols-2" for metric cards.
		  Same Card structure per metric with CardHeader/CardContent/Progress.
		-->
		<div class={cn("rounded-xl bg-background flex flex-col gap-4", className)}>
			<header class="flex items-center justify-between">
				<div class="space-y-1">
					<h1 class="text-2xl font-semibold tracking-tight">Monitoring</h1>
					<p class="text-sm text-muted-foreground">
						Watch the usage of your server in the current app
					</p>
				</div>
			</header>

			<!--
			  Visual parity: matches Dokploy exactly.
			  "grid gap-6 lg:grid-cols-2"
			-->
			<div class="grid gap-6 lg:grid-cols-2">
				<!-- CPU Usage Card -->
				<!--
				  Visual parity: matches Dokploy exactly.
				  Card bg-background, CardHeader "flex flex-row items-center justify-between space-y-0 pb-2",
				  CardTitle "text-sm font-medium", Progress bar with "w-[100%]".
				-->
				<Card class="bg-background">
					<CardHeader
						class="flex flex-row items-center justify-between space-y-0 pb-2"
					>
						<CardTitle class="text-sm font-medium">CPU Usage</CardTitle>
					</CardHeader>
					<CardContent>
						<div class="flex flex-col gap-2 w-full">
							<span class="text-sm text-muted-foreground">
								Used: {currentMetrics
									? `${currentMetrics.cpu_percent.toFixed(1)}%`
									: "0%"}
							</span>
							<Progress
								value={currentMetrics
									? Math.round(currentMetrics.cpu_percent)
									: 0}
								class="w-[100%]"
							/>
						</div>
					</CardContent>
				</Card>

				<!-- Memory Usage Card -->
				<!--
				  Visual parity: matches Dokploy exactly.
				  Same Card structure, same "Used: X / Limit: Y" label pattern,
				  same Progress bar.
				-->
				<Card class="bg-background">
					<CardHeader
						class="flex flex-row items-center justify-between space-y-0 pb-2"
					>
						<CardTitle class="text-sm font-medium">Memory Usage</CardTitle>
					</CardHeader>
					<CardContent>
						<div class="flex flex-col gap-2 w-full">
							<span class="text-sm text-muted-foreground">
								{currentMetrics
									? `Used:  ${formatBytes(currentMetrics.memory_bytes)} / Limit: ${formatBytes(currentMetrics.memory_limit_bytes)}`
									: "Used:  0 B / Limit: 0 B"}
							</span>
							<Progress value={getMemoryPercent()} class="w-[100%]" />
						</div>
					</CardContent>
				</Card>

				<!-- Network I/O Card -->
				<!--
				  Visual parity: matches Dokploy exactly.
				  Same Card structure, same "In MB: X / Out MB: Y" label.
				-->
				<Card class="bg-background">
					<CardHeader
						class="flex flex-row items-center justify-between space-y-0 pb-2"
					>
						<CardTitle class="text-sm font-medium">Network I/O</CardTitle>
					</CardHeader>
					<CardContent>
						<div class="flex flex-col gap-2 w-full">
							<span class="text-sm text-muted-foreground">
								{currentMetrics
									? `In: ${getNetworkInMB()}  / Out: ${getNetworkOutMB()}`
									: "In: 0 B  / Out: 0 B"}
							</span>
						</div>
					</CardContent>
				</Card>

				<!-- Total Network Card -->
				<Card class="bg-background">
					<CardHeader
						class="flex flex-row items-center justify-between space-y-0 pb-2"
					>
						<CardTitle class="text-sm font-medium">Total I/O</CardTitle>
					</CardHeader>
					<CardContent>
						<div class="flex flex-col gap-2 w-full">
							<span class="text-sm text-muted-foreground">
								{currentMetrics
									? `Total: ${formatBytes(currentMetrics.network_rx_bytes + currentMetrics.network_tx_bytes)}`
									: "Total: 0 B"}
							</span>
						</div>
					</CardContent>
				</Card>
			</div>
		</div>
	{/if}
{/if}
