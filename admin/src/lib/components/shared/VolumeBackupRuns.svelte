<script lang="ts">
	import { volumeBackupApi } from "$lib/api/client";
	import type { Schema } from "$lib/api/generated";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";

	let { backupId, name }: { backupId: string; name: string } = $props();

	type Run = Schema<"VolumeBackupExecutionResponse"> & { id: string };

	let runs = $state<Run[] | null>(null);
	let error = $state<Error | null>(null);

	async function load(id: string) {
		runs = null;
		error = null;
		try {
			const listed = await volumeBackupApi.executions(id);
			if (id === backupId) runs = listed.map((run) => ({ ...run, id: run.job_id }));
		} catch (e) {
			if (id === backupId) error = e instanceof Error ? e : new Error(String(e));
		}
	}

	$effect(() => {
		void load(backupId);
	});

	function when(stamp: string | null | undefined): string {
		return stamp ? new Date(stamp).toLocaleString() : "";
	}

	const columns: Column<Run>[] = [
		{ label: "Status", value: (run) => run.status },
		{ label: "Started", value: (run) => when(run.started_at) },
		{ label: "Finished", value: (run) => when(run.finished_at) },
		{ label: "Size", value: (run) => (run.size_bytes === null || run.size_bytes === undefined ? "" : `${run.size_bytes} B`) },
		{ label: "File", value: (run) => run.file_key, class: "font-mono text-xs" },
		{ label: "Error", value: (run) => run.error },
	];
</script>

<section class="flex flex-col gap-3 rounded-lg border p-3">
	<h3 class="text-sm font-semibold">Runs of {name}</h3>
	<ResourceTable
		{columns}
		rows={runs}
		loading={runs === null && error === null}
		error={error?.message ?? null}
		onRetry={() => load(backupId)}
		emptyText="No run yet."
	/>
</section>
