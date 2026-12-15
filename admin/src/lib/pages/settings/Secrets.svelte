<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Loader2, Trash2, PlugZap, KeyRound, X, Plus, Vault } from "lucide-svelte";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import { organizationsApi } from "$lib/api/client";
	import {
		vaultProvidersApi,
	VAULT_PROVIDER_TYPES,
	type VaultProvider,
	} from "$lib/api/client";

	// Mirrors dokploy/components/dashboard/settings/vault/show-vault-providers.tsx.
	// Divergences (logged in docs/ui-divergence.md): generic Vault icon
	// instead of per-brand SVGs; assignment badge reflects the raw
	// assignments JSON (no assignments UI yet); Test/Secret-names actions
	// added (backend capabilities upstream lacks on this page).
	const providers = useQuery(() => vaultProvidersApi.list());
	// A provider belongs to an organization the FK on the table checks: the
	// caller's own, read here, not a literal "default" that no install has.
	const organizations = useQuery(() => organizationsApi.list());
	const organizationId = $derived(organizations.data?.[0]?.id ?? "default");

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
				organization_id: organizationId,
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
			testResults[provider.id] = await vaultProvidersApi.testConnection(provider.id);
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
			secretNames = (await vaultProvidersApi.secretNames(provider.id)).names;
		} catch (e) {
			secretsError = e instanceof Error ? e.message : String(e);
		} finally {
			secretsLoading = false;
		}
	}

	function assignmentCount(provider: VaultProvider): number {
		if (Array.isArray(provider.assignments)) return provider.assignments.length;
		return 0;
	}

	const providerLabels: Record<string, string> = {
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
		infisical: [{ key: "client_id", value: "" }, { key: "client_secret", value: "" }, { key: "project_id", value: "" }, { key: "environment_slug", value: "" }],
		aws: [{ key: "region", value: "" }, { key: "access_key_id", value: "" }, { key: "secret_access_key", value: "" }],
		doppler: [{ key: "service_token", value: "" }],
		azure: [{ key: "vault_uri", value: "" }, { key: "tenant_id", value: "" }, { key: "client_id", value: "" }, { key: "client_secret", value: "" }],
		scaleway: [{ key: "project_id", value: "" }, { key: "secret_key", value: "" }],
		phase: [{ key: "token", value: "" }, { key: "app_id", value: "" }, { key: "env", value: "" }],
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<div class="flex flex-col gap-1.5 p-6">
				<h1 class="text-xl font-semibold flex flex-row gap-2">
					<Vault class="size-6 text-muted-foreground self-center" />
					Secrets Providers
				</h1>
				<p class="text-sm text-muted-foreground">
					Connect external secret managers and reference their secrets in environment variables with
					<code class="font-mono">&#36;&#123;&#123;vault.&lt;name&gt;.&lt;secret&gt;&#125;&#125;</code>
				</p>
			</div>
			<div class="flex flex-col gap-2 py-8 px-6 border-t">
				{#if providers.isLoading}
					<div class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground min-h-[25vh]">
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else if providers.data?.length === 0}
					<div class="flex flex-col items-center gap-3 min-h-[25vh] justify-center">
						<Vault class="size-8 self-center text-muted-foreground" />
						<span class="text-base text-muted-foreground text-center">You don't have any secrets providers configured</span>
						<Button onclick={() => (createOpen = true)}>
							<Plus class="size-4" />
							Add Provider
						</Button>
					</div>
				{:else}
					<div class="flex flex-col gap-4 min-h-[25vh]">
						<div class="flex flex-col gap-4 rounded-lg">
							{#each providers.data ?? [] as provider (provider.id)}
								<div class="flex items-center justify-between bg-sidebar p-1 w-full rounded-lg">
									<div class="flex items-center justify-between p-3.5 rounded-lg bg-background border w-full">
										<div class="flex flex-row items-center gap-3">
											<Vault class="size-7 shrink-0 text-muted-foreground" />
											<div class="flex gap-2 flex-col">
												<span class="text-sm font-medium">{provider.name}</span>
												<div class="flex flex-row gap-2 items-center">
													{#if assignmentCount(provider) === 0}
														<Badge variant="destructive">Not assigned</Badge>
													{:else}
														<Badge variant="secondary">
															{assignmentCount(provider)} {assignmentCount(provider) === 1 ? "project" : "projects"}
														</Badge>
													{/if}
													<Badge variant="outline">
														{providerLabels[provider.provider_type] ?? provider.provider_type}
													</Badge>
													<span class="text-xs text-muted-foreground font-mono">
														&#36;&#36;&#123;vault.{provider.name}.…&#125;&#125;
													</span>
												</div>
											</div>
										</div>

										<div class="flex flex-row gap-1">
											{#if testResults[provider.id]}
												<span class="text-xs self-center mr-1 {testResults[provider.id].ok ? 'text-emerald-600' : 'text-red-600'}">
													{testResults[provider.id].ok ? "Connected" : "Failed"}
												</span>
											{/if}
											<Button
												variant="ghost"
												size="icon"
												class="text-muted-foreground"
												onclick={() => openSecrets(provider)}
												aria-label="List secret names for {provider.name}"
												title="Secret names"
											>
												<KeyRound class="size-4" />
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
												class="group hover:bg-red-500/10"
												onclick={() => (deleting = provider)}
												aria-label="Delete secrets provider"
											>
												<Trash2 class="size-4 text-red-500" />
											</Button>
										</div>
									</div>
								</div>
							{/each}
						</div>
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>

<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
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
						<option value={t}>{providerLabels[t] ?? t}</option>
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
		{#if createMut.error}
			<p role="alert" class="text-sm text-destructive">{createMut.error}</p>
		{/if}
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

<Dialog open={deleting !== null} onOpenChange={(v) => { if (!v) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Secrets Provider</DialogTitle>
			<DialogDescription>
				Deployments referencing this provider will fail. Are you sure?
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
			<DialogDescription>Secret names this provider can read.</DialogDescription>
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
