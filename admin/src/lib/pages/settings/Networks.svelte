<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Loader2, Network as NetworkIcon, Plus, RotateCcw, RefreshCw, Trash2 } from "lucide-svelte";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger, DialogClose,
	} from "$lib/components/ui/dialog";
	import { networksApi, type Network } from "$lib/api/client";

	// Mirrors dokploy/components/dashboard/networks/show-networks.tsx (plan
	// task 19). Divergences (logged in docs/ui-divergence.md): no TanStack
	// table (sort/pagination omitted), docker-format inspect dialog instead of
	// a per-row config expansion.
	const networks = useQuery(() => networksApi.list());

	let createOpen = $state(false);
	let newName = $state("");
	let newDriver = $state("bridge");
	let newInternal = $state(false);
	let newAttachable = $state(false);

	let deleting: Network | null = $state(null);
	let syncing = $state(false);
	let inspecting: Network | null = $state(null);
	let inspectData = $state<Record<string, unknown> | null>(null);
	let inspectLoading = $state(false);

	const createMut = useMutation(
		() =>
			networksApi.create({
				name: newName.trim(),
				driver: newDriver,
				internal: newInternal,
				attachable: newAttachable,
				organization_id: "default",
			}),
		{
			onSuccess: () => {
				createOpen = false;
				newName = "";
				newDriver = "bridge";
				newInternal = false;
				newAttachable = false;
				networks.refetch();
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => networksApi.remove(id),
		{
			onSuccess: () => {
				deleting = null;
				networks.refetch();
			},
		},
	);

	async function handleSync(resync: boolean) {
		syncing = true;
		try {
			await (resync ? networksApi.resync() : networksApi.sync());
			await networks.refetch();
		} catch (e) {
			console.error("Network sync failed", e);
		} finally {
			syncing = false;
		}
	}

	async function openInspect(network: Network) {
		inspecting = network;
		inspectLoading = true;
		inspectData = null;
		try {
			inspectData = await networksApi.inspect(network.id);
		} catch (e) {
			console.error("Network inspect failed", e);
		} finally {
			inspectLoading = false;
		}
	}
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<div class="flex flex-wrap items-center justify-between gap-4 p-6">
				<div class="flex-1 p-0 flex flex-col gap-1.5">
					<h1 class="text-xl font-semibold flex flex-row gap-2">
						<NetworkIcon class="size-6 text-muted-foreground self-center" />
						Networks
					</h1>
					<p class="text-sm text-muted-foreground">
						Create Docker networks and assign them to your services for cross-service communication.
					</p>
				</div>
				<div class="flex items-center gap-2">
					<Button variant="outline" onclick={() => handleSync(true)} disabled={syncing}>
						{#if syncing}
							<Loader2 class="size-4 animate-spin" />
						{:else}
							<RotateCcw class="size-4" />
						{/if}
						Resync
					</Button>
					<Button variant="outline" onclick={() => handleSync(false)} disabled={syncing}>
						<RefreshCw class="size-4" />
						Sync
					</Button>
					<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
						<DialogTrigger>
							<Button>
								<Plus class="size-4" />
								Create Network
							</Button>
						</DialogTrigger>
						<DialogContent class="sm:max-w-md">
							<DialogHeader>
								<DialogTitle>Create Network</DialogTitle>
								<DialogDescription>Create a new Docker network.</DialogDescription>
							</DialogHeader>
							<div class="flex flex-col gap-4 py-4">
								<div class="flex flex-col gap-2">
									<Label for="network-name">Name</Label>
									<Input id="network-name" placeholder="my-network" bind:value={newName} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="network-driver">Driver</Label>
									<select
										id="network-driver"
										class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 rounded-lg border bg-transparent px-2.5 py-1 text-base transition-colors md:text-sm w-full min-w-0 outline-none"
										bind:value={newDriver}
									>
										<option value="bridge">bridge</option>
										<option value="overlay">overlay</option>
									</select>
								</div>
								<div class="flex flex-col gap-2">
									<Label>Options</Label>
									<label class="flex items-center gap-2 text-sm">
										<input type="checkbox" class="accent-primary" bind:checked={newInternal} />
										Internal network
									</label>
									<label class="flex items-center gap-2 text-sm">
										<input type="checkbox" class="accent-primary" bind:checked={newAttachable} />
										Attachable (standalone containers can join)
									</label>
								</div>
							</div>
							<DialogFooter>
								<DialogClose>
									<Button variant="outline">Cancel</Button>
								</DialogClose>
								<Button onclick={() => createMut.mutate()} disabled={!newName.trim() || createMut.isPending}>
									{createMut.isPending ? "Creating..." : "Create"}
								</Button>
							</DialogFooter>
						</DialogContent>
					</Dialog>
				</div>
			</div>

			<div class="flex flex-col gap-4 py-8 px-6 border-t">
				{#if networks.isLoading}
					<div class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground min-h-[25vh]">
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else if networks.data?.length === 0}
					<div class="flex flex-col items-center gap-3 min-h-[25vh] justify-center">
						<NetworkIcon class="size-8 self-center text-muted-foreground" />
						<span class="text-base text-muted-foreground text-center">No networks found</span>
					</div>
				{:else}
					<div class="rounded-md border overflow-x-auto">
						<table class="w-full caption-bottom text-sm">
							<thead class="[&_tr]:border-b">
								<tr class="border-t bg-muted/50 font-medium [&>tr]:last:border-b-0">
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Name</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Driver</th>
									<th class="h-12 px-4 text-left align-middle font-medium whitespace-nowrap text-foreground">Flags</th>
									<th class="h-12 px-4 text-right align-middle font-medium whitespace-nowrap text-foreground">Actions</th>
								</tr>
							</thead>
							<tbody class="[&_tr:last-child]:border-0">
								{#each networks.data ?? [] as network (network.id)}
									<tr class="border-b transition-colors hover:bg-muted/50">
										<td class="p-4 align-middle whitespace-nowrap font-medium">{network.name}</td>
										<td class="p-4 align-middle whitespace-nowrap">
											<Badge variant="outline">{network.driver}</Badge>
										</td>
										<td class="p-4 align-middle whitespace-nowrap">
											<div class="flex flex-row gap-1">
												{#if network.internal}
													<Badge variant="secondary">internal</Badge>
												{/if}
												{#if network.attachable}
													<Badge variant="secondary">attachable</Badge>
												{/if}
												{#if !network.internal && !network.attachable}
													<span class="text-muted-foreground">—</span>
												{/if}
											</div>
										</td>
										<td class="p-4 align-middle whitespace-nowrap text-right">
											<div class="flex justify-end gap-1">
												<Button variant="ghost" size="icon" class="h-8 w-8" onclick={() => openInspect(network)} aria-label="Inspect network" title="Inspect">
													<NetworkIcon class="size-4" />
												</Button>
												<Button
													variant="ghost"
													size="icon"
													class="h-8 w-8 text-muted-foreground hover:bg-red-500/10 hover:text-red-500"
													onclick={() => (deleting = network)}
													aria-label="Delete network"
													title="Delete"
												>
													<Trash2 class="size-4" />
												</Button>
											</div>
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{/if}
			</div>
		</div>
	</Card>
</div>

<Dialog open={deleting !== null} onOpenChange={(v) => { if (!v) deleting = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Network</DialogTitle>
			<DialogDescription>
				Services attached to "{deleting?.name}" will lose connectivity. Are you sure?
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<Button variant="outline" onclick={() => (deleting = null)}>Cancel</Button>
			<Button variant="destructive" onclick={() => deleting && deleteMut.mutate(deleting.id)} disabled={deleteMut.isPending}>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<Dialog open={inspecting !== null} onOpenChange={(v) => { if (!v) inspecting = null; }}>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Network config — {inspecting?.name}</DialogTitle>
			<DialogDescription>Raw Docker inspect output.</DialogDescription>
		</DialogHeader>
		<div class="rounded-lg border bg-muted/30 p-4 font-mono text-xs whitespace-pre-wrap max-h-[50vh] overflow-y-auto">
			{#if inspectLoading}
				<div class="flex items-center justify-center py-8">
					<Loader2 class="size-5 animate-spin text-muted-foreground" />
				</div>
			{:else if inspectData}
				{JSON.stringify(inspectData, null, 2)}
			{:else}
				<span class="text-muted-foreground">Failed to inspect network.</span>
			{/if}
		</div>
	</DialogContent>
</Dialog>
