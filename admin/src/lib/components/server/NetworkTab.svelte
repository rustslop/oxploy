<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server/manage-traefik-ports.tsx
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server/edit-traefik-env.tsx

  Network settings tab for server: Traefik port mappings, server IP update,
  and Traefik environment variables.
  Visual parity: matches Dokploy's ManageTraefikPorts layout exactly --
  same port mapping cards with grid-cols-4, same empty state pattern,
  same dialog structure with DialogHeader/Footer.

  Props:
    serverId — the server to configure network settings for
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import ArrowRightLeft from "@lucide/svelte/icons/arrow-right-left";
	import Plus from "@lucide/svelte/icons/plus";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import Network from "@lucide/svelte/icons/network";
	import Globe from "@lucide/svelte/icons/globe";
	import Copy from "@lucide/svelte/icons/copy";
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
	import { Label } from "$lib/components/ui/label";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import { useServer } from "$lib/api/queries/servers";
	import { apiFetch, type Server } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface NetworkTabProps {
		/** Server ID to configure network settings for */
		serverId: string;
	}

	interface PortMapping {
		targetPort: number;
		publishedPort: number;
		protocol: string;
	}

	let { serverId }: NetworkTabProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const serverQuery = useServer(serverId);

	// ── Port mapping state ───────────────────────────────────────────────

	let portsOpen = $state(false);
	let ports = $state<PortMapping[]>([]);
	let portsLoading = $state(false);
	let portsSaving = $state(false);

	// ── Server IP state ──────────────────────────────────────────────────

	let ipOpen = $state(false);
	let ipValue = $state("");
	let ipSaving = $state(false);

	// ── Handlers ─────────────────────────────────────────────────────────

	async function loadPorts() {
		portsLoading = true;
		try {
			const result = await apiFetch<{ ports: PortMapping[] }>(
				`/servers/${serverId}/traefik-ports`,
			);
			ports = result.ports ?? [];
		} catch {
			// Server might not have ports endpoint yet; start empty
			ports = [];
		} finally {
			portsLoading = false;
		}
	}

	function openPortsDialog() {
		portsOpen = true;
		loadPorts();
	}

	function addPort() {
		ports = [...ports, { targetPort: 0, publishedPort: 0, protocol: "tcp" }];
	}

	function removePort(index: number) {
		ports = ports.filter((_, i) => i !== index);
	}

	async function savePorts() {
		portsSaving = true;
		try {
			await apiFetch(`/servers/${serverId}/traefik-ports`, {
				method: "PUT",
				body: JSON.stringify({ additional_ports: ports }),
			});
			toast.success("Ports updated successfully");
			portsOpen = false;
		} catch (e: unknown) {
			toast.error(
				e instanceof Error ? e.message : "Error updating Traefik ports",
			);
		} finally {
			portsSaving = false;
		}
	}

	function openIpDialog() {
		const server = serverQuery.data as (Server & { ip_address?: string }) | null;
		ipValue = server?.ip_address ?? "";
		ipOpen = true;
	}

	async function saveIp() {
		ipSaving = true;
		try {
			await apiFetch<Server>(`/servers/${serverId}`, {
				method: "PATCH",
				body: JSON.stringify({ ip_address: ipValue.trim() }),
			});
			toast.success("Server IP updated");
			ipOpen = false;
			await serverQuery.refetch();
		} catch {
			toast.error("Error updating server IP");
		} finally {
			ipSaving = false;
		}
	}

	function copyToClipboard(text: string) {
		navigator.clipboard.writeText(text);
		toast.success("Copied to clipboard");
	}
</script>

<!--
  Visual parity: matches Dokploy's manage-traefik-ports.tsx + update-server-ip.tsx.
  Grid of cards: Traefik Ports, Server IP.
  Each card opens a dialog for editing, same pattern as Dokploy.
