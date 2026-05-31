<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/logs/show.tsx

  Compose log viewer with container selection dropdown. Lists all
  containers in the compose and streams logs for the selected container.

  Visual parity: matches Dokploy's ShowDockerLogsCompose exactly — same
  Card with "Logs" title, same Select for container choice, same Badge
  for container state, same LogViewer component below.
-->
<script lang="ts">
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		Select,
		SelectContent,
		SelectGroup,
		SelectItem,
		SelectLabel,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";
	import { Badge } from "$lib/components/ui/badge";
	import { Label } from "$lib/components/ui/label";
	import LogViewer from "$lib/components/application/LogViewer.svelte";
	import {
		useComposeContainers,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ComposeLogsProps {
		/** Application name for container matching */
		appName: string;
		/** Server ID (optional, for remote servers) */
		serverId?: string;
		/** Compose type */
		appType?: "docker-compose" | "stack";
	}

	let {
		appName,
		serverId,
		appType = "docker-compose",
	}: ComposeLogsProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, isLoading } = useComposeContainers(appName, appType, serverId);

	// ── State ────────────────────────────────────────────────────────────

	let selectedContainerId = $state<string | undefined>(undefined);

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data && data.length > 0 && !selectedContainerId) {
			selectedContainerId = data[0].container_id;
		}
	});

	// ── Helpers ──────────────────────────────────────────────────────────

	function getBadgeVariant(state: string): "default" | "secondary" | "destructive" {
		if (state === "running") return "default";
		if (state === "exited") return "secondary";
		return "destructive";
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowDockerLogsCompose exactly.
  Card with "Logs" title, container Select, and LogViewer.
-->
<Card class="bg-background">
	<CardHeader>
		<CardTitle class="text-xl">Logs</CardTitle>
		<CardDescription>
			Watch the logs of the application in real time
		</CardDescription>
	</CardHeader>

	<CardContent class="flex flex-col gap-4">
		<Label>Select a container to view logs</Label>
		<Select onValueChange={(v) => { selectedContainerId = v; }} value={selectedContainerId}>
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
					{#each data ?? [] as container}
						<SelectItem value={container.container_id}>
							{container.name} ({container.container_id})
							<Badge variant={getBadgeVariant(container.state)}>
								{container.state}
							</Badge>
							{container.status ? ` ${container.status}` : ""}
						</SelectItem>
					{/each}
					<SelectLabel>Containers ({data?.length ?? 0})</SelectLabel>
				</SelectGroup>
			</SelectContent>
		</Select>
		{#if selectedContainerId}
			<LogViewer
				containerId={selectedContainerId}
				serverId={serverId ?? ""}
				runType="native"
			/>
		{/if}
	</CardContent>
</Card>
