<script lang="ts">
	import { createQuery } from "@tanstack/svelte-query";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Plus, Container } from "lucide-svelte";
	import { registryApi, type Registry } from "$lib/api/client";

	const registries = createQuery(() => ({
		queryKey: ["registry"],
		queryFn: () => registryApi.list(),
	}));

	const typeBadge: Record<string, string> = {
		dockerhub: "bg-blue-100 text-blue-700",
		ecr: "bg-orange-100 text-orange-700",
		github: "bg-purple-100 text-purple-700",
		gitlab: "bg-orange-100 text-orange-700",
		custom: "bg-muted text-muted-foreground",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Registry</h1>
				<Button>
					<Plus class="size-4" />
					Add Registry
				</Button>
			</div>

			{#if registries.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(2) as _}
						<div class="h-16 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !registries.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Container class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No registries configured</p>
						<p class="text-xs text-muted-foreground mt-1">Add a Docker registry to push and pull images.</p>
					</div>
				</div>
			{:else}
				<div class="rounded-xl border">
					<table class="w-full text-sm">
						<thead>
							<tr class="border-b bg-muted/50">
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Name</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">URL</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Type</th>
								<th class="text-left px-5 py-3 font-medium text-muted-foreground">Image Prefix</th>
							</tr>
						</thead>
						<tbody class="divide-y">
							{#each registries.data as reg (reg.registryId)}
								<tr class="hover:bg-muted/40 transition-colors">
									<td class="px-5 py-3 font-medium">{reg.registryName}</td>
									<td class="px-5 py-3 text-muted-foreground font-mono text-xs">{reg.registryUrl}</td>
									<td class="px-5 py-3">
										<span class="text-xs px-2 py-0.5 rounded-full {typeBadge[reg.registryType] ?? typeBadge.custom}">
											{reg.registryType}
										</span>
									</td>
									<td class="px-5 py-3 text-muted-foreground">{reg.imagePrefix ?? "—"}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</div>
	</Card>
</div>
