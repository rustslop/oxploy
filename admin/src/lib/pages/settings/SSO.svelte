<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		LogIn,
		Loader2,
		Plus,
		Shield,
		Trash2,
		Pencil,
		Eye,
		Crown,
		CheckCircle2,
		XCircle,
		X,
	} from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Dialog,
		DialogContent,
		DialogHeader,
		DialogTitle,
		DialogDescription,
		DialogFooter,
		DialogClose,
	} from "$lib/components/ui/dialog";

	let isCloud = $derived(typeof window !== "undefined" && (window as any).__OXPLOY_CLOUD__ === true);

	interface SSOProvider {
		id: string;
		providerId: string;
		issuer: string;
		domain: string;
		oidcConfig: string | null;
		samlConfig: string | null;
		organizationId: string | null;
	}

	let showAddDialog = $state(false);
	let addType = $state<"oidc" | "saml">("oidc");
	let detailsProvider: SSOProvider | null = $state(null);
	let showDeleteDialog = $state(false);
	let deletingProvider: SSOProvider | null = $state(null);
	let toast: { ok: boolean; message: string } | null = $state(null);

	// Add provider form state
	let formProviderId = $state("");
	let formIssuer = $state("");
	let formDomain = $state("");
	let formClientId = $state("");
	let formClientSecret = $state("");
	let formEntryPoint = $state("");
	let formCert = $state("");

	const providers = useQuery<SSOProvider[]>(async (): Promise<SSOProvider[]> => []);

	const addProviderMut = useMutation(
		(body: { providerId: string; issuer: string; domain: string; type: "oidc" | "saml"; clientId?: string; clientSecret?: string; entryPoint?: string; cert?: string }) =>
			fetch("/api/v1/sso/providers", {
				method: "POST",
				credentials: "include",
				headers: { "Content-Type": "application/json" },
				body: JSON.stringify(body),
			}).then(r => { if (!r.ok) throw new Error("Failed to add provider"); return r.json(); }),
		{
			onSuccess: () => {
				providers.refetch();
				showAddDialog = false;
				resetForm();
				showToast(true, "Provider added successfully.");
			},
			onError: (err) => {
				showToast(false, `Failed to add provider: ${err}`);
			},
		},
	);

	const deleteProviderMut = useMutation(
		(providerId: string) => fetch(`/api/v1/sso/providers/${providerId}`, {
			method: "DELETE",
			credentials: "include",
		}).then(r => { if (!r.ok) throw new Error("Failed to delete"); }),
		{
			onSuccess: () => {
				providers.refetch();
				showDeleteDialog = false;
				deletingProvider = null;
				showToast(true, "Provider removed.");
			},
			onError: (err) => {
				showToast(false, `Failed to remove provider: ${err}`);
			},
		},
	);

	function resetForm() {
		formProviderId = "";
		formIssuer = "";
		formDomain = "";
		formClientId = "";
		formClientSecret = "";
		formEntryPoint = "";
		formCert = "";
	}

	function openAddDialog(type: "oidc" | "saml") {
		addType = type;
		resetForm();
		showAddDialog = true;
	}

	function handleAdd() {
		if (!formProviderId.trim() || !formIssuer.trim() || !formDomain.trim()) return;
		addProviderMut.mutate({
			providerId: formProviderId.trim(),
			issuer: formIssuer.trim(),
			domain: formDomain.trim(),
			type: addType,
			clientId: formClientId.trim() || undefined,
			clientSecret: formClientSecret.trim() || undefined,
			entryPoint: formEntryPoint.trim() || undefined,
			cert: formCert.trim() || undefined,
		});
	}

	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
	}

	function parseOidcConfig(config: string | null): { clientId?: string; scopes?: string[] } | null {
		if (!config) return null;
		try {
			return JSON.parse(config);
		} catch {
			return null;
		}
	}

	function parseSamlConfig(config: string | null): { entryPoint?: string } | null {
		if (!config) return null;
		try {
			return JSON.parse(config);
		} catch {
			return null;
		}
	}
</script>

