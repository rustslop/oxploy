<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Globe, Plus, Trash2, PlugZap, Globe2, X, Loader2 } from "lucide-svelte";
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
			const result = await dnsProvidersApi.testConnection(provider.id);
			testResults[provider.id] = result;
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
			const result = await dnsProvidersApi.zones(provider.id);
			zones = result.zones;
		} catch (e) {
			zonesError = e instanceof Error ? e.message : String(e);
		} finally {
			zonesLoading = false;
		}
	}

	const typeHint: Record<string, string> = {
		cloudflare: "e.g. api_token",
		route53: "e.g. access_key_id / secret_access_key",
		porkbun: "e.g. api_key / secret_api_key",
		infomaniak: "e.g. api_token",
	};

	const typeLabel: Record<string, string> = {
		cloudflare: "Cloudflare",
		route53: "Route53",
		porkbun: "Porkbun",
		infomaniak: "Infomaniak",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">DNS Providers</h1>
					<p class="text-sm text-muted-foreground">
						Connect DNS providers for domain validation and DNS-01 certificates.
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
										<option value={t}>{typeLabel[t] ?? t}</option>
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

			{#if providers.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-20 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !providers.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Globe class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">No DNS providers configured.</p>
				</div>
			{:else}
				<div class="flex flex-col gap-3">
					{#each providers.data as provider (provider.id)}
						<div class="rounded-xl border bg-transparent hover:bg-border/50 transition-colors p-5 flex items-center justify-between">
							<div class="flex items-center gap-4">
								<div class="size-10 rounded-lg bg-muted flex items-center justify-center">
									<Globe class="size-5 text-muted-foreground" />
								</div>
								<div class="flex flex-col">
									<span class="text-sm font-medium">{provider.name}</span>
									<span class="text-xs px-1.5 py-0.5 rounded-full w-fit mt-1 bg-blue-100 text-blue-700">
										{typeLabel[provider.provider_type] ?? provider.provider_type}
									</span>
								</div>
							</div>
							<div class="flex items-center gap-2">
								{#if testResults[provider.id]}
									<span class="text-xs {testResults[provider.id].ok ? 'text-emerald-600' : 'text-red-600'}">
										{testResults[provider.id].ok ? "Connected" : "Failed"}
									</span>
								{/if}
								<Button variant="outline" size="sm" onclick={() => openZones(provider)}>
									<Globe2 class="size-4" />
									Zones
								</Button>
								<Button variant="outline" size="sm" onclick={() => handleTest(provider)} disabled={testingId === provider.id}>
									{#if testingId === provider.id}
										<Loader2 class="size-4 animate-spin" />
									{:else}
										<PlugZap class="size-4" />
									{/if}
									Test
								</Button>
								<Button variant="ghost" size="icon" class="size-8" onclick={() => (deleting = provider)} aria-label="Delete DNS provider">
									<Trash2 class="size-4 text-destructive" />
								</Button>
							</div>
						</div>
					{/each}
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={deleting !== null} onOpenChange={(v) => { if (!v) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete DNS Provider</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete "{deleting?.name}"? Certificates using it for DNS-01 challenges will stop renewing.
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
