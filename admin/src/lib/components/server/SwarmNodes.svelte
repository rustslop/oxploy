<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/cluster/nodes/show-nodes.tsx
  //!          + dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx
  //!
  //! SwarmNodes is the main swarm node management panel with:
  //!   - Overview header with "Docker Swarm Overview" title and description
  //!   - Summary stat cards: Total Nodes, Active Nodes, Manager Nodes
  //!   - Node cards grid showing individual NodeCard for each node
  //!   - Table view for detailed node listing with hostname, status, role,
  //!     availability, engine version, created date, and actions
  //!   - Empty state when no registries configured
  //!   - Delete node action with confirmation dialog
  //!
  //! Visual parity: matches Dokploy's ShowNodes + SwarmMonitorCard exactly:
  //!   - Card h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto
  //!   - CardHeader with Boxes icon + "Cluster" title
  //!   - Summary cards: grid gap-6 lg:grid-cols-3
  //!   - Node cards: grid grid-cols-1 xl:grid-cols-2 2xl:grid-cols-3 gap-4
  //!   - Table with columns: Hostname, Status, Role, Availability,
  //!     Engine Version, Created, Actions
  //!   - Add Node button when registries exist
  //!   - Lock icon empty state when no registries
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import {
		Activity,
		Boxes,
		HelpCircle,
		Loader2,
		LockIcon,
		Monitor,
		MoreHorizontal,
		Server,
		Settings,
		Trash2,
		WorkflowIcon,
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
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Table,
		TableBody,
		TableCaption,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { Tabs, TabsContent, TabsList, TabsTrigger } from "$lib/components/ui/tabs";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import {
		swarmApi,
		registryApi,
		type SwarmNodeDetail,
		type Registry,
	} from "$lib/api/client";
	import NodeCard from "./NodeCard.svelte";
	import NodeDetail from "./NodeDetail.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface SwarmNodesProps {
		/** Optional server ID for remote server queries */
		serverId?: string;
	}

	let { serverId }: SwarmNodesProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let activeTab = $state<string>("overview");

	// ── Queries ──────────────────────────────────────────────────────────

	const nodesQuery = useQuery<SwarmNodeDetail[]>(
		() => swarmApi.listDetailedNodes(serverId),
	);

	const registriesQuery = useQuery<Registry[]>(
		() => registryApi.list(),
	);

	let nodes = $derived((nodesQuery.data as SwarmNodeDetail[] | null) ?? []);
	let registries = $derived((registriesQuery.data as Registry[] | null) ?? []);
	let isPending = $derived(nodesQuery.isLoading);
	let haveAtLeastOneRegistry = $derived(registries.length > 0);

	// ── Derived stats ────────────────────────────────────────────────────

	let totalNodes = $derived(nodes.length);
	let activeNodes = $derived(nodes.filter((n) => n.Status === "Ready"));
	let activeNodesCount = $derived(activeNodes.length);
	let managerNodes = $derived(
		nodes.filter(
			(n) => n.ManagerStatus === "Leader" || n.ManagerStatus === "Reachable",
		),
	);
	let managerNodesCount = $derived(managerNodes.length);

	// ── Mutations ────────────────────────────────────────────────────────

	const deleteNodeMutation = useMutation<{ nodeId: string; serverId?: string }, void>(
		(vars) => swarmApi.removeNode(vars.nodeId, vars.serverId),
		{
			onSuccess: () => {
				toast.success("Node deleted successfully");
				nodesQuery.refetch();
			},
			onError: (err) => {
				toast.error(err || "Error deleting node");
			},
		},
	);

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleDeleteNode(nodeId: string) {
		deleteNodeMutation.mutate({ nodeId, serverId });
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
  Visual parity: matches Dokploy's ShowNodes + SwarmMonitorCard exactly.
  Card h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto,
  rounded-xl bg-background shadow-md inner wrapper.
  Overview tab: summary cards grid + node cards grid.
  Table tab: nodes table with actions.
-->
<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<CardHeader class="flex flex-row gap-2 justify-between w-full items-center flex-wrap">
				<div class="flex flex-col gap-2">
					<CardTitle class="text-xl flex flex-row gap-2">
						<Boxes class="size-6 text-muted-foreground self-center" />
						Cluster
					</CardTitle>
					<CardDescription>Add nodes to your cluster</CardDescription>
				</div>
				{#if haveAtLeastOneRegistry}
					<div class="flex flex-row gap-2">
						<Button class="w-full cursor-pointer space-x-3">
							<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="h-4 w-4"><path d="M5 12h14" /><path d="M12 5v14" /></svg>
							Add Node
						</Button>
					</div>
				{/if}
			</CardHeader>
			<CardContent class="space-y-2 py-8 border-t min-h-[35vh]">
				{#if isPending}
					<div class="flex items-center justify-center w-full h-[40vh]">
						<Loader2 class="size-8 animate-spin text-muted-foreground" />
					</div>
				{:else if haveAtLeastOneRegistry}
					<Tabs bind:value={activeTab}>
						<TabsList>
							<TabsTrigger value="overview">Overview</TabsTrigger>
							<TabsTrigger value="table">Table</TabsTrigger>
						</TabsList>

						<!-- Overview Tab: Summary cards + Node cards grid -->
						<TabsContent value="overview" class="pt-4">
							<div class="flex flex-col gap-4">
								<!-- Summary stat cards -->
								<div class="grid gap-6 lg:grid-cols-3">
									<!-- Total Nodes -->
									<Card class="bg-background">
										<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
											<CardTitle class="text-sm font-medium">Total Nodes</CardTitle>
											<div class="p-2 bg-emerald-600/20 text-emerald-600 rounded-md">
												<Server class="h-4 w-4 text-muted-foreground dark:text-emerald-600" />
											</div>
										</CardHeader>
										<CardContent>
											<div class="text-2xl font-bold">{totalNodes}</div>
										</CardContent>
									</Card>

									<!-- Active Nodes -->
									<Card class="bg-background">
										<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
											<div class="flex items-center gap-2">
												<CardTitle class="text-sm font-medium">Active Nodes</CardTitle>
												<Badge variant="default">Online</Badge>
											</div>
											<div class="p-2 bg-emerald-600/20 text-emerald-600 rounded-md">
												<Activity class="h-4 w-4 text-muted-foreground dark:text-emerald-600" />
											</div>
										</CardHeader>
										<CardContent>
											<TooltipProvider>
												<Tooltip>
													<TooltipTrigger>
														<div class="text-2xl font-bold">
															{activeNodesCount} / {totalNodes}
														</div>
													</TooltipTrigger>
													<TooltipContent>
														<div class="max-h-48 overflow-y-auto">
															{#each activeNodes as node (node.ID)}
																<div class="flex items-center gap-2">
																	{node.Hostname}
																</div>
															{/each}
														</div>
													</TooltipContent>
												</Tooltip>
											</TooltipProvider>
										</CardContent>
									</Card>

									<!-- Manager Nodes -->
									<Card class="bg-background">
										<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
											<div class="flex items-center gap-2">
												<CardTitle class="text-sm font-medium">Manager Nodes</CardTitle>
												<Badge variant="default">Online</Badge>
											</div>
											<div class="p-2 bg-emerald-600/20 text-emerald-600 rounded-md">
												<Monitor class="h-4 w-4 text-muted-foreground dark:text-emerald-600" />
											</div>
										</CardHeader>
										<CardContent>
											<TooltipProvider>
												<Tooltip>
													<TooltipTrigger>
														<div class="text-2xl font-bold">
															{managerNodesCount} / {totalNodes}
														</div>
													</TooltipTrigger>
													<TooltipContent>
														<div class="max-h-48 overflow-y-auto">
															{#each managerNodes as node (node.ID)}
																<div class="flex items-center gap-2">
																	{node.Hostname}
																</div>
															{/each}
														</div>
													</TooltipContent>
												</Tooltip>
											</TooltipProvider>
										</CardContent>
									</Card>
								</div>

								<!-- Node cards grid -->
								<div class="grid grid-cols-1 xl:grid-cols-2 2xl:grid-cols-3 gap-4">
									{#each nodes as node (node.ID)}
										<NodeCard {node} {serverId} />
									{/each}
								</div>
							</div>
						</TabsContent>

						<!-- Table Tab: Detailed node listing -->
						<TabsContent value="table" class="pt-4 overflow-hidden">
							<div class="grid md:grid-cols-1 gap-4">
								<Table>
									<TableCaption>
										A list of your managers / workers.
									</TableCaption>
									<TableHeader>
										<TableRow>
											<TableHead class="text-left">Hostname</TableHead>
											<TableHead class="text-right">Status</TableHead>
											<TableHead class="text-right">Role</TableHead>
											<TableHead class="text-right">Availability</TableHead>
											<TableHead class="text-right">Engine Version</TableHead>
											<TableHead class="text-right">TLS Status</TableHead>
											<TableHead class="text-right">Actions</TableHead>
										</TableRow>
									</TableHeader>
									<TableBody>
										{#each nodes as node (node.ID)}
											{@const isManager = node.ManagerStatus === "Leader" || node.ManagerStatus === "Reachable"}
											{@const isLeader = node.ManagerStatus === "Leader"}
											<TableRow>
												<TableCell class="text-left">
													{node.Hostname}
												</TableCell>
												<TableCell class="text-right">
													<span class="inline-flex items-center gap-1.5">
														<span
															class="h-2 w-2 rounded-full {node.Status === 'Ready'
																? 'bg-green-500'
																: 'bg-red-500'}"
														></span>
														{node.Status}
													</span>
												</TableCell>
												<TableCell class="text-right">
													<Badge variant={isManager ? "default" : "secondary"}>
														{node.ManagerStatus || "Worker"}
													</Badge>
												</TableCell>
												<TableCell class="text-right">
													{node.Availability}
												</TableCell>
												<TableCell class="text-right">
													{node.EngineVersion}
												</TableCell>
												<TableCell class="text-right">
													<Badge variant="outline">
														{node.TLSStatus}
													</Badge>
												</TableCell>
												<TableCell class="text-right flex justify-end">
													<DropdownMenu>
														<DropdownMenuTrigger>
															<Button variant="ghost" class="h-8 w-8 p-0">
																<span class="sr-only">Open menu</span>
																<MoreHorizontal class="h-4 w-4" />
															</Button>
														</DropdownMenuTrigger>
														<DropdownMenuContent align="end">
															<DropdownMenuLabel>Actions</DropdownMenuLabel>
															<NodeDetail data={node} />
															{#if !isLeader}
																<ConfirmDialog
																	title="Delete Node"
																	description="Are you sure you want to delete this node from the cluster?"
																	onconfirm={() => handleDeleteNode(node.ID)}
																	variant="destructive"
																>
																	<DropdownMenuItem
																		onSelect={(e: Event) => e.preventDefault()}
																	>
																		Delete
																	</DropdownMenuItem>
																</ConfirmDialog>
															{/if}
														</DropdownMenuContent>
													</DropdownMenu>
												</TableCell>
											</TableRow>
										{/each}
									</TableBody>
								</Table>
							</div>
						</TabsContent>
					</Tabs>
				{:else}
					<!-- No registry configured state -->
					<div class="flex flex-col items-center gap-3">
						<LockIcon class="size-8 text-muted-foreground" />
						<div class="flex flex-row gap-2">
							<span class="text-base text-muted-foreground">
								To add nodes to your cluster, you need to configure at least
								one registry.
							</span>
							<TooltipProvider delayDuration={0}>
								<Tooltip>
									<TooltipTrigger class="self-center">
										<HelpCircle class="size-5 text-muted-foreground" />
									</TooltipTrigger>
									<TooltipContent>
										Nodes need a registry to pull images from.
									</TooltipContent>
								</Tooltip>
							</TooltipProvider>
						</div>

						<ul class="list-disc list-inside text-sm text-muted-foreground border p-4 rounded-lg flex flex-col gap-1.5 mt-2.5">
							<li>
								<strong>Docker Registry:</strong> Use custom registries like
								Docker Hub, DigitalOcean Registry, etc.
							</li>
						</ul>
					</div>
				{/if}
			</CardContent>
		</div>
	</Card>
</div>
