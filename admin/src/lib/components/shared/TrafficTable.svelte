<script lang="ts">
	import type { ResourceTraffic, TrafficEntry } from "$lib/api/client";
	import ResourceTable, { type Column } from "./ResourceTable.svelte";

	// The counted traffic of one application or compose (OBS-019, P17.S22): the overview of the
	// range and the hosts and paths with the most requests, in plain tables.
	let { title, data, loading = false, error = null }: { title?: string; data: ResourceTraffic | null; loading?: boolean; error?: string | null } = $props();

	type EntryRow = TrafficEntry & { id: string };
	const entryColumns: Column<EntryRow>[] = [
		{ label: "Value", value: (row) => row.value, class: "font-mono text-xs" },
		{ label: "Requests", value: (row) => row.requests },
		{ label: "Bytes out", value: (row) => row.bytes_out },
	];
</script>

<div class="flex flex-col gap-3">
	{#if title}<h3 class="text-sm font-semibold">{title}</h3>{/if}
	{#if error}
		<p role="alert" class="text-sm text-destructive">{error}</p>
	{:else if loading}
		<p role="status" class="text-sm text-muted-foreground">Counting…</p>
	{:else if data}
		{#if !data.analytics_enabled}
			<p class="text-sm text-muted-foreground">Traffic analytics are off for this server, so nothing is counted. Turn them on for the server to see its requests here.</p>
		{/if}
		<p class="text-sm text-muted-foreground">
			{data.overview.requests} requests ({data.overview.s2xx} 2xx, {data.overview.bytes_out} bytes out),
			{data.unique_visitors} unique visitors, in the last day.
		</p>
		<h4 class="text-sm font-medium">Top hosts</h4>
		<ResourceTable columns={entryColumns} rows={data.top_hosts.map((entry) => ({ ...entry, id: entry.value }))} emptyText="No request counted yet." />
		<h4 class="text-sm font-medium">Top paths</h4>
		<ResourceTable columns={entryColumns} rows={data.top_paths.map((entry) => ({ ...entry, id: entry.value }))} emptyText="No request counted yet." />
	{/if}
</div>
