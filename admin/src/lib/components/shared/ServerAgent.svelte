<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { agentApi } from "$lib/api/client";
	import ResourceForm, { type Field } from "./ResourceForm.svelte";
	import TypedConfirm from "./TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";

	// The metrics agent of one remote server (OBS-007/008, P17.S22): its status, the install
	// and upgrade, and the rotation and revocation of its token. A token is shown once, in the
	// answer of the request that made it.
	let { serverId }: { serverId: string } = $props();

	const agent = useQuery(() => agentApi.get(serverId));

	type InstallValues = { panel_url: string; interval_secs: number | null };
	const installFields: Field<InstallValues>[] = [
		{
			kind: "text",
			name: "panel_url",
			label: "Panel URL the agent pushes to",
			placeholder: "https://panel.example.com",
			help: "Empty keeps the panel address of the last install, or the panel's own address.",
		},
		{ kind: "number", name: "interval_secs", label: "Seconds between readings", min: 2, max: 3600, help: "Empty keeps the last install's interval, or 10 seconds." },
	];
	let installValues = $state<InstallValues>({ panel_url: "", interval_secs: null });

	let freshToken = $state<string | null>(null);
	function answered(token: string | null) {
		freshToken = token;
		void agent.refetch();
	}

	const installMut = useMutation(
		(v: InstallValues) =>
			agentApi.install(serverId, {
				panel_url: v.panel_url.trim() || undefined,
				interval_secs: v.interval_secs ?? undefined,
			}),
		{ onSuccess: (result) => answered(result.token ?? null) },
	);
	const upgradeMut = useMutation(() => agentApi.upgrade(serverId), {
		onSuccess: (result) => answered(result.token ?? null),
	});
	const rotateMut = useMutation(() => agentApi.rotateToken(serverId), {
		onSuccess: (result) => answered(result.token ?? null),
	});
	let confirmRevoke = $state(false);
	const revokeMut = useMutation(() => agentApi.revokeToken(serverId), {
		onSuccess: () => {
			confirmRevoke = false;
			answered(null);
		},
	});

	const anyPending = $derived(installMut.isPending || upgradeMut.isPending || rotateMut.isPending || revokeMut.isPending);
	const actionError = $derived(installMut.error ?? upgradeMut.error ?? rotateMut.error ?? revokeMut.error);
</script>

<div class="flex flex-col gap-3">
	{#if agent.error}
		<p role="alert" class="text-sm text-destructive">{agent.error}</p>
	{:else if agent.data}
		<p class="text-sm text-muted-foreground">
			{#if agent.data.container}
				Agent container {agent.data.container.name} is {agent.data.container.status ?? (agent.data.container.running ? "running" : "not running")}
				({agent.data.container.restart_count} restarts).
			{:else}
				No agent container was read on this server.
			{/if}
			Token issued: {agent.data.token_issued ? "yes" : "no"}.
			{#if agent.data.last_push_at}Last push {new Date(agent.data.last_push_at * 1000).toLocaleString()}.{/if}
			{#if agent.data.agent_version}Agent version {agent.data.agent_version}.{/if}
		</p>
		{#if agent.data.last_error}<p role="alert" class="text-sm text-destructive">Last send error: {agent.data.last_error}</p>{/if}
		{#if agent.data.warning}<p role="alert" class="text-sm text-amber-600 dark:text-amber-400">{agent.data.warning}</p>{/if}
		{#if agent.data.message}<p role="status" class="text-sm text-muted-foreground">{agent.data.message}</p>{/if}
	{/if}

	{#if freshToken}
		<p class="text-sm">The new agent token (shown once, now): <code class="font-mono text-xs break-all">{freshToken}</code></p>
	{/if}

	<ResourceForm
		class="max-w-md"
		fields={installFields}
		bind:values={installValues}
		title="Install the agent"
		submitLabel="Install agent"
		pending={installMut.isPending}
		error={installMut.error}
		fieldErrors={installMut.fields}
		onsubmit={(v) => installMut.mutate(v)}
	/>

	<div class="flex flex-wrap items-center gap-2">
		<Button variant="outline" size="sm" disabled={anyPending} onclick={() => upgradeMut.mutate()}>Upgrade agent</Button>
		<Button variant="outline" size="sm" disabled={anyPending} onclick={() => rotateMut.mutate()}>Rotate token</Button>
		<Button variant="outline" size="sm" disabled={anyPending} onclick={() => (confirmRevoke = true)}>Revoke token</Button>
	</div>
	{#if actionError}<p role="alert" class="text-sm text-destructive">{actionError}</p>{/if}

	<TypedConfirm
		open={confirmRevoke}
		title="Revoke the agent token?"
		description="The agent of this server pushes nothing from now on, until a token is issued again."
		expected="revoke"
		confirmLabel="Revoke token"
		pending={revokeMut.isPending}
		error={revokeMut.error}
		onconfirm={() => revokeMut.mutate()}
		onopenchange={(open) => (confirmRevoke = open)}
	/>
</div>
