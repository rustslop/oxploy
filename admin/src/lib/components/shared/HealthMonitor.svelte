<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { healthMonitorApi, type HealthMonitor, type HealthResult } from "$lib/api/client";
	import ResourceForm, { type Field } from "./ResourceForm.svelte";
	import ResourceTable, { type Column } from "./ResourceTable.svelte";
	import TypedConfirm from "./TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";

	// The health monitor of one application (OBS-023, P17.S22): the policy that restarts a
	// failing application at its threshold, and the checks it made.
	let { appId }: { appId: string } = $props();

	const policy = useQuery(() => healthMonitorApi.get(appId));
	const results = useQuery(() => healthMonitorApi.results(appId));

	type PolicyValues = { failure_threshold: number | null; max_restarts: number | null; interval_secs: number | null };
	const policyFields: Field<PolicyValues>[] = [
		{ kind: "number", name: "failure_threshold", label: "Checks in a row that fail before a restart", min: 1, help: "Three failing checks in a row restart the application." },
		{ kind: "number", name: "max_restarts", label: "Restarts before the monitor stops", min: 0, help: "While the application keeps failing, this many restarts are made and the channels are told." },
		{ kind: "number", name: "interval_secs", label: "Seconds between checks", min: 15, help: "15 seconds or more." },
	];

	let values = $state<PolicyValues | null>(null);
	let primed = $state(false);
	$effect(() => {
		if (policy.data && !primed) {
			primed = true;
			values = {
				failure_threshold: policy.data.failure_threshold,
				max_restarts: policy.data.max_restarts,
				interval_secs: policy.data.interval_secs,
			};
		}
	});

	function readPolicy(saved: HealthMonitor) {
		values = { failure_threshold: saved.failure_threshold, max_restarts: saved.max_restarts, interval_secs: saved.interval_secs };
	}

	const saveMut = useMutation(
		(v: PolicyValues) =>
			healthMonitorApi.update(appId, {
				failure_threshold: v.failure_threshold ?? undefined,
				max_restarts: v.max_restarts ?? undefined,
				interval_secs: v.interval_secs ?? undefined,
			}),
		{
			onSuccess: (saved) => {
				readPolicy(saved);
				void results.refetch();
			},
		},
	);

	let confirmRemove = $state(false);
	const removeMut = useMutation(() => healthMonitorApi.remove(appId), {
		onSuccess: () => {
			confirmRemove = false;
			void policy.refetch();
			void results.refetch();
		},
	});

	const resultColumns: Column<HealthResult>[] = [
		{ label: "Checked at", value: (row) => row.checked_at },
		{ label: "Status", value: (row) => row.status },
		{ label: "Took", value: (row) => `${row.duration_ms} ms` },
		{ label: "Restarted", value: (row) => (row.restarted ? "Yes" : "No") },
		{ label: "Reason", value: (row) => row.restart_error ?? row.reason ?? null },
	];
</script>

<div class="flex flex-col gap-4">
	{#if policy.error}
		<p role="alert" class="text-sm text-destructive">{policy.error}</p>
	{:else if policy.data}
		<p class="text-sm text-muted-foreground">
			Last check: {policy.data.last_status ?? "none yet"}{policy.data.last_checked_at ? ` at ${policy.data.last_checked_at}` : ""};
			{policy.data.consecutive_failures} failing in a row, {policy.data.restarts} restarts made
			{#if policy.data.limit_reached} — the restart limit was reached and the channels were told{/if}.
		</p>
	{/if}

	{#if values}
		<ResourceForm
			class="max-w-md"
			fields={policyFields}
			bind:values={values}
			title="Health monitor policy"
			description="After this many failing checks in a row the application is restarted."
			submitLabel="Save policy"
			pending={saveMut.isPending}
			error={saveMut.error}
			fieldErrors={saveMut.fields}
			onsubmit={(v) => saveMut.mutate(v)}
		/>
	{/if}

	<div>
		<Button variant="outline" size="sm" onclick={() => (confirmRemove = true)}>Remove the monitor</Button>
	</div>

	<TypedConfirm
		open={confirmRemove}
		title="Remove the health monitor?"
		description="The application is no longer checked or restarted by the monitor."
		expected="remove"
		confirmLabel="Remove monitor"
		pending={removeMut.isPending}
		error={removeMut.error}
		onconfirm={() => removeMut.mutate()}
		onopenchange={(open) => (confirmRemove = open)}
	/>

	<h3 class="text-sm font-semibold">Checks</h3>
	<ResourceTable columns={resultColumns} rows={results.data} loading={results.isLoading} error={results.error} emptyText="No check yet." onRetry={() => results.refetch()} />
</div>
