<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/servers/show-paid-monitoring.tsx
  //! (Data points and refresh interval Select controls — lines 156-201)
  //! Maps to: dokploy/apps/dokploy/components/dashboard/monitoring/paid/container/show-paid-container-monitoring.tsx
  //! (Data points and refresh interval Select controls — lines 134-183)
  //!
  //! Oxploy extension: Dokploy uses raw data-points counts and refresh-interval selects.
  //! Oxploy adds a higher-level TimeRangePicker abstraction that translates
  //! human-friendly time ranges (1h, 6h, 24h, 7d, 30d) into appropriate
  //! data-points / resolution parameters for the backend API.

  TimeRangePicker provides a horizontal button group for selecting a time range
  for historical stats viewing. Options: 1h, 6h, 24h, 7d, 30d.

  Visual parity: the button group style matches Dokploy's Select controls
  visual appearance — same text-sm text-muted-foreground label, same border
  and background treatment. The button-group approach is used because time
  range selection is a small, fixed set better served by toggle buttons than
  a dropdown.

  Props:
    value       — currently selected time range key
    onChange    — callback fired when the user picks a new range
-->

<script lang="ts">
	import { Button } from "$lib/components/ui/button";
	import { cn } from "$lib/utils.js";
	import Clock from "@lucide/svelte/icons/clock";

	// ── Types ────────────────────────────────────────────────────────────

	/** Available time range options for historical stats */
	export type TimeRange = "1h" | "6h" | "24h" | "7d" | "30d";

	export interface TimeRangePickerProps {
		/** Currently selected time range key */
		value: TimeRange;
		/** Callback fired when the user picks a new range */
		onChange: (range: TimeRange) => void;
		/** Optional additional CSS class */
		class?: string;
	}

	let { value, onChange, class: className }: TimeRangePickerProps = $props();

	// ── Constants ────────────────────────────────────────────────────────

	const TIME_RANGES: { key: TimeRange; label: string }[] = [
		{ key: "1h", label: "1h" },
		{ key: "6h", label: "6h" },
		{ key: "24h", label: "24h" },
		{ key: "7d", label: "7d" },
		{ key: "30d", label: "30d" },
	];
</script>

<!--
  Visual parity: matches Dokploy's monitoring header area style.
  The control sits inline with "Data points:" / "Refresh interval:" labels
  using text-sm text-muted-foreground. Button group uses the same border
  and background treatment as Dokploy's SelectTrigger components.
  flex items-center gap-2 for label + picker alignment.
-->
<div class={cn("flex items-center gap-2", className)}>
	<Clock class="h-4 w-4 text-muted-foreground" />
	<span class="text-sm text-muted-foreground">Range:</span>
	<div class="flex rounded-md border border-input overflow-hidden">
		{#each TIME_RANGES as range}
			<Button
				variant="ghost"
				size="sm"
				class={cn(
					"rounded-none h-8 px-3 text-xs font-medium border-0",
					"hover:bg-accent hover:text-accent-foreground",
					value === range.key
						? "bg-primary text-primary-foreground hover:bg-primary hover:text-primary-foreground"
						: "bg-transparent text-foreground",
				)}
				onclick={() => onChange(range.key)}
			>
				{range.label}
			</Button>
		{/each}
	</div>
</div>
