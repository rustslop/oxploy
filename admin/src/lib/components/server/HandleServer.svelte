<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/handle-servers.tsx
  //!
  //! Create or edit server dialog with form fields for name, description,
  //! IP address, port, username, SSH key, and server type.
  //!
  //! Visual parity: matches Dokploy's HandleServers exactly:
  //!   - Dialog with Create/Edit Server title
  //!   - Provider recommendations list with links
  //!   - AlertBlock for server limit warnings
  //!   - Form fields: name, description, server type select, SSH key select,
  //!     IP address + port (grid-cols-2), username
  //!   - DialogFooter with Create/Update button
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import { Pencil, PlusIcon } from "lucide-svelte";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { Label } from "$lib/components/ui/label";
	import { Textarea } from "$lib/components/ui/textarea";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch, apiFetchList } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface HandleServerProps {
		/** Server ID for editing; undefined for creating */
		serverId?: string;
		/** Whether to render as a small icon button instead of trigger button */
		asButton?: boolean;
	}

	interface SshKey {
		id: string;
		name: string;
	}

	interface Server {
		id: string;
		name: string;
		description?: string;
		ip_address: string;
		port: number;
		username: string;
		ssh_key_id?: string;
		server_type: "deploy" | "build";
	}

	let { serverId, asButton = false }: HandleServerProps = $props();

	// ── State ────────────────────────────────────────────────────────────
	let open = $state(false);
	let name = $state("");
	let description = $state("");
	let ipAddress = $state("");
	let port = $state("22");
	let username = $state("root");
	let sshKeyId = $state("");
	let serverType = $state<"deploy" | "build">("deploy");

	// ── Queries ──────────────────────────────────────────────────────────
	const sshKeysQuery = useQuery<SshKey[]>(
		() => apiFetchList("/ssh-keys"),
	);

	const serverQuery = useQuery<Server>(
		() => apiFetch(`/servers/${serverId}`),
	);

	// ── Derived ──────────────────────────────────────────────────────────
	let sshKeys = $derived(
		(sshKeysQuery.data as SshKey[] | null) ?? [],
	);

	// ── Effects ──────────────────────────────────────────────────────────
	$effect(() => {
		if (serverQuery.data) {
			const s = serverQuery.data as Server;
			name = s.name || "";
			description = s.description || "";
			ipAddress = s.ip_address || "";
			port = String(s.port || 22);
			username = s.username || "root";
			sshKeyId = s.ssh_key_id || "";
			serverType = s.server_type || "deploy";
		}
	});

	// ── Mutations ────────────────────────────────────────────────────────
	const createMutation = useMutation<{
		name: string;
		description: string;
		ip_address: string;
		port: number;
		username: string;
		ssh_key_id: string;
		server_type: string;
	}, { id: string }>(
		(vars) => apiFetch("/servers", {
			method: "POST",
			body: JSON.stringify(vars),
		}),
		{
			onSuccess: () => {
				toast.success("Server Created");
				open = false;
			},
			onError: (err) => {
				toast.error(err || "Error creating a server");
			},
		},
	);

	const updateMutation = useMutation<{
		name: string;
		description: string;
		ip_address: string;
		port: number;
		username: string;
		ssh_key_id: string;
		server_type: string;
		server_id: string;
	}, void>(
		(vars) => apiFetch(`/servers/${serverId}`, {
			method: "PATCH",
			body: JSON.stringify(vars),
		}),
		{
			onSuccess: () => {
				toast.success("Server Updated");
				open = false;
			},
			onError: (err) => {
				toast.error(err || "Error updating a server");
			},
		},
	);

	// ── Derived mutation state ───────────────────────────────────────────
	let isPending = $derived(createMutation.isPending || updateMutation.isPending);
	let mutationError = $derived(createMutation.error || updateMutation.error);

	// ── Handlers ─────────────────────────────────────────────────────────
	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		const payload = {
			name,
			description: description || "",
			ip_address: ipAddress.trim(),
			port: parseInt(port, 10) || 22,
			username: username || "root",
			ssh_key_id: sshKeyId || "",
			server_type: serverType,
		};

		if (serverId) {
			await updateMutation.mutate({ ...payload, server_id: serverId });
		} else {
			await createMutation.mutate(payload);
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's HandleServers dialog exactly.
  Same Dialog with sm:max-w-3xl, same provider recommendation list,
  same form field layout with name, description, server type select, SSH key select,
  IP+port grid-cols-2, username, and Create/Update button.
-->
<Dialog bind:open>
	{#if serverId}
		{#if asButton}
			<DialogTrigger>
				<Button variant="outline" size="icon" class="h-9 w-9">
					<Pencil class="h-4 w-4" />
				</Button>
			</DialogTrigger>
		{/if}
	{:else}
		<DialogTrigger>
			<Button class="cursor-pointer space-x-3">
				<PlusIcon class="h-4 w-4" />
				Create Server
			</Button>
		</DialogTrigger>
	{/if}
	<DialogContent class="sm:max-w-3xl">
		<DialogHeader>
			<DialogTitle>{serverId ? "Edit" : "Create"} Server</DialogTitle>
			<DialogDescription>
				{serverId ? "Edit" : "Create"} a server to deploy your applications remotely.
			</DialogDescription>
		</DialogHeader>
		<div>
			<p class="text-primary text-sm font-medium">
				You may need to purchase or rent a Virtual Private Server (VPS) to proceed.
				We recommend using one of these heavily tested providers:
			</p>
			<ul class="list-inside list-disc pl-4 text-sm text-muted-foreground mt-4">
				<li>
					<a href="https://www.digitalocean.com" target="_blank" rel="noreferrer" class="text-link underline">
						DigitalOcean
					</a>
				</li>
				<li>
					<a href="https://hetzner.cloud" target="_blank" rel="noreferrer" class="text-link underline">
						Hetzner
					</a>
				</li>
				<li>
					<a href="https://www.vultr.com" target="_blank" rel="noreferrer" class="text-link underline">
						Vultr
					</a>
				</li>
				<li>
					<a href="https://www.linode.com" target="_blank" rel="noreferrer" class="text-link underline">
						Linode
					</a>
				</li>
				<li>
					<a href="https://www.hostinger.com" target="_blank" rel="noreferrer" class="text-link underline">
						Hostinger
					</a>
				</li>
			</ul>
			<AlertBlock class="mt-4 px-4">
				You are free to use whatever provider, but we recommend to use one of the above to avoid issues.
			</AlertBlock>
		</div>
		{#if mutationError}
			<AlertBlock type="error">{mutationError}</AlertBlock>
		{/if}
		<form
			id="hook-form-add-server"
			onsubmit={handleSubmit}
			class="grid w-full gap-4"
		>
			<div class="flex flex-col gap-4">
				<div class="flex flex-col gap-2">
					<Label for="server-name">Name</Label>
					<Input id="server-name" placeholder="Hostinger Server" bind:value={name} required />
				</div>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="server-description">Description</Label>
				<Textarea
					id="server-description"
					placeholder="This server is for databases..."
					class="resize-none"
					bind:value={description}
				/>
			</div>
			<div class="flex flex-col gap-2">
				<Label>Server Type</Label>
				<select
					class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
					bind:value={serverType}
				>
					<option value="deploy">Deploy Server</option>
					<option value="build">Build Server</option>
				</select>
				{#if serverType === "deploy"}
					<AlertBlock type="info" class="mt-2">
						Deploy servers are used to run your applications, databases, and services.
						They handle the deployment and execution of your projects.
					</AlertBlock>
				{:else if serverType === "build"}
					<AlertBlock type="info" class="mt-2">
						Build servers are dedicated to building your applications. They handle
						the compilation and build process, offloading this work from your
						deployment servers. Build servers won't appear in deployment options.
					</AlertBlock>
				{/if}
			</div>
			<div class="flex flex-col gap-2">
				<Label>Select a SSH Key</Label>
				<select
					class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
					bind:value={sshKeyId}
				>
					<option value="" disabled selected>Select a SSH Key</option>
					{#each sshKeys as key (key.id)}
						<option value={key.id}>{key.name}</option>
					{/each}
				</select>
			</div>
			<div class="grid grid-cols-2 gap-4">
				<div class="flex flex-col gap-2">
					<Label for="server-ip">IP Address</Label>
					<Input id="server-ip" placeholder="192.168.1.100" bind:value={ipAddress} required />
				</div>
				<div class="flex flex-col gap-2">
					<Label for="server-port">Port</Label>
					<Input id="server-port" placeholder="22" bind:value={port} />
				</div>
			</div>
			<div class="flex flex-col gap-2">
				<Label for="server-username">Username</Label>
				<Input id="server-username" placeholder="root" bind:value={username} />
				<p class="text-sm text-muted-foreground">
					Use "root" or a non-root user with passwordless sudo access.
				</p>
			</div>
		</form>
		<DialogFooter>
			<Button
				form="hook-form-add-server"
				type="submit"
				disabled={isPending}
			>
				{#if isPending}
					Saving...
				{/if}
				{serverId ? "Update" : "Create"}
			</Button>
		</DialogFooter>
	</DialogContent>
</Dialog>
