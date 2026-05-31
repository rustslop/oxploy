import { useQuery } from "$lib/api/use-query.svelte";
import { useMutation } from "$lib/api/use-mutation.svelte";
import { apiFetch } from "$lib/api/client";

// ── Container Metrics (Docker stats polling) ─────────────────────────────

export interface ContainerMetrics {
	container_id: string;
	name: string;
	cpu_percent: number;
	memory_bytes: number;
	memory_limit_bytes: number;
	network_rx_bytes: number;
	network_tx_bytes: number;
}

// ── Host Metrics (single snapshot) ───────────────────────────────────────

export interface HostMetrics {
	cpu_percent: number;
	memory_total_bytes: number;
	memory_used_bytes: number;
	disk_total_bytes: number;
	disk_used_bytes: number;
	uptime_secs: number;
}

// ── Server Metrics (time-series for paid monitoring) ─────────────────────
// Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
// SystemMetrics interface

export interface SystemMetrics {
	cpu: number;
	cpu_model: string;
	cpu_cores: number;
	cpu_physical_cores: number;
	cpu_speed: number;
	os: string;
	distro: string;
	kernel: string;
	arch: string;
	mem_used: number;
	mem_used_gb: number;
	mem_total: string;
	uptime: number;
	disk_used: number;
	total_disk: number;
	network_in: number;
	network_out: number;
	timestamp: string;
}

/** Data points option values matching Dokploy's DATA_POINTS_OPTIONS */
export type DataPointsOption = "50" | "200" | "500" | "800" | "1200" | "1600" | "2000" | "all";

/** Refresh interval option values matching Dokploy's REFRESH_INTERVALS */
export type RefreshIntervalOption = "5000" | "10000" | "20000" | "30000";

export interface ServerMetricsParams {
	serverId?: string;
	dataPoints: DataPointsOption;
}

export function useContainerMetrics() {
	return useQuery<ContainerMetrics[]>(
		() => apiFetch<ContainerMetrics[]>("/monitoring/containers"),
		30000,
	);
}

export function useHostMetrics() {
	return useQuery<HostMetrics>(
		() => apiFetch<HostMetrics>("/monitoring/host"),
		30000,
	);
}

/**
 * Fetches historical server metrics for the monitoring dashboard.
 * Maps to: dokploy server.getServerMetrics tRPC query
 */
export function useServerMetrics(
	params: ServerMetricsParams,
	refreshIntervalMs?: number,
) {
	const endpoint = params.serverId
		? `/servers/${params.serverId}/metrics?dataPoints=${params.dataPoints}`
		: `/monitoring/host/metrics?dataPoints=${params.dataPoints}`;

	return useQuery<SystemMetrics[]>(
		() => apiFetch<SystemMetrics[]>(endpoint),
		refreshIntervalMs,
	);
}

// ── Alert Configuration ──────────────────────────────────────────────────
// Maps to: dokploy monitoring alert configuration (Oxploy extension over Dokploy)

/** The metric being monitored by an alert rule */
export type AlertMetric =
	| "cpu_percent"
	| "memory_percent"
	| "disk_percent"
	| "network_in_bytes"
	| "network_out_bytes"
	| "container_cpu_percent"
	| "container_memory_percent"
	| "container_restart_count"
	| "uptime_secs"
	| "response_latency_ms"
	| "error_rate_percent";

/** Comparison operator for threshold evaluation */
export type AlertOperator = "gt" | "gte" | "lt" | "lte" | "eq";

/** Action to take when alert fires */
export type AlertAction =
	| "notify"
	| "restart_container"
	| "scale_up"
	| "scale_down"
	| "webhook";

/** Severity level for an alert */
export type AlertSeverity = "info" | "warning" | "critical";

/** The current state of an alert rule */
export type AlertRuleState = "active" | "paused" | "firing";

/** An alert rule configuration */
export interface AlertRule {
	id: string;
	name: string;
	description: string | null;
	metric: AlertMetric;
	operator: AlertOperator;
	threshold: number;
	duration_seconds: number;
	action: AlertAction;
	severity: AlertSeverity;
	state: AlertRuleState;
	/** Optional server ID — when set, alert applies to that server only */
	server_id: string | null;
	/** Optional application ID — when set, alert applies to that app only */
	application_id: string | null;
	/** Webhook URL for webhook action */
	webhook_url: string | null;
	/** Notification channel IDs to send alerts to */
	notification_ids: string[];
	/** Whether the alert rule is enabled */
	enabled: boolean;
	created_at: string;
	updated_at: string;
}

export interface CreateAlertRuleBody {
	name: string;
	description?: string;
	metric: AlertMetric;
	operator: AlertOperator;
	threshold: number;
	duration_seconds?: number;
	action: AlertAction;
	severity?: AlertSeverity;
	server_id?: string;
	application_id?: string;
	webhook_url?: string;
	notification_ids?: string[];
	enabled?: boolean;
}

export interface UpdateAlertRuleBody {
	name?: string;
	description?: string;
	metric?: AlertMetric;
	operator?: AlertOperator;
	threshold?: number;
	duration_seconds?: number;
	action?: AlertAction;
	severity?: AlertSeverity;
	server_id?: string | null;
	application_id?: string | null;
	webhook_url?: string | null;
	notification_ids?: string[];
	enabled?: boolean;
	state?: AlertRuleState;
}

// ── Alert History ────────────────────────────────────────────────────────

