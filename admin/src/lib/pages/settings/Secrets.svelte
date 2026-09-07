<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Lock, Plus, Trash2, PlugZap, KeyRound, X, Loader2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import {
		vaultProvidersApi,
	VAULT_PROVIDER_TYPES,
	type VaultProvider,
	} from "$lib/api/client";

	const providers = useQuery(() => vaultProvidersApi.list());

	let createOpen = $state(false);
	let newName = $state("");
	let newType = $state<string>("hashicorp");
	let credRows = $state<{ key: string; value: string }[]>([{ key: "url", value: "" }, { key: "token", value: "" }]);

	let deleting: VaultProvider | null = $state(null);
	let testingId = $state<string | null>(null);
	let testResults = $state<Record<string, { ok: boolean }>>({});
	let secretsOpen = $state(false);
	let secretsLoading = $state(false);
	let secretNames = $state<string[]>([]);
	let secretsError = $state<string | null>(null);
	let secretsProvider: VaultProvider | null = $state(null);

	const createMut = useMutation(
		() => {
			const config: Record<string, string> = {};
			for (const row of credRows) {
				if (row.key.trim() && row.value.trim()) config[row.key.trim()] = row.value.trim();
			}
			return vaultProvidersApi.create({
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
				newType = "hashicorp";
				credRows = [{ key: "url", value: "" }, { key: "token", value: "" }];
				providers.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => vaultProvidersApi.delete(id),
		{
			onSuccess: () => {
				deleting = null;
				providers.refetch();
			},
		},
	);

	async function handleTest(provider: VaultProvider) {
		testingId = provider.id;
		try {
			const result = await vaultProvidersApi.testConnection(provider.id);
			testResults[provider.id] = result;
		} catch (e) {
			testResults[provider.id] = { ok: false };
			console.error("Vault provider test failed", e);
		} finally {
			testingId = null;
		}
	}

	async function openSecrets(provider: VaultProvider) {
		secretsProvider = provider;
		secretsOpen = true;
		secretsLoading = true;
		secretNames = [];
		secretsError = null;
		try {
			const result = await vaultProvidersApi.secretNames(provider.id);
			secretNames = result.names;
		} catch (e) {
			secretsError = e instanceof Error ? e.message : String(e);
		} finally {
			secretsLoading = false;
		}
	}

	const typeLabel: Record<string, string> = {
		hashicorp: "HashiCorp Vault",
		infisical: "Infisical",
		aws: "AWS Secrets Manager",
		doppler: "Doppler",
		azure: "Azure Key Vault",
		scaleway: "Scaleway Secret Manager",
		phase: "Phase",
	};

	const typeDefaults: Record<string, { key: string; value: string }[]> = {
		hashicorp: [{ key: "url", value: "" }, { key: "token", value: "" }],
		infisical: [{ key: "api_token", value: "" }, { key: "project_id", value: "" }],
		aws: [{ key: "access_key_id", value: "" }, { key: "secret_access_key", value: "" }],
		doppler: [{ key: "api_token", value: "" }],
		azure: [{ key: "client_id", value: "" }, { key: "client_secret", value: "" }],
		scaleway: [{ key: "access_key", value: "" }, { key: "secret_key", value: "" }],
		phase: [{ key: "app_token", value: "" }],
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">Secrets</h1>
					<p class="text-sm text-muted-foreground">
						Connect vault providers to reference external secrets at deploy time.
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
							<DialogTitle>Add Vault Provider</DialogTitle>
							<DialogDescription>
								Credentials are encrypted at rest and never displayed again.
							</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="vault-name">Name</Label>
								<Input id="vault-name" placeholder="prod-vault" bind:value={newName} />
							</div>
							<div class="flex flex-col gap-2">
								<Label for="vault-type">Type</Label>
								<select
									id="vault-type"
									class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none"
									bind:value={newType}
									onchange={() => (credRows = (typeDefaults[newType] ?? [{ key: "", value: "" }]).map((r) => ({ ...r })))}
								>
									{#each VAULT_PROVIDER_TYPES as t (t)}
										<option value={t}>{typeLabel[t] ?? t}</option>
									{/each}
								</select>
							</div>
							<div class="flex flex-col gap-2">
								<Label>Credentials</Label>
								{#each credRows as row, i (i)}
									<div class="flex items-center gap-2">
										<Input placeholder="key" bind:value={row.key} aria-label="Credential key" />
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
					<Lock class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">No vault providers configured.</p>
				</div>
			{:else}
				<div class="flex flex-col gap-3">
					{#each providers.data as provider (provider.id)}
						<div class="rounded-xl border bg-transparent hover:bg-border/50 transition-colors p-5 flex items-center justify-between">
							<div class="flex items-center gap-4">
								<div class="size-10 rounded-lg bg-muted flex items-center justify-center">
									<Lock class="size-5 text-muted-foreground" />
								</div>
								<div class="flex flex-col">
									<span class="text-sm font-medium">{provider.name}</span>
									<span class="text-xs px-1.5 py-0.5 rounded-full w-fit mt-1 bg-teal-100 text-teal-700">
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
								<Button variant="outline" size="sm" onclick={() => openSecrets(provider)}>
									<KeyRound class="size-4" />
									Secrets
								</Button>
								<Button variant="outline" size="sm" onclick={() => handleTest(provider)} disabled={testingId === provider.id}>
									{#if testingId === provider.id}
										<Loader2 class="size-4 animate-spin" />
									{:else}
										<PlugZap class="size-4" />
									{/if}
									Test
								</Button>
								<Button variant="ghost" size="icon" class="size-8" onclick={() => (deleting = provider)} aria-label="Delete vault provider">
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
			<DialogTitle>Delete Vault Provider</DialogTitle>
			<DialogDescription>
				Are you sure you want to delete "{deleting?.name}"? Services referencing its secrets will fail to resolve them.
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

<Dialog open={secretsOpen} onOpenChange={(v) => secretsOpen = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Secret names — {secretsProvider?.name}</DialogTitle>
			<DialogDescription>Secret names visible to this provider (HashiCorp KV v2).</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-2 py-2">
			{#if secretsLoading}
				<div class="flex items-center justify-center py-8">
					<Loader2 class="size-5 animate-spin text-muted-foreground" />
				</div>
			{:else if secretsError}
				<p class="text-sm text-red-600">{secretsError}</p>
			{:else if secretNames.length === 0}
				<p class="text-sm text-muted-foreground text-center py-8">No secrets found.</p>
			{:else}
				{#each secretNames as name (name)}
					<div class="flex items-center justify-between rounded-lg border px-4 py-2.5">
						<span class="text-sm font-medium font-mono">{name}</span>
					</div>
				{/each}
			{/if}
		</div>
	</DialogContent>
</Dialog>
