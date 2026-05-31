<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/skeleton.tsx (Skeleton component),
  //!          dokploy/apps/dokploy/components/ui/sidebar.tsx (SidebarMenuSkeleton),
  //!          dokploy/apps/dokploy/components/proprietary/audit-logs/data-table.tsx (loading state),
  //!          dokploy/apps/dokploy/components/dashboard/swarm/applications/data-table.tsx (loading state)
  //! Used in: data tables (loading rows), sidebar (menu skeleton), card placeholders,
  //!          form placeholders, profile placeholders, all data-fetching states

  Animated skeleton placeholder component with multiple layout presets.
  Visual parity: matches Dokploy's Skeleton component exactly — same animate-pulse,
  same rounded-md bg-muted base class, same usage patterns for table rows,
  sidebar items, card grids, form fields, and profile placeholders.

  Dokploy's Skeleton is: <div className="animate-pulse rounded-md bg-muted" />
  Used with varied widths (w-24, w-32, w-20, w-40) for natural appearance.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Skeleton } from "$lib/components/ui/skeleton";
	import { TableCell, TableRow } from "$lib/components/ui/table";

	// ── Types ────────────────────────────────────────────────────────────

	export type SkeletonVariant =
		| "custom"
		| "table"
		| "card"
		| "form"
		| "profile"
		| "sidebar-item";

	export interface LoadingSkeletonProps {
		/** Layout variant — "custom" renders bare skeleton(s), others provide presets */
		variant?: SkeletonVariant;
		/** Additional CSS class applied to the outermost wrapper */
		class?: string;

		// ── Table variant props ─────────────────────────────────────────
		/** Number of columns in the table (variant="table" only) */
		columnCount?: number;
		/** Number of skeleton rows (variant="table" only, default 5) */
		rowCount?: number;

		// ── Card variant props ──────────────────────────────────────────
		/** Number of card skeletons (variant="card" only, default 3) */
		cardCount?: number;

		// ── Form variant props ──────────────────────────────────────────
		/** Number of form field skeletons (variant="form" only, default 4) */
		fieldCount?: number;

		// ── Sidebar-item variant props ──────────────────────────────────
		/** Number of sidebar item skeletons (variant="sidebar-item" only, default 5) */
		itemCount?: number;

		// ── Custom variant props ────────────────────────────────────────
		/** Number of skeleton bars to render (variant="custom" only, default 1) */
		count?: number;
		/** Width class for custom skeletons (e.g. "w-full", "w-3/4", "w-40") */
		width?: string;
		/** Height class for custom skeletons (e.g. "h-4", "h-8", "h-20") */
		height?: string;
	}

	let {
		variant = "custom",
		class: className,
		columnCount = 4,
		rowCount = 5,
		cardCount = 3,
		fieldCount = 4,
		itemCount = 5,
		count = 1,
		width = "w-full",
		height = "h-4",
	}: LoadingSkeletonProps = $props();

	/**
	 * Generate varied skeleton widths per cell for a more natural appearance.
	 * Matches the pattern used in Dokploy's data table loading states
	 * where skeletons have varying widths.
	 */
	const skeletonWidths = [
		"w-24",
		"w-32",
		"w-20",
		"w-40",
		"w-28",
		"w-36",
		"w-16",
		"w-44",
	];
</script>

<!--
  Visual parity: matches Dokploy's loading patterns exactly.
  Same Skeleton h-4 w-* rounded pattern for table cells,
  same animate-pulse rounded-md bg-muted for all skeletons.
-->

{#if variant === "table"}
	<!--
	  Table loading: matches Dokploy's audit-logs/data-table.tsx and
	  swarm/applications/data-table.tsx loading states exactly.
	  Same TableCell > Skeleton h-4 w-* rounded pattern.
	-->
	{#each Array(rowCount) as _, rowIndex}
		<TableRow>
			{#each Array(columnCount) as _, colIndex}
				<TableCell>
					<Skeleton
						class={cn(
							"h-4 rounded",
							skeletonWidths[(rowIndex + colIndex) % skeletonWidths.length],
							className,
						)}
					/>
				</TableCell>
			{/each}
		</TableRow>
	{/each}
{:else if variant === "card"}
	<!--
	  Card grid loading: matches Dokploy's monitoring card grid and
	  settings card grid loading states. Same Card > CardHeader > Skeleton
	  pattern with animate-pulse placeholders.
	-->
	<div class={cn("grid gap-4 md:grid-cols-2 lg:grid-cols-3", className)}>
		{#each Array(cardCount) as _}
			<div class="rounded-xl border bg-card text-card-foreground shadow p-6 space-y-4">
				<div class="flex items-center justify-between">
					<Skeleton class="h-4 w-32" />
					<Skeleton class="size-8 rounded-md" />
				</div>
				<Skeleton class="h-8 w-20" />
				<Skeleton class="h-3 w-24" />
			</div>
		{/each}
	</div>
{:else if variant === "form"}
	<!--
	  Form loading: matches Dokploy's form field loading patterns where
	  each field has a label skeleton and an input skeleton.
	-->
	<div class={cn("space-y-4", className)}>
		{#each Array(fieldCount) as _, i}
			<div class="space-y-2">
				<Skeleton class="h-4 w-24" />
				<Skeleton class={cn("h-10 w-full rounded-md", i % 3 === 0 ? "w-3/4" : "w-full")} />
			</div>
		{/each}
	</div>
{:else if variant === "profile"}
	<!--
	  Profile loading: matches Dokploy's settings/profile page loading state
	  with avatar circle, name, and detail fields.
	-->
	<div class={cn("flex items-start gap-6", className)}>
		<Skeleton class="size-20 rounded-full" />
		<div class="flex-1 space-y-4">
			<Skeleton class="h-6 w-48" />
			<Skeleton class="h-4 w-64" />
			<div class="space-y-3 pt-2">
				<Skeleton class="h-4 w-full" />
				<Skeleton class="h-4 w-3/4" />
				<Skeleton class="h-4 w-1/2" />
			</div>
		</div>
	</div>
{:else if variant === "sidebar-item"}
	<!--
	  Sidebar item loading: matches Dokploy's SidebarMenuSkeleton exactly.
	  Same structure — optional icon skeleton + flex-1 text skeleton.
	  See: dokploy/apps/dokploy/components/ui/sidebar.tsx SidebarMenuSkeleton
	-->
	<div class={cn("space-y-2", className)}>
		{#each Array(itemCount) as _}
			<div class="flex items-center gap-2 rounded-md px-2 py-1.5">
				<Skeleton class="size-4 rounded-md" />
				<Skeleton class="h-4 flex-1 rounded" />
			</div>
		{/each}
	</div>
{:else}
	<!--
	  Custom: bare skeleton bars for any custom layout.
	  Matches Dokploy's base Skeleton: animate-pulse rounded-md bg-muted.
	-->
	{#if count === 1}
		<Skeleton class={cn(height, width, "rounded", className)} />
	{:else}
		<div class={cn("space-y-2", className)}>
			{#each Array(count) as _, i}
				<Skeleton
					class={cn(
						height,
						i === count - 1 && count > 2 ? "w-2/3" : width,
						"rounded",
					)}
				/>
			{/each}
		</div>
	{/if}
{/if}
