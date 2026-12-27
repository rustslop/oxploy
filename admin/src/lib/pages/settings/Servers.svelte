<script lang="ts">
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { HardDriveDownload, Plus } from "lucide-svelte";
	import { serverSettingsApi, serversApi, sshKeysApi, type Server, type SshKey } from "$lib/api/client";
	import TerminalComponent from "$lib/components/Terminal.svelte";
	import ResourceForm, { type Field } from "$lib/components/shared/ResourceForm.svelte";
	import ResourceTable, { type Column } from "$lib/components/shared/ResourceTable.svelte";
	import TypedConfirm from "$lib/components/shared/TypedConfirm.svelte";
	import { Button } from "$lib/components/ui/button";
	import { Card } from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import { Label } from "$lib/components/ui/label";
	import CloudProviders from "./CloudProviders.svelte";
	import ServerDetail from "./ServerDetail.svelte";

	const LOCAL = "local";
	const servers = useQuery(() => serversApi.list());
	const sshKeys = useQuery(() => sshKeysApi.list());
	const organizationId = "default";

	const columns: Column<Server>[] = [
		{ label: "Name", value: (row) => row.name },
		{ label: "Address", value: (row) => `${row.username}@${row.ip_address}:${row.port}`, class: "font-mono text-xs" },
		{ label: "Role", value: (row) => row.server_type },
		{ label: "Made at", value: (row) => (row.cloud ? `${row.cloud.provider}, ${row.cloud.provision_status}` : null) },
	];

	// The server whose validation, security and updates are shown; none until one is picked. The panel's own
	// host is reached under `local`, whether or not the list names it.
	let pickedId = $state("");
	const picked = $derived.by(() => {
		if (!pickedId) return null;
		return (
			servers.data?.find((server) => server.id === pickedId) ??
			(pickedId === LOCAL ? { id: LOCAL, name: "the panel's own server", cloud: null } : null)
		);
	});

	// ── Add a server by its address, and edit one ───────────────────────

	type ServerValues = { name: string; ip_address: string; port: number | null; username: string; ssh_key_id: string };
	const emptyServer: ServerValues = { name: "", ip_address: "", port: 22, username: "root", ssh_key_id: "" };
	const keyOptions = $derived((sshKeys.data ?? []).map((key) => ({ value: key.id, label: key.name })));
	const fields = $derived<Field<ServerValues>[]>([
		{ kind: "text", name: "name", label: "Name", required: true, placeholder: "prod-server" },
		{ kind: "text", name: "ip_address", label: "IP address", required: true, placeholder: "10.0.0.1" },
		{ kind: "number", name: "port", label: "Port", required: true, min: 1, max: 65535 },
		{ kind: "text", name: "username", label: "Username", required: true },
		{ kind: "select", name: "ssh_key_id", label: "SSH key", placeholder: "Default (password)", options: keyOptions },
	]);

	let newKeyName = $state("");
	let newKey = $state<SshKey | null>(null);
	const keyMut = useMutation(
		(target: { name: string; select: (id: string) => void }) => sshKeysApi.generate({ name: target.name }),
		{
			onSuccess: (key, target) => {
				newKey = key;
				newKeyName = "";
				target.select(key.id);
				void sshKeys.refetch();
			},
		},
	);
	function resetNewKey() {
		newKeyName = "";
		newKey = null;
		keyMut.reset();
	}

	let createOpen = $state(false);
	let createValues = $state<ServerValues>({ ...emptyServer });
	// The request takes the name, the address, the port, the user, the organization and the key alone.
	const createMut = useMutation(
		(values: ServerValues) =>
			serversApi.create({
				name: values.name.trim(),
				ip_address: values.ip_address.trim(),
				port: values.port ?? 22,
				username: values.username.trim(),
				organization_id: organizationId,
				ssh_key_id: values.ssh_key_id || null,
			}),
		{
			onSuccess: () => {
				createOpen = false;
				createValues = { ...emptyServer };
				void servers.refetch();
			},
		},
	);

	let editing = $state<Server | null>(null);
	let editValues = $state<ServerValues>({ ...emptyServer });
	// The key the server has is not sent by the list, so the field left alone keeps it.
	const editFields = $derived<Field<ServerValues>[]>(
		fields.map((field) =>
			field.name === "ssh_key_id"
				? { ...field, placeholder: "Keep the key the server has" }
				: field,
		),
	);
	const editMut = useMutation(
		(target: { id: string; values: ServerValues }) =>
			serversApi.update(target.id, {
				name: target.values.name.trim(),
				ip_address: target.values.ip_address.trim(),
				port: target.values.port ?? undefined,
				username: target.values.username.trim(),
				...(target.values.ssh_key_id ? { ssh_key_id: target.values.ssh_key_id } : {}),
			}),
		{
			onSuccess: () => {
				editing = null;
				void servers.refetch();
			},
		},
	);
	function openEdit(server: Server) {
		editValues = {
			name: server.name,
			ip_address: server.ip_address,
			port: server.port,
			username: server.username || "root",
			ssh_key_id: "",
		};
		editMut.reset();
		resetNewKey();
		editing = server;
	}

	// ── Delete ──────────────────────────────────────────────────────────

	let deleting = $state<Server | null>(null);
	// A server a cloud provider made is deleted there only where this is ticked (CLD-007).
	let deleteThere = $state(false);
	let deletedNote = $state<string | null>(null);
	const deleteMut = useMutation(
		(target: { server: Server; atProvider: boolean }) =>
			serversApi.delete(
				target.server.id,
				target.server.cloud ? { delete_cloud_server: target.atProvider } : undefined,
			),
		{
			onSuccess: (answer, target) => {
				deletedNote = target.server.cloud
					? [
							answer.cloud_server_deleted
								? `${target.server.name} was deleted at ${target.server.cloud.provider}.`
								: `${target.server.name} was removed here and stays at ${target.server.cloud.provider}, where it is billed until it is deleted there.`,
							answer.cloud_server_note,
						]
							.filter(Boolean)
							.join(" ")
					: null;
				if (pickedId === target.server.id) pickedId = "";
				deleting = null;
				deleteThere = false;
				void servers.refetch();
			},
		},
	);

	// ── The terminal of a server ────────────────────────────────────────

	let terminalServer: Server | null = $state(null);

	// ── Storage cleanup: the actions of the panel host ──────────────────

	let cleanupOpen = $state(false);
	let cleanupLog = $state<string[]>([]);
	let cleanupRunning = $state(false);
	let confirming = $state<"volumes" | "prune" | null>(null);
	function confirmedCleanup() {
		const action = confirming;
		confirming = null;
		if (action) void runCleanup(action);
	}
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
</script>

