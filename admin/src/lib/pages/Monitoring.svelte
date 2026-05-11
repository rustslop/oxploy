<script lang="ts">
	import { createQuery } from "@tanstack/svelte-query";
	import { Cpu, MemoryStick, HardDrive, Clock, Box, AlertCircle } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { monitoringApi } from "$lib/api/client";

	const REFRESH_INTERVAL = 10_000;

	const stats = createQuery(() => ({
		queryKey: ["monitoring", "host"],
		queryFn: () => monitoringApi.hostStats(),
		refetchInterval: REFRESH_INTERVAL,
	}));

	const containers = createQuery(() => ({
		queryKey: ["monitoring", "containers"],
		queryFn: () => monitoringApi.containerStats(),
		refetchInterval: REFRESH_INTERVAL,
	}));

	function formatUptime(seconds: number): string {
		const days = Math.floor(seconds / 86400);
		const hours = Math.floor((seconds % 86400) / 3600);
		if (days === 0) return `${hours} hour${hours !== 1 ? "s" : ""}`;
		return `${days} day${days !== 1 ? "s" : ""}, ${hours} hour${hours !== 1 ? "s" : ""}`;
	}

	function formatMemory(mb: number): string {
		if (mb >= 1024) return `${(mb / 1024).toFixed(1)} GB`;
		return `${Math.round(mb)} MB`;
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">

			<!-- Header -->
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Monitoring</h1>
				<div class="flex items-center gap-2 text-xs text-muted-foreground">
					<span
						class="size-2 rounded-full {stats.data ? 'bg-emerald-500' : stats.isLoading ? 'bg-amber-500' : 'bg-red-500'}"
						aria-hidden="true"
					></span>
					{stats.data ? 'Live' : stats.isLoading ? 'Loading...' : 'Offline'}
				</div>
			</div>

			<!-- Stat cards -->
			{#if stats.isLoading}
				<div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
					{#each Array(4) as _}
						<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between animate-pulse">
							<div class="h-3 w-20 bg-muted rounded"></div>
							<div class="flex flex-col gap-2">
								<div class="h-8 w-24 bg-muted rounded"></div>
								<div class="w-full bg-muted rounded-full h-1.5"></div>
							</div>
						</div>
					{/each}
				</div>
			{:else if stats.data}
				{@const data = stats.data}
				<div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">

					<!-- CPU Usage -->
					<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
						<div class="flex items-center gap-2">
							<Cpu class="size-4 text-muted-foreground" />
							<span class="text-xs uppercase tracking-wider text-muted-foreground">CPU Usage</span>
						</div>
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{Math.round(data.cpuPercent)}%</span>
							<div class="w-full bg-muted rounded-full h-1.5 mt-1">
								<div
									class="bg-primary rounded-full h-1.5 transition-all"
									style="width: {Math.min(data.cpuPercent, 100)}%"
								></div>
							</div>
						</div>
					</div>

					<!-- Memory Usage -->
					<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
						<div class="flex items-center gap-2">
							<MemoryStick class="size-4 text-muted-foreground" />
							<span class="text-xs uppercase tracking-wider text-muted-foreground">Memory Usage</span>
						</div>
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{Math.round(data.memoryPercent)}%</span>
							<div class="w-full bg-muted rounded-full h-1.5 mt-1">
								<div
									class="bg-primary rounded-full h-1.5 transition-all"
									style="width: {Math.min(data.memoryPercent, 100)}%"
								></div>
							</div>
							<span class="text-xs text-muted-foreground">{formatMemory(data.usedMemoryMb)} / {formatMemory(data.totalMemoryMb)}</span>
						</div>
					</div>

					<!-- Disk Usage -->
					<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
						<div class="flex items-center gap-2">
							<HardDrive class="size-4 text-muted-foreground" />
							<span class="text-xs uppercase tracking-wider text-muted-foreground">Disk Usage</span>
						</div>
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{Math.round(data.diskPercent)}%</span>
							<div class="w-full bg-muted rounded-full h-1.5 mt-1">
								<div
									class="bg-primary rounded-full h-1.5 transition-all"
									style="width: {Math.min(data.diskPercent, 100)}%"
								></div>
							</div>
							<span class="text-xs text-muted-foreground">{data.usedDiskGb.toFixed(1)} / {data.totalDiskGb.toFixed(1)} GB</span>
						</div>
					</div>

					<!-- Uptime -->
					<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
						<div class="flex items-center gap-2">
							<Clock class="size-4 text-muted-foreground" />
							<span class="text-xs uppercase tracking-wider text-muted-foreground">Uptime</span>
						</div>
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{formatUptime(data.uptimeSeconds)}</span>
						</div>
					</div>
				</div>
			{:else if stats.error}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Cpu class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">Unable to load server stats</p>
						<p class="text-xs text-muted-foreground mt-1">{stats.error.message}</p>
					</div>
					<Button variant="outline" onclick={() => stats.refetch()}>
						Retry
					</Button>
				</div>
			{/if}

			<!-- Container stats -->
			{#if containers.isLoading}
				<div class="rounded-xl border">
					<div class="flex items-center gap-2 px-5 py-4 border-b">
						<Box class="size-4 text-muted-foreground" />
						<span class="text-sm font-semibold">Container Stats</span>
					</div>
					{#each Array(4) as _}
						<div class="flex items-center gap-4 px-5 py-3 border-b last:border-b-0">
							<Skeleton class="h-4 w-32 rounded" />
							<Skeleton class="h-4 w-12 rounded" />
							<Skeleton class="h-4 w-16 rounded" />
						</div>
					{/each}
				</div>
			{:else if containers.data && containers.data.length > 0}
				<div class="rounded-xl border">
					<div class="flex items-center gap-2 px-5 py-4 border-b">
						<Box class="size-4 text-muted-foreground" />
						<span class="text-sm font-semibold">Container Stats</span>
					</div>
					<div class="overflow-x-auto">
						<table class="w-full text-sm">
							<thead>
								<tr class="border-b bg-muted/30">
									<th class="text-left font-medium px-5 py-3 text-muted-foreground">Container</th>
									<th class="text-right font-medium px-5 py-3 text-muted-foreground">CPU %</th>
									<th class="text-right font-medium px-5 py-3 text-muted-foreground">Memory</th>
								</tr>
							</thead>
							<tbody class="divide-y">
								{#each containers.data as c (c.containerId)}
									<tr class="hover:bg-muted/40 transition-colors">
										<td class="px-5 py-3 font-medium">{c.name}</td>
										<td class="px-5 py-3 text-right tabular-nums">{c.cpuPercent.toFixed(2)}%</td>
										<td class="px-5 py-3 text-right tabular-nums">{formatMemory(c.memoryUsageMb)}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				</div>
			{/if}

		</div>
	</Card>
</div>
