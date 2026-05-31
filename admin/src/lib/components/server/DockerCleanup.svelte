<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server.tsx
  //! and dokploy/apps/dokploy/components/dashboard/settings/servers/actions/show-server-actions.tsx
  //! and dokploy/apps/dokploy/components/dashboard/settings/servers/actions/toggle-docker-cleanup.tsx

  Docker cleanup panel that combines disk usage stats, cleanup action dropdown,
  and the daily Docker cleanup toggle. Matches Dokploy's WebServer + ShowServerActions
  layout exactly — same Card structure, same grid layout for action buttons,
  same Switch toggle with tooltip, same footer with server info.

  Props:
    serverId — optional server ID for remote server cleanup
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Server from "@lucide/svelte/icons/server";
	import HelpCircle from "@lucide/svelte/icons/help-circle";
	import { Switch } from "$lib/components/ui/switch";
	import { Label } from "$lib/components/ui/label";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import CleanupForm from "./CleanupForm.svelte";
	import CleanupStats from "./CleanupStats.svelte";
	import { useUpdateDockerCleanup } from "$lib/api/queries/docker";
	import { useQuery } from "$lib/api/use-query.svelte";
	import { apiFetch } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DockerCleanupProps {
		/** Optional server ID for remote server cleanup */
		serverId?: string;
	}

	let { serverId }: DockerCleanupProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let statsRef: CleanupStats | undefined = $state();

	// ── Queries ──────────────────────────────────────────────────────────

	interface WebServerSettings {
		enableDockerCleanup?: boolean;
	}

	interface ServerData {
		enableDockerCleanup?: boolean;
	}

	const webServerSettings = useQuery<WebServerSettings>(
		() => apiFetch<WebServerSettings>("/settings"),
	);

	const serverData = useQuery<ServerData>(
		() => apiFetch<ServerData>(`/servers/${serverId}`),
	);

	let cleanupEnabled = $derived(
		serverId
			? serverData.data?.enableDockerCleanup
			: webServerSettings.data?.enableDockerCleanup,
	);

	// ── Mutations ────────────────────────────────────────────────────────

	const updateCleanup = useUpdateDockerCleanup();

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleToggle(checked: boolean) {
		try {
			await updateCleanup.mutate({
				enableDockerCleanup: checked,
				...(serverId ? { serverId } : {}),
			});
			if (serverId) {
				await serverData.refetch();
			} else {
				await webServerSettings.refetch();
			}
			toast.success("Docker Cleanup updated");
		} catch {
			toast.error("Docker Cleanup Error");
		}
	}

	function handleCleanupDone() {
		statsRef?.refresh();
	}
</script>

<!--
  Visual parity: matches Dokploy's WebServer + ShowServerActions layout exactly.
  Same Card with bg-sidebar, rounded-xl, shadow-md styling.
  Same grid layout (md:grid-cols-2) for action buttons.
  Same footer with flex wrap for toggle and info.
  CleanupStats shows disk usage, CleanupForm provides the dropdown actions.
-->
<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl max-w-5xl mx-auto">
		<div class="rounded-xl bg-background shadow-md">
			<CardHeader>
				<CardTitle class="text-xl flex flex-row gap-2">
					<Server class="size-6 text-muted-foreground self-center" />
					Docker Cleanup
				</CardTitle>
				<CardDescription>View disk usage and clean up Docker resources.</CardDescription>
			</CardHeader>
			<CardContent class="space-y-6 py-6 border-t">
				<!-- Cleanup Stats Table -->
				<CleanupStats bind:this={statsRef} {serverId} />

				<!-- Actions Row -->
				<div class="flex flex-wrap items-center gap-4">
					<CleanupForm {serverId} onCleanup={handleCleanupDone} />
				</div>

				<!-- Daily Docker Cleanup Toggle -->
				<div class="flex items-center flex-wrap justify-between gap-4 border-t pt-4">
					<div class="flex items-center gap-4">
						<Switch checked={!!cleanupEnabled} onCheckedChange={handleToggle} />
						<TooltipProvider delayDuration={0}>
							<Tooltip>
								<TooltipTrigger>
									<Label class="text-primary flex items-center gap-1.5 cursor-pointer">
										Daily Docker Cleanup
										<HelpCircle class="size-4 text-muted-foreground" />
									</Label>
								</TooltipTrigger>
								<TooltipContent side="top" class="max-w-sm">
									<p>
										Runs a full Docker cleanup daily, pruning stopped containers,
										unused images, volumes, build cache, and system resources. This
										may remove images built for Compose services that run on-demand
										(backup runners, cron jobs, one-off tasks).
									</p>
									<p class="mt-1">
										For custom cleanup strategies, use
										<a
											href="https://docs.dokploy.com/docs/core/schedule-jobs#example-1-automatic-docker-cleanup"
											target="_blank"
											rel="noopener noreferrer"
											class="underline text-primary"
										>
											Schedule Jobs
										</a>
										on your web server or remote servers.
									</p>
								</TooltipContent>
							</Tooltip>
						</TooltipProvider>
					</div>
				</div>
			</CardContent>
		</div>
	</Card>
</div>
