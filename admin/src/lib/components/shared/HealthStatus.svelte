<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/web-server/update-webserver.tsx (ServiceStatusItem)
  //! Also references: dokploy/apps/dokploy/components/dashboard/swarm/details/details-card.tsx (node status dot)
  //! Used in: infrastructure health check, node status cards, service health indicators

  Health status indicator showing healthy/unhealthy/unknown state.
  Visual parity: matches Dokploy's ServiceStatusItem exactly — same icon pattern
  (CheckCircle2 green for healthy, XCircle red for unhealthy), same gap-2 flex layout,
  same text-sm font-medium styling. Also matches node status dot pattern
  (h-2.5 w-2.5 rounded-full bg-green-500/bg-red-500).
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";
	import CheckCircle2 from "@lucide/svelte/icons/circle-check";
	import XCircle from "@lucide/svelte/icons/circle-x";
	import HelpCircle from "@lucide/svelte/icons/circle-help";

	// ── Types ────────────────────────────────────────────────────────────

	/** Health status values matching Dokploy's ServiceStatus */
	export type HealthStatusValue = "healthy" | "unhealthy" | "unknown";

	export interface HealthStatusProps {
		/** Current health status */
		status: HealthStatusValue;
		/** Display mode: "full" shows icon + label, "dot" shows status dot only, "badge" shows badge */
		mode?: "full" | "dot" | "badge";
		/** Optional message shown alongside status (e.g. error message for unhealthy) */
		message?: string;
		/** Additional CSS class */
		class?: string;
	}

	let {
		status,
		mode = "full",
		message,
		class: className,
	}: HealthStatusProps = $props();

	// ── Status configuration (matches Dokploy exactly) ──────────────────

	type HealthConfig = {
		icon: typeof CheckCircle2;
		iconClass: string;
		dotClass: string;
		badgeVariant: "green" | "red" | "secondary";
		label: string;
	};

	const healthConfig: Record<HealthStatusValue, HealthConfig> = {
		healthy: {
			icon: CheckCircle2,
			iconClass: "text-green-500",
			dotClass: "bg-green-500",
			badgeVariant: "green",
			label: "Healthy",
		},
		unhealthy: {
			icon: XCircle,
			iconClass: "text-red-500",
			dotClass: "bg-red-500",
			badgeVariant: "red",
			label: "Unhealthy",
		},
		unknown: {
			icon: HelpCircle,
			iconClass: "text-muted-foreground",
			dotClass: "bg-muted-foreground",
			badgeVariant: "secondary",
			label: "Unknown",
		},
	};

	let config = $derived(healthConfig[status]);
</script>

{#if mode === "dot"}
	<!--
	  Visual parity: matches Dokploy's node status dot in details-card.tsx exactly.
	  Same h-2.5 w-2.5 rounded-full bg-green-500 / bg-red-500 pattern.
	-->
	<div
		class={cn("h-2.5 w-2.5 rounded-full", config.dotClass, className)}
		aria-label={config.label}
		role="status"
	/>
{:else if mode === "badge"}
	<!--
	  Visual parity: matches Dokploy's Badge variant="green"/"red" pattern
	  in monitoring-card.tsx and details-card.tsx exactly.
	-->
	<Badge variant={config.badgeVariant} class={className}>
		{config.label}
	</Badge>
{:else}
	<!--
	  Visual parity: matches Dokploy's ServiceStatusItem in update-webserver.tsx exactly.
	  Same flex items-center gap-2 layout, same CheckCircle2/XCircle icon with
	  same color classes, same text-sm font-medium label, same muted-foreground message.
	-->
	<div class={cn("flex items-center gap-2", className)}>
		{@const Icon = config.icon}
		<Icon class={cn("h-4 w-4", config.iconClass)} />
		<span class="text-sm font-medium">{config.label}</span>
		{#if message && status === "unhealthy"}
			<span class="text-xs text-muted-foreground">— {message}</span>
		{/if}
	</div>
{/if}
