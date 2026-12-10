<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { ChevronLeft, ChevronRight } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { alertsApi, type Alert } from "$lib/api/client";

	// The alerts the panel stored (NTF-029), each with its state, how often it was seen and how
	// it was resolved. The API pages the list, so one page is read per filter and page; an open
	// alert is closed from the form, with a note.
	type CloseValues = { note: string };
	type Filters = { state: string; severity: string };

	const selectClass =
		"border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 text-sm outline-none";

	const columns: Column<Alert>[] = [
		{ label: "Opened", value: (alert) => when(alert.opened_at) },
		{ label: "Severity", value: (alert) => alert.severity },
		{ label: "State", value: (alert) => alert.state },
		{ label: "Title", value: (alert) => alert.title, class: "font-medium" },
		{
			label: "Event",
			value: (alert) =>
				alert.resource_type ? `${alert.event} on ${alert.resource_type} ${alert.resource_id}` : alert.event,
			class: "font-mono text-xs",
		},
		{ label: "Seen", value: (alert) => alert.occurrences },
		{ label: "Delivered", value: (alert) => `${alert.channels_delivered} of ${alert.channels_subscribed}` },
		{
			label: "Resolution",
			value: (alert) => [alert.resolution, alert.resolution_note, alert.resolved_by].filter(Boolean).join(" — "),
		},
	];

	const closeFields: Field<CloseValues>[] = [
		{ kind: "text", name: "note", label: "Note", placeholder: "Why it is closed" },
	];

	// The filters and the page the table shows. A change reads the first page of the new filter.
	let filters = $state<Filters>({ state: "", severity: "" });
	let page = $state(1);
	const alerts = useQuery(() => alertsApi.list({ ...filters, page }));

	function apply() {
		page = 1;
		picked = null;
		alerts.refetch();
	}

	let picked = $state<Alert | null>(null);
	let note = $state<CloseValues>({ note: "" });

	const closeMut = useMutation(
		(alert: Alert) => alertsApi.close(alert.id, note.note.trim() || undefined),
		{
			onSuccess: (closed) => {
				picked = closed;
				note = { note: "" };
				alerts.refetch();
			},
		},
	);

	function when(iso: string): string {
		const date = new Date(iso);
		return Number.isNaN(date.getTime())
			? iso
			: date.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
	}
</script>

<div class="flex flex-col gap-4">
	<h2 class="text-sm font-semibold">Alert history</h2>
	<div class="flex flex-wrap items-center gap-3">
		<select class={selectClass} bind:value={filters.state} onchange={apply} aria-label="State">
			<option value="">Any state</option>
			<option value="open">Open</option>
			<option value="resolved">Resolved</option>
			<option value="closed">Closed</option>
		</select>
		<select class={selectClass} bind:value={filters.severity} onchange={apply} aria-label="Severity">
			<option value="">Any severity</option>
			<option value="info">Info</option>
			<option value="warn">Warn</option>
			<option value="error">Error</option>
		</select>
		{#if alerts.data}
			<span class="text-sm text-muted-foreground">Page {alerts.data.page} of {Math.max(alerts.data.total_pages, 1)}</span>
		{/if}
	</div>

	<ResourceTable
		{columns}
		rows={alerts.data?.data}
		loading={alerts.isLoading}
		error={alerts.error}
		emptyText="No alert was stored for this filter."
		onRetry={() => alerts.refetch()}
	>
		{#snippet actions(alert)}
			<Button
				variant="outline"
				size="sm"
				disabled={alert.state === "closed"}
				onclick={() => {
					picked = alert;
					note = { note: "" };
					closeMut.reset();
				}}
			>
				Close
			</Button>
		{/snippet}
	</ResourceTable>

	<div class="flex items-center gap-2">
		<Button
			variant="outline"
			size="sm"
			disabled={alerts.isLoading || page <= 1}
			onclick={() => {
				page -= 1;
				picked = null;
				alerts.refetch();
			}}
			aria-label="Previous page"
		>
			<ChevronLeft class="size-4" />
		</Button>
		<Button
			variant="outline"
			size="sm"
			disabled={alerts.isLoading || page >= (alerts.data?.total_pages ?? 1)}
			onclick={() => {
				page += 1;
				picked = null;
				alerts.refetch();
			}}
			aria-label="Next page"
		>
			<ChevronRight class="size-4" />
		</Button>
	</div>

	{#if picked}
		{@const alert = picked}
		<section class="flex max-w-xl flex-col gap-3 rounded-lg border p-4" aria-label="Close an alert">
			<p class="text-sm">{alert.title}{alert.state !== "open" ? ` (it is ${alert.state})` : ""}</p>
			<ResourceForm
				fields={closeFields}
				bind:values={note}
				title="Close it"
				description="A closed alert is kept in the history and is not raised again for what it already reported."
				submitLabel="Close alert"
				pendingLabel="Closing…"
				pending={closeMut.isPending}
				error={closeMut.error}
				fieldErrors={closeMut.fields}
				onsubmit={() => closeMut.mutate(alert)}
				oncancel={() => (picked = null)}
			/>
		</section>
	{/if}
</div>
