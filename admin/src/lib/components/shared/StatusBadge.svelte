<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/logs/show.tsx (badgeStateColor)
  //! Used in: container lists, service status, docker terminal, swarm applications columns

  Colored badge for service/container status display.
  Visual parity: matches Dokploy's badgeStateColor + Badge usage exactly —
  same variant mapping (green for running/ready, red for exited/shutdown,
  blue for accepted/created, default fallback), same Badge component rendering.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";

	// ── Types ────────────────────────────────────────────────────────────

	/**
	 * Badge variant matching Dokploy's custom badge variants.
	 * These correspond to the extended badge variants in our UI library.
	 */
	export type StatusBadgeVariant =
		| "default"
		| "secondary"
		| "destructive"
		| "outline"
		| "red"
		| "yellow"
		| "orange"
		| "green"
		| "blue"
		| "blank";

	/**
	 * Container/service state values matching Dokploy's container states.
	 * Maps to badgeStateColor() in dokploy/components/dashboard/application/logs/show.tsx
	 */
	export type ContainerState =
		| "running"
		| "ready"
		| "exited"
		| "shutdown"
		| "accepted"
		| "created"
		| "paused"
		| "restarting"
		| "dead"
		| "removing"
		| string;

	export interface StatusBadgeProps {
		/** Container/service state — automatically maps to badge variant */
		state?: ContainerState;
		/** Explicit variant override (takes precedence over state mapping) */
		variant?: StatusBadgeVariant;
		/** Display label (defaults to capitalized state if not provided) */
		label?: string;
		/** Additional CSS class */
		class?: string;
	}

	let {
		state,
		variant: variantOverride,
		label,
		class: className,
	}: StatusBadgeProps = $props();

	// ── State-to-variant mapping (matches Dokploy badgeStateColor exactly) ──

	function stateToVariant(state: ContainerState | undefined): StatusBadgeVariant {
		if (!state) return "default";
		switch (state) {
			case "running":
			case "ready":
				return "green";
			case "exited":
			case "shutdown":
				return "red";
			case "accepted":
			case "created":
				return "blue";
			case "paused":
				return "yellow";
			case "restarting":
				return "orange";
			case "dead":
				return "destructive";
			default:
				return "default";
		}
	}

	let resolvedVariant = $derived(variantOverride ?? stateToVariant(state));
	let displayLabel = $derived(label ?? (state ? state.charAt(0).toUpperCase() + state.slice(1) : ""));
</script>

<!--
  Visual parity: matches Dokploy's Badge variant={badgeStateColor(container.state)} exactly.
  Same Badge component with dynamic variant, same capitalized state display.
-->
<Badge variant={resolvedVariant} class={cn(className)}>
	{displayLabel}
</Badge>
