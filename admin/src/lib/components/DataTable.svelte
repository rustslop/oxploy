<script lang="ts" generics="TData extends RowData">
	import {
		createTable,
		createSortedRowModel,
		createFilteredRowModel,
		createPaginatedRowModel,
		FlexRender,
		rowSortingFeature,
		rowPaginationFeature,
		globalFilteringFeature,
		tableFeatures,
		sortFns,
		filterFns,
		type SortingState,
		type PaginationState,
		type ColumnDef,
		type RowData,
	} from "@tanstack/svelte-table";
	import {
		Table,
		TableBody,
		TableCell,
		TableHead,
		TableHeader,
		TableRow,
	} from "$lib/components/ui/table";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { cn } from "$lib/utils.js";
	import {
		ChevronLeft,
		ChevronRight,
		ChevronsLeft,
		ChevronsRight,
		ArrowUpDown,
		ArrowUp,
		ArrowDown,
		Search,
	} from "lucide-svelte";

	let {
		columns,
		data,
		searchKeys = [] as string[],
		pageSize = 10,
		searchable = true,
		searchPlaceholder = "Search...",
		loading = false,
		emptyMessage = "No data found.",
		class: className,
	}: {
		columns: ColumnDef<any, any>[];
		data: TData[];
		searchKeys?: string[];
		pageSize?: number;
		searchable?: boolean;
		searchPlaceholder?: string;
		loading?: boolean;
		emptyMessage?: string;
		class?: string;
	} = $props();

	// ── External state managed with Svelte 5 runes ─────────────────────

	let sorting = $state<SortingState>([]);
	let globalFilter = $state("");
	let pagination = $state<PaginationState>({
		pageIndex: 0,
		pageSize,
	});

	// ── Features & row models ───────────────────────────────────────────

	const _features = tableFeatures({
		rowSortingFeature,
		rowPaginationFeature,
		globalFilteringFeature,
	});

	// ── Table instance ──────────────────────────────────────────────────

	// eslint-disable-next-line @typescript-eslint/no-explicit-any
	const table = createTable(
		{
			_features,
			_rowModels: {
				sortedRowModel: createSortedRowModel(sortFns) as any,
				filteredRowModel: createFilteredRowModel(filterFns) as any,
				paginatedRowModel: createPaginatedRowModel() as any,
			},
			get columns() {
				return columns;
			},
			get data() {
				return data;
			},
			state: {
				get sorting() {
					return sorting;
				},
				get globalFilter() {
					return globalFilter;
				},
				get pagination() {
					return pagination;
				},
			},
			onSortingChange: (updater) => {
				sorting = typeof updater === "function" ? updater(sorting) : updater;
			},
			onGlobalFilterChange: (updater) => {
				globalFilter = typeof updater === "function" ? updater(globalFilter) : updater;
			},
			onPaginationChange: (updater) => {
				pagination = typeof updater === "function" ? updater(pagination) : updater;
			},
			globalFilterFn: (row, _columnId, filterValue) => {
				if (!filterValue || searchKeys.length === 0) return true;
				const search = String(filterValue).toLowerCase();
				const original = row.original as Record<string, unknown>;
				return searchKeys.some((key) => {
					const val = original[key];
					return val != null && String(val).toLowerCase().includes(search);
				});
			},
			getRowId: (_row, index) => String(index),
		},
		(state) => ({
			pagination: state.pagination,
			sorting: state.sorting,
			globalFilter: state.globalFilter,
		}),
	);

	// ── Derived pagination info ─────────────────────────────────────────

	let totalRows = $derived(table.getFilteredRowModel().rows.length);
	let totalPages = $derived(table.getPageCount());
	let currentPageIndex = $derived(table.state.pagination.pageIndex);
	let startRow = $derived(currentPageIndex * pagination.pageSize + 1);
	let endRow = $derived(Math.min((currentPageIndex + 1) * pagination.pageSize, totalRows));

	// ── Helpers ─────────────────────────────────────────────────────────

	function getPageNumbers(): (number | "ellipsis")[] {
		const pages: (number | "ellipsis")[] = [];
		if (totalPages <= 7) {
			for (let i = 0; i < totalPages; i++) pages.push(i);
		} else {
			pages.push(0);
			if (currentPageIndex > 3) pages.push("ellipsis");
			const start = Math.max(1, currentPageIndex - 1);
			const end = Math.min(totalPages - 2, currentPageIndex + 1);
			for (let i = start; i <= end; i++) pages.push(i);
			if (currentPageIndex < totalPages - 4) pages.push("ellipsis");
			pages.push(totalPages - 1);
		}
		return pages;
	}
