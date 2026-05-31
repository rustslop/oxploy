<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/handle-servers.tsx
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/validate-server.tsx

  General settings tab for server configuration: name, description, IP, port,
  username, SSH key, server type, and a validation section.
  Visual parity: matches Dokploy's HandleServers dialog form layout exactly --
  same grid layout, same form field structure, same validation StatusRow pattern.

  Props:
    serverId — the server to configure
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import Pencil from "@lucide/svelte/icons/pencil";
	import RefreshCcw from "@lucide/svelte/icons/refresh-ccw";
	import PcCase from "@lucide/svelte/icons/pc-case";
	import CheckCircle from "@lucide/svelte/icons/circle-check";
	import XCircle from "@lucide/svelte/icons/circle-x";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Input } from "$lib/components/ui/input";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Label } from "$lib/components/ui/label";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { useServer } from "$lib/api/queries/servers";
	import { apiFetch, type Server } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface GeneralTabProps {
		/** Server ID to configure */
		serverId: string;
	}

	interface ValidationResult {
		docker: { enabled: boolean; version: string | null };
		rclone: { enabled: boolean; version: string | null };
		nixpacks: { enabled: boolean; version: string | null };
		swarm_initialized: boolean;
		network_created: boolean;
		main_directory_created: boolean;
		privilege_mode: string;
	}

	interface ValidationStatus {
		label: string;
		isEnabled: boolean | null;
		description: string | null;
	}

	let { serverId }: GeneralTabProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const serverQuery = useServer(serverId);

	// ── Edit dialog state ────────────────────────────────────────────────

	let editOpen = $state(false);

	let formName = $state("");
	let formDescription = $state("");
	let formIpAddress = $state("");
	let formPort = $state(22);
	let formUsername = $state("root");
	let formServerType = $state<"deploy" | "build">("deploy");
	let formSshKeyId = $state("");
	let isSubmitting = $state(false);

	// ── Validation state ─────────────────────────────────────────────────

	let isRefreshing = $state(false);
	let validationResult = $state<ValidationResult | null>(null);
	let validationError = $state<string | null>(null);
	let validationLoading = $state(false);

	// ── Sync form from server data ───────────────────────────────────────

	$effect(() => {
		const raw = serverQuery.data as unknown as Record<string, unknown> | null;
		if (raw) {
			formName = (raw.name as string) ?? "";
			formDescription = "";
			formIpAddress = (raw.ip_address as string) ?? "";
			formPort = (raw.port as number) ?? 22;
			formUsername = (raw.username as string) ?? "root";
			formServerType = ((raw.server_type as string) ?? "deploy") as "deploy" | "build";
			formSshKeyId = (raw.ssh_key_id as string) ?? "";
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit() {
		isSubmitting = true;
		try {
			await apiFetch<Server>(`/servers/${serverId}`, {
				method: "PATCH",
				body: JSON.stringify({
					name: formName,
					description: formDescription,
					ip_address: formIpAddress.trim(),
					port: formPort,
					username: formUsername || "root",
					ssh_key_id: formSshKeyId || null,
				}),
			});
			toast.success("Server Updated");
			editOpen = false;
			await serverQuery.refetch();
		} catch {
			toast.error("Error updating server");
		} finally {
			isSubmitting = false;
		}
	}

	async function runValidation() {
		isRefreshing = true;
		validationLoading = true;
		validationError = null;
		try {
			validationResult = await apiFetch<ValidationResult>(
				`/servers/${serverId}/validate`,
			);
		} catch (e: unknown) {
			validationError = e instanceof Error ? e.message : String(e);
		} finally {
			isRefreshing = false;
			validationLoading = false;
		}
	}

	// ── Derived validation statuses ──────────────────────────────────────

	let statuses = $derived<ValidationStatus[]>(
		validationResult
			? [
					{
						label: "Docker Installed",
						isEnabled: validationResult.docker?.enabled ?? false,
						description: validationResult.docker?.enabled
							? `Installed: ${validationResult.docker.version}`
							: "Not installed",
					},
					{
						label: "Nixpacks Installed",
						isEnabled: validationResult.nixpacks?.enabled ?? false,
						description: validationResult.nixpacks?.enabled
							? `Installed: ${validationResult.nixpacks.version}`
							: "Not installed",
					},
					{
						label: "Docker Swarm Initialized",
						isEnabled: validationResult.swarm_initialized,
						description: validationResult.swarm_initialized ? "Initialized" : "Not Initialized",
					},
					{
						label: "Oxploy Network Created",
						isEnabled: validationResult.network_created,
						description: validationResult.network_created ? "Created" : "Not Created",
					},
					{
						label: "Main Directory Created",
						isEnabled: validationResult.main_directory_created,
						description: validationResult.main_directory_created ? "Created" : "Not Created",
					},
					{
						label: "Privilege Mode",
						isEnabled:
							validationResult.privilege_mode === "root" || validationResult.privilege_mode === "sudo",
						description:
							validationResult.privilege_mode === "root"
								? "Running as root"
								: validationResult.privilege_mode === "sudo"
									? "Running with sudo"
									: "No sudo access",
					},
				]
			: [],
	);
</script>

<!--
  Visual parity: matches Dokploy's setup-server.tsx + validate-server.tsx.
  Two cards side by side: Edit Server (form dialog) + Setup Validation.
  Same CardHeader with icon + title pattern, same grid gap-4 layout.
-->
<div class="grid gap-4">
	<!-- Edit Server Card -->
	<Card class="bg-background">
		<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
			<div class="flex flex-col gap-1">
				<CardTitle class="text-xl">Server Information</CardTitle>
				<CardDescription>
					Edit the server connection details and configuration.
				</CardDescription>
			</div>
			<Button variant="outline" size="icon" class="h-9 w-9" onclick={() => (editOpen = true)}>
				<Pencil class="h-4 w-4" />
			</Button>
		</CardHeader>
		<CardContent class="flex flex-col gap-4">
			{#if serverQuery.isLoading}
				<div class="flex items-center justify-center text-muted-foreground py-4">
					<Loader2 class="mr-2 h-4 w-4 animate-spin" />
					<span>Loading server information</span>
				</div>
			{:else if serverQuery.data}
				{@const server = serverQuery.data as unknown as Record<string, unknown>}
				<div class="grid gap-2.5">
					<div class="flex items-center gap-2 text-sm">
						<span class="text-muted-foreground">Name:</span>
						<span class="font-medium">{server.name}</span>
					</div>
					<div class="flex items-center gap-2 text-sm">
						<span class="text-muted-foreground">IP Address:</span>
						<span class="font-medium">{server.ip_address}</span>
					</div>
					<div class="flex items-center gap-2 text-sm">
						<span class="text-muted-foreground">Port:</span>
						<span class="font-medium">{server.port}</span>
					</div>
					<div class="flex items-center gap-2 text-sm">
						<span class="text-muted-foreground">Username:</span>
						<span class="font-medium">{server.username}</span>
					</div>
					<div class="flex items-center gap-2 text-sm">
						<span class="text-muted-foreground">Type:</span>
						<span class="font-medium capitalize">{server.server_type}</span>
					</div>
				</div>
			{:else if serverQuery.error}
				<AlertBlock type="error">{serverQuery.error}</AlertBlock>
			{/if}
		</CardContent>
	</Card>

	<!-- Edit Server Dialog (separate from Card) -->
	<Dialog bind:open={editOpen}>
		<DialogContent class="sm:max-w-3xl">
			<DialogHeader>
				<DialogTitle>Edit Server</DialogTitle>
				<DialogDescription>
					Edit a server to deploy your applications remotely.
				</DialogDescription>
			</DialogHeader>
			<form
				class="grid w-full gap-4"
				onsubmit={(e) => {
					e.preventDefault();
					handleSubmit();
				}}
			>
				<div class="flex flex-col gap-4">
					<div class="grid gap-2">
						<Label for="server-name">Name</Label>
						<Input
							id="server-name"
							placeholder="My Server"
							bind:value={formName}
						/>
					</div>
				</div>

				<div class="grid gap-2">
					<Label for="server-description">Description</Label>
					<Textarea
						id="server-description"
						placeholder="This server is for databases..."
						class="resize-none"
						bind:value={formDescription}
					/>
				</div>

				<div class="grid gap-2">
					<Label for="server-type">Server Type</Label>
					<select
						id="server-type"
						class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
						bind:value={formServerType}
					>
						<option value="deploy">Deploy Server</option>
						<option value="build">Build Server</option>
					</select>
					{#if formServerType === "deploy"}
						<AlertBlock type="info" class="mt-2">
							Deploy servers are used to run your applications, databases,
							and services. They handle the deployment and execution of your
							projects.
						</AlertBlock>
					{:else if formServerType === "build"}
						<AlertBlock type="info" class="mt-2">
							Build servers are dedicated to building your applications. They
							handle the compilation and build process, offloading this work
							from your deployment servers.
						</AlertBlock>
					{/if}
				</div>

				<div class="grid grid-cols-2 gap-4">
					<div class="grid gap-2">
						<Label for="server-ip">IP Address</Label>
						<Input
							id="server-ip"
							placeholder="192.168.1.100"
							bind:value={formIpAddress}
						/>
					</div>
					<div class="grid gap-2">
						<Label for="server-port">Port</Label>
						<Input
							id="server-port"
							placeholder="22"
							type="number"
							value={formPort}
							oninput={(e) => {
								const val = (e.target as HTMLInputElement).value;
								if (val === "") {
									formPort = 0;
								} else {
									const num = parseInt(val, 10);
									if (!isNaN(num)) formPort = num;
								}
							}}
						/>
					</div>
				</div>

				<div class="grid gap-2">
					<Label for="server-username">Username</Label>
					<Input
						id="server-username"
						placeholder="root"
						bind:value={formUsername}
					/>
					<p class="text-sm text-muted-foreground">
						Use "root" or a non-root user with passwordless sudo access.
					</p>
				</div>
			</form>
			<DialogFooter>
				<Button
					onclick={handleSubmit}
					disabled={isSubmitting}
				>
					{#if isSubmitting}
						<Loader2 class="size-4 animate-spin mr-1" />
					{/if}
					Update
				</Button>
			</DialogFooter>
		</DialogContent>
	</Dialog>

	<!-- Setup Validation Card -->
	<Card class="bg-background">
		<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
			<div class="flex flex-col gap-1">
				<div class="flex items-center gap-2">
					<PcCase class="size-5" />
					<CardTitle class="text-xl">Setup Validation</CardTitle>
				</div>
				<CardDescription>
					Check if your server is ready for deployment
				</CardDescription>
			</div>
			<Button onclick={runValidation} disabled={isRefreshing}>
				<RefreshCcw class="size-4" />
				Refresh
			</Button>
		</CardHeader>

		{#if validationError}
			<CardContent>
				<AlertBlock type="error" class="w-full">
					{validationError}
				</AlertBlock>
			</CardContent>
		{/if}

		<CardContent class="flex flex-col gap-4">
			{#if validationLoading}
				<div class="flex items-center justify-center text-muted-foreground py-4">
					<Loader2 class="mr-2 h-4 w-4 animate-spin" />
					<span>Checking Server configuration</span>
				</div>
			{:else if statuses.length > 0}
				<div class="grid w-full gap-4">
					<div class="border rounded-lg p-4">
						<h3 class="text-lg font-semibold mb-1">Status</h3>
						<p class="text-sm text-muted-foreground mb-4">
							Shows the server configuration status
						</p>
						<div class="grid gap-2.5">
							{#each statuses as status}
								<div class="flex items-center gap-2 text-sm">
									{#if status.isEnabled}
										<CheckCircle class="size-4 text-emerald-500" />
									{:else}
										<XCircle class="size-4 text-destructive" />
									{/if}
									<span class="font-medium">{status.label}</span>
									{#if status.description}
										<span class="text-muted-foreground ml-auto text-xs">
											{status.description}
										</span>
									{/if}
								</div>
							{/each}
						</div>
					</div>
				</div>
			{:else}
				<div class="flex flex-col items-center gap-3 py-8 justify-center">
					<PcCase class="size-8 text-muted-foreground" />
					<span class="text-base text-muted-foreground text-center">
						Click "Refresh" to validate server setup.
					</span>
				</div>
			{/if}
		</CardContent>
	</Card>
</div>
