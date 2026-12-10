<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { databaseApi, destinationsApi } from "$lib/api/client";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import DeploymentLogs from "$lib/components/DeploymentLogs.svelte";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";

	let {
		engine,
		serviceId,
		targets,
		preset,
	}: { engine: string; serviceId: string; targets: string[]; preset: string } = $props();

	type Values = {
		target: string;
		source: string;
		destination_id: string;
		s3_key: string;
		overwrite: boolean;
	};

	let values = $state<Values>({
		target: "",
		source: "upload",
		destination_id: "",
		s3_key: "",
		overwrite: false,
	});
	// The target follows the preset: a logical database the Databases tab named.
	$effect(() => {
		values.target = preset;
	});
	let file = $state<File | null>(null);
	let deploymentId = $state("");

	const destinationsQuery = useQuery(() => destinationsApi.list());
	const destinations = $derived(destinationsQuery.data ?? []);

	const fields = $derived.by(() => {
		const list: Field<Values>[] = [];
		if (targets.length > 0) {
			list.push({
				kind: "select",
				name: "target",
				label: "Import into",
				options: [
					{ value: "", label: "The database of this service" },
					...targets.map((name) => ({ value: name, label: name })),
				],
			});
		}
		list.push({
			kind: "select",
			name: "source",
			label: "Dump",
			options: [
				{ value: "upload", label: "A file on this computer" },
				{ value: "s3", label: "An object of an S3 destination" },
			],
		});
		if (values.source === "s3") {
			list.push({
				kind: "select",
				name: "destination_id",
				label: "Destination",
				required: true,
				placeholder: "Choose a destination",
				options: destinations.map((d) => ({ value: d.id, label: d.name })),
			});
			list.push({ kind: "text", name: "s3_key", label: "Object key", required: true });
		}
		list.push({
			kind: "toggle",
			name: "overwrite",
			label: "Replace what the database holds",
			help: "Without it, the import ends before it writes when the database holds anything.",
		});
		return list;
	});

	const needsFile = $derived(values.source === "upload" && !file);

	const importMut = useMutation(
		(_v: void) => {
			const api = databaseApi(engine);
			const source =
				values.source === "upload"
					? { kind: "upload" as const, file: file as File, overwrite: values.overwrite }
					: {
							kind: "s3" as const,
							destination_id: values.destination_id,
							s3_key: values.s3_key,
							overwrite: values.overwrite,
						};
			return values.target ? api.importInto(serviceId, values.target, source) : api.importDump(serviceId, source);
		},
		{
			onSuccess: (queued) => {
				deploymentId = queued.deploymentId;
			},
		},
	);

	function onFile(event: Event) {
		file = event.currentTarget instanceof HTMLInputElement ? event.currentTarget.files?.[0] ?? null : null;
	}
</script>

<div class="flex flex-col gap-4">
	{#if values.source === "upload"}
		<div class="flex flex-col gap-2">
			<Label for="db-import-file">Dump file</Label>
			<Input id="db-import-file" type="file" onchange={onFile} disabled={importMut.isPending} />
			<p class="text-xs text-muted-foreground">The panel takes a dump of up to 10 GiB.</p>
		</div>
	{/if}

	<ResourceForm
		{fields}
		{values}
		title="Import a dump"
		description="The import runs as a queued job, and its log streams below while it runs."
		submitLabel="Import"
		pendingLabel="Queuing"
		pending={importMut.isPending}
		disabled={needsFile}
		error={importMut.error}
		fieldErrors={importMut.fields}
		onsubmit={() => importMut.mutate()}
	/>

	{#if importMut.isSuccess}
		<p role="status" class="text-sm text-emerald-600">Import queued. Its log:</p>
	{/if}

	{#key deploymentId}
		{#if deploymentId}
			<DeploymentLogs {deploymentId} />
		{/if}
	{/key}
</div>