</script>

<div class={cn("flex flex-col gap-4", className)}>
	{#if searchable}
		<div class="relative max-w-sm">
			<Search class="absolute left-3 top-1/2 -translate-y-1/2 size-4 text-muted-foreground" />
			<Input
				type="text"
				placeholder={searchPlaceholder}
				bind:value={globalFilter}
				class="pl-9"
			/>
		</div>
	{/if}

	<div class="rounded-xl border">
		<Table>
			<TableHeader>
				{#each table.getHeaderGroups() as headerGroup}
					<TableRow class="bg-muted/30 hover:bg-muted/30">
						{#each headerGroup.headers as header (header.id)}
							{@const sort = header.column.getIsSorted()}
							<TableHead
								class={cn(
									header.column.getCanSort() && "cursor-pointer select-none"
								)}
								onclick={() => header.column.getToggleSortingHandler()?.(undefined)}
							>
								<div class="inline-flex items-center gap-1">
									<FlexRender header={header} />
									{#if sort === "asc"}
										<ArrowUp class="size-3" />
									{:else if sort === "desc"}
										<ArrowDown class="size-3" />
									{:else if header.column.getCanSort()}
										<ArrowUpDown class="size-3 opacity-40" />
									{/if}
								</div>
							</TableHead>
						{/each}
					</TableRow>
				{/each}
			</TableHeader>
			<TableBody>
				{#if loading}
					{#each Array(Math.min(pagination.pageSize, 5)) as _}
						<TableRow>
							{#each columns as _}
								<TableCell>
									<Skeleton class="h-4 w-24 rounded" />
								</TableCell>
							{/each}
						</TableRow>
					{/each}
				{:else if table.getRowModel().rows.length === 0}
					<TableRow>
						<TableCell colspan={columns.length} class="h-24 text-center text-muted-foreground">
							{emptyMessage}
						</TableCell>
					</TableRow>
				{:else}
					{#each table.getRowModel().rows as row (row.id)}
						<TableRow class="hover:bg-muted/40 transition-colors">
							{#each row.getAllCells() as cell (cell.id)}
								<TableCell>
									<FlexRender cell={cell} />
								</TableCell>
							{/each}
						</TableRow>
					{/each}
				{/if}
			</TableBody>
		</Table>
	</div>

	{#if !loading && totalRows > pagination.pageSize}
		<!-- Pagination -->
		<div class="flex items-center justify-between">
			<span class="text-sm text-muted-foreground">
				{startRow}--{endRow} of {totalRows}
			</span>
			<div class="flex items-center gap-1">
				<Button
					variant="outline"
					size="icon"
					class="size-8"
					disabled={!table.getCanPreviousPage()}
					onclick={() => table.setPageIndex(0)}
				>
					<ChevronsLeft class="size-4" />
				</Button>
				<Button
					variant="outline"
					size="icon"
					class="size-8"
					disabled={!table.getCanPreviousPage()}
					onclick={() => table.previousPage()}
				>
					<ChevronLeft class="size-4" />
				</Button>

				{#each getPageNumbers() as page}
					{#if page === "ellipsis"}
						<span class="px-1 text-muted-foreground">...</span>
					{:else}
						<Button
							variant={page === currentPageIndex ? "default" : "outline"}
							size="icon"
							class="size-8"
							onclick={() => table.setPageIndex(page)}
						>
							{page + 1}
						</Button>
					{/if}
				{/each}

				<Button
					variant="outline"
					size="icon"
					class="size-8"
					disabled={!table.getCanNextPage()}
					onclick={() => table.nextPage()}
				>
					<ChevronRight class="size-4" />
				</Button>
				<Button
					variant="outline"
					size="icon"
					class="size-8"
					disabled={!table.getCanNextPage()}
					onclick={() => table.setPageIndex(table.getPageCount() - 1)}
				>
					<ChevronsRight class="size-4" />
				</Button>
			</div>
		</div>
	{/if}
</div>
