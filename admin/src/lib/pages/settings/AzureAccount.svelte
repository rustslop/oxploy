<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import { azureApi, type GitProvider } from "$lib/api/client";

	let { provider }: { provider: GitProvider } = $props();

	const account = useQuery(async () => {
		try {
			return await azureApi.account(provider.id);
		} catch (error) {
			if (error instanceof Error && /no Azure DevOps account/i.test(error.message)) return null;
			throw error;
		}
	});

	type Draft = { organization_url: string; token: string; webhook_secret: string };
	let draft = $state<Draft>({ organization_url: "", token: "", webhook_secret: "" });
	const fields: Field<Draft>[] = [
		{
			kind: "text",
			name: "organization_url",
			label: "Organization or collection URL",
			placeholder: "https://dev.azure.com/my-organization",
			help: "For Azure DevOps Server, the collection URL, such as https://tfs.example.com/tfs/DefaultCollection.",
		},
		{
			kind: "secret",
			name: "token",
			label: "Personal access token",
			help: "Code (Read) scope is enough. Use a token scoped to one organization, not a global one. Empty keeps the stored token.",
		},
		{
			kind: "secret",
			name: "webhook_secret",
			label: "Service hook password",
			help: "8 to 256 characters. Empty keeps the stored one.",
		},
	];

	const save = useMutation(
		(_v: void) => {
			const body = Object.fromEntries(
				Object.entries(draft)
					.map(([key, value]) => [key, value.trim()])
					.filter(([, value]) => value !== ""),
			);
			return azureApi.saveAccount(provider.id, account.data != null, body);
		},
		{
			onSuccess: () => {
				draft = { organization_url: "", token: "", webhook_secret: "" };
				void account.refetch();
			},
		},
	);
	const webhookUrl = `${window.location.origin}/api/v1/azure/webhook`;
</script>

<div class="flex flex-col gap-3 rounded-lg border p-4" aria-label="Azure DevOps account of {provider.name}">
	<h2 class="text-sm font-semibold">Azure DevOps account of {provider.name}</h2>
	{#if account.isLoading}
		<p class="text-sm text-muted-foreground">Loading…</p>
	{:else if account.error}
		<p role="alert" class="text-sm text-destructive">{account.error}</p>
	{:else}
		{#if account.data}
			<p class="text-sm text-muted-foreground">
				{account.data.organization_url}: token {account.data.has_token ? "stored" : "missing"}, service hook password
				{account.data.has_webhook_secret ? "stored" : "missing"}.
			</p>
		{/if}
		<p class="text-sm text-muted-foreground">
			For automatic deploys, add a Web Hooks service hook for "Code pushed" with URL {webhookUrl}, basic authentication
			with any user name and the password below, and "Resource details to send" set to All.
		</p>
		<ResourceForm
			class="max-w-md"
			{fields}
			bind:values={draft}
			submitLabel="Save account"
			pendingLabel="Saving…"
			pending={save.isPending}
			error={save.error}
			fieldErrors={save.fields}
			onsubmit={() => save.mutate()}
		/>
	{/if}
</div>
