<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Boxes, Server } from "lucide-svelte";
	import { Card } from "$lib/components/ui/card";
	import { clusterApi, swarmApi } from "$lib/api/client";

	const clusterStatus = useQuery(() => clusterApi.status());
	const nodes = useQuery(() => swarmApi.listNodes());
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Cluster</h1>
				<span class="text-xs text-muted-foreground">Docker Swarm Management</span>
			</div>

			{#if clusterStatus.data}
				<div class="grid grid-cols-3 gap-4">
					<div class="rounded-lg border p-4 text-center">
						<div class="text-2xl font-semibold">{clusterStatus.data.nodes}</div>
						<div class="text-xs text-muted-foreground">Total Nodes</div>
					</div>
					<div class="rounded-lg border p-4 text-center">
						<div class="text-2xl font-semibold">{clusterStatus.data.managers}</div>
						<div class="text-xs text-muted-foreground">Managers</div>
					</div>
					<div class="rounded-lg border p-4 text-center">
						<div class="text-2xl font-semibold">{clusterStatus.data.workers}</div>
						<div class="text-xs text-muted-foreground">Workers</div>
					</div>
				</div>
			{/if}

			<div>
				<h2 class="text-sm font-semibold mb-3">Nodes</h2>
				{#if nodes.isLoading}
					<div class="animate-pulse h-20 bg-muted rounded-lg"></div>
				{:else if (nodes.data ?? []).length === 0}
					<div class="flex flex-col items-center justify-center gap-3 py-10 text-center border rounded-lg">
						<Boxes class="size-8 text-muted-foreground/40" />
						<p class="text-sm text-muted-foreground">No cluster nodes</p>
					</div>
				{:else}
					<div class="rounded-lg border">
						{#each nodes.data ?? [] as node (node.id)}
							<div class="flex items-center gap-3 px-4 py-3 border-b last:border-b-0">
								<Server class="size-4 text-muted-foreground" />
								<span class="font-medium text-sm">{node.hostname ?? node.id}</span>
								<span class="text-xs px-2 py-0.5 rounded-full {node.status === 'ready' ? 'bg-emerald-100 text-emerald-700' : 'bg-red-100 text-red-700'}">{node.status ?? 'unknown'}</span>
								<span class="text-xs text-muted-foreground ml-auto">{node.role ?? 'worker'}</span>
							</div>
						{/each}
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>
