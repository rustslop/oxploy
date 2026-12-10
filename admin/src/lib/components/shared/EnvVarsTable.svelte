<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Pencil, Plus, Save, Trash2, X } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import { envVarsApi, type Variable, type VariableScope } from "$lib/api/client";

	// The variables of a resource one by one (P15.S02, ENV-005 to ENV-009, ENV-012): each is a
	// record the table lists from the API, so a change touches that one and no other, and a page
	// opened again shows what was saved.
	type Draft = { key: string; value: string; description: string | null };
	type Row = { id: string; record: Variable | null; key: string; value: string; description: string | null };
	type Flag = "build_time" | "runtime" | "literal";

	let {
		scope,
		id,
		preview = false,
		onwritten,
	}: {
		scope: VariableScope;
		id: string;
		/** The preview overlay of an application, instead of its production variables. */
		preview?: boolean;
		/** A write changed the environment of an application or of a compose. */
		onwritten?: () => void;
	} = $props();

	const isApplication = $derived(scope === "applications");
	const isShared = $derived(scope === "organizations" || scope === "servers");
	const canPrefill = $derived(scope === "applications" || scope === "compose");

	const list = useQuery(() => envVarsApi.list(scope, id, preview));
	let drafts = $state<Draft[]>([]);

	const rows = $derived<Row[]>([
		...(list.data?.variables ?? []).map((record) => ({
			id: record.id ?? `line:${record.key}`,
			record,
			key: record.key,
			value: record.value,
			description: null,
		})),
		...drafts.map((draft) => ({ id: `draft:${draft.key}`, record: null, key: draft.key, value: draft.value, description: draft.description })),
	]);

	const columns: Column<Row>[] = [
		{ label: "Name", value: (row) => row.key, class: "font-mono text-xs" },
		{ label: "Value", value: (row) => row.value, class: "font-mono text-xs" },
	];

	// ── Add one ─────────────────────────────────────────────────────────

	type AddValues = { key: string; value: string; build_time: boolean; runtime: boolean; literal: boolean };
	const emptyAdd: AddValues = { key: "", value: "", build_time: true, runtime: true, literal: false };

	const addFields = $derived.by((): Field<AddValues>[] => [
		{ kind: "text", name: "key", label: "Name", required: true, placeholder: "DATABASE_URL" },
		{ kind: "code", name: "value", label: "Value", placeholder: "A value may run over several lines." },
		...(isApplication
			? [
					{ kind: "toggle" as const, name: "build_time" as const, label: "Build: the build of the application gets it" },
					{ kind: "toggle" as const, name: "runtime" as const, label: "Runtime: the container of the application gets it" },
					{ kind: "toggle" as const, name: "literal" as const, label: "Literal: a deploy leaves the value as it is, resolving no reference in it" },
				]
			: []),
	]);

	let showAdd = $state(false);
	let adding = $state<AddValues>({ ...emptyAdd });

	function changed() {
		list.refetch();
		onwritten?.();
	}

	const addMut = useMutation(
		(typed: AddValues) =>
			envVarsApi.create(scope, id, {
				key: typed.key.trim(),
				value: typed.value,
				build_time: typed.build_time,
				runtime: typed.runtime,
				literal: typed.literal,
				preview,
			}),
		{
			onSuccess: () => {
				adding = { ...emptyAdd };
				showAdd = false;
				changed();
			},
		},
	);

	// ── Change one ──────────────────────────────────────────────────────

	// One row is edited at a time: a stored variable through the API, a draft in the table alone.
	let editing = $state<Row | null>(null);
	let editValues = $state<{ key: string; value: string }>({ key: "", value: "" });

	const editFields = $derived.by((): Field<{ key: string; value: string }>[] => [
		{ kind: "text", name: "key", label: "Name", required: true },
		{
			kind: "code",
			name: "value",
			label: "Value",
			help: list.data?.masked && editing?.record
				? "You cannot read what is stored. Leave the mask as it is to keep the value, or type a new one."
				: undefined,
		},
	]);

	const editMut = useMutation(
		(typed: { key: string; value: string }) => {
			const record = editing?.record;
			if (!record?.id) return Promise.reject(new Error("Nothing stored is being edited."));
			return envVarsApi.update(
				scope,
				id,
				record.id,
				{ key: typed.key.trim(), ...(typed.value === record.value ? {} : { value: typed.value }) },
				preview,
			);
		},
		{
			onSuccess: () => {
				editing = null;
				changed();
			},
		},
	);

	/** The name or the value of a draft changed in the table: it is still not saved. */
	function saveDraftEdit(typed: { key: string; value: string }) {
		if (!editing) return;
		drafts = drafts.map((draft) => (draft.key === editing?.key ? { ...draft, key: typed.key.trim(), value: typed.value } : draft));
		editing = null;
	}

	function startEdit(row: Row) {
		editing = row;
		editValues = { key: row.key, value: row.value };
		editMut.reset();
	}

	// The flags of a variable of an application are changed where they stand.
	const flagMut = useMutation(
		(vars: { record: Variable; flag: Flag; value: boolean }) =>
			envVarsApi.update(scope, id, vars.record.id ?? "", { [vars.flag]: vars.value }, preview),
		{ onSuccess: changed },
	);

	// ── Remove one ──────────────────────────────────────────────────────

	let removing = $state<Variable | null>(null);
	const removeMut = useMutation(
		() => envVarsApi.remove(scope, id, removing?.id ?? "", preview),
		{
			onSuccess: () => {
				removing = null;
				changed();
			},
		},
	);

	// ── Fill from the example environment of the repository ─────────────

	let prefillFile = $state<string | null>(null);
	let prefillAsked = $state(false);
	const prefillMut = useMutation(
		() => envVarsApi.prefill(scope as "applications" | "compose", id),
		{
			onSuccess: (answer) => {
				prefillFile = answer.file ?? null;
				prefillAsked = true;
				const fresh = (answer.variables ?? []).filter((variable) => !variable.exists);
				drafts = [
					...fresh.map((variable) => ({ key: variable.key, value: variable.value, description: variable.description ?? null })),
					...drafts.filter((draft) => !fresh.some((variable) => variable.key === draft.key)),
				];
			},
		},
	);

	const saveDraftsMut = useMutation(
		() =>
			envVarsApi.bulk(scope, id, {
				variables: drafts.map((draft) => ({ key: draft.key, value: draft.value })),
				preview,
			}),
		{
			onSuccess: () => {
				drafts = [];
				changed();
			},
		},
	);

	const saveDraftMut = useMutation(
		(draft: Draft) => envVarsApi.create(scope, id, { key: draft.key, value: draft.value, preview }),
		{
			onSuccess: (_: unknown, draft: Draft) => {
				drafts = drafts.filter((other) => other.key !== draft.key);
				changed();
			},
		},
	);

	// ── Paste a .env, and show the variables as one ─────────────────────

	type PasteValues = { env: string };
	const pasteFields: Field<PasteValues>[] = [{ kind: "code", name: "env", label: ".env text", placeholder: "KEY=value" }];

	let showPaste = $state(false);
	let pasted = $state<PasteValues>({ env: "" });
	const importMut = useMutation(
		(typed: PasteValues) => envVarsApi.import(scope, id, { env: typed.env, preview }),
		{
			onSuccess: () => {
				pasted = { env: "" };
				showPaste = false;
				drafts = [];
				changed();
			},
		},
	);

	let exported = $state<string | null>(null);
	let exportError = $state("");
	async function toggleExport() {
		exportError = "";
		if (exported !== null) {
			exported = null;
			return;
		}
		try {
			exported = (await envVarsApi.export(scope, id, preview)).env;
		} catch (e) {
			exportError = e instanceof Error ? e.message : String(e);
		}
	}