/** An alert event that has been triggered */
export interface AlertEvent {
	id: string;
	rule_id: string;
	rule_name: string;
	metric: AlertMetric;
	operator: AlertOperator;
	threshold: number;
	observed_value: number;
	severity: AlertSeverity;
	action: AlertAction;
	state: "firing" | "resolved";
	message: string;
	server_id: string | null;
	application_id: string | null;
	fired_at: string;
	resolved_at: string | null;
	created_at: string;
}

// ── Alert Query Hooks ────────────────────────────────────────────────────

export function useAlertRules() {
	return useQuery<AlertRule[]>(
		() => apiFetch<AlertRule[]>("/monitoring/alerts"),
	);
}

export function useAlertHistory(refreshIntervalMs?: number) {
	return useQuery<AlertEvent[]>(
		() => apiFetch<AlertEvent[]>("/monitoring/alerts/history"),
		refreshIntervalMs,
	);
}

export function useCreateAlertRule() {
	return useMutation<CreateAlertRuleBody, AlertRule>(
		(body) => apiFetch<AlertRule>("/monitoring/alerts", {
			method: "POST",
			body: JSON.stringify(body),
		}),
	);
}

export function useUpdateAlertRule() {
	return useMutation<{ id: string; body: UpdateAlertRuleBody }, AlertRule>(
		({ id, body }) => apiFetch<AlertRule>(`/monitoring/alerts/${id}`, {
			method: "PATCH",
			body: JSON.stringify(body),
		}),
	);
}

export function useDeleteAlertRule() {
	return useMutation<{ id: string }, void>(
		({ id }) => apiFetch<void>(`/monitoring/alerts/${id}`, { method: "DELETE" }),
	);
}

export function usePauseAlertRule() {
	return useMutation<{ id: string }, AlertRule>(
		({ id }) => apiFetch<AlertRule>(`/monitoring/alerts/${id}/pause`, { method: "POST" }),
	);
}

export function useResumeAlertRule() {
	return useMutation<{ id: string }, AlertRule>(
		({ id }) => apiFetch<AlertRule>(`/monitoring/alerts/${id}/resume`, { method: "POST" }),
	);
}

// ── Monitoring Settings (Metrics Config) ──────────────────────────────────
// Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/setup-monitoring.tsx

/** Threshold configuration for server alerts */
export interface MonitoringThresholds {
	/** CPU threshold percentage (0 = disabled) */
	cpu: number;
	/** Memory threshold percentage (0 = disabled) */
	memory: number;
}

/** Container monitoring service filter configuration */
export interface MonitoringServiceFilter {
	/** Service app names to include in monitoring */
	include: string[];
	/** Service app names to exclude from monitoring */
	exclude: string[];
}

/** Container-level monitoring configuration */
export interface ContainerMonitoringConfig {
	/** Refresh rate in seconds for container metrics polling */
	refreshRate: number;
	/** Service filter configuration */
	services: MonitoringServiceFilter;
}

/** Server-level monitoring configuration */
export interface ServerMonitoringConfig {
	/** Refresh rate in seconds for server metrics polling */
	refreshRate: number;
	/** Port for the metrics collection agent */
	port: number;
	/** Authentication token for metrics agent */
	token: string;
	/** Callback URL where metrics will be sent */
	urlCallback: string;
	/** Number of days to retain server metrics data */
	retentionDays: number;
	/** Alert threshold configuration */
	thresholds: MonitoringThresholds;
	/** Cron expression for metrics cleanup job */
	cronJob: string;
}

/** Full monitoring configuration (server + container) */
export interface MonitoringConfig {
	/** Server-level monitoring settings */
	server: ServerMonitoringConfig;
	/** Container-level monitoring settings */
	containers: ContainerMonitoringConfig;
}

/** Body for updating monitoring configuration */
export interface UpdateMonitoringConfigBody {
	/** Optional server ID — when provided, updates server-specific config */
	serverId?: string;
	/** The monitoring configuration to save */
	metricsConfig: MonitoringConfig;
}

// ── Monitoring Settings Query Hooks ───────────────────────────────────────

/**
 * Fetches monitoring configuration for the web server (global settings).
 * Maps to: dokploy admin.getWebServerSettings + api.settings.getWebServerSettings
 */
export function useWebServerMonitoringConfig() {
	return useQuery<{ metricsConfig: MonitoringConfig } | null>(
		() => apiFetch<{ metricsConfig: MonitoringConfig }>("/settings/monitoring"),
	);
}

/**
 * Fetches monitoring configuration for a specific server.
 * Maps to: dokploy server.one (with metricsConfig field)
 */
export function useServerMonitoringConfig(serverId: string) {
	return useQuery<{ metricsConfig: MonitoringConfig } | null>(
		() => apiFetch<{ metricsConfig: MonitoringConfig }>(`/servers/${serverId}/monitoring`),
	);
}

/**
 * Updates monitoring configuration (for either web server or a specific server).
 * Maps to: dokploy server.setupMonitoring / admin.setupMonitoring
 */
export function useUpdateMonitoringConfig() {
	return useMutation<UpdateMonitoringConfigBody, { ok: boolean }>(
		(vars) => {
			const endpoint = vars.serverId
				? `/servers/${vars.serverId}/monitoring`
				: "/settings/monitoring";
			return apiFetch<{ ok: boolean }>(endpoint, {
				method: "PUT",
				body: JSON.stringify(vars.metricsConfig),
			});
		},
	);
}
