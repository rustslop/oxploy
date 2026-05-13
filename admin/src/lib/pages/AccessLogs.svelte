<script lang="ts">
	import {
		FileText,
		Filter,
		RefreshCw,
		Activity,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		DropdownMenu,
		DropdownMenuTrigger,
		DropdownMenuContent,
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";

	// ── Types ────────────────────────────────────────────────────────────

	interface AccessLog {
		time: string;
		service: string;
		method: string;
		path: string;
		status: number;
		latency: number;
		ip: string;
	}

	type ServiceFilter = "all" | string;
	type StatusFilter = "all" | "2xx" | "3xx" | "4xx" | "5xx";

	// ── Mock data (until the API endpoint exists) ────────────────────────

	const mockLogs: AccessLog[] = [
		{ time: "2026-05-13T12:00:00Z", service: "myapp", method: "GET", path: "/api/users", status: 200, latency: 45, ip: "192.168.1.1" },
		{ time: "2026-05-13T12:00:01Z", service: "myapp", method: "POST", path: "/api/users", status: 201, latency: 120, ip: "192.168.1.2" },
		{ time: "2026-05-13T12:00:02Z", service: "api", method: "GET", path: "/api/health", status: 200, latency: 12, ip: "10.0.0.1" },
		{ time: "2026-05-13T12:00:03Z", service: "frontend", method: "GET", path: "/", status: 200, latency: 89, ip: "192.168.1.3" },
		{ time: "2026-05-13T12:00:04Z", service: "api", method: "DELETE", path: "/api/users/123", status: 403, latency: 34, ip: "192.168.1.4" },
		{ time: "2026-05-13T12:00:05Z", service: "myapp", method: "PUT", path: "/api/users/456", status: 500, latency: 1567, ip: "192.168.1.5" },
		{ time: "2026-05-13T12:00:06Z", service: "api", method: "GET", path: "/api/v2/products", status: 301, latency: 8, ip: "172.16.0.1" },
		{ time: "2026-05-13T12:00:07Z", service: "frontend", method: "GET", path: "/assets/main.js", status: 200, latency: 22, ip: "192.168.1.6" },
		{ time: "2026-05-13T12:00:08Z", service: "myapp", method: "POST", path: "/api/auth/login", status: 401, latency: 67, ip: "10.0.0.2" },
		{ time: "2026-05-13T12:00:09Z", service: "api", method: "PATCH", path: "/api/users/789", status: 404, latency: 15, ip: "192.168.1.7" },
	];

	// ── Filter options ───────────────────────────────────────────────────

	const serviceOptions: { value: ServiceFilter; label: string }[] = [
		{ value: "all", label: "All Services" },
		{ value: "myapp", label: "myapp" },
		{ value: "api", label: "api" },
		{ value: "frontend", label: "frontend" },
	];

	const statusOptions: { value: StatusFilter; label: string }[] = [
		{ value: "all", label: "All Status" },
		{ value: "2xx", label: "2xx" },
		{ value: "3xx", label: "3xx" },
		{ value: "4xx", label: "4xx" },
		{ value: "5xx", label: "5xx" },
	];

	// ── State ────────────────────────────────────────────────────────────

	let logs = $state<AccessLog[]>([]);
	let serviceFilter = $state<ServiceFilter>("all");
	let statusFilter = $state<StatusFilter>("all");
	let autoRefresh = $state(true);
	let loading = $state(true);
	let timerHandle: ReturnType<typeof setInterval> | undefined = $state();

	// ── Fetch ────────────────────────────────────────────────────────────

	async function fetchLogs() {
		try {
			// TODO: replace with real API call
			// const data = await monitoringApi.accessLogs?.() || [];
			// logs = data;
			await new Promise((resolve) => setTimeout(resolve, 300));
			logs = mockLogs;
		} catch (e) {
			console.error("Failed to fetch logs", e);
		} finally {
			loading = false;
		}
	}

	// ── Polling ──────────────────────────────────────────────────────────

	$effect(() => {
		if (autoRefresh) {
			fetchLogs();
			timerHandle = setInterval(fetchLogs, 5000);
		} else {
			if (timerHandle) clearInterval(timerHandle);
			timerHandle = undefined;
		}

		return () => {
			if (timerHandle) clearInterval(timerHandle);
		};
	});

	// ── Derived ──────────────────────────────────────────────────────────

	let uniqueServices = $derived.by(() => {
		const services = new Set(logs.map((l) => l.service));
		return Array.from(services).sort();
	});

	let filteredLogs = $derived.by(() => {
		let result = logs;
		if (serviceFilter !== "all") {
			result = result.filter((l) => l.service === serviceFilter);
		}
		if (statusFilter !== "all") {
			const prefix = statusFilter.charAt(0);
			result = result.filter((l) => Math.floor(l.status / 100) === Number(prefix));
		}
		return result;
	});

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatTime(iso: string): string {
		const date = new Date(iso);
		return date.toLocaleString(undefined, {
			month: "short",
			day: "numeric",
			hour: "2-digit",
			minute: "2-digit",
			second: "2-digit",
		});
	}

	function statusClass(status: number): string {
		if (status >= 200 && status < 300) return "bg-emerald-500/10 text-emerald-600 dark:text-emerald-400";
		if (status >= 300 && status < 400) return "bg-blue-500/10 text-blue-600 dark:text-blue-400";
		if (status >= 400 && status < 500) return "bg-amber-500/10 text-amber-600 dark:text-amber-400";
		return "bg-red-500/10 text-red-600 dark:text-red-400";
	}

	function methodClass(method: string): string {
		switch (method) {
			case "GET": return "bg-emerald-500/10 text-emerald-600 dark:text-emerald-400";
			case "POST": return "bg-blue-500/10 text-blue-600 dark:text-blue-400";
			case "PUT": return "bg-amber-500/10 text-amber-600 dark:text-amber-400";
			case "DELETE": return "bg-red-500/10 text-red-600 dark:text-red-400";
			case "PATCH": return "bg-purple-500/10 text-purple-600 dark:text-purple-400";
			default: return "bg-muted text-muted-foreground";
		}
	}

	function formatLatency(ms: number): string {
		if (ms >= 1000) return `${(ms / 1000).toFixed(1)}s`;
		return `${ms}ms`;
	}

	function latencyClass(ms: number): string {
		if (ms >= 1000) return "text-red-600 dark:text-red-400 font-medium";
		if (ms >= 500) return "text-amber-600 dark:text-amber-400";
		return "text-muted-foreground";
	}

	function setServiceFilter(value: ServiceFilter) {
		serviceFilter = value;
	}

	function setStatusFilter(value: StatusFilter) {
		statusFilter = value;
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">

			<!-- Header -->
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="flex items-center gap-2.5">
					<FileText class="size-5 text-muted-foreground" />
					<div>
						<h1 class="text-3xl font-semibold tracking-tight">Access Logs</h1>
						<p class="text-sm text-muted-foreground mt-0.5">
							Monitor incoming requests to your services
						</p>
					</div>
				</div>

				<div class="flex items-center gap-3">
					<!-- Service filter -->
					<DropdownMenu>
						<DropdownMenuTrigger>
							<Button variant="outline" size="sm" class="gap-2">
								<Filter class="size-3.5" />
								{serviceOptions.find((o) => o.value === serviceFilter)?.label ?? "All Services"}
							</Button>
						</DropdownMenuTrigger>
						<DropdownMenuContent align="end">
							{#each serviceOptions as option}
								<DropdownMenuItem
									onclick={() => setServiceFilter(option.value)}
									class={serviceFilter === option.value ? "bg-accent" : ""}
								>
									{option.label}
								</DropdownMenuItem>
							{/each}
						</DropdownMenuContent>
					</DropdownMenu>

					<!-- Status filter -->
					<DropdownMenu>
						<DropdownMenuTrigger>
							<Button variant="outline" size="sm" class="gap-2">
								{statusOptions.find((o) => o.value === statusFilter)?.label ?? "All Status"}
							</Button>
						</DropdownMenuTrigger>
						<DropdownMenuContent align="end">
							{#each statusOptions as option}
								<DropdownMenuItem
									onclick={() => setStatusFilter(option.value)}
									class={statusFilter === option.value ? "bg-accent" : ""}
								>
									{option.label}
								</DropdownMenuItem>
							{/each}
						</DropdownMenuContent>
					</DropdownMenu>

					<!-- Auto-refresh toggle -->
					<Button
						variant={autoRefresh ? "default" : "outline"}
						size="sm"
						class="gap-2"
						onclick={() => (autoRefresh = !autoRefresh)}
					>
						<RefreshCw class="size-3.5 {autoRefresh ? 'animate-spin' : ''}" />
						{autoRefresh ? "Live" : "Paused"}
					</Button>
				</div>
			</div>

			<!-- Table -->
			{#if loading && logs.length === 0}
				<div class="rounded-xl border bg-background flex flex-col">
					<div class="grid grid-cols-[160px_100px_80px_1fr_70px_80px_130px] gap-3 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider">
						<span class="hidden md:block">Time</span>
						<span>Service</span>
						<span>Method</span>
						<span>Path</span>
						<span>Status</span>
						<span>Latency</span>
						<span class="hidden lg:block">IP</span>
					</div>
					{#each Array(6) as _}
						<div class="grid grid-cols-[160px_100px_80px_1fr_70px_80px_130px] gap-3 px-5 py-4 items-center">
							<Skeleton class="h-4 w-28 rounded hidden md:block" />
							<Skeleton class="h-5 w-16 rounded-full" />
							<Skeleton class="h-5 w-14 rounded-full" />
							<Skeleton class="h-4 w-40 rounded" />
							<Skeleton class="h-5 w-12 rounded-full" />
							<Skeleton class="h-4 w-12 rounded" />
							<Skeleton class="h-4 w-24 rounded hidden lg:block" />
						</div>
					{/each}
				</div>
			{:else if filteredLogs.length === 0}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<FileText class="size-8 opacity-40" />
					<span>
						{serviceFilter !== "all" || statusFilter !== "all"
							? "No access logs match the current filters."
							: "No access logs yet. Deploy services with domains to see traffic."}
					</span>
				</div>
			{:else}
				<div class="rounded-xl border bg-background overflow-hidden">
					<!-- Table header -->
					<div class="grid grid-cols-[160px_100px_80px_1fr_70px_80px_130px] gap-3 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider">
						<span class="hidden md:block">Time</span>
						<span>Service</span>
						<span>Method</span>
						<span>Path</span>
						<span>Status</span>
						<span>Latency</span>
						<span class="hidden lg:block">IP</span>
					</div>

					<!-- Table rows -->
					{#each filteredLogs as log (log.time + log.ip + log.path)}
						<div class="grid grid-cols-[160px_100px_80px_1fr_70px_80px_130px] gap-3 px-5 py-3.5 items-center border-b last:border-b-0 hover:bg-muted/40 transition-colors">

							<!-- Time -->
							<span class="text-xs text-muted-foreground hidden md:block">
								{formatTime(log.time)}
							</span>

							<!-- Service -->
							<span>
								<span class="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-xs font-medium bg-secondary text-secondary-foreground">
									<Activity class="size-3" />
									{log.service}
								</span>
							</span>

							<!-- Method -->
							<span>
								<span class="inline-flex items-center px-2 py-0.5 rounded text-[11px] font-bold uppercase {methodClass(log.method)}">
									{log.method}
								</span>
							</span>

							<!-- Path -->
							<span class="text-sm font-mono truncate min-w-0" title={log.path}>
								{log.path}
							</span>

							<!-- Status -->
							<span>
								<span class="inline-flex items-center px-2 py-0.5 rounded-full text-xs font-semibold {statusClass(log.status)}">
									{log.status}
								</span>
							</span>

							<!-- Latency -->
							<span class="text-xs tabular-nums {latencyClass(log.latency)}">
								{formatLatency(log.latency)}
							</span>

							<!-- IP -->
							<span class="text-xs text-muted-foreground font-mono hidden lg:block">
								{log.ip}
							</span>
						</div>
					{/each}
				</div>
			{/if}

		</div>
	</Card>
</div>
