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
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { composeApi, type ServiceAction } from "$lib/api/client";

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
</div>
