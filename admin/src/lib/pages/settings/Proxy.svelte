<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Route } from "lucide-svelte";
	import { Card } from "$lib/components/ui/card";
	import { Label } from "$lib/components/ui/label";
	import { serversApi } from "$lib/api/client";
	import ServerProxy from "./ServerProxy.svelte";

	// The proxy of each server: which one it routes through, the certificates Let's Encrypt issued
	// on it, its Cloudflare Tunnel and its auth service of forward auth.
	const LOCAL = "local";
	let serverId = $state(LOCAL);
	const servers = useQuery(() => serversApi.list());
	const isLocal = $derived(serverId === LOCAL);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight flex flex-row gap-2">
						<Route class="size-6 text-muted-foreground self-center" />
						Proxy
					</h1>
					<p class="text-sm text-muted-foreground">
						Which proxy each server routes through, the certificates Let's Encrypt issued on it, its Cloudflare Tunnel and its forward auth.
					</p>
				</div>
				<div class="flex flex-col gap-2 sm:w-72">
					<Label for="proxy-server">Server</Label>
					<select
						id="proxy-server"
						class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 w-full min-w-0 rounded-lg border bg-transparent px-2.5 py-1 text-base outline-none md:text-sm"
						bind:value={serverId}
					>
						<option value={LOCAL}>This host (the panel's own server)</option>
						{#each servers.data ?? [] as server (server.id)}
							<option value={server.id}>{server.name}</option>
						{/each}
					</select>
					{#if servers.error}
						<p role="alert" class="text-xs text-destructive">{servers.error}</p>
					{/if}
				</div>
			</div>

			{#key serverId}
				<ServerProxy {serverId} local={isLocal} />
			{/key}
		</div>
	</Card>
</div>
