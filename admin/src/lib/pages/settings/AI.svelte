<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Bot, Plus, Trash2, PlugZap, List } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import {
		Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { aiApi } from "$lib/api/client";

	let showCreate = $state(false);
	let name = $state("");
	let apiUrl = $state("");
	let apiKey = $state("");
	let model = $state("");
	const providers = useQuery(() => aiApi.list());

	const createMut = useMutation(
		// J-13: BE CreateAiRequest requires api_url/api_key/model +
		// organization_id (no provider_type field).
		() =>
			aiApi.create({
				name,
				api_url: apiUrl,
				api_key: apiKey,
				model,
				organization_id: "default",
			}),
		{
			onSuccess: () => {
				providers.refetch();
				name = ""; apiUrl = ""; apiKey = ""; model = ""; showCreate = false;
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => aiApi.delete(id),
		{ onSuccess: () => providers.refetch() },
	);

	// plan task 19 — test-connection + model list (proxy-domains task 11)
	let testingId = $state<string | null>(null);
	let testResults = $state<Record<string, { ok: boolean }>>({});
	async function handleTest(id: string) {
		testingId = id;
		try {
			testResults[id] = await aiApi.testConnection(id);
		} catch (e) {
			testResults[id] = { ok: false };
			console.error("AI test failed", e);
		} finally {
			testingId = null;
		}
	}

	let modelsOpen = $state(false);
	let modelsLoading = $state(false);
	let models = $state<string[]>([]);
	let modelsError = $state<string | null>(null);
	let modelsProvider = $state("");
	async function openModels(id: string, name: string) {
		modelsProvider = name;
		modelsOpen = true;
		modelsLoading = true;
		models = [];
		modelsError = null;
		try {
			models = (await aiApi.models(id)).models ?? [];
		} catch (e) {
			modelsError = e instanceof Error ? e.message : String(e);
		} finally {
			modelsLoading = false;
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">AI Providers</h1>
				<Button onclick={() => (showCreate = !showCreate)}>
					<Plus class="size-4" />
					Add Provider
				</Button>
			</div>

			{#if showCreate}
				<div class="flex flex-col gap-3 max-w-md border rounded-lg p-4">
					<Input placeholder="Name" bind:value={name} />
					<Input placeholder="API URL (e.g. https://api.openai.com/v1)" bind:value={apiUrl} />
					<Input placeholder="API Key" type="password" bind:value={apiKey} />
					<Input placeholder="Model (e.g. gpt-4o)" bind:value={model} />
					<Button onclick={() => createMut.mutate()} disabled={!name || !apiUrl || !apiKey || !model}>
						Create
					</Button>
				</div>
			{/if}

			{#if providers.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(2) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if (providers.data ?? []).length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Bot class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">No AI providers configured</p>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">API URL</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Model</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground">Actions</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each providers.data ?? [] as p (p.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 font-medium">{p.name}</td>
									<td class="px-5 py-3 text-muted-foreground font-mono text-xs">{p.api_url}</td>
									<td class="px-5 py-3 text-muted-foreground">{p.model}</td>
									<td class="px-5 py-3 text-right">
										<div class="flex items-center justify-end gap-1">
											{#if testResults[p.id]}
												<span class="text-xs mr-1 {testResults[p.id].ok ? 'text-emerald-600' : 'text-red-600'}">
													{testResults[p.id].ok ? "OK" : "Failed"}
												</span>
											{/if}
											<Button variant="ghost" size="sm" onclick={() => openModels(p.id, p.name)} aria-label="List models" title="Models">
												<List class="size-4" />
											</Button>
											<Button variant="ghost" size="sm" onclick={() => handleTest(p.id)} disabled={testingId === p.id} aria-label="Test connection" title="Test connection">
												<PlugZap class="size-4" />
											</Button>
											<Button variant="ghost" size="sm" onclick={() => deleteMut.mutate(p.id)} aria-label="Delete" title="Delete">
												<Trash2 class="size-4 text-destructive" />
											</Button>
										</div>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog open={modelsOpen} onOpenChange={(v) => modelsOpen = v}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Models — {modelsProvider}</DialogTitle>
			<DialogDescription>Models available to this provider.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-2 py-2">
			{#if modelsLoading}
				<p class="text-sm text-muted-foreground text-center py-6">Loading models...</p>
			{:else if modelsError}
				<p class="text-sm text-red-600">{modelsError}</p>
			{:else if models.length === 0}
				<p class="text-sm text-muted-foreground text-center py-6">No models returned.</p>
			{:else}
				{#each models as m (m)}
					<div class="rounded-lg border px-4 py-2.5 text-sm font-mono">{m}</div>
				{/each}
			{/if}
		</div>
	</DialogContent>
</Dialog>
