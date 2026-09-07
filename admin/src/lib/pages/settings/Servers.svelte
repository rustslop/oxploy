<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import { Separator } from "$lib/components/ui/separator";
	import {
		Dialog, DialogClose, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import { Plus, MoreVertical, Trash2, Server, Zap, CheckCircle2, XCircle, X, Loader2, Pencil, Terminal, HardDriveDownload } from "lucide-svelte";
	import TerminalComponent from "$lib/components/Terminal.svelte";
	import { serverSettingsApi } from "$lib/api/client";
	import { serversApi, sshKeysApi, type Server as ServerType } from "$lib/api/client";

	let createOpen = $state(false);
	let editOpen = $state(false);
	let editingServer: ServerType | null = $state(null);
	let deleteOpen = $state(false);
	let deletingServer: ServerType | null = $state(null);
	let testingServer: string | null = $state(null);
	let testResult: { ok: boolean; docker_version: string | null } | null = $state(null);
	let formName = $state("");
	let formIp = $state("");
	let formPort = $state("22");
	let formUsername = $state("root");
	let formSshKeyId = $state("");
	let formDockerPath = $state("/var/run/docker.sock");

	const servers = useQuery(() => serversApi.list());
	const sshKeys = useQuery(() => sshKeysApi.list());

	const createMut = useMutation(
		(body: { name: string; ip_address: string; port: number; username: string; app_name: string; organization_id: string; ssh_key_id?: string | null; docker_path?: string | null }) =>
			serversApi.create(body),
		{
			onSuccess: () => {
				servers.refetch();
				createOpen = false;
				formName = "";
				formIp = "";
				formPort = "22";
				formUsername = "root";
				formSshKeyId = "";
				formDockerPath = "/var/run/docker.sock";
			},
		},
	);

	const deleteMut = useMutation(
		(id: string) => serversApi.delete(id),
		{
			onSuccess: () => {
				servers.refetch();
				deleteOpen = false;
				deletingServer = null;
			},
		},
	);

	// plan task 16 — per-server SSH terminal modal
	let terminalServer: ServerType | null = $state(null);

	// plan task 16 — storage-cleanup dialog (web-server settings actions)
	let cleanupOpen = $state(false);
	let cleanupLog = $state<string[]>([]);
	let cleanupRunning = $state(false);
	async function runCleanup(action: "images" | "volumes" | "builder" | "prune") {
		cleanupRunning = true;
		const label = { images: "Clean unused images", volumes: "Clean unused volumes", builder: "Clean docker builder", prune: "Docker system prune" }[action];
		cleanupLog = [...cleanupLog, `${label}...`];
		try {
			const fn = {
				images: serverSettingsApi.cleanUnusedImages,
				volumes: serverSettingsApi.cleanUnusedVolumes,
				builder: serverSettingsApi.cleanDockerBuilder,
				prune: serverSettingsApi.cleanDockerPrune,
			}[action];
			await fn();
			cleanupLog = [...cleanupLog, `${label}: done`];
		} catch (e) {
			cleanupLog = [...cleanupLog, `${label}: failed — ${e instanceof Error ? e.message : String(e)}`];
		} finally {
			cleanupRunning = false;
		}
	}

	async function testConnection(id: string) {
		testingServer = id;
		testResult = null;
		try {
			testResult = await serversApi.testConnection(id);
		} catch {
			testResult = { ok: false, docker_version: null };
		}
		testingServer = null;
	}

	const editMut = useMutation(
		(body: { id: string; name?: string; ip_address?: string; port?: number; username?: string; ssh_key_id?: string | null; docker_path?: string | null }) =>
			serversApi.update(body.id, body),
		{
			onSuccess: () => {
				servers.refetch();
				editOpen = false;
				editingServer = null;
			},
		},
	);

	function openEdit(srv: ServerType) {
		editingServer = srv;
		formName = srv.name;
		formIp = srv.ip_address;
		formPort = srv.port?.toString() || "22";
		formUsername = srv.username || "root";
		formSshKeyId = srv.ssh_key_id || "";
		formDockerPath = srv.docker_path || "/var/run/docker.sock";
		editOpen = true;
	}

	function handleEdit() {
		if (!editingServer) return;
		editMut.mutate({
			id: editingServer.id,
			name: formName.trim() || undefined,
			ip_address: formIp.trim() || undefined,
			port: parseInt(formPort) || undefined,
			username: formUsername.trim() || undefined,
			ssh_key_id: formSshKeyId || null,
			docker_path: formDockerPath || null,
		});
	}

	function handleCreate() {
		if (!formName.trim() || !formIp.trim()) return;
		createMut.mutate({
			name: formName.trim(),
			ip_address: formIp.trim(),
			port: parseInt(formPort) || 22,
			username: formUsername.trim() || "root",
			app_name: formName.trim().toLowerCase().replace(/\s+/g, "-"),
			organization_id: "default",
			ssh_key_id: formSshKeyId || null,
			docker_path: formDockerPath || null,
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
				<div class="flex items-center gap-2">
					<h1 class="text-2xl font-semibold tracking-tight">Servers</h1>
				</div>
				<div class="flex items-center gap-2">
					<Button variant="outline" onclick={() => { cleanupOpen = true; cleanupLog = []; }}>
						<HardDriveDownload class="size-4" />
						Storage Cleanup
					</Button>
					<Dialog open={createOpen} onOpenChange={(v) => createOpen = v}>
					<DialogTrigger>
						<Button>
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
							<div class="flex flex-col gap-2">
								<Label for="srv-ssh">SSH Key</Label>
								<select id="srv-ssh" bind:value={formSshKeyId} class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring">
									<option value="">Default (password)</option>
									{#if sshKeys.data}
										{#each sshKeys.data as key (key.id)}
											<option value={key.id}>{key.name}</option>
										{/each}
									{/if}
								</select>
								<p class="text-xs text-muted-foreground">Configure keys in <a href="/dashboard/settings/ssh-keys" class="text-primary hover:underline">SSH Keys settings</a></p>
							</div>
							<div class="flex flex-col gap-2">
								<Label for="srv-docker">Docker Socket Path</Label>
								<Input id="srv-docker" placeholder="/var/run/docker.sock" bind:value={formDockerPath} />
							</div>
						</div>
						<DialogFooter>
							<DialogClose>
								<Button variant="outline">Cancel</Button>
							</DialogClose>
							<Button onclick={handleCreate} disabled={!formName.trim() || !formIp.trim() || createMut.isPending}>
								{createMut.isPending ? "Adding..." : "Add Server"}
							</Button>
						</DialogFooter>
					</DialogContent>
				</Dialog>
				</div>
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
					{#each servers.data as srv (srv.id)}
						<div class="flex items-center gap-4 px-5 py-4 hover:bg-muted/40 transition-colors">
							<span class="size-2 rounded-full shrink-0 {statusColor[srv.server_status] ?? statusColor.inactive}"></span>
							<div class="flex flex-col min-w-0 flex-1">
								<span class="text-sm font-medium">{srv.name}</span>
								<span class="text-xs text-muted-foreground">{srv.username}@{srv.ip_address}:{srv.port}</span>
							</div>
							<span class="text-xs px-2 py-0.5 rounded-full bg-muted text-muted-foreground">{srv.server_type}</span>
							<DropdownMenu>
								<DropdownMenuTrigger>
									<Button variant="ghost" size="icon" class="size-8">
										<MoreVertical class="size-4" />
									</Button>
								</DropdownMenuTrigger>
								<DropdownMenuContent align="end">
									<DropdownMenuItem onclick={() => (terminalServer = srv)}>
										<Terminal class="size-4 mr-2" />
										SSH Terminal
									</DropdownMenuItem>
									<DropdownMenuItem onclick={() => testConnection(srv.id)} disabled={testingServer === srv.id}>
										{#if testingServer === srv.id}
											<Loader2 class="size-4 mr-2 animate-spin" />
										{:else}
											<Zap class="size-4 mr-2" />
										{/if}
										Test Connection
									</DropdownMenuItem>
									<DropdownMenuItem onclick={() => openEdit(srv)}>
										<Pencil class="size-4 mr-2" />
										Edit
									</DropdownMenuItem>
									<DropdownMenuSeparator />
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

{#if testResult}
	<div class="fixed bottom-4 right-4 z-50 flex items-center gap-2 px-4 py-3 rounded-lg shadow-lg border {testResult.ok ? 'bg-emerald-50 border-emerald-200 text-emerald-700 dark:bg-emerald-950 dark:border-emerald-800 dark:text-emerald-300' : 'bg-red-50 border-red-200 text-red-700 dark:bg-red-950 dark:border-red-800 dark:text-red-300'}">
		{#if testResult.ok}
			<CheckCircle2 class="size-4" />
			<span class="text-sm font-medium">Connected</span>
			{#if testResult.docker_version}
				<span class="text-xs opacity-70">Docker {testResult.docker_version}</span>
			{/if}
		{:else}
			<XCircle class="size-4" />
			<span class="text-sm font-medium">Connection failed</span>
		{/if}
		<Button variant="ghost" size="icon" class="size-6 ml-2" onclick={() => testResult = null}>
			<X class="size-3" />
		</Button>
	</div>
{/if}

<Dialog open={deleteOpen} onOpenChange={(v) => deleteOpen = v}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Delete Server</DialogTitle>
			<DialogDescription>
				Are you sure you want to remove "{deletingServer?.name}"? Applications running on this server will be affected.
			</DialogDescription>
		</DialogHeader>
		<DialogFooter>
			<DialogClose>
				<Button variant="outline">Cancel</Button>
			</DialogClose>
			<Button variant="destructive" onclick={() => deletingServer && deleteMut.mutate(deletingServer.id)} disabled={deleteMut.isPending}>
				{deleteMut.isPending ? "Deleting..." : "Delete"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- Edit Server Dialog -->
<Dialog open={editOpen} onOpenChange={(v) => { editOpen = v; if (!v) editingServer = null; }}>
	<DialogContent>
		<DialogHeader>
			<DialogTitle>Edit Server</DialogTitle>
			<DialogDescription>Update server connection settings.</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-4 py-4">
			<div class="flex flex-col gap-2">
				<Label for="edit-name">Name</Label>
				<Input id="edit-name" bind:value={formName} />
			</div>
			<div class="grid grid-cols-3 gap-3">
				<div class="col-span-2 flex flex-col gap-2">
					<Label for="edit-ip">IP Address</Label>
					<Input id="edit-ip" bind:value={formIp} />
				</div>
				<div class="flex flex-col gap-2">
					<Label for="edit-port">Port</Label>
					<Input id="edit-port" bind:value={formPort} />
				</div>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="edit-user">Username</Label>
				<Input id="edit-user" bind:value={formUsername} />
			</div>
			<div class="flex flex-col gap-2">
				<Label for="edit-ssh">SSH Key</Label>
				<select id="edit-ssh" bind:value={formSshKeyId} class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring">
					<option value="">Default (password)</option>
					{#if sshKeys.data}
						{#each sshKeys.data as key (key.id)}
							<option value={key.id}>{key.name}</option>
						{/each}
					{/if}
				</select>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="edit-docker">Docker Socket Path</Label>
				<Input id="edit-docker" bind:value={formDockerPath} />
			</div>
		</div>
		<DialogFooter>
			<Button variant="outline" onclick={() => { editOpen = false; editingServer = null; }}>Cancel</Button>
			<Button onclick={handleEdit} disabled={!formName.trim() || !formIp.trim() || editMut.isPending}>
				{editMut.isPending ? "Saving..." : "Save Changes"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>

<!-- SSH Terminal Modal (plan task 16) -->
{#if terminalServer}
	<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/50" onclick={() => (terminalServer = null)}>
		<div class="bg-background rounded-xl shadow-lg border w-[90vw] max-w-4xl h-[80vh] flex flex-col" onclick={(e) => e.stopPropagation()}>
			<div class="flex items-center justify-between p-4 border-b">
				<h3 class="text-sm font-semibold">SSH Terminal: {terminalServer.name} ({terminalServer.ip_address})</h3>
				<button class="inline-flex items-center justify-center rounded-md size-6 hover:bg-muted" onclick={() => (terminalServer = null)} aria-label="Close terminal">x</button>
			</div>
			<div class="flex-1 overflow-hidden p-2">
				<TerminalComponent wsUrl={`${typeof window !== 'undefined' && window.location.protocol === 'https:' ? 'wss:' : 'ws:'}//${window.location.host}/ws/terminal?server_id=${terminalServer.id}`} />
			</div>
		</div>
	</div>
{/if}

<!-- Storage Cleanup Dialog (plan task 16) -->
<Dialog open={cleanupOpen} onOpenChange={(v) => (cleanupOpen = v)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Storage Cleanup</DialogTitle>
			<DialogDescription>
				Free disk space on the Oxploy server. These actions run against the local Docker daemon.
			</DialogDescription>
		</DialogHeader>
		<div class="flex flex-col gap-2 py-2">
			<Button variant="outline" size="sm" onclick={() => runCleanup("images")} disabled={cleanupRunning}>Clean unused images</Button>
			<Button variant="outline" size="sm" onclick={() => runCleanup("volumes")} disabled={cleanupRunning}>Clean unused volumes</Button>
			<Button variant="outline" size="sm" onclick={() => runCleanup("builder")} disabled={cleanupRunning}>Clean docker builder cache</Button>
			<Button variant="outline" size="sm" onclick={() => runCleanup("prune")} disabled={cleanupRunning}>Docker system prune</Button>
			{#if cleanupLog.length}
				<pre class="text-xs font-mono whitespace-pre-wrap rounded-lg border bg-muted/30 p-3 max-h-40 overflow-y-auto">{cleanupLog.join("\n")}</pre>
			{/if}
		</div>
	</DialogContent>
</Dialog>