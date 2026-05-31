<!--
  //! Maps to: dokploy/apps/dokploy/components/proprietary/audit-logs/columns.tsx (header pattern)
  //! References: dokploy/apps/dokploy/components/dashboard/swarm/applications/columns.tsx (header pattern)
  //! Used in: all TanStack Table column definitions that support sorting

  Sortable column header button with ascending/descending/neutral indicators.
  Visual parity: matches Dokploy's columns.tsx header pattern exactly —
  same Button variant="ghost" with onclick toggleSorting,
  same ArrowUpDown icon (ml-2 h-4 w-4) for sortable columns.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import ArrowUp from "@lucide/svelte/icons/arrow-up";
	import ArrowDown from "@lucide/svelte/icons/arrow-down";
	import ArrowUpDown from "@lucide/svelte/icons/arrow-up-down";

	// ── Types ────────────────────────────────────────────────────────────

	export type SortDirection = false | "asc" | "desc";

	export interface ColumnHeaderProps {
		/** Column title text */
		title: string;
		/** Current sort direction: false = unsorted, "asc" = ascending, "desc" = descending */
		sortDirection?: SortDirection;
		/** Whether the column supports sorting (default true) */
		sortable?: boolean;
		/** Callback when the header is clicked to toggle sort */
		onSort?: () => void;
		/** Additional CSS class */
		class?: string;
	}

	let {
		title,
		sortDirection = false,
		sortable = true,
		onSort,
		class: className,
	}: ColumnHeaderProps = $props();

	function handleClick() {
		onSort?.();
	}
</script>

<!--
  Visual parity: matches Dokploy's columns.tsx header pattern exactly.
  Same Button variant="ghost" with ArrowUpDown icon at ml-2 h-4 w-4.
  When sortable and unsorted: shows ArrowUpDown (neutral).
  When sorted asc: shows ArrowUp.
  When sorted desc: shows ArrowDown.
-->
{#if sortable}
	<Button
		variant="ghost"
		onclick={handleClick}
		class={cn("h-auto p-0 font-medium hover:bg-transparent", className)}
	>
		{title}
		{#if sortDirection === "asc"}
			<ArrowUp class="ml-2 h-4 w-4" />
		{:else if sortDirection === "desc"}
			<ArrowDown class="ml-2 h-4 w-4" />
		{:else}
			<ArrowUpDown class="ml-2 h-4 w-4" />
		{/if}
	</Button>
{:else}
	<span class={cn("font-medium", className)}>
		{title}
	</span>
{/if}
