<!--
  //! Maps to: dokploy/apps/dokploy/components/proprietary/audit-logs/data-table.tsx (pagination section)
  //! References: dokploy/apps/dokploy/components/dashboard/swarm/applications/data-table.tsx (pagination)
  //! Used in: all data table views (audit logs, swarm apps, users, etc.)

  Standalone pagination control for data tables.
  Visual parity: matches Dokploy's audit-logs/data-table.tsx pagination exactly —
  same "flex items-center justify-between text-sm text-muted-foreground" container,
  same "Rows per page" Select (w-[80px] h-8),
  same "Page X of Y" display,
  same Previous/Next Button pair (variant="outline" size="sm").
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue,
	} from "$lib/components/ui/select";

	// ── Types ────────────────────────────────────────────────────────────

	/** Standard page size options, matching Dokploy's audit-logs/data-table.tsx */
	const DEFAULT_PAGE_SIZE_OPTIONS = [10, 25, 50, 100, 200];

	export interface DataTablePaginationProps {
		/** Total number of rows across all pages */
		totalRows: number;
		/** Current zero-based page index */
		pageIndex: number;
		/** Number of rows per page */
		pageSize: number;
		/** Callback when the page changes (receives zero-based page index) */
		onPageChange: (pageIndex: number) => void;
		/** Callback when page size changes */
		onPageSizeChange: (pageSize: number) => void;
		/** Available page size options (defaults to [10, 25, 50, 100, 200]) */
		pageSizeOptions?: number[];
		/** Total row label (defaults to "entry"/"entries") */
		rowLabel?: string;
		/** Whether to hide the page size selector (default false) */
		hidePageSizeSelector?: boolean;
		/** Additional CSS class */
		class?: string;
	}

	let {
		totalRows,
		pageIndex,
		pageSize,
		onPageChange,
		onPageSizeChange,
		pageSizeOptions = DEFAULT_PAGE_SIZE_OPTIONS,
		rowLabel = "entry",
		hidePageSizeSelector = false,
		class: className,
	}: DataTablePaginationProps = $props();

	// ── Derived values ──────────────────────────────────────────────────

	let pageCount = $derived(Math.max(1, Math.ceil(totalRows / pageSize)));
	let canPrevious = $derived(pageIndex > 0);
	let canNext = $derived(pageIndex + 1 < pageCount);
	let startRow = $derived(totalRows === 0 ? 0 : pageIndex * pageSize + 1);
	let endRow = $derived(Math.min((pageIndex + 1) * pageSize, totalRows));

	function handlePageSizeChange(value: string) {
		onPageSizeChange(Number(value));
	}
</script>

<!--
  Visual parity: matches Dokploy's audit-logs/data-table.tsx pagination section exactly.
  Same "flex items-center justify-between text-sm text-muted-foreground" layout,
  same "Rows per page" Select with w-[80px] h-8 trigger,
  same "Page X of Y" text with whitespace-nowrap,
  same Previous/Next buttons (variant="outline" size="sm").
-->
<div class={cn("flex items-center justify-between text-sm text-muted-foreground", className)}>
	<span>
		{startRow}–{endRow} of {totalRows} {totalRows === 1 ? rowLabel : `${rowLabel}s`}
	</span>

	<div class="flex items-center gap-3">
		{#if !hidePageSizeSelector}
			<!--
			  Visual parity: matches Dokploy's "Rows per page" Select exactly.
			  Same "flex items-center gap-2" container, same w-[80px] h-8 trigger.
			-->
			<div class="flex items-center gap-2">
				<span class="text-sm whitespace-nowrap">Rows per page</span>
				<Select value={String(pageSize)} onValueChange={handlePageSizeChange}>
					<SelectTrigger class="w-[80px] h-8">
						<SelectValue />
					</SelectTrigger>
					<SelectContent>
						{#each pageSizeOptions as size (size)}
							<SelectItem value={String(size)}>
								{size}
							</SelectItem>
						{/each}
					</SelectContent>
				</Select>
			</div>
		{/if}

		<span class="whitespace-nowrap">
			Page {pageIndex + 1} of {pageCount}
		</span>

		<!--
		  Visual parity: matches Dokploy's Previous/Next buttons exactly.
		  Same variant="outline" size="sm", same disabled state handling.
		-->
		<div class="flex gap-2">
			<Button
				variant="outline"
				size="sm"
				disabled={!canPrevious}
				onclick={() => onPageChange(pageIndex - 1)}
			>
				Previous
			</Button>
			<Button
				variant="outline"
				size="sm"
				disabled={!canNext}
				onclick={() => onPageChange(pageIndex + 1)}
			>
				Next
			</Button>
		</div>
	</div>
</div>
