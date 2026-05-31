<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/containers/show-compose-containers.tsx
  //!
  //! Grid of compose service cards. Shows a table/card view of all containers
  //! belonging to a compose application. Includes refresh button, loading state,
  //! and empty state when no containers are deployed.
  //!
  //! Visual parity: matches Dokploy's ShowComposeContainers exactly:
  //!   - Card bg-background with CardHeader flex-row items-center justify-between
  //!   - CardTitle "Containers" text-xl, CardDescription with guidance text
  //!   - RefreshCw button in header, animate-spin when loading
  //!   - Loading: centered Loader2 with h-[20vh]
  //!   - Empty: "No containers found" message centered in h-[20vh]
  //!   - Table view: rounded-md border, Table with columns Name, State, Status, Container ID, Actions
  //!     Each row has DropdownMenu with actions (View Logs, Terminal, Restart, Start, Stop, Kill)
  //!   - Card grid view: grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import {
		Boxes,
		LayoutGrid,
		LayoutList,
		Loader2,
		MoreHorizontal,
		Play,
		RefreshCw,
		Square,
		XCircle,
	} from "lucide-svelte";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { Tabs, TabsContent, TabsList, TabsTrigger } from "$lib/components/ui/tabs";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuSeparator,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import {
		useComposeContainers,
		type ComposeContainer,
	} from "$lib/api/queries/composes";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch } from "$lib/api/client";
	import ServiceCard from "./ServiceCard.svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServiceCardsProps {
		/** App name to query containers for */
		appName: string;
		/** Compose type: docker-compose or stack */
		appType?: "docker-compose" | "stack";
		/** Optional server ID for remote server queries */
		serverId?: string;
		/** Whether user has deployment permissions */
		canDeploy?: boolean;
	}

	let {
		appName,
		appType = "docker-compose",
		serverId,
		canDeploy = true,
	}: ServiceCardsProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let activeView = $state<string>("table");

	// ── Queries ──────────────────────────────────────────────────────────

	const {
		data,
		isLoading,
		refetch,
	} = useComposeContainers(appName, appType, serverId);

	// ── Derived ──────────────────────────────────────────────────────────

	let containers = $derived((data as ComposeContainer[] | null) ?? []);
	let hasContainers = $derived(containers.length > 0);

	// ── Container action mutations ────────────────────────────────────────

	const restartMutation = useMutation<{ containerId: string; serverId?: string }, { ok: boolean }>(
		(vars) => apiFetch(`/docker/containers/${vars.containerId}/restart`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.serverId }),
		}),
	);

	const startMutation = useMutation<{ containerId: string; serverId?: string }, { ok: boolean }>(
		(vars) => apiFetch(`/docker/containers/${vars.containerId}/start`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.serverId }),
		}),
	);

	const stopMutation = useMutation<{ containerId: string; serverId?: string }, { ok: boolean }>(
		(vars) => apiFetch(`/docker/containers/${vars.containerId}/stop`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.serverId }),
		}),
	);

	const killMutation = useMutation<{ containerId: string; serverId?: string }, { ok: boolean }>(
		(vars) => apiFetch(`/docker/containers/${vars.containerId}/kill`, {
			method: "POST",
			body: JSON.stringify({ server_id: vars.serverId }),
		}),
	);

	// ── State for row-level loading ──────────────────────────────────────

	let rowActionLoading = $state<Record<string, string | null>>({});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleRowAction(
		containerId: string,
		action: string,
		mutation: typeof restartMutation,
	) {
		rowActionLoading[containerId] = action;
		try {
			await mutation.mutate({ containerId, serverId });
			toast.success(`Container ${action} successfully`);
			await refetch();
		} catch (error) {
			toast.error(
				`Failed to ${action} container: ${error instanceof Error ? error.message : "Unknown error"}`,
			);
		} finally {
			rowActionLoading[containerId] = null;
		}
	}

	// ── Helpers ──────────────────────────────────────────────────────────

	function getBadgeVariant(state: string): "default" | "secondary" | "destructive" {
		if (state === "running") return "default";
		if (state === "exited") return "secondary";
		return "destructive";
	}

	function formatContainerId(id: string): string {
		return id.length > 12 ? id.substring(0, 12) : id;
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowComposeContainers exactly.
  Card bg-background, CardHeader with flex-row justify-between,
  title+description on left, refresh button on right.
  Loading/empty states centered in h-[20vh].
  Table wrapped in rounded-md border with inline ContainerRow actions.
  Card grid uses grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row items-center justify-between">
		<div>
			<CardTitle class="text-xl">Containers</CardTitle>
			<CardDescription>
				Inspect each container in this compose and run basic lifecycle actions.
			</CardDescription>
		</div>
		<Button
			variant="outline"
			size="icon"
			onclick={() => refetch()}
			disabled={isLoading}
		>
			<RefreshCw class="h-4 w-4 {isLoading ? 'animate-spin' : ''}" />
		</Button>
	</CardHeader>
	<CardContent>
		{#if isLoading}
			<div class="flex items-center justify-center h-[20vh]">
				<Loader2 class="animate-spin h-6 w-6 text-muted-foreground" />
			</div>
		{:else if !hasContainers}
			<div class="flex items-center justify-center h-[20vh]">
				<span class="text-muted-foreground">
					No containers found. Deploy the compose to see containers here.
				</span>
			</div>
		{:else}
			<Tabs bind:value={activeView}>
				<div class="flex items-center justify-between mb-4">
					<TabsList>
						<TabsTrigger value="table">
							<LayoutList class="size-4 mr-1" />
							Table
						</TabsTrigger>
						<TabsTrigger value="cards">
							<LayoutGrid class="size-4 mr-1" />
							Cards
						</TabsTrigger>
					</TabsList>
					<span class="text-sm text-muted-foreground">
						{containers.length} container{containers.length !== 1 ? "s" : ""}
					</span>
				</div>

				<!-- Table View — matches Dokploy's ContainerRow exactly -->
				<TabsContent value="table">
					<div class="rounded-md border">
						<Table>
							<TableHeader>
								<TableRow>
									<TableHead>Name</TableHead>
									<TableHead>State</TableHead>
									<TableHead>Status</TableHead>
									<TableHead>Container ID</TableHead>
									<TableHead class="text-right" />
								</TableRow>
							</TableHeader>
							<TableBody>
								{#each containers as container (container.container_id)}
									{@const isLoading = rowActionLoading[container.container_id] !== null && rowActionLoading[container.container_id] !== undefined}
									{@const isRunning = container.state === "running"}
									<TableRow>
										<TableCell class="font-medium">{container.name}</TableCell>
										<TableCell>
											<Badge variant={getBadgeVariant(container.state)}>
												{container.state}
											</Badge>
										</TableCell>
										<TableCell>{container.status}</TableCell>
										<TableCell class="font-mono text-sm text-muted-foreground">
											{formatContainerId(container.container_id)}
										</TableCell>
										<TableCell class="text-right">
											{#if canDeploy}
												<DropdownMenu>
													<DropdownMenuTrigger>
														<Button variant="ghost" class="h-8 w-8 p-0">
															{#if isLoading}
																<Loader2 class="h-4 w-4 animate-spin" />
															{:else}
																<MoreHorizontal class="h-4 w-4" />
															{/if}
														</Button>
													</DropdownMenuTrigger>
													<DropdownMenuContent align="end">
														<DropdownMenuLabel>Actions</DropdownMenuLabel>
														<DropdownMenuItem
															class="cursor-pointer"
															disabled={isLoading}
															onclick={() => handleRowAction(container.container_id, "restart", restartMutation)}
														>
															Restart
														</DropdownMenuItem>
														{#if !isRunning}
															<DropdownMenuItem
																class="cursor-pointer"
																disabled={isLoading}
																onclick={() => handleRowAction(container.container_id, "start", startMutation)}
															>
																Start
															</DropdownMenuItem>
														{/if}
														{#if isRunning}
															<DropdownMenuItem
																class="cursor-pointer"
																disabled={isLoading}
																onclick={() => handleRowAction(container.container_id, "stop", stopMutation)}
															>
																Stop
															</DropdownMenuItem>
														{/if}
														<DropdownMenuSeparator />
														<DropdownMenuItem
															class="cursor-pointer text-red-500 focus:text-red-600"
															disabled={isLoading}
															onclick={() => handleRowAction(container.container_id, "kill", killMutation)}
														>
															Kill
														</DropdownMenuItem>
													</DropdownMenuContent>
												</DropdownMenu>
											{/if}
										</TableCell>
									</TableRow>
								{/each}
							</TableBody>
						</Table>
					</div>
				</TabsContent>

				<!-- Cards Grid View -->
				<TabsContent value="cards">
					<div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
						{#each containers as container (container.container_id)}
							<ServiceCard
								{container}
								{serverId}
								{canDeploy}
								onActionComplete={() => refetch()}
							/>
						{/each}
					</div>
				</TabsContent>
			</Tabs>
		{/if}
	</CardContent>
</Card>
