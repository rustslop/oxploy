<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch } from "$lib/api/client";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardHeader, CardTitle, CardDescription, CardContent } from "$lib/components/ui/card";

	// Mesh and federation (P21): the WireGuard mesh of this panel's servers,
	// the service names over it, and the panels this one federates with.
	// One table and one form per section, like every settings page.

	type MeshServer = {
		server_id: string;
		name: string;
		mesh_ip: string | null;
		mesh_public_key: string | null;
		mesh_enabled: boolean;
	};
	type MeshStatus = { enabled: boolean; listen_port: number; servers: MeshServer[] };
	type Peer = {
		id: string;
		name: string;
		base_url: string;
		enabled: boolean;
		stale: boolean;
		last_sync_at: number | null;
		last_sync_error: string | null;
	};
	type DnsEntry = { service: string; logical_name: string; mesh_ip: string; server_id: string };

	const mesh = useQuery(() => apiFetch<MeshStatus>("/mesh"));
	const peers = useQuery(() =>
		apiFetch<{ peers: Peer[] }>("/federation/peers").then((r) => r.peers),
	);
	const dns = useQuery(() =>
		apiFetch<{ entries: DnsEntry[] }>("/mesh/service-dns").then((r) => r.entries),
	);

	let preflightText = $state("");
	const preflightMut = useMutation(
		(serverId: string) =>
			apiFetch("/mesh/preflight", { method: "POST", body: JSON.stringify({ server_id: serverId }) }),
		{
			onSuccess: (result) => {
				preflightText = JSON.stringify(result, null, 2);
			},
		},
	);
	const enableMut = useMutation(() => apiFetch("/mesh/enable", { method: "POST", body: "{}" }), {
		onSuccess: () => void mesh.refetch(),
	});
	const disableMut = useMutation(
		() => apiFetch("/mesh/disable", { method: "POST", body: JSON.stringify({ confirm: true }) }),
		{ onSuccess: () => void mesh.refetch() },
	);
	const syncMut = useMutation(
		(peerId: string) =>
			apiFetch("/federation/peers/" + peerId + "/sync", { method: "POST", body: "{}" }),
		{ onSuccess: () => void peers.refetch() },
	);

	const actionError = $derived(
		enableMut.error ?? disableMut.error ?? preflightMut.error ?? syncMut.error,
	);
</script>

<div class="flex flex-col gap-4 p-4">
	<h1 class="text-xl font-semibold">Mesh &amp; federation</h1>

	{#if actionError}
		<p role="alert" class="text-sm text-destructive">{actionError}</p>
	{/if}

	<Card>
		<CardHeader>
			<CardTitle>WireGuard mesh</CardTitle>
			<CardDescription>
				Servers reach each other over the mesh with no public ports, and services resolve by
				logical name. Enabling gathers each server's public key on that server; a preflight
				failure stops the setup and says why.
			</CardDescription>
		</CardHeader>
		<CardContent>
			{#if mesh.error}
				<p role="alert" class="text-sm text-destructive">{mesh.error}</p>
			{:else if mesh.data}
				<p class="text-sm text-muted-foreground">
					Mesh {mesh.data.enabled ? "on" : "off"} (UDP {mesh.data.listen_port}).
				</p>
				<table class="mt-3 w-full text-sm">
					<thead>
						<tr class="text-left text-muted-foreground">
							<th class="py-1 pr-3">Server</th>
							<th class="py-1 pr-3">Mesh address</th>
							<th class="py-1 pr-3">Public key</th>
							<th class="py-1 pr-3">Mesh</th>
							<th class="py-1"></th>
						</tr>
					</thead>
					<tbody>
						{#each mesh.data.servers as server (server.server_id)}
							<tr>
								<td class="py-1 pr-3">{server.name}</td>
								<td class="py-1 pr-3">{server.mesh_ip ?? "—"}</td>
								<td class="py-1 pr-3 font-mono text-xs">{server.mesh_public_key?.slice(0, 12) ?? "—"}</td>
								<td class="py-1 pr-3">{server.mesh_enabled ? "on" : "off"}</td>
								<td class="py-1">
									<Button
										variant="outline"
										size="sm"
										disabled={preflightMut.isPending}
										onclick={() => preflightMut.mutate(server.server_id)}
									>
										Preflight
									</Button>
								</td>
							</tr>
						{:else}
							<tr><td class="py-1 text-muted-foreground" colspan="5">No remote servers yet.</td></tr>
						{/each}
					</tbody>
				</table>
				<div class="mt-3 flex gap-2">
					<Button disabled={enableMut.isPending} onclick={() => enableMut.mutate()}>Enable mesh</Button>
					<Button
						variant="destructive"
						disabled={disableMut.isPending || !mesh.data.enabled}
						onclick={() => disableMut.mutate()}
					>
						Disable mesh (removes every config)
					</Button>
				</div>
				{#if preflightText}
					<pre class="mt-3 max-h-64 overflow-auto rounded bg-muted p-3 text-xs">{preflightText}</pre>
				{/if}
			{/if}
		</CardContent>
	</Card>

	<Card>
		<CardHeader>
			<CardTitle>Service DNS over the mesh</CardTitle>
			<CardDescription>Logical names resolve to whichever server hosts the service.</CardDescription>
		</CardHeader>
		<CardContent>
			{#if dns.error}
				<p role="alert" class="text-sm text-destructive">{dns.error}</p>
			{:else if dns.data}
				<table class="w-full text-sm">
					<tbody>
						{#each dns.data as entry (entry.logical_name)}
							<tr>
								<td class="py-1 pr-3 font-mono">{entry.logical_name}</td>
								<td class="py-1">{entry.mesh_ip}</td>
							</tr>
						{:else}
							<tr><td class="py-1 text-muted-foreground">No meshed services yet.</td></tr>
						{/each}
					</tbody>
				</table>
			{/if}
		</CardContent>
	</Card>

	<Card>
		<CardHeader>
			<CardTitle>Federated panels</CardTitle>
			<CardDescription>
				Another panel's projects and stacks, cached here. A peer whose data is older than five
				minutes is marked stale instead of shown as fresh.
			</CardDescription>
		</CardHeader>
		<CardContent>
			{#if peers.error}
				<p role="alert" class="text-sm text-destructive">{peers.error}</p>
			{:else if peers.data}
				<table class="w-full text-sm">
					<thead>
						<tr class="text-left text-muted-foreground">
							<th class="py-1 pr-3">Panel</th>
							<th class="py-1 pr-3">Address</th>
							<th class="py-1 pr-3">State</th>
							<th class="py-1"></th>
						</tr>
					</thead>
					<tbody>
						{#each peers.data as peer (peer.id)}
							<tr>
								<td class="py-1 pr-3">{peer.name}</td>
								<td class="py-1 pr-3 font-mono text-xs">{peer.base_url}</td>
								<td class="py-1 pr-3">
									{#if !peer.enabled}
										disabled
									{:else if peer.stale}
										stale{#if peer.last_sync_error} — {peer.last_sync_error}{/if}
									{:else}
										fresh
									{/if}
								</td>
								<td class="py-1">
									<Button
										variant="outline"
										size="sm"
										disabled={syncMut.isPending}
										onclick={() => syncMut.mutate(peer.id)}
									>
										Sync now
									</Button>
								</td>
							</tr>
						{:else}
							<tr><td class="py-1 text-muted-foreground">No federated panels yet.</td></tr>
						{/each}
					</tbody>
				</table>
			{/if}
		</CardContent>
	</Card>
</div>
