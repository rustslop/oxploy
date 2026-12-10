<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Pencil, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import { oauthSettingsApi, type OAuthProviderSetting } from "$lib/api/client";

	// The social sign-in providers of the instance (IAM-014, IAM-015): the ten the API knows, each
	// with settings stored encrypted. A field left empty clears what it held, except the client
	// secret, which is kept when nothing is typed: it is never answered again.
	type ProviderValues = {
		enabled: boolean;
		client_id: string;
		client_secret: string;
		tenant: string;
		base_url: string;
		redirect_uri: string;
		scopes: string;
		custom_label: string;
	};

	const empty: ProviderValues = {
		enabled: false,
		client_id: "",
		client_secret: "",
		tenant: "",
		base_url: "",
		redirect_uri: "",
		scopes: "",
		custom_label: "",
	};

	// A row of the table: the settings of a provider, keyed by the name the API knows it by.
	type Row = { id: string; setting: OAuthProviderSetting };

	const providers = useQuery(() => oauthSettingsApi.list());
	const rows = $derived<Row[]>((providers.data ?? []).map((setting) => ({ id: setting.provider ?? "", setting })));
	let editing = $state<OAuthProviderSetting | null>(null);
	let values = $state<ProviderValues>({ ...empty });

	const SOURCE: Record<string, string> = { database: "stored here", env: "the environment", unconfigured: "not set" };

	const columns: Column<Row>[] = [
		{ label: "Provider", value: ({ setting }) => setting.custom_label || setting.display_name, class: "font-medium" },
		{ label: "On the sign-in page", value: ({ setting }) => (setting.enabled ? "Shown" : "Hidden") },
		{ label: "Configured", value: ({ setting }) => (setting.configured ? "Yes" : "No") },
		{ label: "Settings from", value: ({ setting }) => SOURCE[setting.source] ?? setting.source },
		{ label: "Client ID", value: ({ setting }) => setting.client_id, class: "font-mono text-xs" },
	];

	const fields = $derived.by(() => {
		const provider = editing;
		if (!provider) return [];
		const list: Field<ProviderValues>[] = [
			{
				kind: "toggle",
				name: "enabled",
				label: `Offer ${provider.display_name} on the sign-in page`,
				help: "The API refuses to turn it on until the provider is configured.",
			},
			{ kind: "text", name: "client_id", label: "Client ID" },
			{
				kind: "secret",
				name: "client_secret",
				label: "Client secret",
				help: provider.has_client_secret ? "A secret is stored. Leave this empty to keep it." : undefined,
			},
		];
		if (provider.supports_tenant) {
			list.push({
				kind: "text",
				name: "tenant",
				label: "Tenant",
				required: provider.requires_tenant,
				help: provider.requires_tenant ? undefined : "Only for a provider that is not shared.",
			});
		}
		if (provider.requires_base_url || provider.base_url) {
			list.push({ kind: "text", name: "base_url", label: "Base URL", required: provider.requires_base_url, placeholder: "https://accounts.example.com" });
		}
		list.push(
			{ kind: "text", name: "redirect_uri", label: "Redirect URI (optional)", help: `By default: ${provider.default_redirect_uri}` },
			{ kind: "text", name: "scopes", label: "Scopes (optional)", help: `By default: ${provider.default_scopes}` },
			{ kind: "text", name: "custom_label", label: "Label on the sign-in page (optional)", placeholder: provider.display_name },
		);
		return list;
	});

	function read(provider: OAuthProviderSetting): ProviderValues {
		return {
			enabled: provider.enabled,
			client_id: provider.client_id ?? "",
			client_secret: "",
			tenant: provider.tenant ?? "",
			base_url: provider.base_url ?? "",
			redirect_uri: provider.redirect_uri ?? "",
			scopes: provider.scopes ?? "",
			custom_label: provider.custom_label ?? "",
		};
	}

	const saveMut = useMutation(
		(typed: ProviderValues) => {
			if (!editing) return Promise.reject(new Error("Choose a provider in the table."));
			return oauthSettingsApi.upsert(editing.provider, {
				enabled: typed.enabled,
				client_id: typed.client_id.trim(),
				tenant: typed.tenant.trim(),
				base_url: typed.base_url.trim(),
				redirect_uri: typed.redirect_uri.trim(),
				scopes: typed.scopes.trim(),
				custom_label: typed.custom_label.trim(),
				...(typed.client_secret ? { client_secret: typed.client_secret } : {}),
			});
		},
		{
			onSuccess: (stored: OAuthProviderSetting) => {
				editing = stored;
				values = read(stored);
				providers.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(provider: string) => oauthSettingsApi.remove(provider),
		{
			onSuccess: (_: unknown, provider: string) => {
				if (editing?.provider === provider) editing = null;
				providers.refetch();
			},
		},
	);
</script>

<div class="flex flex-col gap-3 rounded-lg border p-4">
	{#if editing}
		<ResourceForm
			{fields}
			bind:values
			title={editing.display_name}
			description="Empty a field to clear it; the redirect URI and the scopes fall back to their defaults."
			submitLabel="Save"
			pending={saveMut.isPending}
			error={saveMut.error}
			fieldErrors={saveMut.fields}
			onsubmit={(typed) => saveMut.mutate(typed)}
			oncancel={() => editing = null}
		/>
		{#if saveMut.isSuccess}
			<p role="status" class="text-sm text-emerald-600">Saved.</p>
		{/if}
	{:else}
		<p class="text-sm text-muted-foreground">Pick a provider in the table to set it up.</p>
	{/if}
</div>

<ResourceTable
	{columns}
	{rows}
	loading={providers.isLoading}
	error={providers.error}
	emptyText="The API answers no provider."
	onRetry={() => providers.refetch()}
>
	{#snippet actions({ setting: provider })}
		<Button
			variant="ghost"
			size="sm"
			onclick={() => { editing = provider; values = read(provider); saveMut.reset(); }}
			aria-label="Edit {provider.display_name}"
			title="Edit"
		>
			<Pencil class="size-4" />
		</Button>
		{#if provider.source === "database"}
			<Button
				variant="ghost"
				size="sm"
				disabled={deleteMut.isPending}
				onclick={() => deleteMut.mutate(provider.provider)}
				aria-label="Forget the settings of {provider.display_name}"
				title="Forget the settings stored here"
			>
				<Trash2 class="size-4 text-destructive" />
			</Button>
		{/if}
	{/snippet}
</ResourceTable>
