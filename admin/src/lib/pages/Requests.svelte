<script lang="ts">
	import { untrack } from "svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Clock, Globe, RefreshCw } from "lucide-svelte";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { accessLogsApi, serverSettingsApi, type AccessLog } from "$lib/api/client";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";

	type StatusFilter = "all" | "2xx" | "3xx" | "4xx" | "5xx";

	const methodOptions = ["GET", "POST", "PUT", "DELETE", "PATCH"];
	const statusOptions: { value: StatusFilter; label: string }[] = [
		{ value: "all", label: "All status" },
		{ value: "2xx", label: "2xx" },
		{ value: "3xx", label: "3xx" },
		{ value: "4xx", label: "4xx" },
		{ value: "5xx", label: "5xx" },
	];

	let methodFilter = $state("all");
	let statusFilter = $state<StatusFilter>("all");
	let autoRefresh = $state(false);

	const logsQuery = useQuery(() =>
		accessLogsApi.list({
			page: 1,
			perPage: 50,
			sort: "-time",
			...(methodFilter !== "all" ? { method: methodFilter } : {}),
			...(statusFilter !== "all" ? { status: statusFilter } : {}),
		}),
	);

	// A filter change reads the log again at once.
	let firstRead = true;
	$effect(() => {
		void methodFilter;
		void statusFilter;
		if (firstRead) {
			firstRead = false;
			return;
		}
		untrack(() => void logsQuery.refetch());
	});

	// While Live is on, the log is read again every five seconds.
	$effect(() => {
		if (!autoRefresh) return;
		untrack(() => void logsQuery.refetch());
		const timer = setInterval(() => untrack(() => void logsQuery.refetch()), 5_000);
		return () => clearInterval(timer);
	});

	const rows = $derived(logsQuery.data?.data ?? null);

	// ── The switch of the access log, and its cleanup schedule ──────────

	let requestsActive = $state(false);
	// Why the switch is as it is: what `GET` says of a host that routes
	// through another proxy, or what the last toggle did or was refused for.
	let statusNote = $state<string | null>(null);
	let toggleNote = $state<string | null>(null);
	let cleanupActive = $state(false);
	let cleanupCron = $state("0 3 * * *");

	const requestsQuery = useQuery(() => serverSettingsApi.requestsActive());
	$effect(() => {
		if (requestsQuery.data) {
			requestsActive = requestsQuery.data.enabled;
			statusNote = requestsQuery.data.message ?? null;
		}
	});
	const cleanupQuery = useQuery(() => serverSettingsApi.getLogCleanup());
	$effect(() => {
		if (cleanupQuery.data) {
			cleanupActive = cleanupQuery.data.active;
			cleanupCron = cleanupQuery.data.cron;
		}
	});

	const toggleRequestsMut = useMutation(
		(enabled: boolean) => serverSettingsApi.toggleRequests(enabled),
		{
			onSuccess: (result) => {
				toggleNote = result.warning ?? result.message ?? null;
				requestsQuery.refetch();
			},
			onError: (error) => {
				toggleNote = error;
			},
		},
	);
	const saveCleanupMut = useMutation(
		() => serverSettingsApi.updateLogCleanup(cleanupCron.trim()),
		{ onSuccess: () => cleanupQuery.refetch() },
	);

	function formatTime(iso: string): string {
		return new Date(iso).toLocaleString(undefined, {
			month: "short",
			day: "numeric",
			hour: "2-digit",
			minute: "2-digit",
			second: "2-digit",
		});
	}

	function formatDuration(ms: number): string {
		return ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${ms}ms`;
	}

	const columns: Column<AccessLog>[] = [
		{ label: "Method", value: (row) => row.method, class: "font-mono text-xs" },
		{ label: "Path", value: (row) => row.path, class: "font-mono text-xs" },
		{ label: "Status", value: (row) => row.status },
		{ label: "Duration", value: (row) => formatDuration(row.latency) },
		{ label: "Service", value: (row) => row.service },
		{ label: "Timestamp", value: (row) => formatTime(row.time) },
	];

	const selectClass =
		"dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base outline-none md:text-sm";
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4">
				<div class="flex items-center gap-2.5">
					<Globe class="size-5 text-muted-foreground" />
					<div>
						<h1 class="text-3xl font-semibold tracking-tight">Requests</h1>
						<p class="text-sm text-muted-foreground mt-0.5">Browse recent HTTP requests</p>
					</div>
				</div>

				<div class="flex flex-wrap items-end gap-6">
					<div class="flex flex-col gap-1">
						<span class="text-xs text-muted-foreground uppercase tracking-wider">Request tracking</span>
						<div class="flex items-center gap-2">
							<span class="text-sm {requestsActive ? 'text-emerald-600' : 'text-muted-foreground'}">
								{requestsActive ? "Active" : "Inactive"}
							</span>
							<button
								type="button"
								role="switch"
								aria-checked={requestsActive}
								aria-label="Toggle request tracking"
								class="relative inline-flex h-5 w-9 shrink-0 cursor-pointer items-center rounded-full border-2 border-transparent shadow-sm transition-colors {requestsActive ? 'bg-primary' : 'bg-input'}"
								onclick={() => toggleRequestsMut.mutate(!requestsActive)}
							>
								<span class="pointer-events-none block size-4 rounded-full bg-background shadow-lg ring-0 transition-transform {requestsActive ? 'translate-x-4' : 'translate-x-0'}"></span>
							</button>
						</div>
					</div>
					<div class="flex flex-col gap-1">
						<Label for="log-cleanup-cron" class="text-xs text-muted-foreground uppercase tracking-wider">Empty the access log (cron)</Label>
						<div class="flex items-center gap-2">
							<Input id="log-cleanup-cron" class="w-36 font-mono text-xs" bind:value={cleanupCron} />
							<Button variant="outline" size="sm" onclick={() => saveCleanupMut.mutate(undefined)} disabled={saveCleanupMut.isPending}>
								<Clock class="size-3.5" />
								{saveCleanupMut.isPending ? "Saving..." : "Save"}
							</Button>
							<span class="text-xs text-muted-foreground">{cleanupActive ? "enabled" : "disabled"}</span>
						</div>
						{#if saveCleanupMut.error}<p role="alert" class="text-xs text-destructive">{saveCleanupMut.error}</p>{/if}
					</div>
				</div>
				{#if toggleNote ?? statusNote}
					<p class="text-xs text-muted-foreground max-w-xl">
						{toggleNote ?? statusNote}
					</p>
				{/if}
			</div>

			<div class="flex flex-wrap items-end gap-3">
				<div class="flex flex-col gap-1">
					<Label for="requests-method-filter">Method</Label>
					<select id="requests-method-filter" class={selectClass} bind:value={methodFilter}>
						<option value="all">All methods</option>
						{#each methodOptions as method (method)}
							<option value={method}>{method}</option>
						{/each}
					</select>
				</div>
				<div class="flex flex-col gap-1">
					<Label for="requests-status-filter">Status</Label>
					<select id="requests-status-filter" class={selectClass} bind:value={statusFilter}>
						{#each statusOptions as option (option.value)}
							<option value={option.value}>{option.label}</option>
						{/each}
					</select>
				</div>
				<Button
					variant={autoRefresh ? "default" : "outline"}
					size="sm"
					class="gap-2"
					onclick={() => (autoRefresh = !autoRefresh)}
				>
					<RefreshCw class="size-3.5 {autoRefresh ? 'animate-spin' : ''}" />
					{autoRefresh ? "Live" : "Paused"}
				</Button>
				<Button variant="outline" size="sm" class="gap-2" onclick={() => logsQuery.refetch()}>
					<RefreshCw class="size-3.5" />
					Refresh
				</Button>
			</div>

			<ResourceTable
				{columns}
				{rows}
				loading={logsQuery.isLoading}
				error={logsQuery.error}
				emptyText={methodFilter !== "all" || statusFilter !== "all"
					? "No requests match the current filters."
					: "No requests recorded yet."}
				onRetry={() => logsQuery.refetch()}
			/>
		</div>
	</Card>
</div>
