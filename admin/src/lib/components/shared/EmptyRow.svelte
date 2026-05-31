<!--
  //! Maps to: dokploy/apps/dokploy/components/proprietary/audit-logs/data-table.tsx (empty state)
  //! References: dokploy/apps/dokploy/components/dashboard/swarm/applications/data-table.tsx (empty state)
  //! Used in: all data tables when no rows match the current filter/search

  Empty state row that spans all columns with a centered message.
  Visual parity: matches Dokploy's data-table.tsx empty state exactly —
  same TableCell with colSpan, same h-24 text-center text-muted-foreground,
  same "No results." default message.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { TableCell, TableRow } from "$lib/components/ui/table";
	import Inbox from "@lucide/svelte/icons/inbox";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface EmptyRowProps {
		/** Number of columns to span */
		colSpan: number;
		/** Message to display (default "No results.", matches Dokploy) */
		message?: string;
		/** Optional description text below the main message */
		description?: string;
		/** Whether to show the Inbox icon (default true) */
		showIcon?: boolean;
		/** Additional CSS class for the cell */
		class?: string;
		/** Custom content snippet (overrides default message/icon) */
		children?: Snippet;
	}

	let {
		colSpan,
		message = "No results.",
		description,
		showIcon = true,
		class: className,
		children,
	}: EmptyRowProps = $props();
</script>

<!--
  Visual parity: matches Dokploy's data-table.tsx empty state exactly.
  Same TableCell with colSpan, same h-24 text-center text-muted-foreground.
  Adds an optional Inbox icon above the message for better visual hierarchy
  (consistent with Dokploy's general empty state patterns).
-->
<TableRow>
	<TableCell
		colspan={colSpan}
		class={cn("h-24 text-center text-muted-foreground", className)}
	>
		{#if children}
			{@render children()}
		{:else}
			<div class="flex flex-col items-center justify-center gap-2">
				{#if showIcon}
					<Inbox class="size-8 text-muted-foreground/50" />
				{/if}
				<span class="text-sm font-medium">{message}</span>
				{#if description}
					<span class="text-xs text-muted-foreground">{description}</span>
				{/if}
			</div>
		{/if}
	</TableCell>
</TableRow>
