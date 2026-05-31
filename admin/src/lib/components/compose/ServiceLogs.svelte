<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/docker/logs/docker-logs-id.tsx
  //!   as used by dokploy/apps/dokploy/components/dashboard/compose/logs/show.tsx

  Individual service log viewer for compose containers. Wraps the shared
  LogViewer component with service-specific context (container name,
  compose app context) and provides the full log streaming experience.

  Visual parity: matches Dokploy's DockerLogsId as embedded in
  ShowDockerLogsCompose — same flex-col gap-4 layout, same filter toolbar,
  same h-[720px] scroll container, same action buttons, same pause/resume
  with message buffering.

  Props:
    containerId — Docker container ID to stream logs from
    serverId — optional server ID for remote containers
    runType — "native" or "swarm" deployment mode

  Events: none (uses internal WebSocket management)
-->
<script lang="ts">
	import LogViewer from "$lib/components/application/LogViewer.svelte";

	// ── Props ────────────────────────────────────────────────────────────

	export interface ServiceLogsProps {
		/** Docker container ID to stream logs from */
		containerId: string;
		/** Optional server ID for remote containers */
		serverId?: string;
		/** Deployment mode — native or swarm */
		runType?: "native" | "swarm";
	}

	let {
		containerId,
		serverId,
		runType = "native",
	}: ServiceLogsProps = $props();
</script>

<!--
  Visual parity: delegates to the shared LogViewer which matches Dokploy's
  DockerLogsId exactly. Same flex-col gap-4, same toolbar, same scroll
  container, same action buttons.
-->
{#if containerId && containerId !== "select-a-container"}
	<LogViewer
		{containerId}
		{serverId}
		{runType}
	/>
{:else}
	<div
		class="h-[720px] overflow-y-auto border p-4 bg-[#fafafa] dark:bg-[#050506] rounded flex justify-center items-center text-muted-foreground"
	>
		Select a container to view logs
	</div>
{/if}
