<script lang="ts">
	import { createQuery, createMutation as useMutation, useQueryClient } from "@tanstack/svelte-query";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Separator } from "$lib/components/ui/separator";
	import {
		Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import { Plus, MoreVertical, Trash2, Server } from "lucide-svelte";
	import { serversApi, type Server as ServerType } from "$lib/api/client";

	let createOpen = $state(false);
	let deleteOpen = $state(false);
	let deletingServer: ServerType | null = $state(null);
	let formName = $state("");
	let formIp = $state("");
	let formPort = $state("22");
	let formUsername = $state("root");
	const queryClient = useQueryClient();

	const servers = createQuery(() => ({
		queryKey: ["servers"],
		queryFn: () => serversApi.list(),
	}));

	const createMut = useMutation(() => ({
		mutationFn: (body: { name: string; ipAddress: string; port: number; username: string; appName: string; organizationId: string }) =>
			serversApi.create(body),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["servers"] });
			createOpen = false;
			formName = "";
			formIp = "";
			formPort = "22";
			formUsername = "root";
		},
	}));

	const deleteMut = useMutation(() => ({
		mutationFn: (id: string) => serversApi.delete(id),
		onSuccess: () => {
			queryClient.invalidateQueries({ queryKey: ["servers"] });
			deleteOpen = false;
			deletingServer = null;
		},
	}));

	function handleCreate() {
		if (!formName.trim() || !formIp.trim()) return;
		createMut.mutate({
			name: formName.trim(),
			ipAddress: formIp.trim(),
			port: parseInt(formPort) || 22,
			username: formUsername.trim() || "root",
			appName: formName.trim().toLowerCase().replace(/\s+/g, "-"),
			organizationId: "default",
		});
	}

	const statusColor: Record<string, string> = {
		active: "bg-emerald-500",
		inactive: "bg-muted-foreground/40",
		offline: "bg-red-500",
	};
</script>

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6 h-full">
			<div class="flex items-center justify-between">
				<h1 class="text-2xl font-semibold tracking-tight">Servers</h1>
				<Dialog bind:open={createOpen}>
					<DialogTrigger asChild let:builder>
						<Button {...builder}>
							<Plus class="size-4" />
							Add Server
						</Button>
					</DialogTrigger>
					<DialogContent>
						<DialogHeader>
							<DialogTitle>Add Server</DialogTitle>
							<DialogDescription>Connect a remote server via SSH.</DialogDescription>
						</DialogHeader>
						<div class="flex flex-col gap-4 py-4">
							<div class="flex flex-col gap-2">
								<Label for="srv-name">Name</Label>
								<Input id="srv-name" placeholder="prod-server" bind:value={formName} />
							</div>
							<div class="grid grid-cols-3 gap-3">
								<div class="col-span-2 flex flex-col gap-2">
									<Label for="srv-ip">IP Address</Label>
									<Input id="srv-ip" placeholder="10.0.0.1" bind:value={formIp} />
								</div>
								<div class="flex flex-col gap-2">
									<Label for="srv-port">Port</Label>
									<Input id="srv-port" placeholder="22" bind:value={formPort} />
								</div>
							</div>
							<div class="flex flex-col gap-2">
								<Label for="srv-user">Username</Label>
								<Input id="srv-user" placeholder="root" bind:value={formUsername} />
							</div>
						</div>
						<DialogFooter>
							<DialogClose asChild let:builder>
								<Button variant="outline" {...builder}>Cancel</Button>
							</DialogClose>
							<Button onclick={handleCreate} disabled={!formName.trim() || !formIp.trim() || createMut.isPending}>
								{createMut.isPending ? "Adding..." : "Add Server"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
			</div>

			{#if servers.isLoading}
				<div class="animate-pulse flex flex-col gap-3">
					{#each Array(3) as _}
						<div class="h-16 bg-muted rounded-lg"></div>
					{/each}
				</div>
			{:else if !servers.data?.length}
				<div class="flex flex-col items-center justify-center gap-4 py-20 text-center">
					<Server class="size-10 text-muted-foreground/40" />
					<div>
						<p class="text-sm font-medium">No servers configured</p>
						<p class="text-xs text-muted-foreground mt-1">Add a server to deploy applications remotely.</p>
					</div>
				</div>
			{:else}
				<div class="flex flex-col divide-y rounded-xl border">
					{#each servers.data as srv (srv.serverId)}
						<div class="flex items-center gap-4 px-5 py-4 hover:bg-muted/40 transition-colors">
							<span class="size-2 rounded-full shrink-0 {statusColor[srv.serverStatus] ?? statusColor.inactive}"></span>
							<div class="flex flex-col min-w-0 flex-1">
								<span class="text-sm font-medium">{srv.name}</span>
								<span class="text-xs text-muted-foreground">{srv.username}@{srv.ipAddress}:{srv.port}</span>
							</div>
							<span class="text-xs px-2 py-0.5 rounded-full bg-muted text-muted-foreground">{srv.serverType}</span>
							<DropdownMenu>
								<DropdownMenuTrigger asChild let:builder>
									<Button variant="ghost" size="icon" class="size-8" {...builder}>
										<MoreVertical class="size-4" />
									</Button>
								</DropdownMenuTrigger>
								<DropdownMenuContent align="end">
									<DropdownMenuItem class="text-red-600 focus:text-red-600" onclick={() => { deletingServer = srv; deleteOpen = true; }}>
										<Trash2 class="size-4 mr-2" />
										Delete
									</DropdownMenuItem>
								</DropdownMenuContent>
							</DropdownMenu>
						</div>
					{/each}
				</div>
			{/if}
		</div>
	</Card>
</div>

<Dialog bind:open={deleteOpen}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Server</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deletingServer?.name}"? Applications running on this server will be affected.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose asChild let:builder>
				<Button variant="outline" {...builder}>Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={() => deletingServer && deleteMut.mutate(deletingServer.serverId)} disabled={deleteMut.isPending}>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
