<script lang="ts">
	import {
		Cpu,
		MemoryStick,
		HardDrive,
		Clock,
		Box,
		RefreshCw,
		Server,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import {
		monitoringApi,
		type ContainerHistory,
		type ContainerHistoryList,
		type Fleet,
		type HostStats,
	} from "$lib/api/client";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { monitoringAdminApi, type AlertThresholds } from "$lib/api/client";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";

	// J-36: local Line wrapper — keeps Chart.js option callbacks out of
	// Svelte 5 reactive-prop snapshotting (see LineChart.svelte header).
	import LineChart from "$lib/components/shared/LineChart.svelte";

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

	// ── Live stats status ────────────────────────────────────────────────
	//
	// Note: the backend's /ws/listen-docker-stats-monitoring/{id} WebSocket
	// streams per-CONTAINER bollard stats (the {id} segment is a container
	// id) — it has no host-stats producer, and the six-endpoint invariant
	// forbids backend changes. The host charts therefore poll the existing
	// /monitoring/host HTTP endpoint instead of opening that socket.

	let wsStatus = $state<"connecting" | "connected" | "disconnected">("disconnected");
	let pollTimer: ReturnType<typeof setInterval> | null = null;

	// ── Container stats ─────────────────────────────────────────────────
	//
	// The fleet (OBS-010) and the history of a container (OBS-009) are plain
	// tables: the fleet is read every 30 seconds, and the readings of a
	// container when one is picked.

	const fleet = useQuery<Fleet>(() => monitoringApi.fleet(), 30_000);

	let historyServer = $state("local");
	let historyContainer = $state("");
	let historyList = $state<ContainerHistoryList | null>(null);
	let history = $state<ContainerHistory | null>(null);
	let historyError = $state<string | null>(null);
	let listError = $state<string | null>(null);
	let historyRequest = 0;
	let listRequest = 0;

	// The servers the pick lists: those of the fleet, the local host first.
	const serverOptions = $derived(
		(fleet.data?.servers ?? []).map((server) => ({
			id: server.server_id,
			name: server.name,
		})),
	);

	// The latest readings the table shows, newest first: a day of readings
	// is no table to scroll.
	const SHOWN_POINTS = 60;
	const shownPoints = $derived(
		history ? history.history.points.slice(-SHOWN_POINTS).reverse() : [],
	);

	// Whether the container picked is one the server keeps. It is picked by
	// id, and stays picked by name where a container of that name is back.
	function keptContainer(list: ContainerHistoryList | null, picked: string): boolean {
		return (
			list?.containers.some((series) => series.id === picked || series.name === picked) ??
			false
		);
	}

	async function loadHistory() {
		const request = ++historyRequest;
		const server = historyServer;
		const container = historyContainer;
		try {
			const loaded = await monitoringApi.containerPoints(server, container);
			if (request !== historyRequest) return;
			history = loaded;
			historyError = null;
		} catch (e) {
			if (request !== historyRequest) return;
			history = null;
			historyError = e instanceof Error ? e.message : "Failed to fetch container history";
		}
	}

	async function loadHistoryList() {
		const request = ++listRequest;
		const server = historyServer;
		try {
			const loaded = await monitoringApi.containerHistory(server);
			if (request !== listRequest) return;
			historyList = loaded;
			if (!keptContainer(loaded, historyContainer)) {
				historyContainer = loaded.containers[0]?.id ?? "";
			}
		} catch (e) {
			if (request !== listRequest) return;
			historyList = null;
			historyContainer = "";
			listError = e instanceof Error ? e.message : "Failed to fetch containers";
		}
	}

	// The containers of the server picked, whenever it changes.
	$effect(() => {
		void historyServer;
		void loadHistoryList();
	});

	// The readings of the container picked, once the list of its server, or
	// the pick, changes; none while the list is another server's.
	$effect(() => {
		void historyServer;
		if (!keptContainer(historyList, historyContainer)) {
			history = null;
			historyError = null;
			return;
		}
		void loadHistory();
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

	// ── HTTP polling for live stats ──────────────────────────────────────

	function appendHostStatsPoint(data: HostStats) {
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
		dataPoints = [...dataPoints.slice(-(MAX_DATA_POINTS - 1)), point];
		error = null;
	}

	async function pollStatsOnce() {
		wsStatus = "connecting";
		try {
			const data = await monitoringApi.hostStats();
			appendHostStatsPoint(data);
			wsStatus = "connected";
		} catch (e) {
			wsStatus = "disconnected";
			error = e instanceof Error ? e.message : "Failed to fetch stats";
		} finally {
			loading = false;
		}
	}

	function startPolling() {
		if (pollTimer !== null) return;
		wsStatus = "connecting";
		pollTimer = setInterval(pollStatsOnce, 5_000);
		pollStatsOnce();
	}

	function stopPolling() {
		if (pollTimer !== null) {
			clearInterval(pollTimer);
			pollTimer = null;
		}
		wsStatus = "disconnected";
	}

	function togglePolling() {
		isPolling = !isPolling;
		if (isPolling) {
			startPolling();
		} else {
			stopPolling();
		}
	}

	// ── Lifecycle: initial HTTP fetch, then periodic polling ───────────

	$effect(() => {
		fetchStatsOnce().then(() => {
			if (isPolling) {
				startPolling();
			}
		});

		return () => {
			stopPolling();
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

	function formatBytes(bytes: number | null | undefined): string {
		if (bytes === null || bytes === undefined) return "—";
		const units = ["B", "KB", "MB", "GB", "TB", "PB"];
		let value = bytes;
		let unit = 0;
		while (value >= 1024 && unit < units.length - 1) {
			value /= 1024;
			unit += 1;
		}
		return `${unit > 0 && value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
	}

	// A value the backend does not have is a dash, not a zero.
	function formatPercent(value: number | null | undefined): string {
		return value === null || value === undefined ? "—" : `${value.toFixed(1)}%`;
	}

	function formatClock(millis: number): string {
		return new Date(millis).toLocaleTimeString([], {
			hour: "2-digit",
			minute: "2-digit",
			second: "2-digit",
		});
	}

	function formatPair(used: number | null | undefined, total: number | null | undefined): string {
		return `${formatBytes(used)} / ${formatBytes(total)}`;
	}

	// ── Alert thresholds, test alert and history cleanup (P17.S22) ──────

	const thresholdsQuery = useQuery(() => monitoringAdminApi.thresholds());
	type ThresholdValues = { cpu_percent: number | null; memory_percent: number | null; disk_percent: number | null };
	const thresholdFields: Field<ThresholdValues>[] = [
		{ kind: "number", name: "cpu_percent", label: "CPU percent that alerts", min: 0, max: 100, help: "Empty leaves the threshold as it is." },
		{ kind: "number", name: "memory_percent", label: "Memory percent that alerts", min: 0, max: 100 },
		{ kind: "number", name: "disk_percent", label: "Disk percent that alerts", min: 0, max: 100 },
	];
	let thresholdValues = $state<ThresholdValues | null>(null);
	let thresholdsPrimed = $state(false);
	$effect(() => {
		if (thresholdsQuery.data && !thresholdsPrimed) {
			thresholdsPrimed = true;
			const th = thresholdsQuery.data.thresholds;
			thresholdValues = { cpu_percent: th.cpu_percent ?? null, memory_percent: th.memory_percent ?? null, disk_percent: th.disk_percent ?? null };
		}
	});
	const saveThresholdsMut = useMutation(
		(v: ThresholdValues) =>
			monitoringAdminApi.updateThresholds({
				cpu_percent: v.cpu_percent,
				memory_percent: v.memory_percent,
				disk_percent: v.disk_percent,
			}),
		{ onSuccess: () => void thresholdsQuery.refetch() },
	);
	let testAlertResult = $state<{ message: string; triggered: number } | null>(null);
	const testAlertMut = useMutation(() => monitoringAdminApi.testAlert(), { onSuccess: (r) => (testAlertResult = { message: r.message, triggered: r.triggered_alerts.length }) });
	let confirmClean = $state(false);
	let cleanMessage = $state<string | null>(null);
	const cleanMut = useMutation(() => monitoringAdminApi.cleanMonitoring(), {
		onSuccess: (r) => {
			confirmClean = false;
			cleanMessage = r.message;
		},
	});
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">

<section class="flex flex-col gap-3 rounded-lg border p-4" aria-labelledby="alert-thresholds">
	<h2 id="alert-thresholds" class="text-sm font-semibold">Alert thresholds</h2>
	{#if thresholdsQuery.error}<p role="alert" class="text-sm text-destructive">{thresholdsQuery.error}</p>{/if}
	{#if thresholdValues}<ResourceForm class="max-w-md" fields={thresholdFields} bind:values={thresholdValues} submitLabel="Save thresholds" pending={saveThresholdsMut.isPending} error={saveThresholdsMut.error} fieldErrors={saveThresholdsMut.fields} onsubmit={(v) => saveThresholdsMut.mutate(v)} />{/if}
	<div class="flex flex-wrap items-center gap-2">
		<Button variant="outline" size="sm" disabled={testAlertMut.isPending} onclick={() => testAlertMut.mutate()}>{testAlertMut.isPending ? "Sending…" : "Send a test alert"}</Button>
		<Button variant="outline" size="sm" class="text-destructive hover:text-destructive" onclick={() => (confirmClean = true)}>Clean the monitoring history</Button>
	</div>
	{#if testAlertResult}<p role="status" class="text-sm text-muted-foreground">{testAlertResult.message} ({testAlertResult.triggered} triggered)</p>{/if}
	{#if testAlertMut.error}<p role="alert" class="text-sm text-destructive">{testAlertMut.error}</p>{/if}
	{#if cleanMessage}<p role="status" class="text-sm text-muted-foreground">{cleanMessage}</p>{/if}
	{#if cleanMut.error}<p role="alert" class="text-sm text-destructive">{cleanMut.error}</p>{/if}
</section>

<TypedConfirm open={confirmClean} title="Clean the monitoring history?" description="Every kept monitoring sample and container reading is deleted." expected="clean" confirmLabel="Clean history" pending={cleanMut.isPending} error={cleanMut.error} onconfirm={() => cleanMut.mutate()} onopenchange={(open) => (confirmClean = open)} />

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
								<LineChart data={cpuChartData} options={percentChartOptions} />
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
								<LineChart data={memoryChartData} options={percentChartOptions} />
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
								<LineChart data={networkChartData} options={networkChartOptions} />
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
								<LineChart data={diskChartData} options={percentChartOptions} />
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

			<!-- Fleet (OBS-010): a server a row, the reporting ones in the totals. -->
			<div class="rounded-xl border">
				<div class="flex items-center gap-2 px-5 py-4 border-b">
					<Server class="size-4 text-muted-foreground" />
					<span class="text-sm font-semibold">Fleet</span>
				</div>
				{#if fleet.error}
					<p class="px-5 py-8 text-center text-sm text-muted-foreground">{fleet.error}</p>
				{:else if !fleet.data}
					<p class="px-5 py-8 text-center text-sm text-muted-foreground">Loading the fleet…</p>
				{:else}
					<div class="overflow-x-auto">
						<table class="w-full text-sm">
							<thead>
								<tr class="border-b bg-muted/50 text-muted-foreground">
									<th class="text-left px-5 py-3 font-medium">Server</th>
									<th class="text-right px-3 py-3 font-medium">CPU</th>
									<th class="text-right px-3 py-3 font-medium">Memory</th>
									<th class="text-right px-3 py-3 font-medium">Disk</th>
									<th class="text-right px-3 py-3 font-medium">Load (1 min)</th>
									<th class="text-right px-5 py-3 font-medium">Containers</th>
								</tr>
							</thead>
							<tbody class="divide-y">
								{#each fleet.data.servers as server (server.server_id)}
									<tr>
										<td class="px-5 py-3">
											<div class="font-medium">{server.name}</div>
											<div class="text-xs text-muted-foreground">{server.server_id}</div>
											{#if server.message}
												<div class="text-xs text-muted-foreground">{server.message}</div>
											{/if}
										</td>
										<td class="px-3 py-3 text-right">{formatPercent(server.cpu_percent)}</td>
										<td class="px-3 py-3 text-right">{formatPair(server.memory_used_bytes, server.memory_total_bytes)}</td>
										<td class="px-3 py-3 text-right">{formatPercent(server.disk_percent)}</td>
										<td class="px-3 py-3 text-right">{server.load_1 == null ? "—" : server.load_1.toFixed(2)}</td>
										<td class="px-5 py-3 text-right">{server.containers ?? "—"}</td>
									</tr>
								{/each}
								<tr class="font-medium">
									<td class="px-5 py-3">
										Fleet
										<span class="text-xs font-normal text-muted-foreground">
											{fleet.data.totals.servers_reporting} of {fleet.data.totals.servers} servers reporting
										</span>
									</td>
									<td class="px-3 py-3 text-right">{formatPercent(fleet.data.totals.cpu_avg_percent)}</td>
									<td class="px-3 py-3 text-right">{formatPair(fleet.data.totals.memory_used_bytes, fleet.data.totals.memory_total_bytes)}</td>
									<td class="px-3 py-3 text-right">{formatPercent(fleet.data.totals.disk_percent)}</td>
									<td class="px-3 py-3 text-right">—</td>
									<td class="px-5 py-3 text-right">{fleet.data.totals.containers}</td>
								</tr>
							</tbody>
						</table>
					</div>
				{/if}
			</div>

			<!-- Container Stats (OBS-009): the readings the panel keeps of one container. -->
			<div class="rounded-xl border">
				<div class="flex flex-wrap items-center gap-3 px-5 py-4 border-b">
					<Box class="size-4 text-muted-foreground" />
					<span class="text-sm font-semibold">Container Stats</span>
					<label class="ml-auto flex items-center gap-2 text-xs text-muted-foreground">
						Server
						<select
							class="h-8 rounded-md border border-input bg-transparent px-2 text-sm"
							bind:value={historyServer}
						>
							{#each serverOptions as option (option.id)}
								<option value={option.id}>{option.name}</option>
							{/each}
						</select>
					</label>
					<label class="flex items-center gap-2 text-xs text-muted-foreground">
						Container
						<select
							class="h-8 max-w-64 rounded-md border border-input bg-transparent px-2 text-sm"
							bind:value={historyContainer}
						>
							{#each historyList?.containers ?? [] as series (series.id)}
								<option value={series.id}>{series.name} ({series.id})</option>
							{/each}
						</select>
					</label>
				</div>
				{#if listError ?? historyError}
					<p class="px-5 py-8 text-center text-sm text-muted-foreground">{listError ?? historyError}</p>
				{:else if !historyList}
					<p class="px-5 py-8 text-center text-sm text-muted-foreground">Loading the containers…</p>
				{:else if !historyContainer}
					<p class="px-5 py-8 text-center text-sm text-muted-foreground">
						{historyList.message ?? "Pick a container."}
					</p>
				{:else if history}
					<div class="overflow-x-auto">
						<table class="w-full text-sm">
							<caption class="px-5 py-3 text-left text-xs text-muted-foreground">
								{history.history.name}: the latest {shownPoints.length} of {history.history.points.length} readings kept
							</caption>
							<thead>
								<tr class="border-b bg-muted/50 text-muted-foreground">
									<th class="text-left px-5 py-3 font-medium">Time</th>
									<th class="text-right px-3 py-3 font-medium">CPU</th>
									<th class="text-right px-3 py-3 font-medium">Memory</th>
									<th class="text-right px-3 py-3 font-medium">Memory limit</th>
									<th class="text-right px-3 py-3 font-medium">Network in</th>
									<th class="text-right px-5 py-3 font-medium">Network out</th>
								</tr>
							</thead>
							<tbody class="divide-y">
								{#each shownPoints as point (point.timestamp)}
									<tr>
										<td class="px-5 py-2">{formatClock(point.timestamp)}</td>
										<td class="px-3 py-2 text-right">{point.cpu_percent.toFixed(1)}%</td>
										<td class="px-3 py-2 text-right">{formatBytes(point.memory_bytes)}</td>
										<td class="px-3 py-2 text-right">{formatBytes(point.memory_limit_bytes)}</td>
										<td class="px-3 py-2 text-right">{formatBytes(point.network_rx_bytes)}</td>
										<td class="px-5 py-2 text-right">{formatBytes(point.network_tx_bytes)}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{:else}
					<p class="px-5 py-8 text-center text-sm text-muted-foreground">Loading the readings…</p>
				{/if}
			</div>

		</div>
	</Card>
</div>
