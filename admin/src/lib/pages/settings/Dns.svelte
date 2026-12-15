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
	import {
		DNS_CREDENTIAL_KEYS,
		DNS_PROVIDER_TYPES,
		dnsProvidersApi,
		organizationsApi,
		type DnsProvider,
		type DnsProviderType,
	} from "$lib/api/client";
	import DnsProviderRecords from "./DnsProviderRecords.svelte";

	// The DNS providers of the instance, and under each one its zones and the records Oxploy makes
	// and tracks there. The credentials are sent under the keys the API reads them by.
	const providerLabels: Record<string, string> = {
		cloudflare: "Cloudflare",
		route53: "AWS Route53",
		porkbun: "Porkbun",
		infomaniak: "Infomaniak",
	};

	const providers = useQuery(() => dnsProvidersApi.list());
	// A provider belongs to an organization the FK on the table checks: the
	// caller's own, not a literal "default" that no install has.
	const organizations = useQuery(() => organizationsApi.list());
	const organizationId = $derived(organizations.data?.[0]?.id ?? "default");

	const columns: Column<DnsProvider>[] = [
		{ label: "Name", value: (provider) => provider.name, class: "font-medium" },
		{ label: "Type", value: (provider) => providerLabels[provider.provider_type] ?? provider.provider_type },
	];

	type NewProvider = { [key: string]: string };
	const emptyProvider: NewProvider = { name: "", provider_type: "cloudflare" };
	let draft = $state<NewProvider>({ ...emptyProvider });
	const draftFields = $derived<Field<NewProvider>[]>([
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "cloudflare-prod" },
		{
			kind: "select",
			name: "provider_type",
			label: "Type",
			options: DNS_PROVIDER_TYPES.map((type) => ({ value: type, label: providerLabels[type] ?? type })),
		},
		...(DNS_CREDENTIAL_KEYS[draft.provider_type as DnsProviderType] ?? []).map((credential) =>
			credential.secret
				? ({ kind: "secret", name: credential.key, label: credential.label, required: credential.required } as Field<NewProvider>)
				: ({ kind: "text", name: credential.key, label: credential.label } as Field<NewProvider>),
		),
	]);

	let showCreate = $state(false);
	const createMut = useMutation(
		(_v: void) => {
			const config: Record<string, string> = {};
			for (const credential of DNS_CREDENTIAL_KEYS[draft.provider_type as DnsProviderType]) {
				const value = draft[credential.key]?.trim();
				if (value) config[credential.key] = value;
			}
			return dnsProvidersApi.create({
				name: draft.name.trim(),
				provider_type: draft.provider_type,
				config,
				organization_id: organizationId,
			});
		},
		{
			onSuccess: () => {
				void providers.refetch();
				draft = { ...emptyProvider };
				showCreate = false;
			},
		},
	);

	let deleting = $state<DnsProvider | null>(null);
	const deleteMut = useMutation(
		(provider: DnsProvider) => dnsProvidersApi.delete(provider.id),
		{
			onSuccess: () => {
				deleting = null;
				void providers.refetch();
			},
		},
	);

	// What the last test of a provider said, by its id. The route asks Cloudflare for one zone
	// with the stored token; a provider of another type answers that it is not built yet.
	let tested = $state<Record<string, { ok: boolean; message: string }>>({});
	let testing = $state<string | null>(null);
	async function test(provider: DnsProvider) {
		testing = provider.id;
		try {
			const answer = await dnsProvidersApi.testConnection(provider.id);
			tested[provider.id] = {
				ok: answer.ok,
				message: answer.ok ? "Connected: the token reaches the provider." : "The provider did not accept the token.",
			};
		} catch (error) {
			tested[provider.id] = { ok: false, message: error instanceof Error ? error.message : String(error) };
		} finally {
			testing = null;
		}
	}

	// The provider whose zones and records are open.
	let open = $state<DnsProvider | null>(null);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight">DNS Providers</h1>
					<p class="text-sm text-muted-foreground">
						Connect a DNS provider so Oxploy can create the record for a domain instead of you setting it up by hand.
					</p>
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
					title="Add DNS Provider"
					description="Credentials are encrypted at rest and never displayed again."
					submitLabel="Add Provider"
					pendingLabel="Adding…"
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
				emptyText="No DNS providers connected"
				onRetry={() => providers.refetch()}
			>
				{#snippet actions(provider)}
					<Button variant="ghost" size="sm" disabled={testing === provider.id} onclick={() => test(provider)} aria-label="Test connection for {provider.name}">
						{testing === provider.id ? "Testing…" : "Test"}
					</Button>
					<Button
						variant={open?.id === provider.id ? "secondary" : "ghost"}
						size="sm"
						onclick={() => (open = open?.id === provider.id ? null : provider)}
						aria-label="Zones and records for {provider.name}"
					>
						Zones and records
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
					<p role="status" class={`text-sm ${tested[provider.id].ok ? "text-muted-foreground" : "text-destructive"}`}>
						{provider.name}: {tested[provider.id].message}
					</p>
				{/if}
			{/each}

			{#key open?.id ?? ""}
				{#if open}
					<DnsProviderRecords provider={open} />
				{/if}
			{/key}
		</div>
	</Card>
</div>

<Dialog open={deleting !== null} onOpenChange={(value) => { if (!value) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete DNS Provider</DialogTitle>
			<DialogDescription>
				Domains that rely on this provider to manage their records will need to be updated manually. A provider whose records Oxploy still tracks is refused.
				Are you sure you want to delete "{deleting?.name}"?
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
