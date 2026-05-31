<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/containers/show-compose-containers.tsx

  Table showing all containers belonging to a compose service, with
  lifecycle actions (restart, start, stop, kill) in a dropdown menu.

  Visual parity: matches Dokploy's ShowComposeContainers exactly — same
  Card with "Containers" title, same refresh button, same Table with
  Name/State/Status/ContainerID columns, same Badge for state, same
  DropdownMenu with actions.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import RefreshCw from "@lucide/svelte/icons/refresh-ccw";
	import MoreHorizontal from "@lucide/svelte/icons/more-horizontal";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import { Button } from "$lib/components/ui/button";
	import { Badge } from "$lib/components/ui/badge";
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
		DropdownMenuSeparator,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import {
		useComposeContainers,
	} from "$lib/api/queries/composes";
	import { apiFetch } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ComposeContainersProps {
		/** Application name for container matching */
		appName: string;
		/** Server ID (optional, for remote servers) */
		serverId?: string;
		/** Compose type: docker-compose or stack */
		appType?: "docker-compose" | "stack";
	}

	let {
		appName,
		serverId,
		appType = "docker-compose",
	}: ComposeContainersProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, isLoading, refetch } = useComposeContainers(appName, appType, serverId);

	// ── Container Action Helpers ─────────────────────────────────────────

	async function handleContainerAction(containerId: string, action: string) {
		try {
			await apiFetch(`/docker/containers/${containerId}/${action}`, {
				method: "POST",
				body: JSON.stringify({ server_id: serverId }),
			});
			toast.success(`Container ${action} successfully`);
			await refetch();
		} catch (e) {
			toast.error(`Failed to ${action} container: ${e instanceof Error ? e.message : "Unknown error"}`);
		}
	}

	function getBadgeVariant(state: string): "default" | "secondary" | "destructive" {
		if (state === "running") return "default";
		if (state === "exited") return "secondary";
		return "destructive";
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowComposeContainers exactly.
  Card with "Containers" title + refresh button, loading/empty/table states.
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
		{:else if !data || data.length === 0}
			<div class="flex items-center justify-center h-[20vh]">
				<span class="text-muted-foreground">
					No containers found. Deploy the compose to see containers here.
				</span>
			</div>
		{:else}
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
						{#each data as container (container.container_id)}
							<TableRow>
								<TableCell class="font-medium">{container.name}</TableCell>
								<TableCell>
									<Badge variant={getBadgeVariant(container.state)}>
										{container.state}
									</Badge>
								</TableCell>
								<TableCell>{container.status}</TableCell>
								<TableCell class="font-mono text-sm text-muted-foreground">
									{container.container_id}
								</TableCell>
								<TableCell class="text-right">
									<DropdownMenu>
										<DropdownMenuTrigger asChild>
											<Button variant="ghost" class="h-8 w-8 p-0">
												<MoreHorizontal class="h-4 w-4" />
											</Button>
										</DropdownMenuTrigger>
										<DropdownMenuContent align="end">
											<DropdownMenuLabel>Actions</DropdownMenuLabel>
											<DropdownMenuItem onclick={() => {}}>
												View Logs
											</DropdownMenuItem>
											<DropdownMenuItem onclick={() => {}}>
												Terminal
											</DropdownMenuItem>
											<DropdownMenuSeparator />
											<DropdownMenuItem onclick={() => handleContainerAction(container.container_id, "restart")}>
												Restart
											</DropdownMenuItem>
											<DropdownMenuItem onclick={() => handleContainerAction(container.container_id, "start")}>
												Start
											</DropdownMenuItem>
											<DropdownMenuItem onclick={() => handleContainerAction(container.container_id, "stop")}>
												Stop
											</DropdownMenuItem>
											<DropdownMenuItem
												class="text-red-500 focus:text-red-600"
												onclick={() => handleContainerAction(container.container_id, "kill")}
											>
												Kill
											</DropdownMenuItem>
										</DropdownMenuContent>
									</DropdownMenu>
								</TableCell>
							</TableRow>
						{/each}
					</TableBody>
				</Table>
			</div>
		{/if}
	</CardContent>
</Card>
