/**
 * Barrel exports for server components.
 * Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/
 */

// Status check row — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/gpu-support.tsx (StatusRow)
export { default as StatusRow } from "./StatusRow.svelte";
export type { StatusRowProps } from "./StatusRow.svelte";

// Server validation panel — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/validate-server.tsx
export { default as ValidateServer } from "./ValidateServer.svelte";
export type { ValidateServerProps, ValidationResult } from "./ValidateServer.svelte";

// Edit setup script dialog — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/edit-script.tsx
export { default as EditScript } from "./EditScript.svelte";
export type { EditScriptProps } from "./EditScript.svelte";

// Individual setup step — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/welcome-stripe/*.tsx
export { default as SetupStep } from "./SetupStep.svelte";
export type { SetupStepProps, SetupStepStatus } from "./SetupStep.svelte";

// Create/edit server dialog — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/handle-servers.tsx
export { default as HandleServer } from "./HandleServer.svelte";
export type { HandleServerProps } from "./HandleServer.svelte";

// Server onboarding wizard — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/setup-server.tsx
export { default as ServerSetup } from "./ServerSetup.svelte";
export type { ServerSetupProps } from "./ServerSetup.svelte";

// Server list page — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/show-servers.tsx
export { default as ShowServers } from "./ShowServers.svelte";
export type { ShowServersProps } from "./ShowServers.svelte";

// Docker cleanup panel — maps to dokploy/apps/dokploy/components/dashboard/settings/web-server.tsx + show-storage-actions.tsx + toggle-docker-cleanup.tsx
export { default as DockerCleanup } from "./DockerCleanup.svelte";
export type { DockerCleanupProps } from "./DockerCleanup.svelte";

// Cleanup action form — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/actions/show-storage-actions.tsx
export { default as CleanupForm } from "./CleanupForm.svelte";
export type { CleanupFormProps } from "./CleanupForm.svelte";

// Cleanup disk usage stats — maps to dokploy getDockerDiskUsage API
export { default as CleanupStats } from "./CleanupStats.svelte";
export type { CleanupStatsProps } from "./CleanupStats.svelte";

// Server settings panel with tabs — maps to dokploy/apps/dokploy/components/dashboard/settings/web-server.tsx
export { default as ServerSettings } from "./ServerSettings.svelte";
export type { ServerSettingsProps } from "./ServerSettings.svelte";

// General settings tab — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/handle-servers.tsx + validate-server.tsx
export { default as GeneralTab } from "./GeneralTab.svelte";
export type { GeneralTabProps } from "./GeneralTab.svelte";

// Network settings tab — maps to dokploy/apps/dokploy/components/dashboard/settings/web-server/manage-traefik-ports.tsx + update-server-ip.tsx
export { default as NetworkTab } from "./NetworkTab.svelte";
export type { NetworkTabProps } from "./NetworkTab.svelte";

// Docker settings tab — maps to dokploy/apps/dokploy/components/dashboard/settings/servers/show-docker-containers-modal.tsx + toggle-docker-cleanup.tsx
export { default as DockerTab } from "./DockerTab.svelte";
export type { DockerTabProps } from "./DockerTab.svelte";

// Server monitoring dashboard — maps to dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
export { default as ServerMonitoring } from "./ServerMonitoring.svelte";
export type { ServerMonitoringProps } from "./ServerMonitoring.svelte";

// Server charts grid (CPU, Memory, Disk, Network) — maps to Charts Grid section in show-paid-monitoring.tsx
export { default as ServerCharts } from "./ServerCharts.svelte";
export type { ServerChartsProps } from "./ServerCharts.svelte";

// SSH terminal for remote server — maps to dokploy/apps/dokploy/components/dashboard/settings/web-server/terminal.tsx
export { default as ServerTerminal } from "./ServerTerminal.svelte";
export type { ServerTerminalProps } from "./ServerTerminal.svelte";

// Terminal session manager (dialog with SSH terminal) — maps to dokploy/apps/dokploy/components/dashboard/settings/web-server/terminal-modal.tsx
export { default as TerminalSession } from "./TerminalSession.svelte";
export type { TerminalSessionProps } from "./TerminalSession.svelte";

// Swarm node management panel — maps to dokploy/apps/dokploy/components/dashboard/settings/cluster/nodes/show-nodes.tsx + swarm/monitoring-card.tsx
export { default as SwarmNodes } from "./SwarmNodes.svelte";
export type { SwarmNodesProps } from "./SwarmNodes.svelte";

// Individual swarm node card with status, role, resources — maps to dokploy/apps/dokploy/components/dashboard/swarm/details/details-card.tsx
export { default as NodeCard } from "./NodeCard.svelte";
export type { NodeCardProps } from "./NodeCard.svelte";

// Node detail dialog (JSON config viewer) — maps to dokploy/apps/dokploy/components/dashboard/settings/cluster/nodes/show-node-data.tsx
export { default as NodeDetail } from "./NodeDetail.svelte";
export type { NodeDetailProps } from "./NodeDetail.svelte";

// Individual stat card (icon, label, value, detail) — maps to Stats Cards section in show-paid-monitoring.tsx
// Also maps to monitoring cards in show-free-container-monitoring.tsx
export { default as StatCard } from "./StatCard.svelte";
export type { StatCardProps, StatCardVariant } from "./StatCard.svelte";

// Usage graph over time (SVG area chart with tooltip) — maps to cpu-chart.tsx, memory-chart.tsx, network-chart.tsx
export { default as UsageGraph } from "./UsageGraph.svelte";
export type { UsageGraphProps, DataPoint } from "./UsageGraph.svelte";

// Server statistics panel (stats cards + system info + usage graphs) — maps to show-paid-monitoring.tsx
export { default as ServerStats } from "./ServerStats.svelte";
export type { ServerStatsProps } from "./ServerStats.svelte";
