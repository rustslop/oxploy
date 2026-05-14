<script lang="ts">
	import {
		Cpu,
		MemoryStick,
		HardDrive,
		Clock,
		Box,
		RefreshCw,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { monitoringApi, type HostStats, type ContainerStats } from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";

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
		type TooltipItem,
		type ChartOptions,
	} from "chart.js";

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

	// ── Data point interface ─────────────────────────────────────────────

	interface DataPoint {
		timestamp: number;
		cpu: number;
		memory: number;
		disk: number;
		uptime: number;
		network_in_mb: number;
		network_out_mb: number;
	}

	// ── State ────────────────────────────────────────────────────────────

	const MAX_DATA_POINTS = 60;
	let dataPoints = $state<DataPoint[]>([]);
	let isPolling = $state(true);
	let loading = $state(true);
	let error = $state<string | null>(null);
	let latestHostStats = $state<HostStats | null>(null);

	// ── WebSocket state ──────────────────────────────────────────────────

	let wsStatus = $state<"connecting" | "connected" | "disconnected">("disconnected");
	let statsWs: WebSocket | null = $state(null);

	// ── Container stats ─────────────────────────────────────────────────

	let containerStats = $state<ContainerStats[]>([]);
	let containerStatsLoading = $state(true);

	const containerStatsQuery = useQuery(() => monitoringApi.containerStats(), 5_000);

	$effect(() => {
		if (containerStatsQuery.data) {
			containerStats = containerStatsQuery.data;
			containerStatsLoading = false;
		}
		if (containerStatsQuery.isLoading) {
			containerStatsLoading = true;
		}
	});

	// ── Derived chart data ────────────────────────────────────────────────

	let labels = $derived(
		dataPoints.map((dp) =>
			new Date(dp.timestamp).toLocaleTimeString([], {
				hour: "2-digit",
				minute: "2-digit",
				second: "2-digit",
			}),
		),
	);

	let cpuChartData = $derived({
		labels,
		datasets: [
			{
				label: "CPU Usage",
				data: dataPoints.map((dp) => dp.cpu),
				borderColor: "#3b82f6",
				backgroundColor: "rgba(59, 130, 246, 0.1)",
				fill: true,
				tension: 0.4,
				pointRadius: 0,
				borderWidth: 2,
			},
		],
	});

	let memoryChartData = $derived({
		labels,
		datasets: [
			{
				label: "Memory Usage",
				data: dataPoints.map((dp) => dp.memory),
				borderColor: "#22c55e",
				backgroundColor: "rgba(34, 197, 94, 0.1)",
				fill: true,
				tension: 0.4,
				pointRadius: 0,
				borderWidth: 2,
			},
		],
	});

	let networkChartData = $derived({
		labels,
		datasets: [
			{
				label: "In (MB)",
				data: dataPoints.map((dp) => dp.network_in_mb),
				borderColor: "#3b82f6",
				backgroundColor: "rgba(59, 130, 246, 0.08)",
				fill: true,
				tension: 0.4,
				pointRadius: 0,
				borderWidth: 2,
			},
			{
				label: "Out (MB)",
				data: dataPoints.map((dp) => dp.network_out_mb),
				borderColor: "#ef4444",
				backgroundColor: "rgba(239, 68, 68, 0.08)",
				fill: true,
				tension: 0.4,
				pointRadius: 0,
				borderWidth: 2,
			},
		],
	});

	let diskChartData = $derived({
		labels,
		datasets: [
			{
				label: "Disk Usage",
				data: dataPoints.map((dp) => dp.disk),
				borderColor: "#eab308",
				backgroundColor: "rgba(234, 179, 8, 0.1)",
				fill: true,
				tension: 0.4,
				pointRadius: 0,
				borderWidth: 2,
			},
		],
	});

	// ── Chart options ─────────────────────────────────────────────────────

	const percentTooltipLabel = (ctx: TooltipItem<"line">) =>
		`${ctx.dataset.label ?? ""}: ${(ctx.parsed.y ?? 0).toFixed(1)}%`;

	const percentChartOptions: ChartOptions<"line"> = {
		responsive: true,
		maintainAspectRatio: false,
		animation: { duration: 0 },
		interaction: {
			intersect: false,
			mode: "index",
		},
		scales: {
			y: {
				min: 0,
				max: 100,
				ticks: {
					callback: (v: string | number) => `${v}%`,
					maxTicksLimit: 5,
					font: { size: 11 },
				},
				grid: {
					color: "rgba(0,0,0,0.04)",
				},
				border: { display: false },
			},
			x: {
				display: true,
				ticks: {
					maxTicksLimit: 6,
					maxRotation: 0,
					font: { size: 11 },
				},
				grid: { display: false },
				border: { display: false },
			},
		},
		plugins: {
			legend: { display: false },
			tooltip: {
				backgroundColor: "hsl(var(--popover))",
				titleColor: "hsl(var(--popover-foreground))",
				bodyColor: "hsl(var(--popover-foreground))",
				borderColor: "hsl(var(--border))",
				borderWidth: 1,
				padding: 10,
				callbacks: {
					label: percentTooltipLabel,
				},
			},
		},
	};

	const networkChartOptions: ChartOptions<"line"> = {
		responsive: true,
		maintainAspectRatio: false,
		animation: { duration: 0 },
		interaction: {
			intersect: false,
			mode: "index",
		},
		scales: {
			y: {
				min: 0,
				ticks: {
					callback: (v: string | number) => `${v} MB`,
					maxTicksLimit: 5,
					font: { size: 11 },
				},
				grid: {
					color: "rgba(0,0,0,0.04)",
				},
				border: { display: false },
			},
			x: {
				display: true,
				ticks: {
					maxTicksLimit: 6,
					maxRotation: 0,
					font: { size: 11 },
				},
				grid: { display: false },
				border: { display: false },
			},
		},
		plugins: {
			legend: {
				display: true,
				position: "top",
				align: "end",
				labels: {
					boxWidth: 8,
					boxHeight: 8,
					usePointStyle: true,
					pointStyle: "circle",
					font: { size: 11 },
					padding: 12,
				},
			},
			tooltip: {
				backgroundColor: "hsl(var(--popover))",
				titleColor: "hsl(var(--popover-foreground))",
				bodyColor: "hsl(var(--popover-foreground))",
				borderColor: "hsl(var(--border))",
				borderWidth: 1,
				padding: 10,
			},
		},
	};

	// ── Latest stat (for cards) ──────────────────────────────────────────

	let latest = $derived(
		dataPoints.length > 0 ? dataPoints[dataPoints.length - 1] : null,
	);

	// ── Initial load via HTTP, then switch to WebSocket ──────────────────

	async function fetchStatsOnce() {
		try {
			const data = await monitoringApi.hostStats();
			latestHostStats = data;
			const point: DataPoint = {
				timestamp: Date.now(),
				cpu: data.cpu_percent,
				memory: data.memory_percent,
				disk: data.disk_percent,
				uptime: data.uptime_seconds,
				network_in_mb: (data as unknown as { network_in_mb: number }).network_in_mb ?? 0,
				network_out_mb: (data as unknown as { network_out_mb: number }).network_out_mb ?? 0,
			};
			dataPoints = [point];
			error = null;
		} catch (e) {
			error = e instanceof Error ? e.message : "Failed to fetch stats";
		} finally {
			loading = false;
		}
	}

	// ── WebSocket connection for live stats ──────────────────────────────

	function connectStatsWebSocket() {
		if (statsWs && (statsWs.readyState === WebSocket.CONNECTING || statsWs.readyState === WebSocket.OPEN)) {
			return;
		}

		wsStatus = "connecting";
		const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
		const url = `${protocol}//${window.location.host}/ws/listen-docker-stats-monitoring`;
		statsWs = new WebSocket(url);

		statsWs.onopen = () => {
			wsStatus = "connected";
		};

		statsWs.onmessage = (event) => {
			try {
				const frame = JSON.parse(typeof event.data === "string" ? event.data : String(event.data));
				// Frame format: {"ts":"...","cpu_pct":12.4,"mem_pct":3.8,"mem_used":"412MiB","mem_total":"10.2GiB","net_in":"1.2MB","net_out":"450KB","block_in":"0B","block_out":"4.0MB"}
				const point: DataPoint = {
					timestamp: new Date(frame.ts).getTime(),
					cpu: frame.cpu_pct ?? 0,
					memory: frame.mem_pct ?? 0,
					disk: latestHostStats?.disk_percent ?? 0,
					uptime: latestHostStats?.uptime_seconds ?? 0,
					network_in_mb: parseDataSize(frame.net_in ?? "0B"),
					network_out_mb: parseDataSize(frame.net_out ?? "0B"),
				};
				dataPoints = [...dataPoints.slice(-(MAX_DATA_POINTS - 1)), point];
				error = null;
			} catch {
				// Ignore malformed frames
			}
		};

		statsWs.onclose = () => {
			wsStatus = "disconnected";
		};

		statsWs.onerror = () => {
			wsStatus = "disconnected";
		};
	}

	function disconnectStatsWebSocket() {
		statsWs?.close();
		statsWs = null;
		wsStatus = "disconnected";
	}

	function parseDataSize(s: string): number {
		// Parse strings like "1.2MB", "450KB", "0B"
		const match = s.match(/^([\d.]+)\s*(B|KB|MB|GB|TB)$/i);
		if (!match) return 0;
		const val = parseFloat(match[1]);
		const unit = match[2].toUpperCase();
		switch (unit) {
			case "TB": return val * 1024 * 1024;
			case "GB": return val * 1024;
			case "MB": return val;
			case "KB": return val / 1024;
			default: return val / (1024 * 1024);
		}
	}

	function togglePolling() {
		isPolling = !isPolling;
		if (isPolling) {
			connectStatsWebSocket();
		} else {
			disconnectStatsWebSocket();
		}
	}

	// ── Lifecycle: initial HTTP fetch, then WebSocket ───────────────────

	$effect(() => {
		fetchStatsOnce().then(() => {
			if (isPolling) {
				connectStatsWebSocket();
			}
		});

		return () => {
			disconnectStatsWebSocket();
		};
	});

	// ── Helpers ───────────────────────────────────────────────────────────

	function formatUptime(seconds: number): string {
		const days = Math.floor(seconds / 86400);
		const hours = Math.floor((seconds % 86400) / 3600);
		if (days === 0) return `${hours} hour${hours !== 1 ? "s" : ""}`;
		return `${days} day${days !== 1 ? "s" : ""}, ${hours} hour${hours !== 1 ? "s" : ""}`;
	}

	function formatMemory(mb: number | undefined): string {
		if (mb === undefined) return "—";
		if (mb >= 1024) return `${(mb / 1024).toFixed(1)} GB`;
		return `${Math.round(mb)} MB`;
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">

			<!-- Header -->
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="space-y-1">
					<h1 class="text-2xl font-semibold tracking-tight">Monitoring</h1>
					<p class="text-sm text-muted-foreground">
						Watch the usage of your server in real time
					</p>
				</div>
				<div class="flex items-center gap-3">
					<Button variant="outline" size="sm" onclick={togglePolling}>
						<RefreshCw class="size-3.5 {isPolling ? 'animate-spin' : ''}" />
						{isPolling ? "Pause" : "Resume"}
					</Button>
					<div class="flex items-center gap-2 text-xs text-muted-foreground">
						<span
							class="size-2 rounded-full {wsStatus === 'connected' ? 'bg-emerald-500' : loading ? 'bg-amber-500' : 'bg-red-500'}"
							aria-hidden="true"
						></span>
						{wsStatus === "connected" ? "Live" : wsStatus === "connecting" ? "Connecting..." : isPolling ? "Reconnecting..." : "Paused"}
					</div>
				</div>
			</div>

			<!-- Stat cards -->
			{#if loading && dataPoints.length === 0}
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
			{:else if latest && latestHostStats}
				{@const data = latestHostStats}
				<div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">

					<!-- CPU Usage -->
					<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
						<div class="flex items-center gap-2">
							<Cpu class="size-4 text-muted-foreground" />
							<span class="text-xs uppercase tracking-wider text-muted-foreground">CPU Usage</span>
						</div>
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{Math.round(data.cpu_percent)}%</span>
							<div class="w-full bg-muted rounded-full h-1.5 mt-1">
								<div
									class="bg-blue-500 rounded-full h-1.5 transition-all"
									style="width: {Math.min(data.cpu_percent, 100)}%"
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
							<span class="text-3xl font-semibold tracking-tight">{Math.round(data.memory_percent)}%</span>
							<div class="w-full bg-muted rounded-full h-1.5 mt-1">
								<div
									class="bg-green-500 rounded-full h-1.5 transition-all"
									style="width: {Math.min(data.memory_percent, 100)}%"
								></div>
							</div>
							<span class="text-xs text-muted-foreground">{formatMemory(data.used_memory_mb)} / {formatMemory(data.total_memory_mb)}</span>
						</div>
					</div>

					<!-- Disk Usage -->
					<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
						<div class="flex items-center gap-2">
							<HardDrive class="size-4 text-muted-foreground" />
							<span class="text-xs uppercase tracking-wider text-muted-foreground">Disk Usage</span>
						</div>
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{Math.round(data.disk_percent)}%</span>
							<div class="w-full bg-muted rounded-full h-1.5 mt-1">
								<div
									class="bg-yellow-500 rounded-full h-1.5 transition-all"
									style="width: {Math.min(data.disk_percent, 100)}%"
								></div>
							</div>
							<span class="text-xs text-muted-foreground">{data.used_disk_gb.toFixed(1)} / {data.total_disk_gb.toFixed(1)} GB</span>
						</div>
					</div>

					<!-- Uptime -->
					<div class="rounded-xl border bg-background p-5 min-h-[140px] flex flex-col justify-between">
						<div class="flex items-center gap-2">
							<Clock class="size-4 text-muted-foreground" />
							<span class="text-xs uppercase tracking-wider text-muted-foreground">Uptime</span>
						</div>
						<div class="flex flex-col gap-1">
							<span class="text-3xl font-semibold tracking-tight">{formatUptime(data.uptime_seconds)}</span>
						</div>
					</div>
				</div>
			{:else if error}
				<div class="flex flex-col items-center justify-center gap-4 py-10 text-center">
					<Cpu class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">Unable to load server stats</p>
						<p class="text-xs text-muted-foreground mt-1">{error}</p>
					</div>
					<Button variant="outline" onclick={() => fetchStatsOnce()}>
						Retry
					</Button>
				</div>
			{/if}

			<!-- Charts grid -->
			{#if dataPoints.length > 0}
				<div class="grid grid-cols-1 lg:grid-cols-2 gap-6">

					<!-- CPU Chart -->
					<div class="rounded-xl border bg-background">
						<CardHeader class="pb-0">
							<CardTitle class="text-sm font-medium">CPU Usage</CardTitle>
						</CardHeader>
						<CardContent>
							<div class="h-64">
								<Line data={cpuChartData} options={percentChartOptions} />
							</div>
						</CardContent>
					</div>

					<!-- Memory Chart -->
					<div class="rounded-xl border bg-background">
						<CardHeader class="pb-0">
							<CardTitle class="text-sm font-medium">Memory Usage</CardTitle>
						</CardHeader>
						<CardContent>
							<div class="h-64">
								<Line data={memoryChartData} options={percentChartOptions} />
							</div>
						</CardContent>
					</div>

					<!-- Network I/O Chart -->
					<div class="rounded-xl border bg-background">
						<CardHeader class="pb-0">
							<CardTitle class="text-sm font-medium">Network I/O</CardTitle>
						</CardHeader>
						<CardContent>
							<div class="h-64">
								<Line data={networkChartData} options={networkChartOptions} />
							</div>
						</CardContent>
					</div>

					<!-- Disk Usage Chart -->
					<div class="rounded-xl border bg-background">
						<CardHeader class="pb-0">
							<CardTitle class="text-sm font-medium">Disk Usage</CardTitle>
						</CardHeader>
						<CardContent>
							<div class="h-64">
								<Line data={diskChartData} options={percentChartOptions} />
							</div>
						</CardContent>
					</div>

				</div>
			{:else if loading}
				<div class="grid grid-cols-1 lg:grid-cols-2 gap-6">
					{#each Array(4) as _}
						<div class="rounded-xl border bg-background p-5 animate-pulse">
							<div class="h-3 w-24 bg-muted rounded mb-4"></div>
							<div class="h-64 bg-muted/50 rounded"></div>
						</div>
					{/each}
				</div>
			{/if}

			<!-- Container stats -->
			{#if loading && dataPoints.length === 0}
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
			{:else if dataPoints.length > 0}
				<div class="rounded-xl border">
					<div class="flex items-center gap-2 px-5 py-4 border-b">
						<Box class="size-4 text-muted-foreground" />
						<span class="text-sm font-semibold">Container Stats</span>
						<span class="text-xs text-muted-foreground ml-auto">{containerStats.length} containers</span>
					</div>
					{#if containerStatsLoading}
						{#each Array(4) as _}
							<div class="flex items-center gap-4 px-5 py-3 border-b last:border-b-0">
								<Skeleton class="h-4 w-32 rounded" />
								<Skeleton class="h-4 w-12 rounded" />
								<Skeleton class="h-4 w-16 rounded" />
							</div>
						{/each}
					{:else if containerStats.length === 0}
						<div class="flex items-center justify-center py-12 text-sm text-muted-foreground">
							No running containers found.
						</div>
					{:else}
						<table class="w-full text-sm">
							<thead>
								<tr class="border-b bg-muted/30">
									<th class="text-left font-medium px-5 py-2.5 text-muted-foreground">Container</th>
									<th class="text-left font-medium px-5 py-2.5 text-muted-foreground">CPU</th>
									<th class="text-left font-medium px-5 py-2.5 text-muted-foreground">Memory</th>
									<th class="text-left font-medium px-5 py-2.5 text-muted-foreground hidden md:table-cell">Net I/O</th>
									<th class="text-left font-medium px-5 py-2.5 text-muted-foreground hidden lg:table-cell">Block I/O</th>
								</tr>
							</thead>
							<tbody class="divide-y">
								{#each containerStats as cs (cs.id)}
									<tr class="hover:bg-muted/40 transition-colors">
										<td class="px-5 py-3 font-medium font-mono text-xs">{cs.name}</td>
										<td class="px-5 py-3">
											<div class="flex items-center gap-2">
												<div class="w-16 bg-muted rounded-full h-1.5">
													<div class="bg-blue-500 rounded-full h-1.5 transition-all" style="width: {Math.min(cs.cpu_percent, 100)}%"></div>
												</div>
												<span class="text-xs tabular-nums">{cs.cpu_percent.toFixed(1)}%</span>
											</div>
										</td>
										<td class="px-5 py-3">
											<div class="flex items-center gap-2">
												<div class="w-16 bg-muted rounded-full h-1.5">
													<div class="bg-green-500 rounded-full h-1.5 transition-all" style="width: {Math.min(cs.memory_percent, 100)}%"></div>
												</div>
												<span class="text-xs tabular-nums">{cs.memory_percent.toFixed(1)}%</span>
											</div>
											<span class="text-xs text-muted-foreground">{formatMemory(cs.memory_used_mb)} / {formatMemory(cs.memory_total_mb)}</span>
										</td>
										<td class="px-5 py-3 text-xs text-muted-foreground font-mono hidden md:table-cell">
											{cs.network_in_mb.toFixed(1)} / {cs.network_out_mb.toFixed(1)} MB
										</td>
										<td class="px-5 py-3 text-xs text-muted-foreground font-mono hidden lg:table-cell">
											{cs.block_read_mb.toFixed(1)} / {cs.block_write_mb.toFixed(1)} MB
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					{/if}
				</div>
			{/if}

		</div>
	</Card>
</div>
