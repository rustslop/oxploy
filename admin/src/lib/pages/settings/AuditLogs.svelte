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
	import type { Schema } from "$lib/api/generated";

	// ── Types ────────────────────────────────────────────────────────────

	type AuditLog = Schema<"AuditLogResponse">;
	interface Change {
		field: string;
		old: unknown;
		new: unknown;
	}

	// ── State ────────────────────────────────────────────────────────────

	let logs = $state<AuditLog[]>([]);
	let loading = $state(true);
	let error = $state<string | null>(null);

	let actor = $state("");
	let address = $state("");
	let outcomeFilter = $state("all");
	let expanded = $state<string | null>(null);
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
		{ value: "auth.login", label: "Sign-in" },
		{ value: "auth.logout", label: "Sign-out" },
	];

	const resourceTypeOptions: { value: string; label: string }[] = [
		{ value: "all", label: "All Resources" },
		...["Application", "Compose", "Project", "Server", "User", "Organization", "Notification", "SshKey", "ApiKeys", "Settings"].map(
			(value) => ({ value, label: value }),
		),
	];

	const outcomeOptions: { value: string; label: string }[] = [
		{ value: "all", label: "All Outcomes" },
		{ value: "success", label: "Success" },
		{ value: "denied", label: "Denied" },
		{ value: "failed", label: "Failed" },
	];

	// ── Fetch ────────────────────────────────────────────────────────────

	async function fetchLogs() {
		loading = true;
		error = null;
		try {
			const params = new URLSearchParams();
			if (actor) params.set("user_id", actor);
			if (address) params.set("ip_address", address);
			if (outcomeFilter !== "all") params.set("outcome", outcomeFilter);
			if (actionFilter !== "all") params.set("action", actionFilter);
			if (resourceTypeFilter !== "all") params.set("resource_type", resourceTypeFilter);
			if (dateFrom) params.set("from_date", new Date(`${dateFrom}T00:00:00`).toISOString());
			if (dateTo) params.set("to_date", new Date(`${dateTo}T23:59:59`).toISOString());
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
		outcomeFilter;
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

	function who(log: AuditLog): string {
		const through = log.auth_method === "api_key" || log.auth_method === "service_user" ? `key ${log.api_key_name ?? log.api_key_id}` : log.auth_method;
		return [through, log.impersonator_id && `by ${log.impersonator_id}`, log.ip_address].filter(Boolean).join(" · ");
	}

	function changesOf(log: AuditLog): Change[] {
		return (log.changes as Change[] | null | undefined) ?? [];
	}

	function outcomeClass(outcome: string | null | undefined): string {
		if (outcome === "denied") return "text-red-600 dark:text-red-400";
		if (outcome === "failed") return "text-amber-600 dark:text-amber-400";
		return "text-muted-foreground";
	}

	function setOutcomeFilter(value: string) {
		outcomeFilter = value;
		page = 1;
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
							placeholder="Actor email, user or key ID"
							bind:value={actor}
							onkeydown={(e) => e.key === "Enter" && handleSearch()}
						/>
						<Button variant="outline" size="sm" onclick={handleSearch}>
							<Search class="size-4" />
						</Button>
					</div>

					<Input
						class="w-44"
						placeholder="IP address"
						bind:value={address}
						onkeydown={(e) => e.key === "Enter" && handleSearch()}
					/>

					<DropdownMenu>
						<DropdownMenuTrigger>
							<Button variant="outline" size="sm" class="gap-2">
								{outcomeOptions.find((o) => o.value === outcomeFilter)?.label ?? "All Outcomes"}
							</Button>
						</DropdownMenuTrigger>
						<DropdownMenuContent align="end">
							{#each outcomeOptions as option}
								<DropdownMenuItem
									onclick={() => setOutcomeFilter(option.value)}
									class={outcomeFilter === option.value ? "bg-accent" : ""}
								>
									{option.label}
								</DropdownMenuItem>
							{/each}
						</DropdownMenuContent>
					</DropdownMenu>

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
					{#if actor || address || outcomeFilter !== "all" || actionFilter !== "all" || resourceTypeFilter !== "all" || dateFrom || dateTo}
						<Button
							variant="ghost"
							size="sm"
							class="mt-4"
							onclick={() => {
								actor = "";
								address = "";
								outcomeFilter = "all";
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
						{actor || address || outcomeFilter !== "all" || actionFilter !== "all" || resourceTypeFilter !== "all"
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
								<th class="text-left px-5 py-3 font-medium text-muted-foreground hidden md:table-cell">Resource</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Outcome</th>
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
										<span class="block text-xs text-muted-foreground">{who(log)}</span>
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
										{log.resource_name ?? log.resource_id ?? "-"}
									</td>
									<td class="px-5 py-3 text-xs {outcomeClass(log.outcome)}">
										{log.outcome ?? "-"}{log.status_code && log.outcome !== "success" ? ` (${log.status_code})` : ""}
										{#if changesOf(log).length > 0}
											<button class="block underline" onclick={() => (expanded = expanded === log.id ? null : log.id)}>
												{changesOf(log).length} change{changesOf(log).length === 1 ? "" : "s"}
											</button>
										{/if}
									</td>
								</tr>
								{#if expanded === log.id}
									<tr>
										<td colspan="6" class="px-5 py-3 font-mono text-xs break-all">
											{#each changesOf(log) as change}
												<div>{change.field}: {JSON.stringify(change.old)} → {JSON.stringify(change.new)}</div>
											{/each}
											<div class="text-muted-foreground">{log.user_agent}</div>
										</td>
									</tr>
								{/if}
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