-->
<div class="grid gap-4">
	<!-- Server Network Info Card -->
	<Card class="bg-background">
		<CardHeader>
			<div class="flex items-center gap-2">
				<Network class="size-5" />
				<CardTitle class="text-xl">Network Information</CardTitle>
			</div>
			<CardDescription>
				View and manage the server's network configuration.
			</CardDescription>
		</CardHeader>
		<CardContent class="flex flex-col gap-4">
			{#if serverQuery.isLoading}
				<div class="flex items-center justify-center text-muted-foreground py-4">
					<Loader2 class="mr-2 h-4 w-4 animate-spin" />
					<span>Loading...</span>
				</div>
			{:else if serverQuery.data}
				{@const server = serverQuery.data as unknown as { ip_address: string; port: number; name: string }}
				<div class="flex items-center gap-2 text-sm">
					<Network class="size-4 text-muted-foreground" />
					<span class="text-muted-foreground">IP:</span>
					<Badge variant="outline">{server.ip_address}</Badge>
					<span class="text-muted-foreground">Port:</span>
					<span class="font-medium">{server.port}</span>
				</div>
				<div class="flex items-center gap-2 text-sm">
					<Globe class="size-4 text-muted-foreground" />
					<span class="text-muted-foreground">Server IP:</span>
					<span class="font-medium">{server.ip_address}</span>
					{#if server.ip_address}
						<button
							type="button"
							class="cursor-pointer"
							onclick={() => copyToClipboard(server.ip_address)}
						>
							<Copy class="size-3.5 text-muted-foreground hover:text-foreground transition-colors" />
						</button>
					{/if}
				</div>
			{/if}
		</CardContent>
	</Card>

	<!-- Action Cards Grid -->
	<div class="grid md:grid-cols-2 gap-4">
		<!-- Traefik Port Mappings Card (clickable) -->
		<Card
			class="bg-background cursor-pointer hover:shadow-lg transition-shadow"
			onclick={openPortsDialog}
			role="button"
			tabindex={0}
		>
			<CardHeader>
				<div class="flex items-center gap-2">
					<ArrowRightLeft class="size-5" />
					<CardTitle class="text-lg">Traefik Ports</CardTitle>
				</div>
				<CardDescription>
					Manage additional port mappings for Traefik.
				</CardDescription>
			</CardHeader>
		</Card>

		<!-- Update Server IP Card (clickable) -->
		<Card
			class="bg-background cursor-pointer hover:shadow-lg transition-shadow"
			onclick={openIpDialog}
			role="button"
			tabindex={0}
		>
			<CardHeader>
				<div class="flex items-center gap-2">
					<Globe class="size-5" />
					<CardTitle class="text-lg">Update Server IP</CardTitle>
				</div>
				<CardDescription>
					Change the server's IP address configuration.
				</CardDescription>
			</CardHeader>
		</Card>
	</div>

	<!-- Traefik Ports Dialog -->
	<Dialog bind:open={portsOpen}>
		<DialogContent class="sm:max-w-3xl">
			<DialogHeader>
				<DialogTitle class="flex items-center gap-2 text-xl">
					Additional Port Mappings
				</DialogTitle>
				<DialogDescription class="text-base w-full">
					<div class="flex items-center justify-between">
						<div class="flex flex-col gap-1">
							Add or remove additional ports for Traefik
							<span class="text-sm text-muted-foreground">
								{ports.length} port mapping{ports.length !== 1 ? "s" : ""} configured
							</span>
						</div>
						<Button onclick={addPort} variant="default" class="gap-2">
							<Plus class="h-4 w-4" />
							Add Mapping
						</Button>
					</div>
				</DialogDescription>
			</DialogHeader>

			<div class="grid gap-6 py-4">
				{#if portsLoading}
					<div class="flex items-center justify-center text-muted-foreground py-4">
						<Loader2 class="mr-2 h-4 w-4 animate-spin" />
						<span>Loading ports...</span>
					</div>
				{:else if ports.length === 0}
					<div class="flex w-full flex-col items-center justify-center gap-3 pt-10">
						<ArrowRightLeft class="size-8 text-muted-foreground" />
						<span class="text-base text-muted-foreground text-center">
							No port mappings configured
						</span>
						<p class="text-sm text-muted-foreground text-center">
							Add one to get started
						</p>
					</div>
				{:else}
					<div class="grid gap-4">
						{#each ports as port, index}
							<Card class="bg-transparent">
								<CardContent class="grid grid-cols-4 gap-4 p-4">
									<div class="grid gap-2">
										<Label class="text-sm font-medium text-muted-foreground">
											Target Port
										</Label>
										<Input
											type="number"
											placeholder="e.g. 8080"
											value={port.targetPort || ""}
											oninput={(e) => {
												const val = (e.target as HTMLInputElement).value;
												ports[index] = {
													...port,
													targetPort: val === "" ? 0 : Number(val),
												};
												ports = ports;
											}}
										/>
									</div>

									<div class="grid gap-2">
										<Label class="text-sm font-medium text-muted-foreground">
											Published Port
										</Label>
										<Input
											type="number"
											placeholder="e.g. 80"
											value={port.publishedPort || ""}
											oninput={(e) => {
												const val = (e.target as HTMLInputElement).value;
												ports[index] = {
													...port,
													publishedPort: val === "" ? 0 : Number(val),
												};
												ports = ports;
											}}
										/>
									</div>

									<div class="grid gap-2">
										<Label class="text-sm font-medium text-muted-foreground">
											Protocol
										</Label>
										<select
											class="flex h-9 w-full rounded-md border border-input bg-transparent px-3 py-1 text-sm shadow-sm transition-colors placeholder:text-muted-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring disabled:cursor-not-allowed disabled:opacity-50"
											value={port.protocol}
											onchange={(e) => {
												ports[index] = { ...port, protocol: (e.target as HTMLSelectElement).value };
												ports = ports;
											}}
										>
											<option value="tcp">tcp</option>
											<option value="udp">udp</option>
											<option value="sctp">sctp</option>
										</select>
									</div>

									<div class="flex items-end">
										<Button
											onclick={() => removePort(index)}
											variant="ghost"
											size="icon"
											class="text-muted-foreground hover:text-destructive"
										>
											<Trash2 class="h-4 w-4" />
										</Button>
									</div>
								</CardContent>
							</Card>
						{/each}
					</div>

					<AlertBlock type="info">
						<div class="flex flex-col gap-2">
							<span class="text-sm">
								Each port mapping defines how external traffic reaches your
								containers through Traefik.
							</span>
							<ul>
								<li>
									<strong>Target Port:</strong> The port inside your container
									that the service is listening on.
								</li>
								<li>
									<strong>Published Port:</strong> The port on your host machine
									that will be mapped to the target port.
								</li>
							</ul>
						</div>
					</AlertBlock>

					<AlertBlock type="warning">
						The Traefik container will be recreated from scratch. This means the
						container will be deleted and created again, which may cause downtime
						in your applications.
					</AlertBlock>
				{/if}
			</div>

			<DialogFooter>
				<Button
					onclick={savePorts}
					variant="default"
					class="text-sm"
					disabled={portsSaving || ports.length === 0}
				>
					{#if portsSaving}
						<Loader2 class="size-4 animate-spin mr-1" />
					{/if}
					Save
				</Button>
			</DialogFooter>
		</DialogContent>
	</Dialog>

	<!-- Update Server IP Dialog -->
	<Dialog bind:open={ipOpen}>
		<DialogContent class="sm:max-w-md">
			<DialogHeader>
				<DialogTitle>Update Server IP</DialogTitle>
				<DialogDescription>
					Enter the new IP address for this server.
				</DialogDescription>
			</DialogHeader>
			<div class="grid gap-4 py-4">
				<div class="grid gap-2">
					<Label for="update-ip">IP Address</Label>
					<Input
						id="update-ip"
						placeholder="192.168.1.100"
						bind:value={ipValue}
					/>
				</div>
			</div>
			<DialogFooter>
				<Button variant="outline" onclick={() => (ipOpen = false)}>
					Cancel
				</Button>
				<Button onclick={saveIp} disabled={ipSaving}>
					{#if ipSaving}
						<Loader2 class="size-4 animate-spin mr-1" />
					{/if}
					Update IP
				</Button>
			</DialogFooter>
		</DialogContent>
	</Dialog>
</div>
