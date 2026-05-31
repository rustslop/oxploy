/**
 * Barrel exports for application components.
 * Maps to: dokploy/apps/dokploy/components/dashboard/application/
 */

// Deploy settings card — maps to dokploy/apps/dokploy/components/dashboard/application/general/show.tsx
export { default as GeneralSettings } from "./GeneralSettings.svelte";
export type { GeneralSettingsProps } from "./GeneralSettings.svelte";

// Application name update dialog — maps to dokploy/apps/dokploy/components/dashboard/application/update-application.tsx
export { default as AppNameForm } from "./AppNameForm.svelte";
export type { AppNameFormProps } from "./AppNameForm.svelte";

// Application description inline form — maps to update-application.tsx (description field)
export { default as AppDescriptionForm } from "./AppDescriptionForm.svelte";
export type { AppDescriptionFormProps } from "./AppDescriptionForm.svelte";

// Security credentials card — maps to dokploy/apps/dokploy/components/dashboard/application/advanced/security/show-security.tsx
export { default as SecurityHeaders } from "./SecurityHeaders.svelte";
export type { SecurityHeadersProps } from "./SecurityHeaders.svelte";

// Security credential create/edit dialog — maps to dokploy/apps/dokploy/components/dashboard/application/advanced/security/handle-security.tsx
export { default as SecurityForm } from "./SecurityForm.svelte";
export type { SecurityFormProps } from "./SecurityForm.svelte";

// xterm.js terminal with WebSocket — maps to dokploy/apps/dokploy/components/dashboard/docker/terminal/docker-terminal.tsx
// and dokploy/apps/dokploy/components/dashboard/settings/web-server/terminal.tsx
export { default as Terminal } from "./Terminal.svelte";
export type { TerminalProps } from "./Terminal.svelte";

// Terminal toolbar controls (clear, copy, font size, reconnect, shell selector)
// Extracted from Dokploy's terminal header area
export { default as TerminalToolbar } from "./TerminalToolbar.svelte";
export type { TerminalToolbarProps } from "./TerminalToolbar.svelte";

// Deployment history card — maps to dokploy/apps/dokploy/components/dashboard/application/deployments/show-deployments.tsx
export { default as DeploymentHistory } from "./DeploymentHistory.svelte";
export type { DeploymentHistoryProps } from "./DeploymentHistory.svelte";

// Individual deployment entry row — maps to show-deployments.tsx (deployment list items)
export { default as DeploymentRow } from "./DeploymentRow.svelte";
export type { DeploymentRowProps } from "./DeploymentRow.svelte";

// Real-time log viewer with WebSocket streaming — maps to
// dokploy/apps/dokploy/components/dashboard/docker/logs/docker-logs-id.tsx
// and dokploy/apps/dokploy/components/dashboard/application/logs/show.tsx
export { default as LogViewer } from "./LogViewer.svelte";
export type { LogViewerProps } from "./LogViewer.svelte";

// Individual log line with timestamp and color coding — maps to
// dokploy/apps/dokploy/components/dashboard/docker/logs/terminal-line.tsx
export { default as LogLineComponent } from "./LogLine.svelte";
export type { LogLineProps } from "./LogLine.svelte";

// Log filter bar (line count, time range, type, search) — maps to
// dokploy/apps/dokploy/components/dashboard/docker/logs/line-count-filter.tsx
// since-logs-filter.tsx, status-logs-filter.tsx
export { default as LogFilters } from "./LogFilters.svelte";
export type { LogFiltersProps } from "./LogFilters.svelte";

// Log utility types and helpers — maps to
// dokploy/apps/dokploy/components/dashboard/docker/logs/utils.ts
export type {
	LogType,
	LogVariant,
	TimeFilter,
	LogLine,
	LogStyle,
	LogPriorityOption,
} from "./log-utils.js";
export {
	parseLogs,
	getLogType,
	getLogTypeVariant,
	escapeRegExp,
	LINE_COUNT_OPTIONS,
	TIME_RANGES,
	LOG_PRIORITIES,
	CONTAINER_STATE_COLORS,
} from "./log-utils.js";
