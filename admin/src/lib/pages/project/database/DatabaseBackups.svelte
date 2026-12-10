<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import type { Schema } from "$lib/api/generated";
	import { backupApi, destinationsApi } from "$lib/api/client";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import DeploymentLogs from "$lib/components/DeploymentLogs.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogDescription,
		DialogFooter,
	} from "$lib/components/ui/dialog";

	// The backups of one database, which the backup rows name by their `app_name`.
	let {
		engine,
		serviceId,
		appName,
		walArchiving,
	}: { engine: string; serviceId: string; appName: string; walArchiving: boolean } = $props();

	type Backup = Schema<"BackupResponse">;
	type Execution = Schema<"BackupExecutionResponse"> & { id: string };
	type FileEntry = Schema<"BackupFileEntry"> & { id: string };

	const backupsQuery = useQuery(() => backupApi.listByApp(appName));
	const backups = $derived(backupsQuery.data ?? []);
	const destinationsQuery = useQuery(() => destinationsApi.list());
	const destinations = $derived(destinationsQuery.data ?? []);

	function destinationName(id: string | null | undefined): string {
		return id ? (destinations.find((d) => d.id === id)?.name ?? id) : "";
	}
	function when(stamp: string | null | undefined): string {
		return stamp ? new Date(stamp).toLocaleString() : "";
	}

	const columns: Column<Backup>[] = [
		{ label: "Schedule", value: (b) => b.schedule || "Manual", class: "font-mono text-xs" },
		{ label: "Enabled", value: (b) => (b.enabled ? "Active" : "Inactive") },
		{ label: "Database", value: (b) => b.database },
		{ label: "Destination", value: (b) => destinationName(b.destination_id) },
		{
			label: "Replica",
			value: (b) => destinationName(b.replica_destination_id),
		},
		{ label: "Last success", value: (b) => when(b.last_success_at) },
	];

	// Creating and editing a backup take the same fields. The replica is a second S3
	// destination that receives a copy after the primary upload (BAK-013).
	type Values = {
		schedule: string;
		destination_id: string;
		replica_destination_id: string;
		database: string;
		keep_latest_count: number | null;
		wal_archiving: boolean;
	};
	function empty(): Values {
		return {
			schedule: "",
			destination_id: "",
			replica_destination_id: "",
			database: "",
			keep_latest_count: null,
			wal_archiving: false,
		};
	}
	let editing = $state<Backup | "new" | null>(null);
	let values = $state<Values>(empty());

	function open(target: Backup | "new") {
		editing = target;
		values =
			target === "new"
				? empty()
				: {
						schedule: target.schedule,
						destination_id: target.destination_id,
						replica_destination_id: target.replica_destination_id ?? "",
						database: target.database,
						keep_latest_count: target.keep_latest_count ?? null,
						wal_archiving: target.wal_archiving,
					};
	}

	const fields = $derived.by(() => {
		const list: Field<Values>[] = [
			{ kind: "text", name: "schedule", label: "Schedule (cron)", placeholder: "0 2 * * *", help: "Empty backs up by hand alone." },
			{
				kind: "select",
				name: "destination_id",
				label: "Destination",
				required: true,
				placeholder: "Choose an S3 destination",
				options: destinations.map((d) => ({ value: d.id, label: d.name })),
			},
			{
				kind: "select",
				name: "replica_destination_id",
				label: "Replica destination",
				placeholder: "None",
				options: destinations.filter((d) => d.id !== values.destination_id).map((d) => ({ value: d.id, label: d.name })),
			},
			{ kind: "text", name: "database", label: "Database", help: "Empty takes the database of the service." },
			{ kind: "number", name: "keep_latest_count", label: "Keep the latest", min: 1, help: "How many files to keep. Empty keeps every one." },
		];
		if (walArchiving) {
			list.push({
				kind: "toggle",
				name: "wal_archiving",
				label: "Keep a continuous archive of WAL",
				help: "Lets the database be restored to a moment. The next run restarts the database once for it.",
			});
		}
		return list;
	});

	const saveMut = useMutation(
		(_v: void) => {
			if (!editing) return Promise.reject(new Error("No backup is being edited."));
			return editing === "new"
				? backupApi.create({
						service_type: engine,
						service_id: serviceId,
						database: values.database || undefined,
						schedule: values.schedule || undefined,
						retention: values.keep_latest_count ?? undefined,
						destination_id: values.destination_id,
						replica_destination_id: values.replica_destination_id || undefined,
						wal_archiving: walArchiving ? values.wal_archiving : undefined,
					})
				: backupApi.update(editing.id, {
						schedule: values.schedule,
						destination_id: values.destination_id,
						replica_destination_id: values.replica_destination_id,
						database: values.database,
						keep_latest_count: values.keep_latest_count ?? undefined,
						wal_archiving: walArchiving ? values.wal_archiving : undefined,
					});
		},
		{
			onSuccess: () => {
				editing = null;
				void backupsQuery.refetch();
			},
		},
	);

	// What a backup, a restore or a run writes while it works streams from its deployment.
	let logDeployment = $state("");
	const runMut = useMutation((id: string) => backupApi.manual(id, engine), {
		onSuccess: (run) => {
			if (run.deployment_id) logDeployment = run.deployment_id;
			void backupsQuery.refetch();
		},
	});

	// The history of one backup: each of its runs, and the files its destination holds.
	let historyOf = $state<string | null>(null);
	let executions = $state<Execution[] | null>(null);
	let files = $state<FileEntry[] | null>(null);
	let historyError = $state<string | null>(null);

	async function loadHistory(id: string) {
		historyOf = id;
		executions = null;
		files = null;
		historyError = null;
		try {
			const [runs, listed] = await Promise.all([backupApi.executions(id), backupApi.files(id)]);
			if (historyOf !== id) return;
			executions = runs.map((run) => ({ ...run, id: run.job_id }));
			files = listed.files
				.filter((entry) => !entry.is_dir)
				.map((entry) => ({ ...entry, id: entry.path }));
		} catch (e) {
			if (historyOf === id) historyError = e instanceof Error ? e.message : String(e);
		}
	}

	const executionColumns: Column<Execution>[] = [
		{ label: "Run", value: (run) => when(run.created_at) },
		{ label: "Status", value: (run) => run.status },
		{ label: "Size", value: (run) => (run.size_bytes === null || run.size_bytes === undefined ? "" : `${run.size_bytes} B`) },
		{ label: "Took", value: (run) => `${run.duration_ms} ms` },
		{ label: "Replica", value: (run) => (run.replica_uploaded === null || run.replica_uploaded === undefined ? "" : run.replica_uploaded ? "Copied" : "Failed") },
		{ label: "Error", value: (run) => run.error ?? run.replica_warning },
	];
	const fileColumns: Column<FileEntry>[] = [
		{ label: "File", value: (entry) => entry.name, class: "font-mono text-xs" },
		{ label: "Size", value: (entry) => `${entry.size} B` },
	];

	const downloadMut = useMutation(
		({ id, key }: { id: string; key?: string }) => backupApi.downloadUrl(id, key),
		{
			onSuccess: (link) => {
				window.open(link.url, "_blank", "noopener");
			},
		},
	);

	// A restore replaces what the database holds with the dump. A ClickHouse or a SQLite one is
	// refused by a database that is not empty unless it says `overwrite`.
	const engineTakesOverwrite = $derived(engine === "clickhouse" || engine === "sqlite");
	let restoreAsk = $state<Backup | null>(null);
	let overwrite = $state(false);
	const restoreMut = useMutation(
		(_v: void) => {
			if (!restoreAsk) return Promise.reject(new Error("No backup to restore."));
			return engineTakesOverwrite
				? backupApi.restoreEngine(restoreAsk.id, engine as "clickhouse" | "sqlite", { overwrite })
				: backupApi.restoreWithLogs(restoreAsk.id, {});
		},
		{
			onSuccess: (queued) => {
				restoreAsk = null;
				logDeployment = queued.deployment_id;
			},
		},
	);

	const deleteMut = useMutation((id: string) => backupApi.delete(id), {
		onSuccess: () => {
			historyOf = null;
			void backupsQuery.refetch();
		},
	});
