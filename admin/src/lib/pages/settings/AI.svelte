<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { createMutation, useQueryClient } from "@tanstack/svelte-query";
	import { Bot, Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { aiApi } from "$lib/api/client";

	let showCreate = $state(false);
	let name = $state("");
	let providerType = $state("openai");
	let apiKey = $state("");
	let model = $state("");
	const queryClient = useQueryClient();
	const providers = useQuery(() => aiApi.list());

	const createMut = createMutation(() => ({
		mutationFn: () => aiApi.create({ name, provider_type: providerType, api_key: apiKey, model }),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["ai"] });
			name = ""; apiKey = ""; model = ""; showCreate = false;
		},
	}));

	const deleteMut = createMutation(() => ({
		mutationFn: (id: string) => aiApi.delete(id),
		onSuccess: () => queryClient.invalidateQueries({ queryKey: ["ai"] }),
	}));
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
					<Input placeholder="Provider (openai, anthropic, etc.)" bind:value={providerType} />
					<Input placeholder="API Key" type="password" bind:value={apiKey} />
					<Input placeholder="Model (optional)" bind:value={model} />
					<Button onclick={() => createMut.mutate()} disabled={!name || !apiKey}>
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
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Provider</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Model</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground">Actions</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each providers.data ?? [] as p (p.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 font-medium">{p.name}</td>
									<td class="px-5 py-3">{p.provider_type}</td>
									<td class="px-5 py-3 text-muted-foreground">{p.model ?? "—"}</td>
									<td class="px-5 py-3 text-right">
										<Button variant="ghost" size="sm" onclick={() => deleteMut.mutate(p.id)}>
											<Trash2 class="size-4 text-destructive" />
										</Button>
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
