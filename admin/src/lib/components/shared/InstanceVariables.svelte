<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Pencil, Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import { instanceVariablesApi, type InstanceVariable } from "$lib/api/client";

	// The variables of the whole instance (ENV-011). A deploy writes the value in place of
	// `[[NAME]]` in the environment of an application and in the files of a compose, of every
	// team; a name that no variable has stops the deploy. The value of a secret is never answered.
	type Values = { name: string; value: string; secret: boolean };

	const fields: Field<Values>[] = [
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "DATABASE_URL" },
		{ kind: "text", name: "value", label: "Value", placeholder: "What [[NAME]] becomes in a deploy" },
		{ kind: "toggle", name: "secret", label: "The value is a secret", help: "It is stored sealed and shown as ********. The panel needs OXPLOY_DATA_KEY set for it." },
	];

	const editFields: Field<Values>[] = [
		{ kind: "text", name: "name", label: "Name", required: true },
		{ kind: "text", name: "value", label: "Value", placeholder: "Keep the stored value" },
		{ kind: "toggle", name: "secret", label: "The value is a secret" },
	];

	const columns: Column<InstanceVariable>[] = [
		{ label: "Name", value: (variable) => variable.name, class: "font-mono text-xs font-medium" },
		{ label: "Value", value: (variable) => variable.value, class: "font-mono text-xs" },
		{ label: "Secret", value: (variable) => (variable.secret ? "Yes" : "No") },
	];

	const empty: Values = { name: "", value: "", secret: false };

	const variables = useQuery(() => instanceVariablesApi.list());

	let showCreate = $state(false);
	let values = $state<Values>({ ...empty });

	// The value is typed behind a password field where it is a secret.
	const createFields = $derived(
		fields.map((field): Field<Values> =>
			field.name === "value" ? { ...field, kind: values.secret ? "secret" : "text" } : field,
		),
	);
	let editing = $state<InstanceVariable | null>(null);
	let removing = $state<InstanceVariable | null>(null);

	const createMut = useMutation(
		() =>
			instanceVariablesApi.create({ name: values.name.trim(), value: values.value, secret: values.secret }),
		{
			onSuccess: () => {
				values = { ...empty };
				variables.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(variable: InstanceVariable) => instanceVariablesApi.remove(variable.id),
		{
			onSuccess: (_: void, variable: InstanceVariable) => {
				removing = null;
				if (editing?.id === variable.id) editing = null;
				variables.refetch();
			},
		},
	);

	/** The reasons of the API under a field this form does not show, else its message. */
	const createError = $derived(
		Object.entries(createMut.fields)
			.filter(([name]) => !fields.some((field) => field.name === name))
			.map(([, reasons]) => reasons.join(" "))
			.join(" ") || createMut.error,
	);
</script>

<div class="flex flex-col gap-6">
	<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
		<div class="flex flex-col gap-1">
			<h2 class="text-base font-semibold">Instance variables</h2>
			<p class="text-sm text-muted-foreground">
				For every team: a deploy writes the value where its files name <code>[[NAME]]</code>, and a name no
				variable has stops the deploy. A change reaches a resource at its next deploy.
			</p>
		</div>
		<Button onclick={() => { showCreate = !showCreate; editing = null; }}>
			<Plus class="size-4" />
			Add Variable
		</Button>
	</div>

	{#if showCreate}
		<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl">
			<ResourceForm
				fields={createFields}
				bind:values
				title="Add an instance variable"
				submitLabel="Add"
				pendingLabel="Adding…"
				pending={createMut.isPending}
				error={createError}
				fieldErrors={createMut.fields}
				onsubmit={() => createMut.mutate()}
				oncancel={() => (showCreate = false)}
			/>
		</div>
	{/if}

	{#if editing}
		{@const variable = editing}
		<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-xl">
			<SettingsForm
				fields={editFields}
				resource={variable}
				title="Edit {variable.name}"
				read={(stored) => ({ name: stored.name, value: stored.secret ? "" : stored.value, secret: stored.secret })}
				write={(typed) =>
					instanceVariablesApi.update(variable.id, {
						name: typed.name.trim(),
						secret: typed.secret,
						// An empty value keeps the stored one, which a secret never shows.
						...(typed.value === "" ? {} : { value: typed.value }),
					})}
				onSaved={(stored) => {
					editing = stored;
					variables.refetch();
				}}
			/>
			<p class="text-xs text-muted-foreground">Leave the value empty to keep the one that is stored.</p>
			<div>
				<Button variant="outline" onclick={() => (editing = null)}>Done</Button>
			</div>
		</div>
	{/if}

	<ResourceTable
		{columns}
		rows={variables.data}
		loading={variables.isLoading}
		error={variables.error}
		emptyText="No variable of the instance yet."
		onRetry={() => variables.refetch()}
	>
		{#snippet actions(variable)}
			<Button variant="ghost" size="sm" aria-label="Edit {variable.name}" title="Edit" onclick={() => { editing = variable; showCreate = false; }}>
				<Pencil class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" aria-label="Remove {variable.name}" title="Remove" onclick={() => removing = variable}>
				<Trash2 class="size-4 text-destructive" />
			</Button>
		{/snippet}
	</ResourceTable>

</div>

<TypedConfirm
	open={removing !== null}
	title="Remove {removing?.name ?? "the variable"}?"
	description="The variable is forgotten. A deploy of a resource whose files still name it fails until the name is removed or the variable is added again."
	expected={removing?.name ?? ""}
	confirmLabel="Remove"
	pending={deleteMut.isPending}
	error={deleteMut.error}
	onconfirm={() => removing && deleteMut.mutate(removing)}
	onopenchange={(open) => {
		if (!open) {
			removing = null;
			deleteMut.reset();
		}
	}}
/>
