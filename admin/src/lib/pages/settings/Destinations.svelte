<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { createMutation, useQueryClient } from "@tanstack/svelte-query";
	import { Database, Plus, Trash2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { destinationsApi } from "$lib/api/client";

	let showCreate = $state(false);
	let name = $state("");
	let endpoint = $state("");
	let bucket = $state("");
	const queryClient = useQueryClient();
	const destinations = useQuery(() => destinationsApi.list());

	const createMut = createMutation(() => ({
		mutationFn: () => destinationsApi.create({ name, type: "s3", endpoint, bucket }),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["destinations"] });
			name = ""; endpoint = ""; bucket = ""; showCreate = false;
		},
	}));

	const deleteMut = createMutation(() => ({
		mutationFn: (id: string) => destinationsApi.delete(id),
		onSuccess: () => queryClient.invalidateQueries({ queryKey: ["destinations"] }),
	}));
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">S3 Destinations</h1>
				<Button onclick={() => (showCreate = !showCreate)}>
					<Plus class="size-4" />
					Add Destination
				</Button>
			</div>

			{#if showCreate}
				<div class="flex flex-col gap-3 max-w-md border rounded-lg p-4">
					<Input placeholder="Name" bind:value={name} />
					<Input placeholder="Endpoint URL" bind:value={endpoint} />
					<Input placeholder="Bucket name" bind:value={bucket} />
					<Button onclick={() => createMut.mutate()} disabled={!name || !endpoint}>
						Create
					</Button>
				</div>
			{/if}

			{#if destinations.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-14 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if (destinations.data ?? []).length === 0}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Database class="size-10 text-muted-foreground/40" />
					<p class="text-sm text-muted-foreground">No S3 destinations configured</p>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Type</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Endpoint</th>
								<th class="text-right px-5 py-3 font-medium text-muted-foreground">Actions</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each destinations.data ?? [] as dest (dest.id)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 font-medium">{dest.name}</td>
									<td class="px-5 py-3">{dest.type}</td>
									<td class="px-5 py-3 text-muted-foreground">{dest.endpoint}</td>
									<td class="px-5 py-3 text-right">
										<Button variant="ghost" size="sm" onclick={() => deleteMut.mutate(dest.id)}>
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
