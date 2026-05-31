<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/show-docker-containers-modal.tsx
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/actions/toggle-docker-cleanup.tsx

  Docker settings tab for server: container management, cleanup controls,
  Docker status information.
  Visual parity: matches Dokploy's ShowDockerContainersModal + ToggleDockerCleanup layout --
  same container list pattern with StatusBadge, same grid layout for action cards.

  Props:
    serverId — the server to manage Docker settings for
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import Container from "@lucide/svelte/icons/container";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import RefreshCcw from "@lucide/svelte/icons/refresh-ccw";
	import Play from "@lucide/svelte/icons/play";
	import Square from "@lucide/svelte/icons/square";
	import RotateCcw from "@lucide/svelte/icons/rotate-ccw";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import { Button } from "$lib/components/ui/button";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import { Switch } from "$lib/components/ui/switch";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { apiFetch, type DockerContainerSummary } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DockerTabProps {
		/** Server ID to manage Docker settings for */
		serverId: string;
	}

	interface DockerCleanupSettings {
		enabled: boolean;
		cron_expression: string;
		last_run: string | null;
	}

	let { serverId }: DockerTabProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let containers = $state<DockerContainerSummary[]>([]);
	let containersLoading = $state(false);
	let containersError = $state<string | null>(null);

	let cleanupEnabled = $state(false);
	let cleanupLoading = $state(false);

	// ── Load containers on mount ─────────────────────────────────────────

	async function loadContainers() {
		containersLoading = true;
		containersError = null;
		try {
			containers = await apiFetch<DockerContainerSummary[]>(
				`/servers/${serverId}/docker/containers`,
			);
		} catch (e: unknown) {
			containersError = e instanceof Error ? e.message : String(e);
		} finally {
			containersLoading = false;
		}
	}

	async function loadCleanupSettings() {
		try {
			const settings = await apiFetch<DockerCleanupSettings>(
				`/servers/${serverId}/docker-cleanup`,
			);
			cleanupEnabled = settings.enabled;
		} catch {
			// Endpoint may not exist yet; default off
			cleanupEnabled = false;
		}
	}

	$effect(() => {
		loadContainers();
		loadCleanupSettings();
	});

	// ── Container actions ────────────────────────────────────────────────

	async function startContainer(containerId: string) {
		try {
			await apiFetch(`/servers/${serverId}/docker/containers/${containerId}/start`, {
				method: "POST",
			});
			toast.success("Container started");
			await loadContainers();
		} catch {
			toast.error("Error starting container");
		}
	}

	async function stopContainer(containerId: string) {
		try {
			await apiFetch(`/servers/${serverId}/docker/containers/${containerId}/stop`, {
				method: "POST",
			});
			toast.success("Container stopped");
			await loadContainers();
		} catch {
			toast.error("Error stopping container");
		}
	}

	async function restartContainer(containerId: string) {
		try {
			await apiFetch(
				`/servers/${serverId}/docker/containers/${containerId}/restart`,
				{ method: "POST" },
			);
			toast.success("Container restarted");
			await loadContainers();
		} catch {
			toast.error("Error restarting container");
		}
	}

	async function toggleCleanup(checked: boolean) {
		cleanupLoading = true;
		try {
			await apiFetch(`/servers/${serverId}/docker-cleanup`, {
				method: "PUT",
				body: JSON.stringify({ enabled: checked }),
			});
			cleanupEnabled = checked;
			toast.success(checked ? "Docker cleanup enabled" : "Docker cleanup disabled");
		} catch {
			toast.error("Error updating cleanup settings");
		} finally {
			cleanupLoading = false;
		}
	}

	async function runCleanup() {
		try {
			await apiFetch(`/servers/${serverId}/docker-cleanup/run`, {
				method: "POST",
			});
			toast.success("Docker cleanup triggered");
			await loadContainers();
		} catch {
			toast.error("Error running Docker cleanup");
		}
	}

	// ── Helpers ──────────────────────────────────────────────────────────

	function getContainerName(names: string[]): string {
		if (names.length === 0) return "unknown";
		return names[0].replace(/^\//, "");
	}

	function statusVariant(state: string): "default" | "secondary" | "destructive" | "outline" {
		if (state === "running") return "default";
		if (state === "exited" || state === "dead") return "destructive";
		return "secondary";
	}

	let runningCount = $derived(
		containers.filter((c) => c.State === "running").length,
	);
</script>

<!--
  Visual parity: matches Dokploy's show-docker-containers-modal.tsx.
  Container table with name, image, status badge, and action buttons.
  Cleanup toggle card matches ToggleDockerCleanup.
-->
<div class="grid gap-4">
	<!-- Docker Cleanup Card -->
	<Card class="bg-background">
		<CardHeader>
			<div class="flex items-center justify-between">
				<div class="flex items-center gap-2">
					<Trash2 class="size-5" />
					<CardTitle class="text-xl">Docker Cleanup</CardTitle>
				</div>
				<Button
					variant="outline"
					size="sm"
					onclick={runCleanup}
					title="Remove unused Docker resources"
				>
					<RefreshCcw class="size-4" />
					Run Cleanup
				</Button>
			</div>
			<CardDescription>
				Automatically clean up unused Docker images, containers, and networks.
			</CardDescription>
		</CardHeader>
		<CardContent>
			<div class="flex flex-row items-center gap-2 justify-between rounded-md px-4 py-2 border">
				<span class="text-sm font-medium">Auto Cleanup</span>
				<Switch
					aria-label="Toggle Docker auto cleanup"
					checked={cleanupEnabled}
					onCheckedChange={toggleCleanup}
					disabled={cleanupLoading}
					class="flex flex-row gap-2 items-center data-[state=checked]:bg-primary"
				/>
			</div>
		</CardContent>
	</Card>

	<!-- Docker Containers Card -->
	<Card class="bg-background">
		<CardHeader>
			<div class="flex items-center justify-between">
				<div class="flex items-center gap-2">
					<Container class="size-5" />
					<CardTitle class="text-xl">Containers</CardTitle>
				</div>
				<div class="flex items-center gap-2">
					<Badge variant="outline">
						{runningCount} / {containers.length} running
					</Badge>
					<Button
						variant="outline"
						size="icon"
						class="h-9 w-9"
						onclick={loadContainers}
						disabled={containersLoading}
					>
						<RefreshCcw class="size-4" />
					</Button>
				</div>
			</div>
			<CardDescription>
				Manage Docker containers running on this server.
			</CardDescription>
		</CardHeader>
		<CardContent>
			{#if containersLoading}
				<div class="flex items-center justify-center text-muted-foreground py-4">
					<Loader2 class="mr-2 h-4 w-4 animate-spin" />
					<span>Loading containers...</span>
				</div>
			{:else if containersError}
				<p class="text-sm text-destructive">{containersError}</p>
			{:else if containers.length === 0}
				<div class="flex flex-col items-center gap-3 py-8 justify-center">
					<Container class="size-8 text-muted-foreground" />
					<span class="text-base text-muted-foreground text-center">
						No containers found on this server.
					</span>
				</div>
			{:else}
				<div class="rounded-md border">
					<Table>
						<TableHeader>
							<TableRow>
								<TableHead class="w-[200px]">Name</TableHead>
								<TableHead>Image</TableHead>
								<TableHead class="w-[120px]">Status</TableHead>
								<TableHead class="w-[120px] text-right">Actions</TableHead>
							</TableRow>
						</TableHeader>
						<TableBody>
							{#each containers as container (container.Id)}
								<TableRow>
									<TableCell class="font-medium">
										{getContainerName(container.Names)}
									</TableCell>
									<TableCell class="text-muted-foreground">
										{container.Image}
									</TableCell>
									<TableCell>
										<Badge variant={statusVariant(container.State)}>
											{container.State}
										</Badge>
									</TableCell>
									<TableCell class="text-right">
										<div class="flex items-center justify-end gap-1">
											{#if container.State === "running"}
												<Button
													variant="ghost"
													size="icon"
													class="h-8 w-8"
													onclick={() => stopContainer(container.Id)}
													title="Stop"
												>
													<Square class="h-3.5 w-3.5" />
												</Button>
											{:else}
												<Button
													variant="ghost"
													size="icon"
													class="h-8 w-8"
													onclick={() => startContainer(container.Id)}
													title="Start"
												>
													<Play class="h-3.5 w-3.5" />
												</Button>
											{/if}
											<Button
												variant="ghost"
												size="icon"
												class="h-8 w-8"
												onclick={() => restartContainer(container.Id)}
												title="Restart"
											>
												<RotateCcw class="h-3.5 w-3.5" />
											</Button>
										</div>
									</TableCell>
								</TableRow>
							{/each}
						</TableBody>
					</Table>
				</div>
			{/if}
		</CardContent>
	</Card>
</div>
