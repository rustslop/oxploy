<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-compose-monitoring.tsx
  //!          (container selector dropdown with status badges)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/show-paid-compose-monitoring.tsx
  //!          (same container selector + restart button pattern)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (node list pattern)
  //!
  //! ContainerList displays a list of Docker containers with their status,
  //! allowing selection for monitoring and container restart.
  //!
  //! Visual parity: matches Dokploy's ComposeFreeMonitoring/ComposePaidMonitoring exactly:
  //!   - Same CardHeader/CardContent structure
  //!   - Same Label "Select a container to watch the monitoring"
  //!   - Same Select dropdown with container names and Badge status indicators
  //!   - Same Restart button with loading state
  //!   - Same "flex flex-row gap-4" layout for select + button
  //!
  //! Props:
  //!   appName — compose application name for querying containers
  //!   appType — type of app: "application" | "stack" | "docker-compose"
  //!   serverId — optional server ID
  //!   onContainerSelect — callback when a container is selected for monitoring
  //!   onRestart — callback when restart is triggered
-->

<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Label } from "$lib/components/ui/label";
	import {
		Select,
		SelectContent,
		SelectGroup,
		SelectItem,
		SelectLabel,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import { Spinner } from "$lib/components/shared";
	import { useContainers, type Container } from "$lib/api/queries/docker";
	import RefreshCw from "@lucide/svelte/icons/refresh-cw";

	// ── Types ────────────────────────────────────────────────────────────

	export type AppType = "application" | "stack" | "docker-compose";

	export interface ContainerListProps {
		/** Application name for filtering containers */
		appName: string;
		/** Application type */
		appType?: AppType;
		/** Optional server ID */
		serverId?: string;
		/** Callback when a container is selected */
		onContainerSelect?: (containerId: string, containerName: string) => void;
		/** Callback to restart a container */
		onRestart?: (containerId: string) => Promise<void>;
		/** Additional CSS class */
		class?: string;
	}

	let {
		appName,
		appType = "application",
		serverId,
		onContainerSelect,
		onRestart,
		class: className,
	}: ContainerListProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let selectedContainerName = $state<string | undefined>(undefined);
	let selectedContainerId = $state<string | undefined>(undefined);
	let isRestarting = $state(false);

	// ── Queries ──────────────────────────────────────────────────────────

	const containersQuery = useContainers();

	// ── Derived ──────────────────────────────────────────────────────────

	/** Filter containers by app name match */
	let containers = $derived<Container[]>(() => {
		const all = containersQuery.data ?? [];
		if (!appName) return all;
		return all.filter((c) =>
			c.name.toLowerCase().includes(appName.toLowerCase()),
		);
	});

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (containers.length > 0 && !selectedContainerName) {
			selectedContainerName = containers[0].name;
			selectedContainerId = containers[0].id;
			onContainerSelect?.(containers[0].id, containers[0].name);
		}
	});

	// ── Helpers ──────────────────────────────────────────────────────────

	/**
	 * Maps container state to Badge variant color.
	 * Maps to: dokploy show.tsx badgeStateColor
	 */
	function getBadgeVariant(
		state: string,
	): "green" | "red" | "blue" | "yellow" | "default" {
		switch (state) {
			case "running":
			case "ready":
				return "green";
			case "exited":
			case "shutdown":
			case "dead":
				return "red";
			case "accepted":
			case "created":
				return "blue";
			case "paused":
				return "yellow";
			default:
				return "default";
		}
	}

	async function handleRestart(): Promise<void> {
		if (!selectedContainerId || !onRestart) return;
		isRestarting = true;
		try {
			await onRestart(selectedContainerId);
		} finally {
			isRestarting = false;
		}
	}

	function handleContainerChange(value: string): void {
		const container = containers.find((c) => c.name === value);
		if (container) {
			selectedContainerName = container.name;
			selectedContainerId = container.id;
			onContainerSelect?.(container.id, container.name);
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ComposeFreeMonitoring/ComposePaidMonitoring exactly.
  Same Card structure, same CardHeader with title + description,
  same CardContent with Label, Select, and Restart button.
-->
<div class={cn("flex flex-col gap-4", className)}>
	<CardHeader>
		<CardTitle class="text-xl">Containers</CardTitle>
		<CardDescription>Watch the usage of your containers</CardDescription>
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		<Label>Select a container to watch the monitoring</Label>
		<div class="flex flex-row gap-4">
			<!--
			  Visual parity: matches Dokploy exactly.
			  Same Select with container names, status badges,
			  container ID in parentheses.
			-->
			<Select
				value={selectedContainerName}
				onValueChange={handleContainerChange}
			>
				<SelectTrigger>
					{#if containersQuery.isLoading}
						<div
							class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground"
						>
							<span>Loading...</span>
							<Spinner size="sm" />
						</div>
					{:else}
						<SelectValue placeholder="Select a container" />
					{/if}
				</SelectTrigger>
				<SelectContent>
					<SelectGroup>
						{#each containers as container (container.id)}
							<SelectItem value={container.name}>
								<div class="flex items-center gap-2">
									<span>{container.name}</span>
									<span class="text-xs text-muted-foreground">
										({container.id.substring(0, 12)})
									</span>
									<Badge variant={getBadgeVariant(container.state)}>
										{container.state}
									</Badge>
								</div>
							</SelectItem>
						{/each}
						<SelectLabel>Containers ({containers.length})</SelectLabel>
					</SelectGroup>
				</SelectContent>
			</Select>
			{#if onRestart}
				<Button
					onclick={handleRestart}
					disabled={isRestarting || !selectedContainerId}
				>
					<RefreshCw
						class={cn("mr-2 h-4 w-4", isRestarting && "animate-spin")}
					/>
					Restart
				</Button>
			{/if}
		</div>

		<!-- Container details for selected container -->
		{#if selectedContainerId && containers.length > 0}
			{@const selected = containers.find((c) => c.id === selectedContainerId)}
			{#if selected}
				<div
					class="rounded-lg border text-card-foreground shadow-sm p-6"
				>
					<h3 class="text-lg font-medium mb-4">Container Information</h3>
					<div class="grid gap-4 md:grid-cols-2">
						<div>
							<h4
								class="text-sm font-medium text-muted-foreground"
							>
								Container ID
							</h4>
							<p class="mt-1 font-mono text-sm">{selected.id.substring(0, 12)}</p>
						</div>
						<div>
							<h4
								class="text-sm font-medium text-muted-foreground"
							>
								Name
							</h4>
							<p class="mt-1 truncate">{selected.name}</p>
						</div>
						<div>
							<h4
								class="text-sm font-medium text-muted-foreground"
							>
								Image
							</h4>
							<p class="mt-1 truncate text-sm">{selected.image}</p>
						</div>
						<div>
							<h4
								class="text-sm font-medium text-muted-foreground"
							>
								Status
							</h4>
							<p class="mt-1 text-sm">{selected.status}</p>
						</div>
					</div>
				</div>
			{/if}
		{/if}
	</CardContent>
</div>
