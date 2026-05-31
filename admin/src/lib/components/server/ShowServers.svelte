<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/show-servers.tsx
  //!
  //! Server list page showing all servers as cards with IP, user, SSH key,
  //! creation date, and action buttons (Setup, Terminal, Edit, Delete).
  //!
  //! Visual parity: matches Dokploy's ShowServers exactly:
  //!   - Card container with max-w-5xl mx-auto, rounded-xl bg-background shadow-md
  //!   - CardHeader with ServerIcon + "Servers" title
  //!   - Loading state: Loader2 + "Loading..."
  //!   - Empty state: "Start adding servers..." with Create Server button
  //!   - Server cards: grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3
  //!   - Each card: hover:shadow-lg, ServerIcon + name, badges, IP/Port/User/SSH info
  //!   - Action buttons row at bottom of each card
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import {
		Clock,
		Key,
		KeyIcon,
		Loader2,
		Network,
		ServerIcon,
		Terminal,
		Trash2,
	} from "lucide-svelte";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch, apiFetchList } from "$lib/api/client";
	import HandleServer from "./HandleServer.svelte";
	import ServerSetup from "./ServerSetup.svelte";

	// ── Types ────────────────────────────────────────────────────────────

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
		server_status: "active" | "inactive";
		total_sum: number;
		created_at: string;
	}

	export interface ShowServersProps {
		/** Additional CSS class */
		class?: string;
	}

	let { class: className }: ShowServersProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────
	const serversQuery = useQuery<Server[]>(
		() => apiFetchList("/servers"),
	);

	const sshKeysQuery = useQuery<SshKey[]>(
		() => apiFetchList("/ssh-keys"),
	);

	// ── Derived ──────────────────────────────────────────────────────────
	let servers = $derived((serversQuery.data as Server[] | null) ?? []);
	let sshKeys = $derived((sshKeysQuery.data as SshKey[] | null) ?? []);
	let isPending = $derived(serversQuery.isLoading);

	// ── Mutations ────────────────────────────────────────────────────────
	const deleteMutation = useMutation<{ server_id: string }, void>(
		(vars) => apiFetch(`/servers/${vars.server_id}`, {
			method: "DELETE",
		}),
		{
			onSuccess: () => {
				toast.success("Server deleted successfully");
				serversQuery.refetch();
			},
			onError: (err) => {
				toast.error(err || "Failed to delete server");
			},
		},
	);

	// ── Handlers ─────────────────────────────────────────────────────────
	async function handleDelete(server: Server) {
		await deleteMutation.mutate({ server_id: server.id });
	}

	function formatDate(dateStr: string): string {
		try {
			return new Date(dateStr).toLocaleDateString("en-US", {
				year: "numeric",
				month: "short",
				day: "numeric",
				hour: "2-digit",
				minute: "2-digit",
			});
		} catch {
			return dateStr;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowServers layout exactly.
  Same Card with max-w-5xl mx-auto, same header with ServerIcon,
  same loading/empty/server card grid layout, same action buttons.
-->
<div class="w-full">
	<Card class="h-full p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<CardHeader>
				<CardTitle class="text-xl flex flex-row gap-2">
					<ServerIcon class="size-6 text-muted-foreground self-center" />
					Servers
				</CardTitle>
				<CardDescription>
					Add servers to deploy your applications remotely.
				</CardDescription>
			</CardHeader>
			<CardContent class="space-y-2 py-8 border-t">
				{#if isPending}
					<div class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground min-h-[25vh]">
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else}
					{#if sshKeys.length === 0 && servers.length === 0}
						<div class="flex flex-col items-center gap-3 min-h-[25vh] justify-center">
							<KeyIcon class="size-8" />
							<span class="text-base text-muted-foreground">
								No SSH Keys found. Add a SSH Key to start adding servers.
							</span>
						</div>
					{:else if servers.length === 0}
						<div class="flex flex-col items-center gap-3 min-h-[25vh] justify-center">
							<ServerIcon class="size-8 self-center text-muted-foreground" />
							<span class="text-base text-muted-foreground">
								Start adding servers to deploy your applications remotely.
							</span>
							<HandleServer />
						</div>
					{:else}
						<div class="flex flex-col gap-4 min-h-[25vh]">
							<div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
								{#each servers as server (server.id)}
									{@const canDelete = server.total_sum === 0}
									{@const isActive = server.server_status === "active"}
									{@const isBuildServer = server.server_type === "build"}
									<Card class="relative hover:shadow-lg transition-shadow flex flex-col bg-transparent">
										<CardHeader class="pb-3">
											<div class="flex items-start justify-between">
												<div class="flex items-center gap-2">
													<ServerIcon class="size-5 text-muted-foreground" />
													<CardTitle class="text-lg">
														{server.name}
													</CardTitle>
												</div>
											</div>
											<TooltipProvider>
												<div class="flex gap-2 mt-2 flex-wrap">
													<Badge variant={isBuildServer ? "secondary" : "default"}>
														{server.server_type}
													</Badge>
													{#if !isActive}
														<Badge variant="destructive">
															{server.server_status}
														</Badge>
													{/if}
												</div>
											</TooltipProvider>
										</CardHeader>
										<CardContent class="space-y-3 flex-1 flex flex-col">
											<div class="flex items-center gap-2 text-sm">
												<Network class="size-4 text-muted-foreground" />
												<span class="text-muted-foreground">IP:</span>
												<Badge variant="outline">{server.ip_address}</Badge>
												<span class="text-muted-foreground">Port:</span>
												<span class="font-medium">{server.port}</span>
											</div>
											<div class="flex items-center gap-2 text-sm">
												<Terminal class="size-4 text-muted-foreground" />
												<span class="text-muted-foreground">User:</span>
												<span class="font-medium">{server.username}</span>
											</div>
											<div class="flex items-center gap-2 text-sm">
												<Key class="size-4 text-muted-foreground" />
												<span class="text-muted-foreground">SSH Key:</span>
												<span class="font-medium">{server.ssh_key_id ? "Yes" : "No"}</span>
											</div>
											<div class="flex items-center gap-2 text-sm pt-2 border-t">
												<Clock class="size-4 text-muted-foreground" />
												<span class="text-xs text-muted-foreground">
													Created {formatDate(server.created_at)}
												</span>
											</div>

											<!-- Compact Actions -->
											{#if isActive}
												<div class="flex items-center gap-2 pt-3 border-t mt-auto flex-wrap">
													<div class="flex items-center gap-2 w-full">
														<TooltipProvider>
															<Tooltip>
																<TooltipTrigger>
																	<ServerSetup serverId={server.id} />
																</TooltipTrigger>
																<TooltipContent class="max-w-xs" side="bottom">
																	<div class="space-y-1">
																		<p class="font-semibold">Setup Server</p>
																		<p class="text-xs text-muted-foreground">
																			Configure and initialize your server with Docker,
																			Traefik, and other essential services
																		</p>
																	</div>
																</TooltipContent>
															</Tooltip>

															{#if server.ssh_key_id}
																<Tooltip>
																	<TooltipTrigger>
																		<Button variant="outline" size="icon" class="h-9 w-9">
																			<Terminal class="h-4 w-4" />
																		</Button>
																	</TooltipTrigger>
																	<TooltipContent>
																		<p>Terminal</p>
																	</TooltipContent>
																</Tooltip>
															{/if}

															<Tooltip>
																<TooltipTrigger>
																	<HandleServer serverId={server.id} asButton={true} />
																</TooltipTrigger>
																<TooltipContent>
																	<p>Edit Server</p>
																</TooltipContent>
															</Tooltip>

															<div class="flex-1"></div>

															<Tooltip>
																<TooltipTrigger>
																	<ConfirmDialog
																		title={canDelete ? "Delete Server" : "Server has active services"}
																		description={canDelete
																			? "This will delete the server and all associated data"
																			: "You cannot delete this server because it has active services."}
																		onconfirm={() => handleDelete(server)}
																		variant="destructive"
																	>
																		<Button
																			variant="ghost"
																			size="icon"
																			class="h-9 w-9 {canDelete
																				? 'text-destructive hover:text-destructive hover:bg-destructive/10'
																				: 'text-muted-foreground hover:bg-muted'}"
																			disabled={!canDelete}
																		>
																			<Trash2 class="h-4 w-4" />
																		</Button>
																	</ConfirmDialog>
																</TooltipTrigger>
																<TooltipContent>
																	<p>
																		{canDelete
																			? "Delete Server"
																			: "Cannot delete - has active services"}
																	</p>
																</TooltipContent>
															</Tooltip>
														</TooltipProvider>
													</div>
												</div>
											{/if}
										</CardContent>
									</Card>
								{/each}
							</div>

							<div class="flex flex-row gap-2 flex-wrap w-full justify-end mt-4">
								{#if servers.length > 0}
									<HandleServer />
								{/if}
							</div>
						</div>
					{/if}
				{/if}
			</CardContent>
		</div>
	</Card>
</div>
