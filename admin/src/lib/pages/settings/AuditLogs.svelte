<script lang="ts">
	import { ClipboardList, Filter, Search, AlertCircle, ChevronLeft, ChevronRight } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import {
		DropdownMenu,
		DropdownMenuTrigger,
		DropdownMenuContent,
		DropdownMenuItem,
	} from "$lib/components/ui/dropdown-menu";

	// ── Types ────────────────────────────────────────────────────────────

	interface AuditLog {
		id: string;
		user_id: string;
		user_email: string;
		action: string;
		resource_type: string;
		resource_id: string | null;
		details: Record<string, unknown> | null;
		created_at: string;
	}

	// ── State ────────────────────────────────────────────────────────────

	let logs = $state<AuditLog[]>([]);
	let loading = $state(true);
	let error = $state<string | null>(null);

	let search = $state("");
	let actionFilter = $state("all");
	let resourceTypeFilter = $state("all");
	let dateFrom = $state("");
	let dateTo = $state("");

	let page = $state(1);
	let perPage = $state(20);
	let totalPages = $state(1);
	let total = $state(0);

	// ── Filter options ───────────────────────────────────────────────────

	const actionOptions: { value: string; label: string }[] = [
		{ value: "all", label: "All Actions" },
		{ value: "create", label: "Create" },
		{ value: "update", label: "Update" },
		{ value: "delete", label: "Delete" },
		{ value: "deploy", label: "Deploy" },
		{ value: "login", label: "Login" },
		{ value: "logout", label: "Logout" },
	];

	const resourceTypeOptions: { value: string; label: string }[] = [
		{ value: "all", label: "All Resources" },
		{ value: "application", label: "Application" },
		{ value: "compose", label: "Compose" },
		{ value: "server", label: "Server" },
		{ value: "user", label: "User" },
		{ value: "database", label: "Database" },
		{ value: "notification", label: "Notification" },
		{ value: "ssh_key", label: "SSH Key" },
	];

	// ── Fetch ────────────────────────────────────────────────────────────

	async function fetchLogs() {
		loading = true;
		error = null;
		try {
			const params = new URLSearchParams();
			if (search) params.set("search", search);
			if (actionFilter !== "all") params.set("action", actionFilter);
			if (resourceTypeFilter !== "all") params.set("resource_type", resourceTypeFilter);
			if (dateFrom) params.set("date_from", dateFrom);
			if (dateTo) params.set("date_to", dateTo);
			params.set("page", String(page));
			params.set("per_page", String(perPage));

			const res = await fetch(`/api/v1/audit-logs?${params.toString()}`, { credentials: "include" });
			if (!res.ok) {
				throw new Error("Failed to fetch audit logs");
			}
			const data = await res.json();
			if (Array.isArray(data)) {
				logs = data;
				totalPages = 1;
				total = data.length;
			} else {
				logs = data.data ?? [];
				totalPages = data.total_pages ?? 1;
				total = data.total ?? logs.length;
			}
		} catch (e) {
			error = e instanceof Error ? e.message : "An error occurred";
		} finally {
			loading = false;
		}
	}

	// Re-fetch when filters change
	$effect(() => {
		// Read all reactive dependencies to track them
		search;
		actionFilter;
		resourceTypeFilter;
		dateFrom;
		dateTo;
		page;
		fetchLogs();
	});

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatDate(iso: string): string {
		try {
			return new Date(iso).toLocaleString(undefined, {
				month: "short",
				day: "numeric",
				hour: "2-digit",
				minute: "2-digit",
			});
		} catch {
			return iso;
		}
	}

	function actionBadgeClass(action: string): string {
		switch (action) {
			case "create": return "bg-emerald-500/10 text-emerald-600 dark:text-emerald-400";
			case "update": return "bg-blue-500/10 text-blue-600 dark:text-blue-400";
			case "delete": return "bg-red-500/10 text-red-600 dark:text-red-400";
			case "deploy": return "bg-purple-500/10 text-purple-600 dark:text-purple-400";
			case "login": return "bg-cyan-500/10 text-cyan-600 dark:text-cyan-400";
			case "logout": return "bg-gray-500/10 text-gray-600 dark:text-gray-400";
			default: return "bg-muted text-muted-foreground";
		}
	}

	function setActionFilter(value: string) {
		actionFilter = value;
		page = 1;
	}

	function setResourceTypeFilter(value: string) {
		resourceTypeFilter = value;
		page = 1;
	}

	function handleSearch() {
		page = 1;
		fetchLogs();
	}

	function prevPage() {
		if (page > 1) page -= 1;
	}

	function nextPage() {
		if (page < totalPages) page += 1;
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Audit Logs</h1>
			</div>

			<!-- Filters -->
			<div class="flex flex-col gap-3">
				<div class="flex flex-wrap items-center gap-3">
					<div class="flex items-center gap-2 flex-1 min-w-[200px] max-w-sm">
						<Input
							class="w-full"
							placeholder="Search by user or action..."
							bind:value={search}
							onkeydown={(e) => e.key === "Enter" && handleSearch()}
						/>
						<Button variant="outline" size="sm" onclick={handleSearch}>
							<Search class="size-4" />
						</Button>
					</div>

					<DropdownMenu>
						<DropdownMenuTrigger>
							<Button variant="outline" size="sm" class="gap-2">
								<Filter class="size-3.5" />
								{actionOptions.find((o) => o.value === actionFilter)?.label ?? "All Actions"}
							</Button>
						</DropdownMenuTrigger>
						<DropdownMenuContent align="end">
							{#each actionOptions as option}
								<DropdownMenuItem
									onclick={() => setActionFilter(option.value)}
									class={actionFilter === option.value ? "bg-accent" : ""}
								>
									{option.label}
								</DropdownMenuItem>
							{/each}
						</DropdownMenuContent>
					</DropdownMenu>

					<DropdownMenu>
						<DropdownMenuTrigger>
							<Button variant="outline" size="sm" class="gap-2">
								{resourceTypeOptions.find((o) => o.value === resourceTypeFilter)?.label ?? "All Resources"}
							</Button>
						</DropdownMenuTrigger>
						<DropdownMenuContent align="end">
							{#each resourceTypeOptions as option}
								<DropdownMenuItem
									onclick={() => setResourceTypeFilter(option.value)}
									class={resourceTypeFilter === option.value ? "bg-accent" : ""}
								>
									{option.label}
								</DropdownMenuItem>
							{/each}
						</DropdownMenuContent>
					</DropdownMenu>
				</div>

				<div class="flex flex-wrap items-center gap-3">
					<div class="flex flex-col gap-1">
						<Label class="text-xs text-muted-foreground">From</Label>
						<Input type="date" class="w-40" bind:value={dateFrom} />
					</div>
					<div class="flex flex-col gap-1">
						<Label class="text-xs text-muted-foreground">To</Label>
						<Input type="date" class="w-40" bind:value={dateTo} />
					</div>
					{#if search || actionFilter !== "all" || resourceTypeFilter !== "all" || dateFrom || dateTo}
						<Button
							variant="ghost"
							size="sm"
							class="mt-4"
							onclick={() => {
								search = "";
								actionFilter = "all";
								resourceTypeFilter = "all";
								dateFrom = "";
								dateTo = "";
								page = 1;
							}}
						>
							Clear filters
						</Button>
				{/if}
				</div>
			</div>

			<!-- Table -->
			{#if loading && logs.length === 0}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(5) as _}
						<div class="h-12 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if error}
				<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
					<AlertCircle class="size-8 text-red-500 opacity-60" />
					<span>{error}</span>
					<Button variant="outline" size="sm" onclick={() => fetchLogs()}>Retry</Button>
				</div>
			{:else if logs.length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<ClipboardList class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">
						{search || actionFilter !== "all" || resourceTypeFilter !== "all"
							? "No audit logs match the current filters."
							: "No audit logs recorded yet."}
					</p>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Timestamp</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">User</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Action</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground hidden sm:table-cell">Resource Type</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground hidden md:table-cell">Resource ID</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each logs as log (log.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 text-muted-foreground text-xs">
										{formatDate(log.created_at)}
									</td>
									<td class="px-5 py-3">
										<span class="text-sm font-medium">{log.user_email}</span>
									</td>
									<td class="px-5 py-3">
										<span class="inline-flex items-center px-2 py-0.5 rounded-full text-xs font-semibold {actionBadgeClass(log.action)}">
											{log.action}
										</span>
									</td>
									<td class="px-5 py-3 hidden sm:table-cell">
										<span class="text-xs text-muted-foreground">{log.resource_type}</span>
									</td>
									<td class="px-5 py-3 text-muted-foreground font-mono text-xs hidden md:table-cell truncate max-w-[200px]" title={log.resource_id ?? ""}>
										{log.resource_id ?? "-"}
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>

				<!-- Pagination -->
				{#if totalPages > 1}
					<div class="flex items-center justify-between">
						<span class="text-xs text-muted-foreground">
							{total} log{total !== 1 ? "s" : ""} &middot; Page {page} of {totalPages}
						</span>
						<div class="flex items-center gap-1">
							<Button variant="outline" size="sm" disabled={page <= 1} onclick={prevPage}>
								<ChevronLeft class="size-4" />
								Previous
							</Button>
							<Button variant="outline" size="sm" disabled={page >= totalPages} onclick={nextPage}>
								Next
								<ChevronRight class="size-4" />
							</Button>
						</div>
					</div>
				{/if}
			{/if}
		</div>
	</Card>
</div>
