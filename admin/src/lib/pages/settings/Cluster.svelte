<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Boxes, Server, Plus, LogOut, Trash2, CheckCircle2, XCircle, X, Loader2 } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import { clusterApi, swarmApi, type SwarmNode } from "$lib/api/client";

	let joinOpen = $state(false);
	let leaveOpen = $state(false);
	let removeOpen = $state(false);
	let leavingNode: SwarmNode | null = $state(null);
	let removingNode: SwarmNode | null = $state(null);
	let toast: { ok: boolean; message: string } | null = $state(null);

	let formRemoteAddress = $state("");
	let formRemotePort = $state("2377");
	let formJoinToken = $state("");

	const clusterStatus = useQuery(() => clusterApi.status());
	const nodes = useQuery(() => swarmApi.listNodes());

	function showToast(ok: boolean, message: string) {
		toast = { ok, message };
	}

	const joinMut = useMutation(
		(body: { remote_address: string; remote_port?: number; join_token: string }) =>
			clusterApi.join(body),
		{
			onSuccess: () => {
				showToast(true, "Successfully joined the cluster.");
				joinOpen = false;
				formRemoteAddress = "";
				formRemotePort = "2377";
				formJoinToken = "";
				nodes.refetch();
				clusterStatus.refetch();
			},
			onError: (err) => {
				showToast(false, `Failed to join cluster: ${err}`);
			},
		},
	);

	const leaveNodeMut = useMutation(
		// J-28: BE route is DELETE /cluster/nodes/{node_id} (remove_node);
		// the old /cluster/nodes/{id}/leave route never existed.
		(nodeId: string) => clusterApi.removeNode(nodeId),
		{
			onSuccess: () => {
				showToast(true, "Node left the cluster successfully.");
				leaveOpen = false;
				leavingNode = null;
				nodes.refetch();
				clusterStatus.refetch();
			},
			onError: (err) => {
				showToast(false, `Failed to leave cluster: ${err}`);
			},
		},
	);

	const removeNodeMut = useMutation(
		(nodeId: string) => clusterApi.removeNode(nodeId),
		{
			onSuccess: () => {
				showToast(true, "Node removed successfully.");
				removeOpen = false;
				removingNode = null;
				nodes.refetch();
				clusterStatus.refetch();
			},
			onError: (err) => {
				showToast(false, `Failed to remove node: ${err}`);
			},
		},
	);

	function handleJoin() {
		if (!formRemoteAddress.trim() || !formJoinToken.trim()) return;
		joinMut.mutate({
			remote_address: formRemoteAddress.trim(),
			remote_port: parseInt(formRemotePort) || 2377,
			join_token: formJoinToken.trim(),
		});
	}

	function isLeader(node: SwarmNode): boolean {
		return node.role === "manager";
	}

	function isSelf(node: SwarmNode): boolean {
		return node.availability === "active" && node.status === "ready" && node.role === "manager";
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Cluster</h1>
				<div class="flex items-center gap-2">
					<span class="text-xs text-muted-foreground">Docker Swarm Management</span>
					<Dialog open={joinOpen} onOpenChange={(v) => joinOpen = v}>
						<DialogTrigger>
							<Button size="sm">
								<Plus class="size-4" />
								Join Cluster
							</Button>
						</DialogTrigger>
						<DialogContent>
							<DialogHeader>
								<DialogTitle>Join Cluster</DialogTitle>
								<DialogDescription>Connect this node to an existing Docker Swarm cluster.</DialogDescription>
							</DialogHeader>
							<div class="flex flex-col gap-4 py-4">
								<div class="flex flex-col gap-2">
									<Label for="join-addr">Remote Server Address</Label>
									<Input id="join-addr" placeholder="10.0.0.1" bind:value={formRemoteAddress} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="join-port">Remote Server Port</Label>
									<Input id="join-port" placeholder="2377" bind:value={formRemotePort} />
									<p class="text-xs text-muted-foreground">Default Docker Swarm port is 2377.</p>
								</div>
								<div class="flex flex-col gap-2">
									<Label for="join-token">Join Token</Label>
									<Input id="join-token" type="password" placeholder="SWMTKN-..." bind:value={formJoinToken} />
								</div>
							</div>
							<DialogFooter>
								<DialogClose>
									<Button variant="outline">Cancel</Button>
								</DialogClose>
								<Button onclick={handleJoin} disabled={!formRemoteAddress.trim() || !formJoinToken.trim() || joinMut.isPending}>
									{#if joinMut.isPending}
										<Loader2 class="size-4 animate-spin" />
									{/if}
									{joinMut.isPending ? "Joining..." : "Join Cluster"}
								</Button>
							</DialogFooter>
						</DialogContent>
					</Dialog>
				</div>
			</div>

			{#if clusterStatus.data}
				<div class="grid grid-cols-3 gap-4">
					<div class="rounded-lg border p-4 text-center">
						<div class="text-2xl font-semibold">{clusterStatus.data.managers + clusterStatus.data.workers}</div>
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
				{:else if nodes.error}
					<div class="flex flex-col items-center justify-center gap-3 py-10 text-center border border-amber-300/60 bg-amber-50/40 dark:border-amber-800/60 dark:bg-amber-950/20 rounded-lg px-4">
						<Boxes class="size-8 text-muted-foreground/40" />
						<p class="text-sm text-muted-foreground max-w-md">{nodes.error}</p>
					</div>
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
								<span class="text-xs text-muted-foreground">{node.role ?? 'worker'}</span>
								<span class="text-xs text-muted-foreground ml-auto">{node.availability ?? 'active'}</span>
								{#if !isSelf(node)}
									<div class="flex items-center gap-1 ml-2">
										{#if isLeader(node)}
											<Button
												variant="ghost"
												size="icon"
												class="size-7 text-red-600 hover:text-red-700 hover:bg-red-50 dark:hover:bg-red-950"
												onclick={() => { removingNode = node; removeOpen = true; }}
												disabled={removeNodeMut.isPending}
											>
												<Trash2 class="size-3.5" />
											</Button>
										{:else}
											<Button
												variant="ghost"
												size="icon"
												class="size-7 text-amber-600 hover:text-amber-700 hover:bg-amber-50 dark:hover:bg-amber-950"
												onclick={() => { leavingNode = node; leaveOpen = true; }}
												disabled={leaveNodeMut.isPending}
											>
												<LogOut class="size-3.5" />
											</Button>
										{/if}
									</div>
								{/if}
							</div>
						{/each}
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>

<!-- Leave Node Confirmation -->
<Dialog open={leaveOpen} onOpenChange={(v) => leaveOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Leave Cluster</DialogTitle>
			<DialogDescription>
				Are you sure you want node "{leavingNode?.hostname ?? leavingNode?.id}" to leave the cluster? This node will be removed from the swarm.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={() => leavingNode && leaveNodeMut.mutate(leavingNode.id)} disabled={leaveNodeMut.isPending}>
				{#if leaveNodeMut.isPending}
					<Loader2 class="size-4 animate-spin" />
				{/if}
				{leaveNodeMut.isPending ? "Leaving..." : "Leave Cluster"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Remove Node Confirmation -->
<Dialog open={removeOpen} onOpenChange={(v) => removeOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Remove Node</DialogTitle>
			<DialogDescription>
				Are you sure you want to forcefully remove node "{removingNode?.hostname ?? removingNode?.id}" from the cluster? This operation cannot be undone and services running on this node may be affected.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={() => removingNode && removeNodeMut.mutate(removingNode.id)} disabled={removeNodeMut.isPending}>
				{#if removeNodeMut.isPending}
					<Loader2 class="size-4 animate-spin" />
				{/if}
				{removeNodeMut.isPending ? "Removing..." : "Remove Node"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

{#if toast}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {toast.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if toast.ok}
			<CheckCircle2 class="size-4" />
		{:else}
			<XCircle class="size-4" />
		{/if}
		<span class="text-sm font-medium">{toast.message}</span>
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => toast = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}
