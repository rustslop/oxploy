<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (Recent deployments section)
  //! Also references: dokploy/apps/dokploy/components/dashboard/deployments/show-deployments-table.tsx
  //!
  //! Visual parity: matches Dokploy's "Recent deployments" panel exactly:
  //!   - Outer container: "rounded-xl border bg-background"
  //!   - Header row: "flex items-center justify-between px-5 py-4 border-b"
  //!   - Header icon + title: "flex items-center gap-2" with "size-4 text-muted-foreground" icon + "text-sm font-semibold"
  //!   - Header link: "text-xs text-muted-foreground hover:text-foreground transition-colors"
  //!   - Empty state: "min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10"
  //!   - Items list: <ul class="divide-y">
  //!   - Scroll area: max-height with overflow-y-auto for scrollability
-->
<script lang="ts">
	import { Rocket } from "lucide-svelte";
	import { ScrollArea } from "$lib/components/ui/scroll-area";
	import { cn } from "$lib/utils.js";
	import ActivityItem from "./ActivityItem.svelte";
	import type { ActivityItemProps } from "./ActivityItem.svelte";

	export interface ActivityFeedProps {
		/** Section title shown in the header bar */
		title?: string;
		/** Icon component for the header. Defaults to Rocket. */
		icon?: typeof Rocket;
		/** Link label for the header action (e.g. "view all →") */
		actionLabel?: string;
		/** Click handler for the header action link */
		onAction?: () => void;
		/** Activity items to render in the feed */
		items: ActivityItemProps[];
		/** Message shown when the feed is empty */
		emptyMessage?: string;
		/** Icon shown in the empty state */
		emptyIcon?: typeof Rocket;
		/** Whether the feed is in a loading state */
		loading?: boolean;
		/** Number of skeleton rows to show while loading */
		loadingRows?: number;
		/** Maximum height before scrolling. Defaults to "500px" */
		maxHeight?: string;
		/** Additional CSS class */
		class?: string;
	}

	let {
		title = "Recent deployments",
		icon: Icon = Rocket,
		actionLabel = "view all →",
		onAction,
		items = [],
		emptyMessage = "No deployments yet.",
		emptyIcon: EmptyIcon = Rocket,
		loading = false,
		loadingRows = 5,
		maxHeight = "500px",
		class: className,
	}: ActivityFeedProps = $props();

	// ── Derived state ──────────────────────────────────────────────────────
	let isEmpty = $derived(!loading && items.length === 0);
</script>

<div class={cn("rounded-xl border bg-background", className)}>
	<!-- Header -->
	<div class="flex items-center justify-between px-5 py-4 border-b">
		<div class="flex items-center gap-2">
			<Icon class="size-4 text-muted-foreground" />
			<h2 class="text-sm font-semibold">{title}</h2>
		</div>
		{#if onAction}
			<button
				class="text-xs text-muted-foreground hover:text-foreground transition-colors"
				onclick={onAction}
			>
				{actionLabel}
			</button>
		{/if}
	</div>

	<!-- Content -->
	{#if loading}
		<ScrollArea style="max-height: {maxHeight};">
			<ul class="divide-y">
				{#each Array(loadingRows) as _, i}
					<ActivityItem
						id={String(i)}
						title=""
						loading={true}
					/>
				{/each}
			</ul>
		</ScrollArea>
	{:else if isEmpty}
		<div class="min-h-[400px] flex flex-col items-center justify-center gap-3 text-center text-sm text-muted-foreground p-10">
			<EmptyIcon class="size-8 opacity-40" />
			<span>{emptyMessage}</span>
		</div>
	{:else}
		<ScrollArea style="max-height: {maxHeight};">
			<ul class="divide-y">
				{#each items as item (item.id)}
					<ActivityItem {...item} />
				{/each}
			</ul>
		</ScrollArea>
	{/if}
</div>
