<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import { secretManagerApi, vaultProvidersApi } from "$lib/api/client";
	import type { Schema } from "$lib/api/generated";

	// The secret manager an application or a compose is linked to (SEC-009): the page lists the
	// names of its secrets from it, and imports a variable that refers to each of them.
	type Link = Schema<"LinkResponse">;
	type LinkValues = { vault_provider_id: string };
	type Imported = { imported: string[]; kept: string[]; skipped: string[] };

	let {
		scope,
		id,
		onimported,
	}: { scope: "applications" | "compose"; id: string; onimported: () => void } = $props();

	const link = useQuery(() => secretManagerApi.get(scope, id));
	const providers = useQuery(() => vaultProvidersApi.list());
	const providerOptions = $derived(
		(providers.data ?? []).map((provider) => ({ value: provider.id, label: `${provider.name} (${provider.provider_type})` })),
	);

	const fields = $derived.by(
		(): Field<LinkValues>[] => [
			{
				kind: "select",
				name: "vault_provider_id",
				label: "Secret manager",
				required: true,
				options: providerOptions,
				placeholder: "Choose one",
				help: "It has to be of the organization of this application or compose.",
			},
		],
	);

	let values = $state<LinkValues>({ vault_provider_id: "" });

	const linkMut = useMutation(
		(typed: LinkValues) => secretManagerApi.link(scope, id, typed.vault_provider_id),
		{
			onSuccess: () => {
				values = { vault_provider_id: "" };
				link.refetch();
			},
		},
	);

	const unlinkMut = useMutation(
		() => secretManagerApi.unlink(scope, id),
		{ onSuccess: () => link.refetch() },
	);

	let names = $state<string[] | null>(null);
	let namesError = $state("");

	// The names are read from the manager when they are asked for: a value is never part of them.
	async function showNames() {
		names = null;
		namesError = "";
		try {
			names = (await secretManagerApi.secrets(scope, id)).names;
		} catch (e) {
			namesError = e instanceof Error ? e.message : String(e);
		}
	}

	let imported = $state<Imported | null>(null);
	const importMut = useMutation(
		() => secretManagerApi.import(scope, id),
		{
			onSuccess: (answer: Imported) => {
				imported = answer;
				onimported();
			},
		},
	);
</script>

<div class="flex flex-col gap-3 rounded-lg border p-4">
	<h3 class="text-sm font-semibold">Secret manager</h3>
	{#if link.error}
		<p role="alert" class="text-sm text-destructive">{link.error}</p>
	{:else if link.data?.provider}
		<p class="text-sm">
			Linked to <strong>{link.data.provider.name}</strong>. A variable refers to one of its secrets as
			<code class="font-mono text-xs">{link.data.reference_prefix}&lt;name&gt;&#125;&#125;</code>.
		</p>
		<div class="flex flex-wrap items-center gap-2">
			<Button size="sm" variant="outline" onclick={showNames}>Secret names</Button>
			<Button size="sm" disabled={importMut.isPending} onclick={() => importMut.mutate()}>Import a reference for each secret</Button>
			<Button size="sm" variant="outline" disabled={unlinkMut.isPending} onclick={() => unlinkMut.mutate()}>Unlink</Button>
		</div>
		{#if namesError}
			<p role="alert" class="text-xs text-destructive">{namesError}</p>
		{:else if names}
			{#if names.length === 0}
				<p class="text-xs text-muted-foreground">The manager answers no secret.</p>
			{:else}
				<p class="font-mono text-xs break-all">{names.join(", ")}</p>
			{/if}
		{/if}
		{#if imported}
			<p role="status" class="text-xs">
				Imported: {imported.imported.join(", ") || "none"}.
				Kept, a variable of that name being here: {imported.kept.join(", ") || "none"}.
				Skipped, the name not being a variable name: {imported.skipped.join(", ") || "none"}.
			</p>
		{/if}
		{#if importMut.error}
			<p role="alert" class="text-xs text-destructive">{importMut.error}</p>
		{/if}
	{:else}
		<p class="text-sm text-muted-foreground">
			No secret manager is linked. A reference in a value is still read at deploy when it names one of the organization.
		</p>
	{/if}

	{#if providers.error}
		<p role="alert" class="text-sm text-destructive">{providers.error}</p>
	{:else if providers.data?.length}
		<ResourceForm
			{fields}
			bind:values
			title={link.data?.provider ? "Link another" : "Link a secret manager"}
			submitLabel="Link"
			pending={linkMut.isPending}
			error={linkMut.error}
			fieldErrors={linkMut.fields}
			onsubmit={(typed) => linkMut.mutate(typed)}
		/>
	{:else if providers.data}
		<p class="text-sm text-muted-foreground">
			No secret manager yet. Add one on the <a class="underline" href="#/dashboard/settings/secrets">Secrets page</a>.
		</p>
	{/if}
</div>
