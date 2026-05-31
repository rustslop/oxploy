<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/gpu-support.tsx (StatusRow component)
  //! Also references: dokploy/apps/dokploy/components/dashboard/settings/servers/validate-server.tsx (StatusRow usage)
  //! Used in: SystemHealth panel, server validation pages, setup verification

  Individual health metric indicator showing status with icon, label, and description.
  Visual parity: matches Dokploy's StatusRow exactly:
    - "flex items-center justify-between" row layout
    - "text-sm" label on left side
    - "text-sm text-green-500" / "text-sm text-red-500" description on right
    - CheckCircle2 "size-4 text-green-500" icon for healthy state
    - XCircle "size-4 text-red-500" icon for unhealthy state
    - Optional loading state with Loader2 "animate-spin"
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import CheckCircle2 from "@lucide/svelte/icons/circle-check";
	import XCircle from "@lucide/svelte/icons/circle-x";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import Minus from "@lucide/svelte/icons/minus";

	// ── Types ────────────────────────────────────────────────────────────

	/** Health status values for an individual service/metric */
	export type HealthStatus = "healthy" | "unhealthy" | "degraded" | "loading" | "unknown";

	export interface HealthIndicatorProps {
		/** Label for the health metric (e.g. "API Server", "PostgreSQL", "Docker", "Traefik") */
		label: string;
		/** Current health status */
		status: HealthStatus;
		/** Optional description text shown next to the status icon */
		description?: string;
		/** Optional icon component displayed in the row (defaults to status icon) */
		icon?: typeof CheckCircle2;
		/** Whether to show the status icon (default true) */
		showIcon?: boolean;
		/** Additional CSS class */
		class?: string;
	}

	let {
		label,
		status,
		description,
		icon,
		showIcon = true,
		class: className,
	}: HealthIndicatorProps = $props();

	// ── Computed ─────────────────────────────────────────────────────────

	type StatusConfig = {
		descriptionClass: string;
		iconComponent: typeof CheckCircle2;
		iconClass: string;
		defaultDescription: string;
	};

	const statusConfig: Record<HealthStatus, StatusConfig> = {
		healthy: {
			descriptionClass: "text-green-500",
			iconComponent: CheckCircle2,
			iconClass: "size-4 text-green-500",
			defaultDescription: "Healthy",
		},
		unhealthy: {
			descriptionClass: "text-red-500",
			iconComponent: XCircle,
			iconClass: "size-4 text-red-500",
			defaultDescription: "Unhealthy",
		},
		degraded: {
			descriptionClass: "text-yellow-500",
			iconComponent: Minus,
			iconClass: "size-4 text-yellow-500",
			defaultDescription: "Degraded",
		},
		loading: {
			descriptionClass: "text-muted-foreground",
			iconComponent: Loader2,
			iconClass: "size-4 text-muted-foreground animate-spin",
			defaultDescription: "Checking...",
		},
		unknown: {
			descriptionClass: "text-muted-foreground",
			iconComponent: Minus,
			iconClass: "size-4 text-muted-foreground",
			defaultDescription: "Unknown",
		},
	};

	let config = $derived(statusConfig[status]);

	let displayDescription = $derived(
		description ?? config.defaultDescription,
	);
</script>

<!--
  Visual parity: matches Dokploy's StatusRow from gpu-support.tsx exactly.
  Same "flex items-center justify-between" row layout,
  same "text-sm" label, same status icon + description on the right side.
-->
<div class={cn("flex items-center justify-between", className)}>
	<span class="text-sm">{label}</span>
	<div class="flex items-center gap-2">
		{#if showIcon}
			{@const Icon = icon ?? config.iconComponent}
			<span class={config.descriptionClass}>
				{displayDescription}
			</span>
			<Icon class={config.iconClass} />
		{:else if description}
			<span class="text-sm text-muted-foreground">{description}</span>
		{/if}
	</div>
</div>
