<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { Card } from "$lib/components/ui/card";
	import EnvVars from "$lib/components/shared/EnvVars.svelte";
	import InstanceVariables from "$lib/components/shared/InstanceVariables.svelte";
	import { organizationsApi, serversApi, type Organization } from "$lib/api/client";

	// The variables a team or a server shares (ENV-004): a deploy of an application merges them
	// under its own. The page picks the team or the server, and the table is made again for it.
	type Choice = { scope: "organizations" | "servers"; id: string; label: string };

	const organizations = useQuery(() => organizationsApi.list());
	const servers = useQuery(() => serversApi.list());

	let chosen = $state("");

	const choices = $derived<Choice[]>([
		...(organizations.data ?? []).map((organization: Organization) => ({
			scope: "organizations" as const,
			id: organization.id,
			label: `Team: ${organization.name}`,
		})),
		...(servers.data ?? []).map((server) => ({ scope: "servers" as const, id: server.id, label: `Server: ${server.name}` })),
	]);
	const picked = $derived(choices.find((choice) => `${choice.scope}:${choice.id}` === chosen) ?? null);
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<div class="flex flex-col gap-1">
					<h1 class="text-2xl font-semibold tracking-tight">Shared Variables</h1>
					<p class="text-sm text-muted-foreground">
						What a team or a server gives to every application that takes it, and what the whole instance gives to every deploy.
					</p>
				</div>
				<select
					class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-sm outline-none md:text-sm w-full min-w-0 sm:w-72"
					bind:value={chosen}
					aria-label="Team or server"
				>
					{#if choices.length === 0}
						<option value="">No team and no server yet</option>
					{/if}
					{#each choices as choice (`${choice.scope}:${choice.id}`)}
						<option value={`${choice.scope}:${choice.id}`}>{choice.label}</option>
					{/each}
				</select>
			</div>

			{#if organizations.error}
				<p role="alert" class="text-sm text-destructive">{organizations.error}</p>
			{/if}
			{#if servers.error}
				<p role="alert" class="text-sm text-destructive">{servers.error}</p>
			{/if}

			{#if picked}
				{#key chosen}
					<EnvVars scope={picked.scope} id={picked.id} />
				{/key}
			{:else if !organizations.isLoading && !servers.isLoading}
				<p class="py-12 text-center text-sm text-muted-foreground">Pick a team or a server above.</p>
			{/if}

			<InstanceVariables />
		</div>
	</Card>
</div>
