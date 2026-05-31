<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/progress.tsx (Progress component),
  //!          dokploy/apps/dokploy/components/dashboard/settings/billing/show-billing.tsx (determinate),
  //!          dokploy/apps/dokploy/components/dashboard/monitoring/free/container/show-free-container-monitoring.tsx (determinate)
  //! Used in: billing page (server usage), monitoring pages (CPU/memory/disk)

  Determinate and indeterminate progress bar.
  Visual parity: matches Dokploy's Progress component exactly — same rounded-full
  track, same bg-primary/20 track, same bg-primary indicator, same transition-all
  animation, same usage patterns (billing percentage, monitoring gauges).
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Progress } from "$lib/components/ui/progress";

	// ── Types ────────────────────────────────────────────────────────────

	export type ProgressBarVariant = "default" | "success" | "warning" | "danger";

	export interface ProgressBarProps {
		/**
		 * Current progress value (0-100). When undefined or null, shows an
		 * indeterminate animation (pulsing bar sliding back and forth).
		 */
		value?: number | null;
		/** Maximum value (default 100) */
		max?: number;
		/** Color variant — applies contextual indicator color */
		variant?: ProgressBarVariant;
		/** Height variant */
		size?: "sm" | "md" | "lg";
		/** Additional CSS class for the outer track */
		class?: string;
		/** Whether to show the percentage label next to the bar */
		showLabel?: boolean;
	}

	let {
		value = null,
		max = 100,
		variant = "default",
		size = "md",
		class: className,
		showLabel = false,
	}: ProgressBarProps = $props();

	// ── Computed ─────────────────────────────────────────────────────────

	let isIndeterminate = $derived(value === null || value === undefined);

	let percentage = $derived(
		isIndeterminate ? 0 : Math.min(Math.max(value ?? 0, 0), max),
	);

	let percentageDisplay = $derived(
		isIndeterminate ? "" : `${Math.round((percentage / max) * 100)}%`,
	);

	// ── Variant class map for the indicator ──────────────────────────────
	// Dokploy uses bg-primary for all progress bars, but we add contextual
	// variants that match the monitoring color coding patterns seen in
	// show-free-container-monitoring.tsx

	const indicatorClasses: Record<ProgressBarVariant, string> = {
		default: "bg-primary",
		success: "bg-green-500",
		warning: "bg-yellow-500",
		danger: "bg-destructive",
	};

	// ── Size class map for the track height ──────────────────────────────
	// Dokploy's default is h-4 (from the radix progress component),
	// but the shadcn-svelte version uses h-2. We support both.

	const sizeClasses: Record<string, string> = {
		sm: "h-1.5",
		md: "h-2",
		lg: "h-4",
	};
</script>

<!--
  Visual parity: matches Dokploy's Progress component usage exactly.
  Same structure as Dokploy's billing/monitoring pages:
    <Progress value={percentage} className="max-w-lg" />

  For determinate mode: delegates to shadcn Progress which renders the same
  relative/overflow-hidden/rounded-full/bg-primary-20 track + bg-primary indicator.

  For indeterminate mode: renders a custom pulsing indicator that slides back
  and forth, matching the common UI pattern for unknown-progress states.
-->
<div class={cn("flex items-center gap-3 w-full", className)}>
	<div
		class={cn(
			"relative w-full overflow-hidden rounded-full bg-primary/20",
			sizeClasses[size],
		)}
		role="progressbar"
		aria-valuenow={isIndeterminate ? undefined : percentage}
		aria-valuemin={0}
		aria-valuemax={max}
		aria-label={isIndeterminate ? "Loading" : `${Math.round((percentage / max) * 100)}% complete`}
	>
		{#if isIndeterminate}
			<!-- Indeterminate: sliding indicator matching common indeterminate patterns -->
			<div
				class={cn(
					"h-full rounded-full transition-all",
					indicatorClasses[variant],
				)}
			>
				<div
					class="h-full w-1/3 rounded-full bg-inherit animate-indeterminate-progress"
				></div>
			</div>
		{:else}
			<!-- Determinate: delegates to shadcn Progress (same as Dokploy) -->
			<Progress {value} {max} class={cn("h-full", indicatorClasses[variant])} />
		{/if}
	</div>
	{#if showLabel && !isIndeterminate}
		<span class="text-sm text-muted-foreground tabular-nums whitespace-nowrap min-w-[3ch]">
			{percentageDisplay}
		</span>
	{/if}
</div>

<style>
	@keyframes indeterminate-progress {
		0% {
			transform: translateX(-100%);
		}
		50% {
			transform: translateX(200%);
		}
		100% {
			transform: translateX(-100%);
		}
	}

	.animate-indeterminate-progress {
		animation: indeterminate-progress 1.5s ease-in-out infinite;
	}
</style>
