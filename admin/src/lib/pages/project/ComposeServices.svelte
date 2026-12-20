<script lang="ts" module>
	/**
	 * The services a compose file names: the keys under its `services:` block, at the indentation of
	 * the first of them. They are the names Docker knows its services by, and the ones
	 * `POST /compose/{id}/services/{service}/…` takes.
	 */
	export function composeServices(file: string): string[] {
		const lines = file.split("\n");
		const start = lines.findIndex((line) => /^services:\s*(#.*)?$/.test(line));
		if (start < 0) return [];
		const names: string[] = [];
		let indent: number | null = null;
		for (const line of lines.slice(start + 1)) {
			const text = line.trim();
			if (!text || text.startsWith("#")) continue;
			const depth = line.length - line.trimStart().length;
			if (indent === null) {
				if (depth === 0) break;
				indent = depth;
			}
			if (depth < indent) break;
			if (depth > indent) continue;
			const key = text.match(/^([A-Za-z0-9_.][A-Za-z0-9_.-]*):(\s|$)/)?.[1];
			if (key) names.push(key);
		}
		return names;
	}
</script>

<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Play, RotateCcw, Square } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { composeApi, type ServiceAction, type ServiceRun } from "$lib/api/client";

	type Service = { id: string };

	const columns: Column<Service>[] = [
		{ label: "Service", value: (service) => service.id, class: "font-medium" },
	];

	const buttons: { action: ServiceAction; label: string; done: string; icon: typeof Play }[] = [
		{ action: "start", label: "Start", done: "started", icon: Play },
		{ action: "stop", label: "Stop", done: "stopped", icon: Square },
		{ action: "restart", label: "Restart", done: "restarted", icon: RotateCcw },
	];

	let { composeId }: { composeId: string } = $props();

	const file = useQuery(() => composeApi.convertedCompose(composeId));
	const services = $derived(
		file.data ? composeServices(file.data.composeFile).map((id) => ({ id })) : null,
	);

	let done = $state<string | null>(null);
	const run = useMutation(
		(target: { service: string; action: ServiceAction }) =>
			composeApi.serviceAction(composeId, target.service, target.action),
		{
			onSuccess: (_result, target) => {
				done = `${target.service} ${buttons.find((entry) => entry.action === target.action)?.done}.`;
			},
		},
	);

	/** Why the action was refused: the reasons the API gave under a field, else its message. */
	const reason = $derived(Object.values(run.fields).flat().join(" ") || run.error);

	// A one-off run of a service (CMP-019): `docker compose run --rm`, in a container of the
	// service's image, environment, volumes and networks that goes when the command ends. The
	// words of the command reach the entrypoint as arguments; Oxploy puts no shell in between.
	type RunValues = { service: string; command: string[] };

	const runFields: Field<RunValues>[] = [
		{ kind: "select", name: "service", label: "Service", options: [], required: true },
		{
			kind: "list",
			name: "command",
			label: "Command",
			required: true,
			placeholder: "sh\n-c\nphp artisan migrate",
			help: "One word a line. To let a shell parse a line, name the shell: sh, -c, then the line.",
		},
	];

	const shownRunFields = $derived(
		runFields.map((field): Field<RunValues> =>
			field.kind === "select" && field.name === "service"
				? { ...field, options: (services ?? []).map((entry) => ({ value: entry.id, label: entry.id })) }
				: field,
		),
	);

	let once = $state<RunValues>({ service: "", command: [] });
	let onceOutput = $state<ServiceRun | null>(null);
	const onceMut = useMutation(
		() => composeApi.runService(composeId, once.service, { command: once.command }),
		{ onSuccess: (result) => (onceOutput = result) },
	);
</script>

<div class="flex flex-col gap-4">
	<ResourceTable
		{columns}
		rows={services}
		loading={file.isLoading}
		error={file.error}
		emptyText="This compose file names no service."
		onRetry={() => file.refetch()}
	>
		{#snippet actions(service)}
			{#each buttons as { action, label, icon: Icon } (action)}
				<Button
					variant="ghost"
					size="sm"
					aria-label="{label} {service.id}"
					title={label}
					onclick={() => {
						done = null;
						run.mutate({ service: service.id, action });
					}}
					disabled={run.isPending}
				>
					<Icon class="size-4" />
				</Button>
			{/each}
		{/snippet}
	</ResourceTable>
	{#if run.isError}
		<p role="alert" class="text-sm text-destructive">{reason}</p>
	{:else if done && !run.isPending}
		<p role="status" class="text-sm text-emerald-600">{done}</p>
	{/if}

	<section class="flex max-w-xl flex-col gap-3 rounded-lg border p-4" aria-label="Run once in a service">
		<ResourceForm
			fields={shownRunFields}
			bind:values={once}
			title="Run once in a service"
			description="A new container of the service runs the command and is removed when it ends. The service need not be running, but the stack must have been deployed."
			submitLabel="Run"
			pendingLabel="Running…"
			pending={onceMut.isPending}
			error={Object.values(onceMut.fields).flat().join(" ") || onceMut.error}
			fieldErrors={onceMut.fields}
			onsubmit={() => {
				onceOutput = null;
				onceMut.mutate();
			}}
		/>
		{#if onceOutput}
			<p class="text-sm">Exited with {onceOutput.exit_code}.</p>
			<pre class="max-h-80 overflow-auto rounded-lg border bg-muted/30 p-3 font-mono text-xs whitespace-pre-wrap">{onceOutput.stdout || onceOutput.stderr || "The command printed nothing."}</pre>
		{/if}
	</section>
</div>
