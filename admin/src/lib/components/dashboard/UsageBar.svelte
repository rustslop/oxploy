<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx
  //!          (CPU Usage, Memory Usage, Disk Space cards with <Progress> bars)
  //! Also references: dokploy/apps/dokploy/components/ui/progress.tsx (Progress component)
  //!
  //! Visual parity: matches Dokploy's Progress usage in monitoring pages exactly:
  //!   - Same "flex flex-col gap-2 w-full" container
  //!   - Same "text-sm text-muted-foreground" label text
  //!   - Same <Progress value={...} className="w-[100%]" /> bar
  //!   - Color coding derived from usage thresholds (green/yellow/red)
  //!
  //! Used in: ResourceUsage panel, server monitoring cards, container monitoring
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Progress } from "$lib/components/ui/progress";

	// ── Types ────────────────────────────────────────────────────────────

	/** Color coding variant based on usage thresholds */
	export type UsageBarVariant = "default" | "success" | "warning" | "danger";

	export interface UsageBarProps {
		/**
		 * Current usage value (0-100 percentage).
		 * When undefined or null, shows an indeterminate state.
		 */
		value?: number | null;
		/** Optional label text displayed above the bar (e.g. "Used: 45%") */
		label?: string;
		/** Optional secondary text shown after label (e.g. " / Limit: 8 GB") */
		subLabel?: string;
		/**
		 * Explicit variant override. When not provided, variant is auto-derived
		 * from the value: < 60% = success, 60-85% = warning, > 85% = danger.
		 */
		variant?: UsageBarVariant;
		/** Additional CSS class for the outer container */
		class?: string;
	}

	let {
		value,
		label,
		subLabel,
		variant: variantOverride,
		class: className,
	}: UsageBarProps = $props();

	// ── Computed ─────────────────────────────────────────────────────────

	let isIndeterminate = $derived(value === null || value === undefined);

	let clampedValue = $derived(
		isIndeterminate ? 0 : Math.min(Math.max(value ?? 0, 0), 100),
	);

	/**
	 * Auto-derive variant from value when not explicitly provided.
	 * Matches Dokploy's visual coding pattern:
	 *   - Green for healthy usage
	 *   - Yellow for moderate warning
	 *   - Red for critical usage
	 */
	let resolvedVariant = $derived(
		variantOverride ??
			(isIndeterminate
				? "default"
				: clampedValue < 60
					? "success"
					: clampedValue < 85
						? "warning"
						: "danger"),
	);

	let percentageDisplay = $derived(
		isIndeterminate ? "--" : `${Math.round(clampedValue)}%`,
	);

	// ── Variant indicator class map ──────────────────────────────────────
	// Dokploy uses bg-primary for all Progress bars. We add contextual
	// color coding via CSS custom property overrides on the indicator,
	// matching the threshold patterns in monitoring pages.

	const variantIndicatorClass: Record<UsageBarVariant, string> = {
		default: "[&>[data-slot=progress-indicator]]:bg-primary",
		success: "[&>[data-slot=progress-indicator]]:bg-green-500",
		warning: "[&>[data-slot=progress-indicator]]:bg-yellow-500",
		danger: "[&>[data-slot=progress-indicator]]:bg-destructive",
	};
</script>

<!--
  Visual parity: matches Dokploy's monitoring Progress usage exactly.
  Same structure as show-free-container-monitoring.tsx:
    <div class="flex flex-col gap-2 w-full">
      <span class="text-sm text-muted-foreground">Used: {value}%</span>
      <Progress value={value} class="w-[100%]" />
    </div>
-->
<div class={cn("flex flex-col gap-2 w-full", className)}>
	{#if label !== undefined || subLabel !== undefined}
		<span class="text-sm text-muted-foreground">
			{#if label}
				{label}
			{:else if !isIndeterminate}
				Used: {percentageDisplay}
			{/if}
			{#if subLabel}
				{subLabel}
			{/if}
		</span>
	{/if}

	<div class="flex items-center gap-3 w-full">
		<Progress
			value={isIndeterminate ? undefined : clampedValue}
			class={cn(
				"h-2 w-full",
				variantIndicatorClass[resolvedVariant],
			)}
		/>
		<span class="text-sm font-medium tabular-nums text-muted-foreground min-w-[3ch] text-right">
			{percentageDisplay}
		</span>
	</div>
</div>