{#snippet keyMaker(select: (id: string) => void)}
	<div class="flex flex-col gap-2">
		{#if !sshKeys.isLoading && keyOptions.length === 0}
			<p class="text-xs text-muted-foreground">No SSH key yet. Generate one here, or add your own on the SSH Keys page.</p>
		{/if}
		<div class="flex items-center gap-2">
			<Input aria-label="Name of the new SSH key" placeholder="Name of a new SSH key" bind:value={newKeyName} />
			<Button
				variant="outline"
				size="sm"
				disabled={!newKeyName.trim() || keyMut.isPending}
				onclick={() => keyMut.mutate({ name: newKeyName.trim(), select })}
			>
				{keyMut.isPending ? "Generating…" : "New key"}
			</Button>
		</div>
		{#if keyMut.error}<p role="alert" class="text-sm text-destructive">{keyMut.error}</p>{/if}
		{#if newKey}
			<p role="status" class="text-xs text-muted-foreground">
				{newKey.name} is selected. Add this public key to the server's authorized_keys:
				<code class="block font-mono break-all select-all">{newKey.public_key}</code>
			</p>
		{/if}
	</div>
{/snippet}

<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl min-h-[85vh]">
		<div class="rounded-xl bg-background shadow-md p-6 flex flex-col gap-6">
			<div class="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
				<div>
					<h1 class="text-2xl font-semibold tracking-tight">Servers</h1>
					<p class="text-sm text-muted-foreground">
						The servers Oxploy deploys to, each with its validation, its security tools and its updates.
					</p>
				</div>
				<div class="flex items-center gap-2">
					<Button variant="outline" onclick={() => { cleanupOpen = true; cleanupLog = []; }}>
						<HardDriveDownload class="size-4" />
						Storage Cleanup
					</Button>
					<Button onclick={() => { createMut.reset(); resetNewKey(); createOpen = true; }}>
						<Plus class="size-4" />
						Add Server
					</Button>
				</div>
			</div>

			<ResourceTable
				{columns}
				rows={servers.data}
				loading={servers.isLoading}
				error={servers.error}
				emptyText="No server yet. Add one by its address, or create one at a cloud provider below."
				onRetry={() => servers.refetch()}
			>
				{#snippet actions(server)}
					<Button variant="ghost" size="sm" onclick={() => (pickedId = server.id)} aria-label="Manage {server.name}">
						Manage
					</Button>
					<Button variant="ghost" size="sm" onclick={() => (terminalServer = server)} aria-label="Open a terminal on {server.name}">
						Terminal
					</Button>
					<Button variant="ghost" size="sm" onclick={() => openEdit(server)} aria-label="Edit {server.name}">Edit</Button>
					<Button
						variant="ghost"
						size="sm"
						class="text-destructive hover:text-destructive"
						onclick={() => { deleteMut.reset(); deleteThere = false; deleting = server; }}
						aria-label="Delete {server.name}"
					>
						Delete
					</Button>
				{/snippet}
			</ResourceTable>
			{#if deletedNote}
				<p role="status" class="text-sm text-muted-foreground">{deletedNote}</p>
			{/if}

			<div class="flex flex-col gap-2 sm:w-72">
				<Label for="server-detail-server">Validation, security and updates of</Label>
				<select
					id="server-detail-server"
					class="dark:bg-input/30 border-input focus-visible:border-ring focus-visible:ring-ring/50 h-8 w-full min-w-0 rounded-lg border bg-transparent px-2.5 py-1 text-base outline-none md:text-sm"
					bind:value={pickedId}
				>
					<option value="">Choose a server</option>
					<option value={LOCAL}>This host (the panel's own server)</option>
					{#each servers.data ?? [] as server (server.id)}
						<option value={server.id}>{server.name}</option>
					{/each}
				</select>
			</div>
			{#key pickedId}
				{#if picked}
					<ServerDetail
						serverId={picked.id}
						name={picked.name}
						local={picked.id === LOCAL}
						cloud={picked.cloud !== null && picked.cloud !== undefined}
					/>
				{/if}
			{/key}

			<h2 class="pt-4 text-lg font-semibold tracking-tight">Cloud providers</h2>
			<CloudProviders
				oncreated={(serverId) => {
					pickedId = serverId;
					void servers.refetch();
				}}
			/>
		</div>
	</Card>
</div>

<Dialog open={createOpen} onOpenChange={(open) => (createOpen = open)}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Add Server</DialogTitle>
			<DialogDescription>Connect a remote server over SSH.</DialogDescription>
		</DialogHeader>
		{@render keyMaker((id) => (createValues = { ...createValues, ssh_key_id: id }))}
		<ResourceForm
			fields={fields}
			bind:values={createValues}
			submitLabel="Add Server"
			pending={createMut.isPending}
			error={createMut.error}
			fieldErrors={createMut.fields}
			onsubmit={() => createMut.mutate(createValues)}
			oncancel={() => (createOpen = false)}
		/>
	</DialogContent>
</Dialog>

<Dialog open={editing !== null} onOpenChange={(open) => { if (!open) editing = null; }}>
	<DialogContent class="sm:max-w-md">
		<DialogHeader>
			<DialogTitle>Edit {editing?.name}</DialogTitle>
			<DialogDescription>The address and the user Oxploy reaches the server with.</DialogDescription>
		</DialogHeader>
		{@render keyMaker((id) => (editValues = { ...editValues, ssh_key_id: id }))}
		{#if editing}
			{@const server = editing}
			<ResourceForm
				fields={editFields}
				bind:values={editValues}
				submitLabel="Save"
				pending={editMut.isPending}
				error={editMut.error}
				fieldErrors={editMut.fields}
				onsubmit={() => editMut.mutate({ id: server.id, values: editValues })}
				oncancel={() => (editing = null)}
			/>
		{/if}
	</DialogContent>
</Dialog>

<TypedConfirm
	open={deleting !== null}
	title={deleting ? `Delete ${deleting.name}?` : ""}
	description={deleting?.cloud
		? `${deleting.cloud.provider} made this server. Say whether it is deleted there too.`
		: "The server is removed from Oxploy. What runs on it is not stopped, and nothing can be deployed to it from here."}
	expected={deleting?.name ?? ""}
	confirmLabel="Delete"
	pending={deleteMut.isPending}
	error={deleteMut.error}
	onconfirm={() => {
		if (deleting) deleteMut.mutate({ server: deleting, atProvider: deleteThere });
	}}
	onopenchange={(open) => {
		if (!open) {
			deleting = null;
			deleteThere = false;
		}
	}}
>
	{#snippet children()}
		{#if deleting?.cloud}
			<Label class="font-normal" for="delete-at-provider">
				<input id="delete-at-provider" type="checkbox" class="accent-primary" bind:checked={deleteThere} />
				Also delete it at {deleting.cloud.provider}
			</Label>
			<p class="text-xs text-muted-foreground">
				Left unticked, the server stays there, and is billed there, until it is deleted by hand.
			</p>
		{/if}
	{/snippet}
</TypedConfirm>

<TypedConfirm
	open={confirming !== null}
	title={confirming === "volumes" ? "Delete unused volumes?" : "Run a Docker system prune?"}
	description={confirming === "volumes"
		? "Every volume no container uses is deleted with its data."
		: "Unused images, stopped containers, the build cache and every volume no container uses are deleted with their data."}
	expected={confirming ?? ""}
	confirmLabel="Delete"
	onconfirm={confirmedCleanup}
	onopenchange={(open) => {
		if (!open) confirming = null;
	}}
/>

{#if terminalServer}
	<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/50" onclick={() => (terminalServer = null)}>
		<div class="bg-background rounded-xl shadow-lg border w-[90vw] max-w-4xl h-[80vh] flex flex-col" onclick={(e) => e.stopPropagation()}>
			<div class="flex items-center justify-between p-4 border-b">
				<h3 class="text-sm font-semibold">SSH Terminal: {terminalServer.name} ({terminalServer.ip_address})</h3>
				<Button variant="ghost" size="icon-xs" onclick={() => (terminalServer = null)} aria-label="Close terminal">x</Button>
			</div>
			<div class="flex-1 overflow-hidden p-2">
				<TerminalComponent wsUrl={`${typeof window !== 'undefined' && window.location.protocol === 'https:' ? 'wss:' : 'ws:'}//${window.location.host}/ws/terminal?server_id=${terminalServer.id}`} />
			</div>
		</div>
	</div>
{/if}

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
			<Button variant="outline" size="sm" onclick={() => (confirming = "volumes")} disabled={cleanupRunning}>Clean unused volumes</Button>
			<Button variant="outline" size="sm" onclick={() => runCleanup("builder")} disabled={cleanupRunning}>Clean docker builder cache</Button>
			<Button variant="outline" size="sm" onclick={() => (confirming = "prune")} disabled={cleanupRunning}>Docker system prune</Button>
			{#if cleanupLog.length}
				<pre class="text-xs font-mono whitespace-pre-wrap rounded-lg border bg-muted/30 p-3 max-h-40 overflow-y-auto">{cleanupLog.join("\n")}</pre>
			{/if}
		</div>
	</DialogContent>
</Dialog>
