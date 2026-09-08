<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { PieChart, Server } from "lucide-svelte";
	import { Card } from "$lib/components/ui/card";
	import { swarmApi } from "$lib/api/client";

	const services = useQuery(() => swarmApi.listServices());
	const nodes = useQuery(() => swarmApi.listNodes());
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Swarm</h1>
				<span class="text-xs text-muted-foreground">Docker Swarm Cluster</span>
			</div>

				<div class="grid grid-cols-1 lg:grid-cols-2 gap-6">
					<div>
						<h2 class="text-sm font-semibold mb-3">Nodes</h2>
						{#if nodes.isLoading}
							<div class="animate-pulse h-20 bg-muted rounded-lg"></div>
						{:else if nodes.error}
							<div class="flex flex-col items-center justify-center gap-3 py-10 text-center border border-amber-300/60 bg-amber-50/40 dark:border-amber-800/60 dark:bg-amber-950/20 rounded-lg px-4">
								<Server class="size-8 text-muted-foreground/40" />
								<p class="text-sm text-muted-foreground max-w-md">{nodes.error}</p>
							</div>
						{:else if (nodes.data ?? []).length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-10 text-center border rounded-lg">
							<Server class="size-8 text-muted-foreground/40" />
							<p class="text-sm text-muted-foreground">No swarm nodes</p>
						</div>
					{:else}
						<div class="rounded-lg border">
							{#each nodes.data ?? [] as node (node.id)}
								<div class="flex items-center gap-3 px-4 py-3 border-b last:border-b-0">
									<span class="size-2 rounded-full {node.status === 'ready' ? 'bg-emerald-500' : 'bg-red-500'}"></span>
									<span class="font-medium text-sm">{node.hostname ?? node.id}</span>
									<span class="text-xs text-muted-foreground ml-auto">{node.role ?? 'worker'}</span>
								</div>
							{/each}
						</div>
					{/if}
				</div>

					<div>
						<h2 class="text-sm font-semibold mb-3">Services</h2>
						{#if services.isLoading}
							<div class="animate-pulse h-20 bg-muted rounded-lg"></div>
						{:else if services.error}
							<div class="flex flex-col items-center justify-center gap-3 py-10 text-center border border-amber-300/60 bg-amber-50/40 dark:border-amber-800/60 dark:bg-amber-950/20 rounded-lg px-4">
								<PieChart class="size-8 text-muted-foreground/40" />
								<p class="text-sm text-muted-foreground max-w-md">{services.error}</p>
							</div>
						{:else if (services.data ?? []).length === 0}
						<div class="flex flex-col items-center justify-center gap-3 py-10 text-center border rounded-lg">
							<PieChart class="size-8 text-muted-foreground/40" />
							<p class="text-sm text-muted-foreground">No swarm services</p>
						</div>
					{:else}
						<div class="rounded-lg border">
							{#each services.data ?? [] as service (service.id)}
								<div class="flex items-center gap-3 px-4 py-3 border-b last:border-b-0">
									<span class="size-2 rounded-full bg-emerald-500"></span>
									<span class="font-medium text-sm">{service.name}</span>
									<span class="text-xs text-muted-foreground ml-auto">{service.image ?? ''}</span>
								</div>
							{/each}
						</div>
					{/if}
				</div>
			</div>
		</div>
	</Card>
</div>
