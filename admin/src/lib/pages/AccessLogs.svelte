<script lang="ts">
	import {
		FileText,
		Filter,
		RefreshCw,
		Activity,
		Search,
		ChevronLeft,
		ChevronRight,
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
	import { useQuery } from "$lib/api/use-query.svelte";
	import {
		accessLogsApi,
		type AccessLog,
		type AccessLogSummary,
		type AccessLogParams,
	} from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	type StatusFilter = "all" | "2xx" | "3xx" | "4xx" | "5xx";

	// ── Filter options ───────────────────────────────────────────────────

	const statusOptions: { value: StatusFilter; label: string }[] = [
		{ value: "all", label: "All Status" },
		{ value: "2xx", label: "2xx" },
		{ value: "3xx", label: "3xx" },
		{ value: "4xx", label: "4xx" },
		{ value: "5xx", label: "5xx" },
	];

	// ── State ────────────────────────────────────────────────────────────

	let statusFilter = $state<StatusFilter>("all");
	let searchQuery = $state("");
	let currentPage = $state(1);
	let autoRefresh = $state(true);

	// ── Query params builder ─────────────────────────────────────────────

	let queryParams = $derived<AccessLogParams>({
		page: currentPage,
		perPage: 50,
		sort: "-time",
		...(statusFilter !== "all" ? { status: statusFilter } : {}),
		...(searchQuery.trim() ? { search: searchQuery.trim() } : {}),
	});

	// ── API queries ──────────────────────────────────────────────────────

	const logsQuery = useQuery(() => accessLogsApi.list(queryParams), autoRefresh ? 5_000 : undefined);
	const summaryQuery = useQuery(() => accessLogsApi.summary(), 10_000);

	let logs = $derived(logsQuery.data?.data ?? []);
	let totalPages = $derived(logsQuery.data?.total_pages ?? 1);
	let totalCount = $derived(logsQuery.data?.total ?? 0);
	let summary = $derived(summaryQuery.data);

	// ── Derived: unique services for filter dropdown ─────────────────────

	let serviceOptions = $derived.by(() => {
		const top = summary?.top_services ?? [];
		const services = top.map((s) => s.service);
		return [
			{ value: "all" as const, label: "All Services" },
			...services.map((s) => ({ value: s, label: s })),
		];
	});

	let serviceFilter = $state<string>("all");

	// ── Client-side filtering (service only, status + search done server-side) ──

	let filteredLogs = $derived.by(() => {
		if (serviceFilter === "all") return logs;
		return logs.filter((l) => l.service === serviceFilter);
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function setServiceFilter(value: string) {
		serviceFilter = value;
	}

	function setStatusFilter(value: StatusFilter) {
		statusFilter = value;
		currentPage = 1;
	}

	function handleSearch(e: Event) {
		searchQuery = (e.target as HTMLInputElement).value;
		currentPage = 1;
	}

	function goToPage(page: number) {
		if (page < 1 || page > totalPages) return;
		currentPage = page;
	}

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

	function formatNumber(n: number): string {
		if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
		if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
		return String(n);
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
							{#if summary}
								{formatNumber(summary.total_requests)} requests
								&middot; {summary.success_rate.toFixed(1)}% success
								&middot; {formatNumber(summary.error_count)} errors
								&middot; avg {formatLatency(summary.avg_latency_ms)}
							{:else}
								Monitor incoming requests to your services
							{/if}
						</p>
					</div>
				</div>

				<div class="flex items-center gap-3 flex-wrap">
					<!-- Search -->
					<div class="relative">
						<Search class="size-3.5 absolute left-2.5 top-1/2 -translate-y-1/2 text-muted-foreground" />
						<input
							type="text"
							placeholder="Search path, IP..."
							value={searchQuery}
							oninput={handleSearch}
							class="h-8 w-48 rounded-lg border border-input bg-transparent pl-8 pr-2.5 text-sm shadow-xs focus:outline-none focus:ring-2 focus:ring-ring"
						/>
					</div>

					<!-- Service filter -->
					{#if serviceOptions.length > 1}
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
					{/if}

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
			{#if logsQuery.isLoading && logs.length === 0}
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
			{:else if logsQuery.error}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<FileText class="size-8 opacity-40" />
					<span class="text-red-500">{logsQuery.error}</span>
					<Button variant="outline" size="sm" onclick={() => logsQuery.refetch()}>Retry</Button>
				</div>
			{:else if filteredLogs.length === 0}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<FileText class="size-8 opacity-40" />
					<span>
						{serviceFilter !== "all" || statusFilter !== "all" || searchQuery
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
					{#each filteredLogs as log (log.id ?? log.time + log.ip + log.path)}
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

				<!-- Pagination -->
				{#if totalPages > 1}
					<div class="flex items-center justify-between pt-4">
						<span class="text-xs text-muted-foreground">
							{totalCount} total &middot; Page {currentPage} of {totalPages}
						</span>
						<div class="flex items-center gap-1">
							<Button
								variant="outline"
								size="sm"
								disabled={currentPage <= 1}
								onclick={() => goToPage(1)}
							>
								<ChevronLeft class="size-3.5" />
								<ChevronLeft class="size-3.5 -ml-1.5" />
							</Button>
							<Button
								variant="outline"
								size="sm"
								disabled={currentPage <= 1}
								onclick={() => goToPage(currentPage - 1)}
							>
								<ChevronLeft class="size-3.5" />
							</Button>
							<span class="text-sm px-2 tabular-nums">{currentPage} / {totalPages}</span>
							<Button
								variant="outline"
								size="sm"
								disabled={currentPage >= totalPages}
								onclick={() => goToPage(currentPage + 1)}
							>
								<ChevronRight class="size-3.5" />
							</Button>
							<Button
								variant="outline"
								size="sm"
								disabled={currentPage >= totalPages}
								onclick={() => goToPage(totalPages)}
							>
								<ChevronRight class="size-3.5" />
								<ChevronRight class="size-3.5 -ml-1.5" />
							</Button>
						</div>
					</div>
				{/if}
			{/if}

		</div>
	</Card>
</div>
