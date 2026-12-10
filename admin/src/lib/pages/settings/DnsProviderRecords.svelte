<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import {
		dnsProvidersApi,
		type DnsProvider,
		type DnsRecord,
		type StoredRecord,
		type StoredZone,
	} from "$lib/api/client";

	// The zones a zone sync stored for one DNS provider, the records Oxploy tracks in them, and
	// the records of one zone as the provider holds them. Oxploy answers with `501` for a provider
	// of another type than Cloudflare, so the zones of one are not synced.
	let { provider }: { provider: DnsProvider } = $props();

	const managed = $derived(provider.provider_type === "cloudflare");
	const overview = useQuery(() => dnsProvidersApi.managedDns(provider.id));
	const zones = $derived(overview.data?.zones ?? []);
	const tracked = $derived(overview.data?.records ?? []);

	function zoneName(zoneId: string): string {
		return zones.find((zone) => zone.zone_id === zoneId)?.name ?? zoneId;
	}

	let note = $state<{ ok: boolean; text: string } | null>(null);
	const syncMut = useMutation(
		(_v: void) => dnsProvidersApi.syncZones(provider.id),
		{
			onSuccess: (result) => {
				note = { ok: true, text: `Stored ${result.synced} zones. A domain created under one of them gets its record made there.` };
				void overview.refetch();
			},
		},
	);

	// The table keys its rows by `id`, which the answers of the zones and of the tracked records do not send.
	type ZoneRow = StoredZone & { id: string };
	type TrackedRow = StoredRecord & { id: string };
	const zoneRows = $derived<ZoneRow[]>(zones.map((zone) => ({ ...zone, id: zone.zone_id })));
	const trackedRows = $derived<TrackedRow[]>(tracked.map((record) => ({ ...record, id: record.record_id })));

	const zoneColumns: Column<ZoneRow>[] = [
		{ label: "Zone", value: (zone) => zone.name, class: "font-mono text-xs" },
		{ label: "Account", value: (zone) => zone.account_name ?? zone.account_id },
	];
	const trackedColumns: Column<TrackedRow>[] = [
		{ label: "Name", value: (record) => record.name, class: "font-mono text-xs" },
		{ label: "Type", value: (record) => record.record_type },
		{ label: "Points at", value: (record) => record.content },
		{ label: "Zone", value: (record) => zoneName(record.zone_id) },
		{ label: "Made by", value: (record) => (record.owned ? "Oxploy" : "Someone else") },
		{
			label: "Used by",
			value: (record) => (record.references === 1 ? "1 domain" : `${record.references} domains`),
		},
	];

	// ── The records of one zone, as the provider holds them ─────────────

	let zone = $state<StoredZone | null>(null);
	let records = $state<DnsRecord[] | null>(null);
	let recordsError = $state<string | null>(null);

	async function loadRecords() {
		if (!zone) return;
		records = null;
		recordsError = null;
		try {
			records = (await dnsProvidersApi.records(provider.id, zone.provider_zone_id)).records ?? [];
		} catch (error) {
			recordsError = error instanceof Error ? error.message : String(error);
		}
	}
	function openRecords(target: StoredZone) {
		zone = target;
		void loadRecords();
	}
	function refreshRecords() {
		void loadRecords();
		void overview.refetch();
	}

	// A record Oxploy tracks is one of these: it is made again when the domain that uses it is saved.
	function isTracked(record: DnsRecord): boolean {
		return tracked.some((row) => row.provider_record_id === record.id);
	}

	const RECORD_TYPES = ["A", "AAAA", "CNAME", "MX", "NS", "SRV", "TXT"].map((type) => ({ value: type, label: type }));
	type NewRecord = { type: string; name: string; content: string; ttl: number | null; proxied: boolean };
	const emptyRecord: NewRecord = { type: "A", name: "", content: "", ttl: null, proxied: false };
	let newRecord = $state<NewRecord>({ ...emptyRecord });
	const newRecordFields: Field<NewRecord>[] = [
		{ kind: "select", name: "type", label: "Type", options: RECORD_TYPES },
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "app.example.com" },
		{ kind: "text", name: "content", label: "Points at", required: true, placeholder: "203.0.113.10" },
		{ kind: "number", name: "ttl", label: "TTL in seconds", min: 1, help: "Empty is automatic." },
		{ kind: "toggle", name: "proxied", label: "Proxied through Cloudflare" },
	];
	const createRecordMut = useMutation(
		(_v: void) =>
			dnsProvidersApi.createRecord(provider.id, {
				zone_id: zone?.provider_zone_id ?? "",
				type: newRecord.type,
				name: newRecord.name.trim(),
				content: newRecord.content.trim(),
				ttl: newRecord.ttl ?? 1,
				proxied: newRecord.proxied,
			}),
		{
			onSuccess: () => {
				newRecord = { ...emptyRecord };
				refreshRecords();
			},
		},
	);

	// Only what changed is sent: a type that cannot be proxied is left alone, and so is the
	// comment that marks a record as Oxploy's.
	type EditRecord = { name: string; content: string; ttl: number | null; proxied: boolean; comment: string };
	let editing = $state<DnsRecord | null>(null);
	let edit = $state<EditRecord>({ name: "", content: "", ttl: null, proxied: false, comment: "" });
	const editFields: Field<EditRecord>[] = [
		{ kind: "text", name: "name", label: "Name", required: true },
		{ kind: "text", name: "content", label: "Points at", required: true },
		{ kind: "number", name: "ttl", label: "TTL in seconds", min: 1, help: "Empty is automatic." },
		{ kind: "toggle", name: "proxied", label: "Proxied through Cloudflare" },
		{
			kind: "text",
			name: "comment",
			label: "Comment",
			help: "A comment that says the record is managed by Oxploy is what lets Oxploy change it later.",
		},
	];
	function openEdit(record: DnsRecord) {
		editing = record;
		edit = {
			name: record.name,
			content: record.content,
			ttl: record.ttl ?? null,
			proxied: record.proxied === true,
			comment: record.comment ?? "",
		};
	}
	const editRecordMut = useMutation(
		(_v: void) => {
			if (!editing || !zone) return Promise.reject(new Error("No record is open."));
			return dnsProvidersApi.updateRecord(provider.id, editing.id, {
				zone_id: zone.provider_zone_id,
				name: edit.name.trim(),
				content: edit.content.trim(),
				...(edit.ttl !== null ? { ttl: edit.ttl } : {}),
				...(edit.proxied !== (editing.proxied === true) ? { proxied: edit.proxied } : {}),
				...(edit.comment.trim() ? { comment: edit.comment.trim() } : {}),
			});
		},
		{
			onSuccess: () => {
				editing = null;
				refreshRecords();
			},
		},
	);

	let deleting = $state<DnsRecord | null>(null);
	const deleteRecordMut = useMutation(
		(record: DnsRecord) => dnsProvidersApi.deleteRecord(provider.id, zone?.provider_zone_id ?? "", record.id),
		{
			onSuccess: () => {
				deleting = null;
				refreshRecords();
			},
		},
	);

	const recordColumns: Column<DnsRecord>[] = [
		{ label: "Type", value: (record) => record.type },
		{ label: "Name", value: (record) => record.name, class: "font-mono text-xs" },
		{ label: "Points at", value: (record) => record.content, class: "font-mono text-xs" },
		{ label: "TTL", value: (record) => (record.ttl === null || record.ttl === 1 ? "Automatic" : `${record.ttl} s`) },
		{ label: "Proxied", value: (record) => (record.proxied === null ? null : record.proxied ? "Yes" : "No") },
		{ label: "Oxploy", value: (record) => (isTracked(record) ? "Tracked" : null) },
	];
