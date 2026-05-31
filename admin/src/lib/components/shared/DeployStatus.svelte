<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/deployments/show-deployments.tsx
  //! Also references: dokploy/apps/dokploy/components/shared/status-tooltip.tsx
  //! Used in: deployments list, service cards, preview deployments, search command results

  Deployment status badge showing running/building/failed/cancelled/done/idle states.
  Visual parity: matches Dokploy's deployment status display exactly —
  same StatusTooltip dot for compact mode, same Badge with variant for full mode,
  same color mapping (green=done, yellow=running, red/error=error, muted=idle/cancelled).
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";
	import StatusTooltip, {
		type DeployStatusValue,
	} from "./StatusTooltip.svelte";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import CheckCircle2 from "@lucide/svelte/icons/circle-check";
	import XCircle from "@lucide/svelte/icons/circle-x";
	import Ban from "@lucide/svelte/icons/ban";
	import MinusCircle from "@lucide/svelte/icons/minus-circle";

	// ── Types ────────────────────────────────────────────────────────────

	export type DeployStatusType = Extract<DeployStatusValue, string>;

	export interface DeployStatusProps {
		/** Current deployment status */
		status: DeployStatusValue;
		/** Display mode: "badge" shows full badge with label, "dot" shows StatusTooltip dot only */
		mode?: "badge" | "dot";
		/** Show icon alongside badge label (default false) */
		showIcon?: boolean;
		/** Additional CSS class */
		class?: string;
	}

	let {
		status,
		mode = "badge",
		showIcon = false,
		class: className,
	}: DeployStatusProps = $props();

	// ── Status configuration (matches Dokploy's color mapping exactly) ──

	type StatusInfo = {
		variant: "default" | "secondary" | "destructive" | "outline" | "green" | "yellow" | "red" | "blue" | "orange" | "blank";
		label: string;
		icon: typeof Loader2;
	};

	const statusConfig: Record<string, StatusInfo> = {
		running: {
			variant: "yellow",
			label: "Running",
			icon: Loader2,
		},
		done: {
			variant: "green",
			label: "Done",
			icon: CheckCircle2,
		},
		error: {
			variant: "red",
			label: "Failed",
			icon: XCircle,
		},
		idle: {
			variant: "secondary",
			label: "Idle",
			icon: MinusCircle,
		},
		cancelled: {
			variant: "blank",
			label: "Cancelled",
			icon: Ban,
		},
	};

	let config = $derived(statusConfig[status ?? ""] ?? statusConfig.idle);
</script>

{#if mode === "dot"}
	<!--
	  Visual parity: matches Dokploy's StatusTooltip usage in deployment lists exactly.
	-->
	<StatusTooltip {status} class={className} />
{:else}
	<!--
	  Visual parity: matches Dokploy's Badge variant={badgeStateColor()} in
	  swarm applications columns exactly. Same variant mapping, same label display.
	-->
	<Badge variant={config.variant} class={cn("gap-1", className)}>
		{#if showIcon}
			{@const Icon = config.icon}
			<Icon
				class={cn(
					"size-3.5",
					status === "running" && "animate-spin",
				)}
			/>
		{/if}
		{config.label}
	</Badge>
{/if}
