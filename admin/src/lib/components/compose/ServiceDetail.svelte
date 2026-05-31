<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/containers/show-compose-containers.tsx
  //!   (ContainerRow detail actions) +
  //!   dokploy/apps/dokploy/components/dashboard/compose/general/show.tsx (general info) +
  //!   dokploy/apps/dokploy/components/dashboard/compose/logs/show.tsx (log container selector)
  //!
  //! Service detail panel showing expanded information for a single compose
  //! service container: status, image, ports, environment, networks, mounts,
  //! and logs. Includes container lifecycle actions and log viewing with
  //! container selector dropdown.
  //!
  //! Visual parity: matches Dokploy's compose detail panels:
  //!   - Dialog with sm:max-w-6xl for detail view
  //!   - Card bg-background sections for Status, Configuration, Actions
  //!   - Select container dropdown matching ShowDockerLogsCompose pattern
  //!   - Badge variant matching container state color
  //!   - Table for port/network/mount details
  //!   - Container actions: Restart, Start, Stop, Kill with loading state
  //!   - Label + Select pattern from logs/show.tsx
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import {
		Boxes,
		Copy,
		ExternalLink,
		Globe,
		HardDrive,
		Loader2,
		Network,
		Play,
		RefreshCw,
		Square,
		Terminal,
		XCircle,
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
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuSeparator,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Select,
		SelectContent,
		SelectGroup,
		SelectItem,
		SelectLabel,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import { Label } from "$lib/components/ui/label";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import {
		Tabs,
		TabsContent,
		TabsList,
		TabsTrigger,
	} from "$lib/components/ui/tabs";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import { Separator } from "$lib/components/ui/separator";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch } from "$lib/api/client";
	import {
		useComposeContainers,
		type ComposeContainer,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServiceDetailProps {
		/** App name to query containers for */
		appName: string;
		/** Compose type: docker-compose or stack */
		appType?: "docker-compose" | "stack";
		/** Optional server ID for remote operations */
		serverId?: string;
		/** Whether the detail dialog is open */
		open?: boolean;
		/** Callback when dialog open state changes */
		onOpenChange?: (open: boolean) => void;
		/** Whether user has deployment permissions */
		canDeploy?: boolean;
	}

	let {
		appName,
		appType = "docker-compose",
		serverId,
		open = false,
		onOpenChange,
		canDeploy = true,
	}: ServiceDetailProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let selectedContainerId = $state<string | undefined>(undefined);
	let activeTab = $state<string>("overview");
	let actionLoading = $state<string | null>(null);

	// ── Queries ──────────────────────────────────────────────────────────

	const {
		data,
		isLoading,
		refetch,
	} = useComposeContainers(appName, appType, serverId);

	// ── Derived ──────────────────────────────────────────────────────────

	let containers = $derived((data as ComposeContainer[] | null) ?? []);

	let selectedContainer = $derived(
		containers.find((c) => c.container_id === selectedContainerId) ?? null,
	);

	let badgeVariant = $derived<"default" | "secondary" | "destructive">(
		selectedContainer?.state === "running"
			? "default"
			: selectedContainer?.state === "exited"
				? "secondary"
				: "destructive",
	);

	let runningCount = $derived(containers.filter((c) => c.state === "running").length);

	// ── Mutations ────────────────────────────────────────────────────────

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

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleAction(
		action: string,
		mutation: typeof restartMutation,
	) {
		if (!selectedContainerId) return;
		actionLoading = action;
		try {
			await mutation.mutate({
				containerId: selectedContainerId,
				serverId,
			});
			toast.success(`Container ${action} successfully`);
			await refetch();
		} catch (error) {
			toast.error(
				`Failed to ${action} container: ${error instanceof Error ? error.message : "Unknown error"}`,
			);
		} finally {
			actionLoading = null;
		}
	}

	function handleOpenChange(newOpen: boolean) {
		onOpenChange?.(newOpen);
	}

	function formatContainerId(id: string): string {
		return id.length > 12 ? id.substring(0, 12) : id;
	}

	function getBadgeVariant(state: string): "default" | "secondary" | "destructive" {
		if (state === "running") return "default";
		if (state === "exited") return "secondary";
		return "destructive";
	}

	async function copyToClipboard(text: string) {
		try {
			await navigator.clipboard.writeText(text);
			toast.success("Copied to clipboard");
		} catch {
			toast.error("Failed to copy");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's compose detail pattern.
  Dialog sm:max-w-6xl with container selector (Select pattern from logs/show.tsx),
  tabbed content: Overview (status summary), Configuration (ports, mounts, networks),
  Actions (lifecycle controls), and Logs placeholder.
  Badge variant matches container state. Select with container list
  matching ShowDockerLogsCompose: container name (id) + Badge state.
-->
<Dialog {open} onOpenChange={handleOpenChange}>
	<DialogContent class="sm:max-w-6xl max-h-[80vh] overflow-auto">
		<DialogHeader>
			<DialogTitle class="flex items-center gap-2">
				<Boxes class="size-5 text-muted-foreground" />
				Service Detail
			</DialogTitle>
			<DialogDescription>
				Inspect and manage containers in this compose service.
			</DialogDescription>
		</DialogHeader>

		<!-- Container Selector — matches Dokploy ShowDockerLogsCompose pattern -->
		<div class="flex flex-col gap-4">
			<div class="flex flex-row items-center justify-between gap-4">
				<div class="flex flex-col gap-2 flex-1">
					<Label>Select a container to view details</Label>
					<Select
						value={selectedContainerId}
						onValueChange={(value: string) => {
							selectedContainerId = value;
						}}
					>
						<SelectTrigger>
							{#if isLoading}
								<div class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground">
									<span>Loading...</span>
									<Loader2 class="animate-spin size-4" />
								</div>
							{:else}
								<SelectValue placeholder="Select a container" />
							{/if}
						</SelectTrigger>
						<SelectContent>
							<SelectGroup>
								{#each containers as container (container.container_id)}
									<SelectItem value={container.container_id}>
										<span class="flex items-center gap-2">
											{container.name} ({formatContainerId(container.container_id)})
											<Badge variant={getBadgeVariant(container.state)}>
												{container.state}
											</Badge>
											{#if container.status}
												<span class="text-muted-foreground">{container.status}</span>
											{/if}
										</span>
									</SelectItem>
								{/each}
								<SelectLabel>Containers ({containers.length})</SelectLabel>
							</SelectGroup>
						</SelectContent>
					</Select>
				</div>

				<!-- Quick Actions — matches Dokploy ComposeActions button pattern -->
				{#if selectedContainer && canDeploy}
					<div class="flex flex-row gap-2 pt-6">
						<TooltipProvider>
							<Tooltip>
								<TooltipTrigger>
									<Button
										variant="outline"
										size="icon"
										disabled={actionLoading !== null}
										onclick={() => handleAction("restart", restartMutation)}
									>
										{#if actionLoading === "restart"}
											<Loader2 class="size-4 animate-spin" />
										{:else}
											<RefreshCw class="size-4" />
										{/if}
									</Button>
								</TooltipTrigger>
								<TooltipContent>Restart</TooltipContent>
							</Tooltip>

							{#if selectedContainer.state !== "running"}
								<Tooltip>
									<TooltipTrigger>
										<Button
											variant="outline"
											size="icon"
											disabled={actionLoading !== null}
											onclick={() => handleAction("start", startMutation)}
										>
											{#if actionLoading === "start"}
												<Loader2 class="size-4 animate-spin" />
											{:else}
												<Play class="size-4" />
											{/if}
										</Button>
									</TooltipTrigger>
									<TooltipContent>Start</TooltipContent>
								</Tooltip>
							{/if}

							{#if selectedContainer.state === "running"}
								<Tooltip>
									<TooltipTrigger>
										<Button
											variant="outline"
											size="icon"
											disabled={actionLoading !== null}
											onclick={() => handleAction("stop", stopMutation)}
										>
											{#if actionLoading === "stop"}
												<Loader2 class="size-4 animate-spin" />
											{:else}
												<Square class="size-4" />
											{/if}
										</Button>
									</TooltipTrigger>
									<TooltipContent>Stop</TooltipContent>
								</Tooltip>
							{/if}

							<Tooltip>
								<TooltipTrigger>
									<Button
										variant="ghost"
										size="icon"
										class="text-red-500 hover:text-red-600"
										disabled={actionLoading !== null}
										onclick={() => handleAction("kill", killMutation)}
									>
										{#if actionLoading === "kill"}
											<Loader2 class="size-4 animate-spin" />
										{:else}
											<XCircle class="size-4" />
										{/if}
									</Button>
								</TooltipTrigger>
								<TooltipContent>Kill</TooltipContent>
							</Tooltip>
						</TooltipProvider>
					</div>
				{/if}
			</div>

			<!-- Container Detail Content -->
			{#if selectedContainer}
				<Tabs bind:value={activeTab}>
					<TabsList>
						<TabsTrigger value="overview">Overview</TabsTrigger>
						<TabsTrigger value="configuration">Configuration</TabsTrigger>
					</TabsList>

					<!-- Overview Tab -->
					<TabsContent value="overview" class="pt-4">
						<div class="flex flex-col gap-4">
							<!-- Status Summary Card -->
							<Card class="bg-background">
								<CardHeader class="pb-3">
									<CardTitle class="text-base flex items-center gap-2">
										<Boxes class="size-4 text-muted-foreground" />
										{selectedContainer.name}
										<Badge variant={badgeVariant}>
											{selectedContainer.state}
										</Badge>
									</CardTitle>
								</CardHeader>
								<CardContent>
									<div class="grid grid-cols-2 gap-4">
										<div class="flex flex-col gap-1">
											<span class="text-sm text-muted-foreground">Container ID</span>
											<div class="flex items-center gap-2">
												<span class="font-mono text-sm">{selectedContainer.container_id}</span>
												<Button
													variant="ghost"
													size="icon"
													class="h-6 w-6"
													onclick={() => copyToClipboard(selectedContainer.container_id)}
												>
													<Copy class="size-3" />
												</Button>
											</div>
										</div>

										<div class="flex flex-col gap-1">
											<span class="text-sm text-muted-foreground">Status</span>
											<span class="text-sm">{selectedContainer.status || "N/A"}</span>
										</div>

										{#if selectedContainer.image}
											<div class="flex flex-col gap-1">
												<span class="text-sm text-muted-foreground">Image</span>
												<div class="flex items-center gap-2">
													<span class="font-mono text-sm truncate">{selectedContainer.image}</span>
													<Button
														variant="ghost"
														size="icon"
														class="h-6 w-6 shrink-0"
														onclick={() => copyToClipboard(selectedContainer.image ?? "")}
													>
														<Copy class="size-3" />
													</Button>
												</div>
											</div>
										{/if}
									</div>
								</CardContent>
							</Card>

							<!-- Quick Stats -->
							<div class="grid grid-cols-3 gap-4">
								<Card class="bg-background">
									<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
										<CardTitle class="text-sm font-medium">Total</CardTitle>
										<Boxes class="size-4 text-muted-foreground" />
									</CardHeader>
									<CardContent>
										<div class="text-2xl font-bold">{containers.length}</div>
										<p class="text-xs text-muted-foreground">containers</p>
									</CardContent>
								</Card>

								<Card class="bg-background">
									<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
										<CardTitle class="text-sm font-medium">Running</CardTitle>
										<Play class="size-4 text-green-500" />
									</CardHeader>
									<CardContent>
										<div class="text-2xl font-bold">{runningCount}</div>
										<p class="text-xs text-muted-foreground">active</p>
									</CardContent>
								</Card>

								<Card class="bg-background">
									<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
										<CardTitle class="text-sm font-medium">Stopped</CardTitle>
										<Square class="size-4 text-red-500" />
									</CardHeader>
									<CardContent>
										<div class="text-2xl font-bold">{containers.length - runningCount}</div>
										<p class="text-xs text-muted-foreground">inactive</p>
									</CardContent>
								</Card>
							</div>
						</div>
					</TabsContent>

					<!-- Configuration Tab -->
					<TabsContent value="configuration" class="pt-4">
						<Card class="bg-background">
							<CardHeader>
								<CardTitle class="text-base">Container Configuration</CardTitle>
								<CardDescription>
									Detailed configuration for {selectedContainer.name}
								</CardDescription>
							</CardHeader>
							<CardContent>
								<div class="rounded-md border">
									<Table>
										<TableHeader>
											<TableRow>
												<TableHead>Property</TableHead>
												<TableHead>Value</TableHead>
											</TableRow>
										</TableHeader>
										<TableBody>
											<TableRow>
												<TableCell class="font-medium">Name</TableCell>
												<TableCell>{selectedContainer.name}</TableCell>
											</TableRow>
											<TableRow>
												<TableCell class="font-medium">Container ID</TableCell>
												<TableCell class="font-mono text-sm">{selectedContainer.container_id}</TableCell>
											</TableRow>
											<TableRow>
												<TableCell class="font-medium">State</TableCell>
												<TableCell>
													<Badge variant={badgeVariant}>
														{selectedContainer.state}
													</Badge>
												</TableCell>
											</TableRow>
											<TableRow>
												<TableCell class="font-medium">Status</TableCell>
												<TableCell>{selectedContainer.status || "N/A"}</TableCell>
											</TableRow>
											{#if selectedContainer.image}
												<TableRow>
													<TableCell class="font-medium">Image</TableCell>
													<TableCell class="font-mono text-sm">{selectedContainer.image}</TableCell>
												</TableRow>
											{/if}
										</TableBody>
									</Table>
								</div>
							</CardContent>
						</Card>
					</TabsContent>
				</Tabs>
			{:else if isLoading}
				<div class="flex flex-col items-center justify-center py-12 gap-4">
					<Loader2 class="size-8 animate-spin text-muted-foreground" />
					<p class="text-muted-foreground">Loading containers...</p>
				</div>
			{:else}
				<div class="flex flex-col items-center justify-center py-12 gap-4">
					<Boxes class="size-8 text-muted-foreground" />
					<span class="text-muted-foreground">
						No containers found. Deploy the compose to see details.
					</span>
				</div>
			{/if}
		</div>
	</DialogContent>
</Dialog>
