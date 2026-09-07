<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Globe, Loader2, PlugZap, Trash2, X, Plus, Globe2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import {
		dnsProvidersApi,
	DNS_PROVIDER_TYPES,
	type DnsProvider,
	type DnsZone,
	} from "$lib/api/client";

	// Mirrors dokploy/components/dashboard/settings/dns/show-dns-providers.tsx.
	// Divergences (logged in docs/ui-divergence.md): generic Globe icon
	// instead of per-brand SVGs; zones shown in a dialog instead of a detail
	// route; Test-connection action added (backend capability upstream lacks).
	const providers = useQuery(() => dnsProvidersApi.list());

	let createOpen = $state(false);
	let newName = $state("");
	let newType = $state<string>("cloudflare");
	let credRows = $state<{ key: string; value: string }[]>([{ key: "api_token", value: "" }]);

	let deleting: DnsProvider | null = $state(null);
	let testingId = $state<string | null>(null);
	let testResults = $state<Record<string, { ok: boolean }>>({});
	let zonesOpen = $state(false);
	let zonesLoading = $state(false);
	let zones = $state<DnsZone[]>([]);
	let zonesError = $state<string | null>(null);
	let zonesProvider: DnsProvider | null = $state(null);

	const createMut = useMutation(
		() => {
			const config: Record<string, string> = {};
			for (const row of credRows) {
				if (row.key.trim() && row.value.trim()) config[row.key.trim()] = row.value.trim();
			}
			return dnsProvidersApi.create({
				name: newName.trim(),
				provider_type: newType,
				config,
				organization_id: "default",
			});
		},
		{
			onSuccess: () => {
				createOpen = false;
				newName = "";
				newType = "cloudflare";
				credRows = [{ key: "api_token", value: "" }];
				providers.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => dnsProvidersApi.delete(id),
		{
			onSuccess: () => {
				deleting = null;
				providers.refetch();
			},
		},
	);

	async function handleTest(provider: DnsProvider) {
		testingId = provider.id;
		try {
			testResults[provider.id] = await dnsProvidersApi.testConnection(provider.id);
		} catch (e) {
			testResults[provider.id] = { ok: false };
			console.error("DNS provider test failed", e);
		} finally {
			testingId = null;
		}
	}

	async function openZones(provider: DnsProvider) {
		zonesProvider = provider;
		zonesOpen = true;
		zonesLoading = true;
		zones = [];
		zonesError = null;
		try {
			zones = (await dnsProvidersApi.zones(provider.id)).zones;
		} catch (e) {
			zonesError = e instanceof Error ? e.message : String(e);
		} finally {
			zonesLoading = false;
		}
	}

	const providerLabels: Record<string, string> = {
		cloudflare: "Cloudflare",
		route53: "AWS Route53",
		porkbun: "Porkbun",
		infomaniak: "Infomaniak",
	};

	const typeHint: Record<string, string> = {
		cloudflare: "e.g. api_token",
		route53: "e.g. access_key_id / secret_access_key",
		porkbun: "e.g. api_key / secret_api_key",
		infomaniak: "e.g. api_token",
	};
</script>

<div class="w-full max-w-5xl mx-auto">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl">
		<div class="rounded-xl bg-background shadow-md">
			<div class="flex flex-wrap items-center justify-between gap-4 p-6">
				<div class="flex-1 p-0 flex flex-col gap-1.5">
					<h1 class="text-xl font-semibold flex flex-row gap-2">
						<Globe class="size-6 text-muted-foreground self-center" />
						DNS Providers
					</h1>
					<p class="text-sm text-muted-foreground">
						Connect a DNS provider so Oxploy can create the A/CNAME record for a domain instead of you setting it up by hand.
					</p>
				</div>
				<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
					<DialogTrigger>
						<Button>
							<Plus class="size-4" />
							Add Provider
						</Button>
					</DialogTrigger>
					<DialogContent class="sm:max-w-md">
						<DialogHeader>
							<DialogTitle>Add DNS Provider</DialogTitle>
							<DialogDescription>
								Credentials are encrypted at rest and never displayed again.
							</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="dns-name">Name</Label>
								<Input id="dns-name" placeholder="cloudflare-prod" bind:value={newName} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="dns-type">Type</Label>
								<select
									id="dns-type"
									class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none"
									bind:value={newType}
								>
									{#each DNS_PROVIDER_TYPES as t (t)}
										<option value={t}>{providerLabels[t] ?? t}</option>
									{/each}
								</select>
							</div>
							<div class="flex flex-col gap-2">
								<Label>Credentials</Label>
								{#each credRows as row, i (i)}
									<div class="flex items-center gap-2">
										<Input placeholder={typeHint[newType] ?? "key"} bind:value={row.key} aria-label="Credential key" />
										<Input type="password" placeholder="value" bind:value={row.value} aria-label="Credential value" />
										<Button variant="ghost" size="icon" class="size-8" onclick={() => (credRows = credRows.filter((_, j) => j !== i))} aria-label="Remove credential row">
											<X class="size-4" />
										</Button>
									</div>
								{/each}
								<Button variant="outline" size="sm" class="w-fit" onclick={() => (credRows = [...credRows, { key: "", value: "" }])}>
									<Plus class="size-4" />
									Add credential
								</Button>
							</div>
						</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={() => createMut.mutate()} disabled={!newName.trim() || createMut.isPending}>
								{createMut.isPending ? "Adding..." : "Add Provider"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			<div class="flex min-h-[60vh] flex-col gap-4 border-t py-8 px-6">
				{#if providers.isLoading}
					<div class="flex flex-1 flex-row items-center justify-center gap-2 text-sm text-muted-foreground">
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else if providers.data?.length === 0}
					<div class="flex min-h-[50vh] flex-col items-center justify-center gap-3">
						<Globe class="size-8 text-muted-foreground" />
						<span class="font-medium text-muted-foreground">No DNS providers connected</span>
						<span class="max-w-sm text-center text-sm text-muted-foreground">
							Add Cloudflare or Route53 credentials to manage domain records without leaving Oxploy.
						</span>
					</div>
				{:else}
					<ul class="flex flex-col gap-2">
						{#each providers.data ?? [] as provider (provider.id)}
							<li class="group relative flex items-center gap-3 rounded-lg border bg-background px-4 py-3 transition-colors duration-150 ease-out hover:border-foreground/20 hover:bg-muted/50 focus-within:border-ring">
								<Globe class="size-7 shrink-0 text-muted-foreground" />
								<div class="flex min-w-0 flex-col gap-0.5">
									<span class="truncate text-sm font-medium">{provider.name}</span>
									<span class="text-xs text-muted-foreground">
										{providerLabels[provider.provider_type] ?? provider.provider_type}
									</span>
								</div>
								<div class="relative z-10 ml-auto flex flex-row items-center gap-1">
									{#if testResults[provider.id]}
										<span class="text-xs mr-1 {testResults[provider.id].ok ? 'text-emerald-600' : 'text-red-600'}">
											{testResults[provider.id].ok ? "Connected" : "Failed"}
										</span>
									{/if}
									<Button
										variant="ghost"
										size="icon"
										class="text-muted-foreground"
										onclick={() => openZones(provider)}
										aria-label="View zones for {provider.name}"
										title="View zones"
									>
										<Globe2 class="size-4" />
									</Button>
									<Button
										variant="ghost"
										size="icon"
										class="text-muted-foreground"
										onclick={() => handleTest(provider)}
										disabled={testingId === provider.id}
										aria-label="Test connection for {provider.name}"
										title="Test connection"
									>
										{#if testingId === provider.id}
											<Loader2 class="size-4 animate-spin" />
										{:else}
											<PlugZap class="size-4" />
										{/if}
									</Button>
									<Button
										variant="ghost"
										size="icon"
										class="text-muted-foreground hover:bg-red-500/10 hover:text-red-500"
										onclick={() => (deleting = provider)}
										aria-label="Delete provider"
									>
										<Trash2 class="size-4" />
									</Button>
								</div>
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		</div>
	</Card>
</div>

<Dialog open={deleting !== null} onOpenChange={(v) => { if (!v) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete DNS Provider</DialogTitle>
			<DialogDescription>
				Domains that rely on this provider to manage their records will need to be updated manually. Are you sure?
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (deleting = null)}>Cancel</Button>
			<Button variant="destructive" onclick={() => deleting && deleteMut.mutate(deleting.id)} disabled={deleteMut.isPending}>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={zonesOpen} onOpenChange={(v) => zonesOpen = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Zones — {zonesProvider?.name}</DialogTitle>
			<DialogDescription>Zones visible to this provider's credentials (Cloudflare).</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-2 py-2">
			{#if zonesLoading}
				<div class="flex items-center justify-center py-8">
					<Loader2 class="size-5 animate-spin text-muted-foreground" />
				</div>
			{:else if zonesError}
				<p class="text-sm text-red-600">{zonesError}</p>
			{:else if zones.length === 0}
				<p class="text-sm text-muted-foreground text-center py-8">No zones found.</p>
			{:else}
				{#each zones as zone (zone.id)}
					<div class="flex items-center justify-between rounded-lg border px-4 py-2.5">
						<span class="text-sm font-medium">{zone.name}</span>
						<span class="text-xs text-muted-foreground">{zone.status}</span>
					</div>
				{/each}
			{/if}
		</div>
	</DialogContent>
</Dialog>
