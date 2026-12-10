<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { ScrollText } from "lucide-svelte";
	import { Card } from "$lib/components/ui/card";
	import { Label } from "$lib/components/ui/label";
	import { serversApi } from "$lib/api/client";
	import ServerLogDrain from "./ServerLogDrain.svelte";

	// Where each server sends what its containers write (OBS-014 to OBS-017). The settings of a
	// drain are saved on the row of a remote server, so the host of the panel is not listed.
	let serverId = $state("");
	const servers = useQuery(() => serversApi.list());
	const remote = $derived((servers.data ?? []).filter((server) => server.id !== "local"));
	const picked = $derived(remote.find((server) => server.id === serverId) ?? null);

	// The first remote server is picked until another one is.
	$effect(() => {
		if (!picked) serverId = remote[0]?.id ?? "";
	});
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight flex flex-row gap-2">
						<ScrollText class="size-6 text-muted-foreground self-center" />
						Log Drains
					</h1>
					<p class="text-sm text-muted-foreground">
						Where each server sends what its containers write: Axiom, New Relic Logs, CloudWatch Logs, or a Fluent Bit config of your own.
					</p>
				</div>
				<div class="flex flex-col gap-2 sm:w-72">
					<Label for="drain-server">Server</Label>
					<select
						id="drain-server"
						class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 w-full min-w-0 rounded-lg border bg-transparent px-2.5 py-1 text-base outline-none md:text-sm"
						bind:value={serverId}
					>
						{#each remote as server (server.id)}
							<option value={server.id}>{server.name}</option>
						{/each}
					</select>
					{#if servers.error}
						<p role="alert" class="text-xs text-destructive">{servers.error}</p>
					{:else if servers.data && remote.length === 0}
						<p class="text-xs text-muted-foreground">No remote server yet. Add one on the Servers page.</p>
					{/if}
				</div>
			</div>

			{#if picked}
				{#key serverId}
					<ServerLogDrain serverId={picked.id} serverName={picked.name} />
				{/key}
			{/if}
		</div>
	</Card>
</div>