</script>

<div class="flex flex-col gap-4">
	<div class="flex items-center justify-between">
		<h2 class="text-sm font-semibold">Backups</h2>
		<Button size="sm" onclick={() => open("new")}>Create Backup</Button>
	</div>

	<ResourceTable
		{columns}
		rows={backupsQuery.isLoading ? null : backups}
		loading={backupsQuery.isLoading}
		error={backupsQuery.error}
		onRetry={() => backupsQuery.refetch()}
		emptyText="No backup configured."
	>
		{#snippet actions(b)}
			<Button variant="ghost" size="sm" disabled={runMut.isPending} onclick={() => runMut.mutate(b.id)}>Run now</Button>
			<Button variant="ghost" size="sm" onclick={() => (historyOf === b.id ? (historyOf = null) : loadHistory(b.id))}>
				{historyOf === b.id ? "Hide history" : "History"}
			</Button>
			<Button variant="ghost" size="sm" onclick={() => { overwrite = false; restoreAsk = b; }}>Restore</Button>
			<Button variant="ghost" size="sm" onclick={() => open(b)}>Edit</Button>
			<Button variant="ghost" size="sm" class="text-destructive" disabled={deleteMut.isPending} onclick={() => deleteMut.mutate(b.id)}>Delete</Button>
		{/snippet}
	</ResourceTable>

	{#if historyOf}
		{@const historyId = historyOf}
		<section class="flex flex-col gap-3 rounded-lg border p-3">
			<h3 class="text-sm font-semibold">History</h3>
			{#if historyError}
				<p role="alert" class="text-sm text-destructive">{historyError}</p>
			{:else if executions === null || files === null}
				<p role="status" class="text-sm text-muted-foreground">Loading…</p>
			{:else}
				<ResourceTable columns={executionColumns} rows={executions} emptyText="No run yet." />
				<div class="flex items-center justify-between gap-2">
					<h3 class="text-sm font-semibold">Files</h3>
					<Button
						variant="outline"
						size="sm"
						disabled={downloadMut.isPending}
						onclick={() => downloadMut.mutate({ id: historyId })}
					>
						Download the newest
					</Button>
				</div>
				<ResourceTable columns={fileColumns} rows={files} emptyText="No file in the destination yet.">
					{#snippet actions(entry)}
						<Button
							variant="ghost"
							size="sm"
							disabled={downloadMut.isPending}
							onclick={() => downloadMut.mutate({ id: historyId, key: entry.path })}
						>
							Download
						</Button>
					{/snippet}
				</ResourceTable>
				{#if downloadMut.isError}
					<p role="alert" class="text-sm text-destructive">{downloadMut.error}</p>
				{/if}
			{/if}
		</section>
	{/if}

	{#key logDeployment}
		{#if logDeployment}
			<h3 class="text-sm font-semibold">Log</h3>
			<DeploymentLogs deploymentId={logDeployment} />
		{/if}
	{/key}
</div>

<Dialog open={editing !== null} onOpenChange={(open) => { if (!open) editing = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>{editing === "new" ? "Create Backup" : "Edit Backup"}</DialogTitle>
			<DialogDescription>Where each dump goes, and when it is taken.</DialogDescription>
		</DialogHeader>
		<div class="py-4">
			<ResourceForm
				{fields}
				{values}
				submitLabel="Save"
				pending={saveMut.isPending}
				error={saveMut.error}
				fieldErrors={saveMut.fields}
				onsubmit={() => saveMut.mutate()}
				oncancel={() => (editing = null)}
			/>
		</div>
	</DialogContent>
</Dialog>

<Dialog open={restoreAsk !== null} onOpenChange={(open) => { if (!open) restoreAsk = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Restore {restoreAsk?.database || appName}</DialogTitle>
			<DialogDescription>
				The newest dump of this backup replaces what the database holds. Its log shows below while it runs.
			</DialogDescription>
		</DialogHeader>
		{#if engineTakesOverwrite}
			<div class="flex items-center gap-2 py-4">
				<input
					id="db-restore-overwrite"
					type="checkbox"
					class="size-4 accent-primary"
					checked={overwrite}
					onchange={(event) => (overwrite = event.currentTarget.checked)}
				/>
				<Label for="db-restore-overwrite" class="font-normal">Replace what the database holds</Label>
			</div>
		{/if}
		{#if restoreMut.isError}
			<p role="alert" class="text-sm text-destructive">{restoreMut.error}</p>
		{/if}
		<DialogFooter>
			<Button variant="outline" onclick={() => (restoreAsk = null)}>Cancel</Button>
			<Button variant="destructive" disabled={restoreMut.isPending} onclick={() => restoreMut.mutate()}>
				{restoreMut.isPending ? "Queuing…" : "Restore"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
