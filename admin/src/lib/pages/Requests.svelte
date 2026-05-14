<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Globe, Filter, RefreshCw, AlertCircle } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		DropdownMenu,
		DropdownMenuTrigger,
		DropdownMenuContent,
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";
	import { Badge } from "$lib/components/ui/badge";

	// ── Types ────────────────────────────────────────────────────────────

	interface RequestLog {
		time: string;
		method: string;
		path: string;
		status: number;
		duration: number;
		timestamp: string;
	}

	type MethodFilter = "all" | string;
	type StatusFilter = "all" | "2xx" | "3xx" | "4xx" | "5xx";

	// ── State ────────────────────────────────────────────────────────────

	let logs = $state<RequestLog[]>([]);
	let methodFilter = $state<MethodFilter>("all");
	let statusFilter = $state<StatusFilter>("all");
	let autoRefresh = $state(false);
	let loading = $state(true);
	let timerHandle: ReturnType<typeof setInterval> | undefined = $state();

	// ── Filter options ───────────────────────────────────────────────────

	const methodOptions: { value: MethodFilter; label: string }[] = [
		{ value: "all", label: "All Methods" },
		{ value: "GET", label: "GET" },
		{ value: "POST", label: "POST" },
		{ value: "PUT", label: "PUT" },
		{ value: "DELETE", label: "DELETE" },
		{ value: "PATCH", label: "PATCH" },
	];

	const statusOptions: { value: StatusFilter; label: string }[] = [
		{ value: "all", label: "All Status" },
		{ value: "2xx", label: "2xx" },
		{ value: "3xx", label: "3xx" },
		{ value: "4xx", label: "4xx" },
		{ value: "5xx", label: "5xx" },
	];

	// ── Fetch ────────────────────────────────────────────────────────────

	async function fetchLogs() {
		try {
			const params = new URLSearchParams();
			if (methodFilter !== "all") params.set("method", methodFilter);
			if (statusFilter !== "all") params.set("status", statusFilter);
			const query = params.toString();
			const res = await fetch(`/api/v1/monitoring/access-logs${query ? `?${query}` : ""}`, { credentials: "include" });
			if (res.ok) {
				logs = await res.json();
			} else {
				logs = [];
			}
		} catch (e) {
			console.error("Failed to fetch requests", e);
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

	let filteredLogs = $derived.by(() => {
		let result = logs;
		if (methodFilter !== "all") {
			result = result.filter((l) => l.method === methodFilter);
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

	function formatDuration(ms: number): string {
		if (ms >= 1000) return `${(ms / 1000).toFixed(1)}s`;
		return `${ms}ms`;
	}

	function durationClass(ms: number): string {
		if (ms >= 1000) return "text-red-600 dark:text-red-400 font-medium";
		if (ms >= 500) return "text-amber-600 dark:text-amber-400";
		return "text-muted-foreground";
	}

	function setMethodFilter(value: MethodFilter) {
		methodFilter = value;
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
					<Globe class="size-5 text-muted-foreground" />
					<div>
						<h1 class="text-3xl font-semibold tracking-tight">Requests</h1>
						<p class="text-sm text-muted-foreground mt-0.5">
							Browse recent HTTP requests
						</p>
					</div>
				</div>

				<div class="flex items-center gap-3">
					<!-- Method filter -->
					<DropdownMenu>
						<DropdownMenuTrigger>
							<Button variant="outline" size="sm" class="gap-2">
								<Filter class="size-3.5" />
								{methodOptions.find((o) => o.value === methodFilter)?.label ?? "All Methods"}
							</Button>
						</DropdownMenuTrigger>
						<DropdownMenuContent align="end">
							{#each methodOptions as option}
								<DropdownMenuItem
									onclick={() => setMethodFilter(option.value)}
									class={methodFilter === option.value ? "bg-accent" : ""}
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

					<Button variant="outline" size="sm" class="gap-2" onclick={() => { loading = true; fetchLogs(); }}>
						<RefreshCw class="size-3.5" />
						Refresh
					</Button>
				</div>
			</div>

			<!-- Table -->
			{#if loading && logs.length === 0}
				<div class="rounded-xl border bg-background flex flex-col">
					<div class="grid grid-cols-[80px_1fr_80px_90px_160px] gap-3 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider">
						<span>Method</span>
						<span>Path</span>
						<span>Status</span>
						<span>Duration</span>
						<span class="hidden md:block">Timestamp</span>
					</div>
					{#each Array(6) as _}
						<div class="grid grid-cols-[80px_1fr_80px_90px_160px] gap-3 px-5 py-4 items-center">
							<Skeleton class="h-5 w-14 rounded-full" />
							<Skeleton class="h-4 w-40 rounded" />
							<Skeleton class="h-5 w-12 rounded-full" />
							<Skeleton class="h-4 w-12 rounded" />
							<Skeleton class="h-4 w-28 rounded hidden md:block" />
						</div>
					{/each}
				</div>
			{:else if filteredLogs.length === 0}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<Globe class="size-8 opacity-40" />
					<span>
						{methodFilter !== "all" || statusFilter !== "all"
							? "No requests match the current filters."
							: "No requests recorded yet."}
					</span>
				</div>
			{:else}
				<div class="rounded-xl border bg-background overflow-hidden">
					<!-- Table header -->
					<div class="grid grid-cols-[80px_1fr_80px_90px_160px] gap-3 px-5 py-3 border-b text-xs text-muted-foreground font-medium uppercase tracking-wider">
						<span>Method</span>
						<span>Path</span>
						<span>Status</span>
						<span>Duration</span>
						<span class="hidden md:block">Timestamp</span>
					</div>

					<!-- Table rows -->
					{#each filteredLogs as log (log.timestamp + log.method + log.path)}
						<div class="grid grid-cols-[80px_1fr_80px_90px_160px] gap-3 px-5 py-3.5 items-center border-b last:border-b-0 hover:bg-muted/40 transition-colors">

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

							<!-- Duration -->
							<span class="text-xs tabular-nums {durationClass(log.duration)}">
								{formatDuration(log.duration)}
							</span>

							<!-- Timestamp -->
							<span class="text-xs text-muted-foreground hidden md:block">
								{formatTime(log.timestamp)}
							</span>
						</div>
					{/each}
				</div>
			{/if}

		</div>
	</Card>
</div>
