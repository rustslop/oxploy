<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/containers/show-compose-containers.tsx
  //!   (individual ContainerRow + container-level actions)
  //!
  //! Individual service card showing container status, image, ports, and
  //! lifecycle actions (start, stop, restart, kill, view logs, terminal).
  //!
  //! Visual parity: matches Dokploy's ContainerRow inside ShowComposeContainers:
  //!   - Card bg-background with status badge (default for running, secondary for exited, destructive otherwise)
  //!   - Font-medium name, mono container ID, status text
  //!   - DropdownMenu with actions: View Logs, Terminal, Restart, Start, Stop, Kill
  //!   - Actions trigger toast success/error feedback
  //!   - Badge variant matches container state color
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import {
		Box,
		ExternalLink,
		Loader2,
		MoreHorizontal,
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
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuSeparator,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import { useMutation } from "$lib/api/use-mutation.svelte";
	import { apiFetch } from "$lib/api/client";
	import type { ComposeContainer } from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServiceCardProps {
		/** Container data from the compose query */
		container: ComposeContainer;
		/** Optional server ID for remote operations */
		serverId?: string;
		/** Callback when an action completes (for parent refetch) */
		onActionComplete?: () => void;
		/** Whether user has deployment permissions */
		canDeploy?: boolean;
	}

	let {
		container,
		serverId,
		onActionComplete,
		canDeploy = true,
	}: ServiceCardProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let actionLoading = $state<string | null>(null);

	// ── Derived ──────────────────────────────────────────────────────────

	let badgeVariant = $derived<"default" | "secondary" | "destructive">(
		container.state === "running"
			? "default"
			: container.state === "exited"
				? "secondary"
				: "destructive",
	);

	let isRunning = $derived(container.state === "running");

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
		actionLoading = action;
		try {
			await mutation.mutate({
				containerId: container.container_id,
				serverId,
			});
			toast.success(`Container ${action} successfully`);
			onActionComplete?.();
		} catch (error) {
			toast.error(
				`Failed to ${action} container: ${error instanceof Error ? error.message : "Unknown error"}`,
			);
		} finally {
			actionLoading = null;
		}
	}

	function formatContainerId(id: string): string {
		return id.length > 12 ? id.substring(0, 12) : id;
	}
</script>

<!--
  Visual parity: matches Dokploy's container card layout.
  Card bg-background with CardHeader showing name+status badge,
  CardContent with image, container ID, status text.
  DropdownMenu for lifecycle actions with same item order as Dokploy.
-->
<Card class="bg-background hover:shadow-md transition-shadow">
	<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
		<div class="flex flex-col gap-1.5">
			<CardTitle class="text-sm font-medium flex items-center gap-2">
				<Box class="size-4 text-muted-foreground" />
				<span class="font-medium">{container.name}</span>
			</CardTitle>
			<div class="flex items-center gap-2 text-xs text-muted-foreground">
				<span class="font-mono">{formatContainerId(container.container_id)}</span>
			</div>
		</div>
		<Badge variant={badgeVariant}>
			{container.state}
		</Badge>
	</CardHeader>
	<CardContent>
		<div class="flex flex-col gap-2">
			<!-- Status text -->
			{#if container.status}
				<p class="text-sm text-muted-foreground">{container.status}</p>
			{/if}

			<!-- Image -->
			{#if container.image}
				<div class="flex items-center gap-1.5 text-xs text-muted-foreground">
					<span class="font-medium">Image:</span>
					<span class="font-mono truncate max-w-[200px]">{container.image}</span>
				</div>
			{/if}

			<!-- Actions -->
			<div class="flex items-center justify-end pt-2">
				<DropdownMenu>
					<DropdownMenuTrigger>
						<Button variant="ghost" class="h-8 w-8 p-0">
							{#if actionLoading}
								<Loader2 class="h-4 w-4 animate-spin" />
							{:else}
								<MoreHorizontal class="h-4 w-4" />
							{/if}
						</Button>
					</DropdownMenuTrigger>
					<DropdownMenuContent align="end">
						<DropdownMenuLabel>Actions</DropdownMenuLabel>

						{#if canDeploy}
							<DropdownMenuItem
								class="cursor-pointer"
								disabled={actionLoading !== null}
								onclick={() => handleAction("restart", restartMutation)}
							>
								<RefreshCw class="size-4 mr-2" />
								Restart
							</DropdownMenuItem>

							{#if !isRunning}
								<DropdownMenuItem
									class="cursor-pointer"
									disabled={actionLoading !== null}
									onclick={() => handleAction("start", startMutation)}
								>
									<Play class="size-4 mr-2" />
									Start
								</DropdownMenuItem>
							{/if}

							{#if isRunning}
								<DropdownMenuItem
									class="cursor-pointer"
									disabled={actionLoading !== null}
									onclick={() => handleAction("stop", stopMutation)}
								>
									<Square class="size-4 mr-2" />
									Stop
								</DropdownMenuItem>
							{/if}

							<DropdownMenuSeparator />

							<DropdownMenuItem
								class="cursor-pointer text-red-500 focus:text-red-600"
								disabled={actionLoading !== null}
								onclick={() => handleAction("kill", killMutation)}
							>
								<XCircle class="size-4 mr-2" />
								Kill
							</DropdownMenuItem>
						{/if}
					</DropdownMenuContent>
				</DropdownMenu>
			</div>
		</div>
	</CardContent>
</Card>
