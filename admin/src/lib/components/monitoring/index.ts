/**
 * Monitoring components barrel export.
 *
 * Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/
 *
 * Components:
 * - ContainerList: Container selector with status badges and restart
 * - ContainerStats: Container stats table with CPU%, memory, network I/O
 * - AlertConfig: Alert configuration panel with list of configured alert rules
 * - AlertForm: Add/edit alert form with metric, threshold, action fields
 * - AlertHistory: Alert history log table displaying fired and resolved alerts
 * - NetworkMonitor: Network I/O monitoring panel with current stats and chart
 * - NetworkChart: Network throughput line chart with in/out data
 * - CpuChart: CPU usage area chart (free-tier + paid-tier data formats)
 * - CpuMonitor: CPU usage monitoring panel with progress bar and real-time chart
 */

export { default as ContainerList } from "./ContainerList.svelte";
export { default as ContainerStats } from "./ContainerStats.svelte";

// CPU usage chart — maps to dokploy/apps/dokploy/components/dashboard/monitoring/free/container/docker-cpu-chart.tsx
// and dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/container-cpu-chart.tsx
export { default as CpuChart } from "./CpuChart.svelte";
export type { CpuChartProps } from "./CpuChart.svelte";

// CPU usage monitoring panel — maps to the CPU Usage Card in
// dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
export { default as CpuMonitor } from "./CpuMonitor.svelte";
export type { CpuMonitorProps } from "./CpuMonitor.svelte";

export { default as AlertConfig } from "./AlertConfig.svelte";
export type { AlertConfigProps } from "./AlertConfig.svelte";

export { default as AlertForm } from "./AlertForm.svelte";
export type { AlertFormProps } from "./AlertForm.svelte";

export { default as AlertHistory } from "./AlertHistory.svelte";
export type { AlertHistoryProps } from "./AlertHistory.svelte";

export { default as NetworkMonitor } from "./NetworkMonitor.svelte";
export type { NetworkMonitorProps } from "./NetworkMonitor.svelte";

export { default as NetworkChart } from "./NetworkChart.svelte";
export type { NetworkChartProps } from "./NetworkChart.svelte";

// Memory monitoring — maps to dokploy memory charts (free + paid + server)
export { default as MemoryMonitor } from "./MemoryMonitor.svelte";
export type { MemoryMonitorProps } from "./MemoryMonitor.svelte";
export { default as MemoryChart } from "./MemoryChart.svelte";
export type { MemoryChartProps, ContainerMemoryMetric } from "./MemoryChart.svelte";

export { default as MonitoringSettings } from "./MonitoringSettings.svelte";
export type { MonitoringSettingsProps } from "./MonitoringSettings.svelte";

export { default as ThresholdForm } from "./ThresholdForm.svelte";
export type { ThresholdFormProps } from "./ThresholdForm.svelte";

export { default as DockerDiskUsageChart } from "./DockerDiskUsageChart.svelte";

// TimeRangePicker — Oxploy extension: time range selection for historical stats (1h, 6h, 24h, 7d, 30d)
export { default as TimeRangePicker } from "./TimeRangePicker.svelte";
export type { TimeRangePickerProps, TimeRange } from "./TimeRangePicker.svelte";

// StatsHistory — historical stats viewer with time range picker
// Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
// and dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/show-paid-container-monitoring.tsx
export { default as StatsHistory } from "./StatsHistory.svelte";
export type { StatsHistoryProps, MonitoringMode } from "./StatsHistory.svelte";
