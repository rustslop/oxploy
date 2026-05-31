/**
 * Barrel exports for dashboard components.
 * Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx
 * And:     dokploy/apps/dokploy/components/dashboard/monitoring/
 * And:     dokploy/apps/dokploy/components/dashboard/swarm/containers/summary-cards.tsx
 * And:     dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx
 * And:     dokploy/apps/dokploy/components/dashboard/application/deployments/
 * And:     dokploy/apps/dokploy/components/dashboard/settings/servers/show-servers.tsx
 */

// ── Main dashboard layout ────────────────────────────────────────────
export { default as DashboardOverview } from "./DashboardOverview.svelte";
export type { DashboardOverviewProps } from "./DashboardOverview.svelte";

export { default as WelcomePanel } from "./WelcomePanel.svelte";
export type { WelcomePanelProps } from "./WelcomePanel.svelte";

// ── Stat cards ───────────────────────────────────────────────────────
export { default as StatCard } from "./StatCard.svelte";
export type { StatCardProps, StatCardVariant, TrendDirection } from "./StatCard.svelte";

export { default as StatsCards } from "./StatsCards.svelte";
export type { StatsCardsProps } from "./StatsCards.svelte";

export { default as StatusListCard } from "./StatusListCard.svelte";
export type { StatusListCardProps, StatusItem } from "./StatusListCard.svelte";

// ── Server cards ─────────────────────────────────────────────────────
export { default as ServerCard } from "./ServerCard.svelte";
export type { ServerCardProps, ServerCardData, ServerStatus } from "./ServerCard.svelte";

export { default as ServerStatusGrid } from "./ServerStatusGrid.svelte";
export type { ServerStatusGridProps } from "./ServerStatusGrid.svelte";

// ── Deployment list ──────────────────────────────────────────────────
export { default as DeploymentCard } from "./DeploymentCard.svelte";
export type { DeploymentCardProps, DeploymentServiceInfo } from "./DeploymentCard.svelte";

export { default as RecentDeployments } from "./RecentDeployments.svelte";
export type { RecentDeploymentsProps } from "./RecentDeployments.svelte";

// ── Actions ──────────────────────────────────────────────────────────
export { default as ActionButton } from "./ActionButton.svelte";
export type { ActionButtonProps } from "./ActionButton.svelte";

export { default as QuickActions } from "./QuickActions.svelte";
export type { QuickAction, QuickActionsProps } from "./QuickActions.svelte";

// ── Resource usage ───────────────────────────────────────────────────
export { default as UsageBar } from "./UsageBar.svelte";
export type { UsageBarProps, UsageBarVariant } from "./UsageBar.svelte";

export { default as ResourceUsage } from "./ResourceUsage.svelte";
export type { ResourceUsageProps, ResourceMetric } from "./ResourceUsage.svelte";

// ── Activity feed ────────────────────────────────────────────────────
export { default as ActivityFeed } from "./ActivityFeed.svelte";
export type { ActivityFeedProps } from "./ActivityFeed.svelte";

export { default as ActivityItem } from "./ActivityItem.svelte";
export type { ActivityItemProps } from "./ActivityItem.svelte";

// ── System health ────────────────────────────────────────────────────
export { default as HealthIndicator } from "./HealthIndicator.svelte";
export type { HealthIndicatorProps, HealthStatus } from "./HealthIndicator.svelte";

export { default as SystemHealth } from "./SystemHealth.svelte";
export type { SystemHealthProps, ServiceHealth, SystemHealthResponse } from "./SystemHealth.svelte";

// ── Setup wizard ──────────────────────────────────────────────────────
export { default as SetupWizard } from "./SetupWizard.svelte";
export type { SetupWizardProps, WizardStep } from "./SetupWizard.svelte";

export { default as SetupStep } from "./SetupStep.svelte";
export type { SetupStepProps, SetupStepStatus } from "./SetupStep.svelte";
