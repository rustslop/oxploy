<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import {
		Dialog,
		DialogClose,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import { gitProvidersApi, usersApi, type GitProvider } from "$lib/api/client";
	import GithubApp from "./GithubApp.svelte";

	const providerLabels: Record<string, string> = {
		github: "GitHub",
		gitlab: "GitLab",
		bitbucket: "Bitbucket",
		gitea: "Gitea",
	};
	const TYPES = Object.entries(providerLabels).map(([value, label]) => ({ value, label }));

	const providers = useQuery(() => gitProvidersApi.list());

	const columns: Column<GitProvider>[] = [
		{ label: "Name", value: (provider) => provider.name, class: "font-medium" },
		{ label: "Type", value: (provider) => providerLabels[provider.provider_type] ?? provider.provider_type },
		{
			label: "Sharing",
			value: (provider) => (provider.shared_with_organization ? "Shared with the organization" : "Its maker alone"),
		},
		{ label: "Created", value: (provider) => day(provider.created_at) },
	];

	function day(iso: string): string {
		const date = new Date(iso);
		return Number.isNaN(date.getTime()) ? iso : date.toLocaleDateString();
	}

	// A provider is created under the member who makes it: only they, or an admin, may give it a GitHub App.
	const me = useQuery(() => usersApi.me());
	const meId = $derived(me.data?.id ?? null);

	type NewProvider = { name: string; provider_type: string };
	const empty: NewProvider = { name: "", provider_type: "github" };
	let draft = $state<NewProvider>({ ...empty });
	const draftFields: Field<NewProvider>[] = [
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "my-github" },
		{ kind: "select", name: "provider_type", label: "Type", options: TYPES },
	];
	let showCreate = $state(false);
	const createMut = useMutation(
		(_v: void) =>
			gitProvidersApi.create({
				name: draft.name.trim(),
				provider_type: draft.provider_type,
				organization_id: "default",
				user_id: meId ?? "",
			}),
		{
			onSuccess: () => {
				void providers.refetch();
				draft = { ...empty };
				showCreate = false;
			},
		},
	);

	// What the last test of a provider said, by its id. The answer is always `200`: the failure of
	// the connection is the result of the test, and its `message` says what the host answered.
	let tested = $state<Record<string, { ok: boolean; message: string; warning: string | null }>>({});
	let testing = $state<string | null>(null);
	async function test(provider: GitProvider) {
		testing = provider.id;
		try {
			const answer = await gitProvidersApi.test(provider.id);
			tested[provider.id] = { ok: answer.ok, message: answer.message, warning: answer.warning ?? null };
		} catch (error) {
			tested[provider.id] = { ok: false, message: error instanceof Error ? error.message : String(error), warning: null };
		} finally {
			testing = null;
		}
	}

	let editing = $state<GitProvider | null>(null);
	type Edit = { name: string; provider_type: string };
	let edit = $state<Edit>({ name: "", provider_type: "github" });
	const editFields: Field<Edit>[] = [
		{
			kind: "select",
			name: "provider_type",
			label: "Type",
			options: TYPES,
			help: "The kind cannot change while the provider holds an account: take the account away first.",
		},
	];
	const editMut = useMutation(
		(_v: void) => {
			if (!editing) return Promise.reject(new Error("No provider is open."));
			return gitProvidersApi.update(editing.id, { name: edit.name.trim(), provider_type: edit.provider_type });
		},
		{
			onSuccess: () => {
				editing = null;
				void providers.refetch();
			},
		},
	);

	let deleting = $state<GitProvider | null>(null);
	const deleteMut = useMutation(
		(provider: GitProvider) => gitProvidersApi.delete(provider.id),
		{
			onSuccess: () => {
				deleting = null;
				void providers.refetch();
			},
		},
	);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight">Git Providers</h1>
					<p class="text-sm text-muted-foreground">Connect a Git hosting provider for deployments.</p>
				</div>
				<Button onclick={() => (showCreate = !showCreate)}>
					<Plus class="size-4" />
					Add Provider
				</Button>
			</div>

			{#if showCreate}
				<ResourceForm
					class="max-w-md border rounded-lg p-4"
					fields={draftFields}
					bind:values={draft}
					title="Add Git Provider"
					submitLabel="Add Provider"
					pendingLabel="Adding…"
					disabled={meId === null}
					pending={createMut.isPending}
					error={createMut.error}
					fieldErrors={createMut.fields}
					onsubmit={() => createMut.mutate()}
				/>
			{/if}

			<ResourceTable
				{columns}
				rows={providers.data}
				loading={providers.isLoading}
				error={providers.error}
				emptyText="No git providers. Add one to connect your repositories."
				onRetry={() => providers.refetch()}
			>
				{#snippet actions(provider)}
					<Button variant="ghost" size="sm" disabled={testing === provider.id} onclick={() => test(provider)} aria-label="Test connection for {provider.name}">
						{testing === provider.id ? "Testing…" : "Test"}
					</Button>
					<Button variant="ghost" size="sm" onclick={() => { editing = provider; edit = { name: provider.name, provider_type: provider.provider_type }; }}>
						Edit
					</Button>
					<Button
						variant="ghost"
						size="sm"
						class="text-destructive hover:text-destructive"
						onclick={() => (deleting = provider)}
						aria-label="Delete {provider.name}"
					>
						<Trash2 class="size-4" />
						Delete
					</Button>
				{/snippet}
			</ResourceTable>

			{#each providers.data ?? [] as provider (provider.id)}
				{#if tested[provider.id]}
					<div role="status" class={`text-sm ${tested[provider.id].ok ? "text-muted-foreground" : "text-destructive"}`}>
						<p>{provider.name}: {tested[provider.id].message}</p>
						{#if tested[provider.id].warning}
							<p>{tested[provider.id].warning}</p>
						{/if}
					</div>
				{/if}
			{/each}

			{#each providers.data ?? [] as provider (provider.id)}
				{#if provider.provider_type === "github"}
					<GithubApp {provider} />
				{/if}
			{/each}
		</div>
	</Card>
</div>

<Dialog open={editing !== null} onOpenChange={(open) => { if (!open) editing = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Edit Git Provider</DialogTitle>
			<DialogDescription>Change the name or the type of {editing?.name}.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4">
			<ResourceForm
				class="max-w-md"
				fields={[{ kind: "text", name: "name", label: "Name", required: true }, ...editFields]}
				bind:values={edit}
				submitLabel="Save"
				pendingLabel="Saving…"
				pending={editMut.isPending}
				error={editMut.error}
				fieldErrors={editMut.fields}
				onsubmit={() => editMut.mutate()}
			/>
		</div>
	</DialogContent>
</Dialog>

<Dialog open={deleting !== null} onOpenChange={(open) => { if (!open) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Git Provider</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deleting?.name}"? Services using this provider will be affected.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button
				variant="destructive"
				disabled={deleteMut.isPending}
				onclick={() => deleting && deleteMut.mutate(deleting)}
			>
				{deleteMut.isPending ? "Deleting…" : "Delete"}
			</Button>
			{#if deleteMut.error}
				<p role="alert" class="text-sm text-destructive">{deleteMut.error}</p>
			{/if}
		</DialogFooter>
	</DialogContent>
</Dialog>
