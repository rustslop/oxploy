<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/status-tooltip.tsx
  //! Used in: deployments list, service pages, search command, preview deployments

  Status dot indicator with tooltip showing deployment status.
  Visual parity: matches Dokploy's StatusTooltip exactly — same size-3.5 dot,
  same colors per status (yellow for running, green for done, red for error,
  muted-foreground for idle/cancelled), same TooltipProvider + Tooltip pattern.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";

	// ── Types ────────────────────────────────────────────────────────────

	/** Deployment status values matching Dokploy's application.status */
	export type DeployStatusValue =
		| "running"
		| "error"
		| "done"
		| "idle"
		| "cancelled"
		| undefined
		| null;

	export interface StatusTooltipProps {
		/** Current deployment status */
		status: DeployStatusValue;
		/** Additional CSS class applied to the status dot */
		class?: string;
	}

	let { status, class: className }: StatusTooltipProps = $props();

	// ── Helpers ──────────────────────────────────────────────────────────

	type StatusConfig = {
		dotClass: string;
		label: string;
	};

	const statusMap: Record<string, StatusConfig> = {
		idle: {
			dotClass: "size-3.5 rounded-full bg-muted-foreground dark:bg-card",
			label: "Idle",
		},
		error: {
			dotClass: "size-3.5 rounded-full bg-destructive",
			label: "Error",
		},
		done: {
			dotClass: "size-3.5 rounded-full bg-green-500",
			label: "Done",
		},
		cancelled: {
			dotClass: "size-3.5 rounded-full bg-muted-foreground",
			label: "Cancelled",
		},
		running: {
			dotClass: "size-3.5 rounded-full bg-yellow-500",
			label: "Running",
		},
	};

	let config = $derived(statusMap[status ?? ""] ?? statusMap.idle);
</script>

<!--
  Visual parity: matches Dokploy's StatusTooltip exactly.
  Same TooltipProvider with delayDuration={0}, same Tooltip + TooltipTrigger wrapping
  the status dot div, same TooltipContent with align="center".
-->
<TooltipProvider delayDuration={0}>
	<Tooltip>
		<TooltipTrigger>
			<div class={cn(config.dotClass, className)} />
		</TooltipTrigger>
		<TooltipContent align="center">
			<span>{config.label}</span>
		</TooltipContent>
	</Tooltip>
</TooltipProvider>
