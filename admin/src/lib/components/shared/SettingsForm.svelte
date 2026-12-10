<script lang="ts" module>
	import type { Field } from "./ResourceForm.svelte";
</script>

<script lang="ts" generics="Values extends object, Resource extends { id: string }">
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import ResourceForm from "./ResourceForm.svelte";

	let {
		fields,
		resource,
		read,
		write,
		title,
		description,
		submitLabel = "Save",
		onSaved,
	}: {
		fields: Field<Values>[];
		/** The resource as it was last read; `null` until it has arrived. */
		resource: Resource | null;
		/** The values of the resource as its fields show them. */
		read: (resource: Resource) => Values;
		/** Writes the values, and answers with the resource as it is stored. */
		write: (values: Values) => Promise<Resource>;
		title?: string;
		description?: string;
		submitLabel?: string;
		onSaved?: (resource: Resource) => void;
	} = $props();

	let values = $state<Values | null>(null);
	let readFrom = "";

	// The values are read once per resource: a refetch elsewhere on the page must not discard
	// what was typed here and not saved.
	$effect(() => {
		if (resource && readFrom !== resource.id) {
			values = read(resource);
			readFrom = resource.id;
		}
	});

	const save = useMutation((typed: Values) => write(typed), {
		onSuccess: (stored: Resource) => {
			values = read(stored);
			onSaved?.(stored);
		},
	});
</script>

{#if values}
	<ResourceForm
		{fields}
		{values}
		{title}
		{description}
		{submitLabel}
		pending={save.isPending}
		error={save.error}
		fieldErrors={save.fields}
		onsubmit={(typed) => save.mutate(typed)}
	/>
	{#if save.isSuccess}
		<p role="status" class="text-sm text-emerald-600">Saved.</p>
	{/if}
{:else}
	<p role="status" class="text-sm text-muted-foreground">Loading…</p>
{/if}