{#if !isCloud}
	<div class="w-full">
		<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
			<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
				<div class="flex flex-col items-center justify-center gap-6 py-20 text-center">
					<div class="rounded-full bg-muted p-6">
						<Crown class="size-12 text-muted-foreground" />
					</div>
					<div>
						<h1 class="text-2xl font-semibold tracking-tight">Enterprise Feature</h1>
						<p class="text-sm text-muted-foreground mt-2 max-w-md">
							SSO is part of Oxploy Enterprise. Upgrade to unlock SSO with OIDC and SAML providers.
						</p>
					</div>
					<Button size="lg">
						<Crown class="mr-2 size-4" />
						Upgrade to Enterprise
					</Button>
				</div>
			</div>
		</Card>
	</div>
{:else}
	<div class="w-full">
		<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
			<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
				<div class="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
					<div class="flex flex-col gap-2">
						<div class="flex items-center gap-2">
							<LogIn class="size-6 text-muted-foreground" />
							<h1 class="text-2xl font-semibold tracking-tight">Single Sign-On (SSO)</h1>
						</div>
						<p class="text-sm text-muted-foreground">
							Configure OIDC or SAML identity providers for enterprise sign-in.
						</p>
					</div>
					<Button variant="outline" size="sm" class="shrink-0">
						<Shield class="mr-2 size-4" />
						Manage origins
					</Button>
				</div>

				{#if providers.isLoading}
					<div class="flex items-center gap-2 justify-center min-h-[25vh]">
						<Loader2 class="size-6 text-muted-foreground animate-spin" />
						<span class="text-sm text-muted-foreground">Loading providers...</span>
					</div>
				{:else if providers.data && providers.data.length > 0}
					<div class="flex flex-wrap items-center gap-2">
						<Button variant="secondary" size="sm" onclick={() => openAddDialog("oidc")}>
							<LogIn class="mr-2 size-4" />
							Add OIDC provider
						</Button>
						<Button variant="secondary" size="sm" onclick={() => openAddDialog("saml")}>
							<LogIn class="mr-2 size-4" />
							Add SAML provider
						</Button>
					</div>

					<div class="space-y-3">
						<span class="text-sm font-medium">Registered providers</span>
						<div class="grid gap-3 sm:grid-cols-2">
							{#each providers.data as provider (provider.id)}
								{@const isOidc = !!provider.oidcConfig}
								{@const isSaml = !!provider.samlConfig}
								<Card class="overflow-hidden bg-background">
									<CardHeader class="pb-2">
										<div class="flex flex-col gap-1">
											<CardTitle class="text-base font-medium">{provider.providerId}</CardTitle>
											<CardDescription class="text-xs">{provider.issuer}</CardDescription>
											<div class="flex flex-wrap gap-1 mt-1">
												<Badge variant="secondary" class="text-xs">{provider.domain}</Badge>
												{#if isOidc}
													<Badge variant="outline" class="text-xs">OIDC</Badge>
												{/if}
												{#if isSaml}
													<Badge variant="outline" class="text-xs">SAML</Badge>
												{/if}
											</div>
										</div>
									</CardHeader>
									<CardContent class="flex flex-wrap gap-2 pt-0">
										<Button variant="ghost" size="sm" onclick={() => detailsProvider = provider}>
											<Eye class="mr-1 size-3" />
											View details
										</Button>
										<Button variant="ghost" size="sm" onclick={() => openAddDialog(isOidc ? "oidc" : "saml")}>
											<Pencil class="mr-1 size-3" />
											Edit
										</Button>
										<Button variant="ghost" size="sm" class="text-destructive hover:text-destructive" onclick={() => { deletingProvider = provider; showDeleteDialog = true; }}>
											<Trash2 class="mr-1 size-3" />
											Remove
										</Button>
									</CardContent>
								</Card>
							{/each}
						</div>
					</div>
				{:else}
					<div class="flex flex-col items-center gap-4 justify-center min-h-[30vh] text-center">
						<div class="flex flex-col items-center gap-2 max-w-[400px]">
							<div class="rounded-full bg-muted p-4">
								<LogIn class="size-8 text-muted-foreground" />
							</div>
							<div class="space-y-1">
								<h3 class="text-lg font-semibold">No SSO providers</h3>
								<p class="text-sm text-muted-foreground">
									Add an OIDC or SAML provider so users can sign in with their organization's IdP.
								</p>
							</div>
						</div>
						<div class="flex flex-wrap gap-2 justify-center">
							<Button variant="secondary" onclick={() => openAddDialog("oidc")}>
								<LogIn class="mr-2 size-4" />
								Add OIDC provider
							</Button>
							<Button variant="outline" onclick={() => openAddDialog("saml")}>
								<LogIn class="mr-2 size-4" />
								Add SAML provider
							</Button>
						</div>
					</div>
				{/if}
			</div>
		</Card>
	</div>
{/if}

<!-- Add/Edit Provider Dialog -->
<Dialog open={showAddDialog} onOpenChange={(v) => { if (!v) showAddDialog = false; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add {addType === "oidc" ? "OIDC" : "SAML"} Provider</DialogTitle>
			<DialogDescription>
				Configure a {addType === "oidc" ? "OpenID Connect" : "SAML"} identity provider for SSO.
			</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label>Provider ID</Label>
				<Input placeholder="my-idp" bind:value={formProviderId} />
			</div>
			<div class="flex flex-col gap-2">
				<Label>Issuer URL</Label>
				<Input placeholder="https://idp.example.com" bind:value={formIssuer} />
			</div>
			<div class="flex flex-col gap-2">
				<Label>Domain</Label>
				<Input placeholder="example.com" bind:value={formDomain} />
			</div>
			{#if addType === "oidc"}
				<div class="flex flex-col gap-2">
					<Label>Client ID</Label>
					<Input placeholder="client-id" bind:value={formClientId} />
				</div>
				<div class="flex flex-col gap-2">
					<Label>Client Secret</Label>
					<Input type="password" placeholder="client-secret" bind:value={formClientSecret} />
				</div>
			{:else}
				<div class="flex flex-col gap-2">
					<Label>Entry Point URL</Label>
					<Input placeholder="https://idp.example.com/sso" bind:value={formEntryPoint} />
				</div>
				<div class="flex flex-col gap-2">
					<Label>Certificate</Label>
					<textarea
						class="flex min-h-[100px] w-full rounded-md border border-input bg-transparent px-3 py-2 text-sm shadow-sm placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring"
						placeholder="-----BEGIN CERTIFICATE-----"
						bind:value={formCert}
					></textarea>
				</div>
			{/if}
		</div>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button onclick={handleAdd} disabled={!formProviderId.trim() || !formIssuer.trim() || !formDomain.trim() || addProviderMut.isPending}>
				{addProviderMut.isPending ? "Adding..." : "Add Provider"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Provider Details Dialog -->
<Dialog open={!!detailsProvider} onOpenChange={(v) => { if (!v) detailsProvider = null; }}>
	<DialogContent class="sm:max-w-[480px]">
		{#if detailsProvider}
			<DialogHeader>
				<DialogTitle>SSO provider details</DialogTitle>
				<DialogDescription>
					Provider configuration details. Use Edit to change settings.
				</DialogDescription>
			</DialogHeader>
			<div class="grid gap-3 py-2">
				<div class="grid gap-1">
					<span class="text-xs font-medium text-muted-foreground">Provider ID</span>
					<p class="rounded-md bg-muted px-2 py-1.5 font-mono text-sm">{detailsProvider.providerId}</p>
				</div>
				<div class="grid gap-1">
					<span class="text-xs font-medium text-muted-foreground">Issuer URL</span>
					<p class="break-all rounded-md bg-muted px-2 py-1.5 text-sm">{detailsProvider.issuer}</p>
				</div>
				<div class="grid gap-1">
					<span class="text-xs font-medium text-muted-foreground">Domain</span>
					<p class="rounded-md bg-muted px-2 py-1.5 text-sm">{detailsProvider.domain}</p>
				</div>
				{#if detailsProvider.oidcConfig}
					{@const oidc = parseOidcConfig(detailsProvider.oidcConfig)}
					{#if oidc?.clientId}
						<div class="grid gap-1">
							<span class="text-xs font-medium text-muted-foreground">Client ID</span>
							<p class="rounded-md bg-muted px-2 py-1.5 font-mono text-sm">{oidc.clientId}</p>
						</div>
					{/if}
				{/if}
				{#if detailsProvider.samlConfig}
					{@const saml = parseSamlConfig(detailsProvider.samlConfig)}
					{#if saml?.entryPoint}
						<div class="grid gap-1">
							<span class="text-xs font-medium text-muted-foreground">Entry point</span>
							<p class="break-all rounded-md bg-muted px-2 py-1.5 text-sm">{saml.entryPoint}</p>
						</div>
					{/if}
				{/if}
				<div class="grid gap-1">
					<span class="text-xs font-medium text-muted-foreground">Callback URL</span>
					<p class="break-all rounded-md bg-muted px-2 py-1.5 font-mono text-xs">
						{detailsProvider.samlConfig ? "/api/auth/sso/saml2/callback/" : "/api/auth/sso/callback/"}{detailsProvider.providerId}
					</p>
				</div>
			</div>
			<DialogFooter>
				<Button variant="outline" onclick={() => detailsProvider = null}>Close</Button>
			</DialogFooter>
		{/if}
	</DialogContent>
</Dialog>

<!-- Delete Provider Dialog -->
<Dialog open={showDeleteDialog} onOpenChange={(v) => { if (!v) { showDeleteDialog = false; deletingProvider = null; } }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Remove SSO provider</DialogTitle>
			<DialogDescription>
				Remove provider "{deletingProvider?.providerId}"? Users will no longer be able to sign in with this IdP.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={() => deletingProvider && deleteProviderMut.mutate(deletingProvider.providerId)} disabled={deleteProviderMut.isPending}>
				{deleteProviderMut.isPending ? "Removing..." : "Remove"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

{#if toast}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {toast.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if toast.ok}
			<CheckCircle2 class="size-4" />
		{:else}
			<XCircle class="size-4" />
		{/if}
		<span class="text-sm font-medium">{toast.message}</span>
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => toast = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}
