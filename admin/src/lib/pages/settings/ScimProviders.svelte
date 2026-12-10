<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Check, Copy, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { organizationsApi, scimApi, type Organization } from "$lib/api/client";
	import type { Schema } from "$lib/api/generated";

	// The tokens an identity provider provisions users and groups with (IAM-020). A token is shown
	// once, when its provider is made: the API keeps its hash alone.
	type ScimProvider = Schema<"ScimProviderResponse">;
	type Values = { provider_id: string; organization_id: string };

	const empty: Values = { provider_id: "", organization_id: "" };
	const endpoint = `${window.location.origin}/api/v1/scim/v2`;

	const providers = useQuery(() => scimApi.listProviders());
	const organizations = useQuery(() => organizationsApi.list());
	const organizationOptions = $derived(
		(organizations.data ?? []).map((organization: Organization) => ({ value: organization.id, label: organization.name })),
	);

	const fields = $derived.by((): Field<Values>[] => [
		{ kind: "text", name: "provider_id", label: "Name", required: true, placeholder: "okta", help: "What you call the identity provider: 1 to 100 characters." },
		{
			kind: "select",
			name: "organization_id",
			label: "Organization",
			required: true,
			options: organizationOptions,
			help: "Everyone the provider provisions is a member of it. A token without one can do nothing.",
		},
	]);

	const columns: Column<ScimProvider>[] = [
		{ label: "Provider", value: (provider) => provider.provider_id, class: "font-medium" },
		{
			label: "Organization",
			value: (provider) =>
				organizations.data?.find((organization) => organization.id === provider.organization_id)?.name
					?? provider.organization_id,
		},
	];

	let values = $state<Values>({ ...empty });
	let token = $state<{ provider: string; token: string } | null>(null);
	let copied = $state(false);

	const createMut = useMutation(
		(typed: Values) => scimApi.createProvider({ provider_id: typed.provider_id.trim(), organization_id: typed.organization_id }),
		{
			onSuccess: (provider: ScimProvider) => {
				if (provider.scim_token) token = { provider: provider.provider_id, token: provider.scim_token };
				values = { ...empty };
				providers.refetch();
			},
		},
	);

	async function copy() {
		if (!token) return;
		await navigator.clipboard.writeText(token.token).catch(() => {});
		copied = true;
		setTimeout(() => (copied = false), 2000);
	}

	const deleteMut = useMutation(
		(id: string) => scimApi.deleteProvider(id),
		{ onSuccess: () => providers.refetch() },
	);
</script>

<div class="flex flex-col gap-3 rounded-lg border p-4">
	{#if token}
		<h2 class="text-sm font-semibold">Copy the token of {token.provider} now</h2>
		<p class="text-sm text-muted-foreground">
			It is shown only this once. In the identity provider, the SCIM base URL is
			<code class="font-mono text-xs">{endpoint}</code>, and the token goes as a bearer token.
		</p>
		<code class="rounded-lg border bg-muted/40 p-3 font-mono text-xs break-all">{token.token}</code>
		<div class="flex items-center gap-2">
			<Button variant="outline" onclick={copy}>
				{#if copied}<Check class="size-4" />{:else}<Copy class="size-4" />{/if}
				{copied ? "Copied" : "Copy token"}
			</Button>
			<Button onclick={() => (token = null)}>Done</Button>
		</div>
	{:else}
		<ResourceForm
			{fields}
			bind:values
			title="Add a SCIM provider"
			submitLabel="Add"
			pendingLabel="Adding…"
			pending={createMut.isPending}
			error={createMut.error}
			fieldErrors={createMut.fields}
			onsubmit={(typed) => createMut.mutate(typed)}
			oncancel={() => { values = { ...empty }; createMut.reset(); }}
		/>
	{/if}
</div>

<ResourceTable
	{columns}
	rows={providers.data}
	loading={providers.isLoading}
	error={providers.error}
	emptyText="No SCIM provider yet."
	onRetry={() => providers.refetch()}
>
	{#snippet actions(provider)}
		<Button
			variant="ghost"
			size="sm"
			disabled={deleteMut.isPending}
			onclick={() => deleteMut.mutate(provider.id)}
			aria-label="Delete {provider.provider_id}"
			title="Delete: its token stops working"
		>
			<Trash2 class="size-4 text-destructive" />
		</Button>
	{/snippet}
</ResourceTable>