</script>

{#if flagMut.error}
	<p role="alert" class="text-sm text-destructive">{flagMut.error}</p>
{/if}

<ResourceTable {columns} {rows} loading={list.isLoading} error={list.error} emptyText="No variable yet." onRetry={() => list.refetch()}>
	{#snippet actions(row)}
		{#if row.record?.id}
			{#if isApplication}
				<label class="inline-flex items-center gap-1 text-xs text-muted-foreground" title="The build of the application gets it">
					<input type="checkbox" class="accent-primary" checked={row.record.build_time} disabled={flagMut.isPending} onchange={(event) => flagMut.mutate({ record: row.record!, flag: "build_time", value: event.currentTarget.checked })} />
					Build
				</label>
				<label class="inline-flex items-center gap-1 text-xs text-muted-foreground" title="The container of the application gets it">
					<input type="checkbox" class="accent-primary" checked={row.record.runtime} disabled={flagMut.isPending} onchange={(event) => flagMut.mutate({ record: row.record!, flag: "runtime", value: event.currentTarget.checked })} />
					Runtime
				</label>
				<label class="inline-flex items-center gap-1 text-xs text-muted-foreground" title="A deploy leaves the value as it is">
					<input type="checkbox" class="accent-primary" checked={row.record.literal} disabled={flagMut.isPending} onchange={(event) => flagMut.mutate({ record: row.record!, flag: "literal", value: event.currentTarget.checked })} />
					Literal
				</label>
			{/if}
			<Button variant="ghost" size="sm" onclick={() => startEdit(row)} aria-label="Edit {row.key}" title="Change the name or the value">
				<Pencil class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" onclick={() => { removing = row.record ?? null; removeMut.reset(); }} aria-label="Remove {row.key}" title="Remove">
				<Trash2 class="size-4 text-destructive" />
			</Button>
		{:else if row.record}
			<span class="text-xs text-muted-foreground" title="A line of the older text, with no record of its own: paste the whole .env to change it.">No record</span>
		{:else}
			<Button variant="ghost" size="sm" onclick={() => startEdit(row)} aria-label="Edit {row.key}" title="Change the name or the value">
				<Pencil class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" disabled={saveDraftMut.isPending} onclick={() => saveDraftMut.mutate({ key: row.key, value: row.value, description: row.description })} aria-label="Save {row.key}" title="Save">
				<Save class="size-4" />
			</Button>
			<Button variant="ghost" size="sm" onclick={() => (drafts = drafts.filter((draft) => draft.key !== row.key))} aria-label="Discard {row.key}" title="Discard">
				<X class="size-4 text-muted-foreground" />
			</Button>
		{/if}
	{/snippet}
</ResourceTable>

{#if rows.some((row) => row.description)}
	<ul class="flex flex-col gap-1 text-xs text-muted-foreground">
		{#each rows.filter((row) => row.description) as row (row.id)}
			<li><span class="font-mono text-foreground">{row.key}</span>: {row.description}</li>
		{/each}
	</ul>
{/if}

{#if drafts.length > 0}
	<p class="text-xs text-muted-foreground">
		{drafts.length} filled from {prefillFile ?? "the example environment"} and not saved yet: change a name or a value with its pencil, then save them.
	</p>
	{#if saveDraftMut.error}
		<p role="alert" class="text-xs text-destructive">{saveDraftMut.error}</p>
	{/if}
	<Button size="sm" disabled={saveDraftsMut.isPending} onclick={() => saveDraftsMut.mutate()}>Save the {drafts.length} filled</Button>
{/if}
{#if prefillAsked && prefillFile === null}
	<p role="status" class="text-xs text-muted-foreground">The repository has no example environment file in this directory.</p>
{/if}
{#if prefillMut.error}
	<p role="alert" class="text-sm text-destructive">{prefillMut.error}</p>
{/if}

{#if editing}
	<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-md">
		<ResourceForm
			fields={editFields}
			bind:values={editValues}
			title={editing.record ? `Edit ${editing.key}` : `${editing.key}, not saved yet`}
			submitLabel={editing.record ? "Save" : "Keep the change"}
			pending={editMut.isPending}
			error={editMut.error}
			fieldErrors={editMut.fields}
			onsubmit={(typed) => (editing?.record ? editMut.mutate(typed) : saveDraftEdit(typed))}
			oncancel={() => (editing = null)}
		/>
	</div>
{/if}

{#if showAdd}
	<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-md">
		<ResourceForm
			fields={addFields}
			bind:values={adding}
			title="Add a variable"
			submitLabel="Add"
			pendingLabel="Adding…"
			pending={addMut.isPending}
			error={addMut.error}
			fieldErrors={addMut.fields}
			onsubmit={(typed) => addMut.mutate(typed)}
			oncancel={() => (showAdd = false)}
		/>
	</div>
{:else if showPaste}
	<div class="flex flex-col gap-3 rounded-lg border p-4">
		<ResourceForm
			fields={pasteFields}
			bind:values={pasted}
			title="Paste a .env"
			description="The text stands for the whole set: a variable it does not name is forgotten. A name that is already here keeps its flags."
			submitLabel="Replace the variables"
			pending={importMut.isPending}
			error={importMut.error}
			fieldErrors={importMut.fields}
			onsubmit={(typed) => importMut.mutate(typed)}
			oncancel={() => (showPaste = false)}
		/>
	</div>
{:else if exported !== null}
	<div class="flex flex-col gap-3 rounded-lg border p-4">
		<h3 class="text-sm font-semibold">The variables as .env</h3>
		<pre class="max-h-96 overflow-auto rounded-lg bg-muted/40 p-3 font-mono text-xs whitespace-pre-wrap">{exported}</pre>
		<Button variant="outline" size="sm" onclick={() => (exported = null)}>Hide</Button>
	</div>
{:else}
	<div class="flex flex-wrap items-center gap-2">
		<Button size="sm" onclick={() => (showAdd = true)} disabled={!list.data}>
			<Plus class="size-4" />
			Add a variable
		</Button>
		<Button size="sm" variant="outline" onclick={() => (showPaste = true)} disabled={!list.data}>Paste .env</Button>
		<Button size="sm" variant="outline" onclick={toggleExport} disabled={!list.data}>Show as .env</Button>
		{#if canPrefill}
			<Button size="sm" variant="outline" disabled={prefillMut.isPending || !list.data} onclick={() => prefillMut.mutate()}>
				{prefillMut.isPending ? "Reading the repository…" : "Fill from .env.example"}
			</Button>
		{/if}
	</div>
	{#if exportError}
		<p role="alert" class="text-sm text-destructive">{exportError}</p>
	{/if}
{/if}

{#if isShared && list.data?.affected.length}
	<div class="flex flex-col gap-2">
		<h3 class="text-sm font-semibold">Applications that take a variable from here</h3>
		<p class="text-xs text-muted-foreground">
			Nothing is deployed by a change here. An application whose variable changed is marked for a redeploy until its next deploy succeeds.
		</p>
		<ul class="flex flex-col gap-1 text-sm">
			{#each list.data.affected as application (application.application_id)}
				<li>
					<a class="underline" href="#/dashboard/project/{application.project_id}/environment/{application.environment_id}/application/{application.application_id}">{application.name}</a>
					{#if application.needs_redeploy}
						<span class="text-xs text-amber-600">· marked for a redeploy</span>
					{/if}
				</li>
			{/each}
		</ul>
	</div>
{/if}

<TypedConfirm
	open={removing !== null}
	title="Remove the variable"
	description="The variable {removing?.key} is forgotten, and a deploy after it no longer passes it."
	expected={removing?.key ?? ""}
	confirmLabel="Remove"
	pending={removeMut.isPending}
	error={removeMut.error}
	onconfirm={() => removeMut.mutate()}
	onopenchange={(open) => { if (!open) removing = null; }}
/>