</script>

<section class="flex flex-col gap-4 rounded-lg border p-4" aria-label="Zones and records of {provider.name}">
	<h2 class="text-sm font-semibold">Zones and records of {provider.name}</h2>

	{#if overview.isLoading}
		<p role="status" class="text-sm text-muted-foreground">Loading…</p>
	{:else if overview.error}
		<div role="alert" class="flex flex-col items-start gap-2 text-sm">
			<p class="text-destructive">{overview.error}</p>
			<Button variant="outline" size="sm" onclick={() => overview.refetch()}>Retry</Button>
		</div>
	{:else if overview.data}
		{#if managed}
			<div class="flex flex-wrap items-center gap-2 text-sm">
				<Button variant="outline" size="sm" disabled={syncMut.isPending} onclick={() => syncMut.mutate()}>
					{syncMut.isPending ? "Syncing…" : "Sync zones"}
				</Button>
				<span class="text-muted-foreground">
					{#if overview.data.zones_synced_at}
						Last synced {new Date(overview.data.zones_synced_at).toLocaleString()}.
					{:else}
						No zone stored yet.
					{/if}
				</span>
			</div>
			{#if syncMut.error}
				<p role="alert" class="text-sm text-destructive">{syncMut.error}</p>
			{/if}
		{:else}
			<p class="text-sm text-muted-foreground">
				Zones are synced and records made for Cloudflare alone; the other providers serve the DNS challenge of Let's Encrypt.
			</p>
		{/if}
		{#if note}
			<p role="status" class="text-sm text-muted-foreground">{note.text}</p>
		{/if}

		<h3 class="text-sm font-medium">Zones</h3>
		<ResourceTable
			columns={zoneColumns}
			rows={zoneRows}
			emptyText="No zone stored"
		>
			{#snippet actions(row)}
				<Button
					variant={zone?.zone_id === row.zone_id ? "secondary" : "ghost"}
					size="sm"
					disabled={!managed}
					onclick={() => openRecords(row)}
					aria-label="Records of {row.name}"
				>
					Records
				</Button>
			{/snippet}
		</ResourceTable>

		<h3 class="text-sm font-medium">Records Oxploy made or follows</h3>
		<p class="text-sm text-muted-foreground">
			Made when a domain under a zone is saved, followed when its server moves, and deleted when no domain uses them.
		</p>
		<ResourceTable columns={trackedColumns} rows={trackedRows} emptyText="Oxploy tracks no record of this provider" />
	{/if}

	{#if zone}
		<div class="flex flex-col gap-3 border-t pt-4">
			<h3 class="text-sm font-medium">Records of {zone.name} at the provider</h3>
			<ResourceForm
				class="max-w-md"
				fields={newRecordFields}
				bind:values={newRecord}
				title="Add a record"
				submitLabel="Add record"
				pendingLabel="Adding…"
				pending={createRecordMut.isPending}
				error={createRecordMut.error}
				fieldErrors={createRecordMut.fields}
				onsubmit={() => createRecordMut.mutate()}
			/>
			{#if recordsError}
				<div role="alert" class="flex flex-col items-start gap-2 text-sm">
					<p class="text-destructive">{recordsError}</p>
					<Button variant="outline" size="sm" onclick={loadRecords}>Retry</Button>
				</div>
			{:else}
				<ResourceTable
					columns={recordColumns}
					rows={records}
					loading={records === null}
					emptyText="No record in this zone"
				>
					{#snippet actions(record)}
						<Button variant="ghost" size="sm" onclick={() => openEdit(record)} aria-label="Change {record.name}">
							Change
						</Button>
						<Button
							variant="ghost"
							size="sm"
							class="text-destructive hover:text-destructive"
							onclick={() => (deleting = record)}
							aria-label="Delete {record.name}"
						>
							Delete
						</Button>
					{/snippet}
				</ResourceTable>
			{/if}
		</div>
	{/if}
</section>

<Dialog open={editing !== null} onOpenChange={(open) => { if (!open) editing = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Change {editing?.name}</DialogTitle>
			<DialogDescription>Only what differs from the record is sent to the provider.</DialogDescription>
		</DialogHeader>
		<ResourceForm
			fields={editFields}
			bind:values={edit}
			submitLabel="Save"
			pendingLabel="Saving…"
			pending={editRecordMut.isPending}
			error={editRecordMut.error}
			fieldErrors={editRecordMut.fields}
			onsubmit={() => editRecordMut.mutate()}
		/>
	</DialogContent>
</Dialog>

<Dialog open={deleting !== null} onOpenChange={(open) => { if (!open) deleting = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Delete the record {deleting?.name}?</DialogTitle>
			<DialogDescription>
				The record is deleted at the provider, and the name stops resolving.
				{#if deleting && isTracked(deleting)}
					Oxploy tracks this record: it is made again when a domain that uses it is saved.
				{/if}
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				variant="destructive"
				disabled={deleteRecordMut.isPending}
				onclick={() => deleting && deleteRecordMut.mutate(deleting)}
			>
				{deleteRecordMut.isPending ? "Deleting…" : "Delete"}
			</Button>
			{#if deleteRecordMut.error}
				<p role="alert" class="text-sm text-destructive">{deleteRecordMut.error}</p>
			{/if}
		</DialogFooter>
	</DialogContent>
</Dialog>
