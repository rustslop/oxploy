<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Check, Copy, Pencil, Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import SettingsForm from "$lib/components/shared/SettingsForm.svelte";
	import ProjectPicker from "$lib/components/shared/ProjectPicker.svelte";
	import { apiKeysApi, TOKEN_SCOPES, type ApiKey, type CreatedApiKey, type TokenScope } from "$lib/api/client";

	// What a key may do is its scopes (IAM-012), one toggle each; a key never exceeds the rights of
	// its owner, and a key made before scopes existed has `root` and says so.
	type Scopes = Record<TokenScope, boolean>;
	type KeyValues = Scopes & { name: string; expires_in_days: number | null };
	type EditValues = KeyValues & { enabled: boolean };

	const scopeFields: Field<KeyValues>[] = TOKEN_SCOPES.map((scope) => ({
		kind: "toggle" as const,
		name: scope.value,
		label: scope.label,
		help: scope.help,
	}));

	const createFields: Field<KeyValues>[] = [
		{ kind: "text", name: "name", label: "Name", placeholder: "ci-pipeline" },
		{
			kind: "number",
			name: "expires_in_days",
			label: "Expires in (days)",
			placeholder: "30",
			min: 1,
			help: "Leave empty for a key that never expires.",
		},
		...scopeFields,
	];

	const editFields: Field<EditValues>[] = [
		{ kind: "text", name: "name", label: "Name" },
		{ kind: "toggle", name: "enabled", label: "Enabled" },
		{
			kind: "number",
			name: "expires_in_days",
			label: "Expires in (days from now)",
			min: 1,
			help: "Leave empty to keep the expiry the key has.",
		},
		...scopeFields,
	];

	const columns: Column<ApiKey>[] = [
		{ label: "Name", value: (key) => key.name, class: "font-medium" },
		{
			label: "Scopes",
			value: (key) => key.scopes.map((scope) => TOKEN_SCOPES.find((entry) => entry.value === scope)?.label ?? scope).join(", "),
		},
		{
			label: "Limit",
			value: (key) =>
				key.project_ids || key.service_ids
					? `${key.project_ids?.length ?? 0} projects, ${key.service_ids?.length ?? 0} services`
					: "None",
		},
		{ label: "State", value: (key) => (key.enabled === false ? "Revoked" : "Enabled") },
		{ label: "Prefix", value: (key) => key.prefix, class: "font-mono text-xs" },
		{ label: "Created", value: (key) => when(key.created_at) },
		{ label: "Expires", value: (key) => (key.expires_at ? when(key.expires_at) : "Never") },
	];

	const empty: KeyValues = {
		name: "",
		expires_in_days: null,
		read: true,
		"read:sensitive": false,
		write: false,
		deploy: false,
		root: false,
	};

	const keys = useQuery(() => apiKeysApi.list());

	let showCreate = $state(false);
	let values = $state<KeyValues>({ ...empty });
	let created = $state<CreatedApiKey | null>(null);
	let scopeError = $state("");
	let copied = $state(false);
	let editing = $state<ApiKey | null>(null);
	let createProjects = $state<string[]>([]);
	let createServices = $state<string[]>([]);
	let editProjects = $state<string[]>([]);
	let editServices = $state<string[]>([]);

	function edit(key: ApiKey) {
		editing = key;
		editProjects = key.project_ids ?? [];
		editServices = key.service_ids ?? [];
	}

	function scopesOf(typed: Scopes): TokenScope[] {
		return TOKEN_SCOPES.filter((scope) => typed[scope.value]).map((scope) => scope.value);
	}

	const createMut = useMutation(
		(scopes: TokenScope[]) =>
			apiKeysApi.create({
				name: values.name.trim() || undefined,
				expires_in_days: values.expires_in_days ?? undefined,
				scopes,
				project_ids: createProjects,
				service_ids: createServices,
			}),
		{
			onSuccess: (key) => {
				created = key;
				keys.refetch();
				values = { ...empty };
				createProjects = [];
				createServices = [];
			},
		},
	);

	function submitCreate() {
		const scopes = scopesOf(values);
		if (scopes.length === 0) {
			scopeError = "Choose at least one scope.";
			return;
		}
		scopeError = "";
		createMut.mutate(scopes);
	}

	function closeCreate() {
		showCreate = false;
		created = null;
		scopeError = "";
		createMut.reset();
	}

	async function copy() {
		if (!created) return;
		await navigator.clipboard.writeText(created.key).catch(() => {});
		copied = true;
		setTimeout(() => (copied = false), 2000);
	}

	const revokeMut = useMutation(
		(id: string) => apiKeysApi.revoke(id),
		{ onSuccess: () => keys.refetch() },
	);

	const deleteMut = useMutation(
		(id: string) => apiKeysApi.delete(id),
		{
			onSuccess: (_: unknown, id: string) => {
				if (editing?.id === id) editing = null;
				keys.refetch();
			},
		},
	);

	function when(iso: string): string {
		const date = new Date(iso);
		return Number.isNaN(date.getTime()) ? iso : date.toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" });
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">API Keys</h1>
					<p class="text-sm text-muted-foreground">
						Create and manage API keys for programmatic access to the Oxploy API.
					</p>
				</div>
				<Button onclick={() => (showCreate ? closeCreate() : (showCreate = true))}>
					<Plus class="size-4" />
					Create API Key
				</Button>
			</div>

			{#if showCreate}
				<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-md">
					{#if created}
						<h2 class="text-sm font-semibold">Copy your API key now</h2>
						<p class="text-sm text-muted-foreground">
							The full key is shown only once. It may do: {created.scopes.map((scope) => TOKEN_SCOPES.find((entry) => entry.value === scope)?.label ?? scope).join(", ")}.
						</p>
						<code class="rounded-lg border bg-muted/40 p-3 font-mono text-xs break-all">{created.key}</code>
						<div class="flex items-center gap-2">
							<Button variant="outline" onclick={copy}>
								{#if copied}<Check class="size-4" />{:else}<Copy class="size-4" />{/if}
								{copied ? "Copied" : "Copy key"}
							</Button>
							<Button onclick={closeCreate}>Done</Button>
						</div>
					{:else}
						<p class="text-sm text-muted-foreground">Limit the key to chosen projects and services. None chosen means no limit.</p>
						<ProjectPicker bind:projects={createProjects} bind:services={createServices} withServices />
						<ResourceForm
							fields={createFields}
							bind:values
							title="Create API Key"
							description="The key is shown once, after it is made."
							submitLabel="Create"
							pendingLabel="Creating…"
							pending={createMut.isPending}
							error={scopeError || createMut.error}
							fieldErrors={createMut.fields}
							onsubmit={submitCreate}
							oncancel={closeCreate}
						/>
					{/if}
				</div>
			{/if}

			{#if editing}
				<div class="flex flex-col gap-3 rounded-lg border p-4 max-w-md">
					{#if editing.warning}
						<p role="alert" class="text-sm text-destructive">{editing.warning}</p>
					{/if}
					<p class="text-sm text-muted-foreground">Projects and services this key is limited to. Saved with the form below; none chosen means no limit.</p>
					<ProjectPicker bind:projects={editProjects} bind:services={editServices} withServices />
					<SettingsForm
						fields={editFields}
						resource={editing}
						title="Edit {editing.name ?? editing.id}"
						read={(key) => ({
							name: key.name ?? "",
							enabled: key.enabled !== false,
							expires_in_days: null,
							read: key.scopes.includes("read"),
							"read:sensitive": key.scopes.includes("read:sensitive"),
							write: key.scopes.includes("write"),
							deploy: key.scopes.includes("deploy"),
							root: key.scopes.includes("root"),
						})}
						write={(typed) => {
							const scopes = scopesOf(typed);
							if (scopes.length === 0) throw new Error("Choose at least one scope.");
							return apiKeysApi.update(editing!.id, {
								name: typed.name.trim(),
								enabled: typed.enabled,
								scopes,
								project_ids: editProjects,
								service_ids: editServices,
								...(typed.expires_in_days === null ? {} : { expires_in_days: typed.expires_in_days }),
							});
						}}
						onSaved={(key) => {
							editing = key;
							keys.refetch();
						}}
					/>
					<div>
						<Button variant="outline" onclick={() => (editing = null)}>Done</Button>
					</div>
				</div>
			{/if}

			<ResourceTable
				{columns}
				rows={keys.data}
				loading={keys.isLoading}
				error={keys.error}
				emptyText="No API keys yet"
				onRetry={() => keys.refetch()}
			>
				{#snippet actions(key)}
					<Button variant="ghost" size="sm" onclick={() => edit(key)} aria-label="Edit {key.name ?? key.id}" title="Edit scopes and expiry">
						<Pencil class="size-4" />
					</Button>
					{#if key.enabled !== false}
						<Button
							variant="ghost"
							size="sm"
							disabled={revokeMut.isPending}
							onclick={() => revokeMut.mutate(key.id)}
							aria-label="Revoke API key"
							title="Revoke"
						>
							<Trash2 class="size-4 text-muted-foreground" />
						</Button>
					{/if}
					<Button
						variant="ghost"
						size="sm"
						disabled={deleteMut.isPending}
						onclick={() => deleteMut.mutate(key.id)}
						aria-label="Delete API key"
						title="Delete"
					>
						<Trash2 class="size-4 text-destructive" />
					</Button>
				{/snippet}
			</ResourceTable>
		</div>
	</Card>
</div>
