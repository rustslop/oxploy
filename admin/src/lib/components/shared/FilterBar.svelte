<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/projects/show.tsx (filter bar section)
  //! References: dokploy/apps/dokploy/components/shared/tag-filter.tsx
  //! Used in: all list pages (projects, deployments, docker, requests, etc.)

  Composite filter bar combining SearchInput, tag filters, and SortDropdown.
  Visual parity: matches Dokploy's filter bar in projects/show.tsx exactly —
  same "flex max-sm:flex-col gap-4 items-center w-full" layout,
  same search input (flex-1 relative max-sm:w-full),
  same filter controls row (flex items-center gap-2),
  same responsive breakpoints.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import { Checkbox } from "$lib/components/ui/checkbox";
	import {
		Popover,
		PopoverContent,
		PopoverTrigger,
	} from "$lib/components/ui/popover";
	import {
		Command,
		CommandEmpty,
		CommandGroup,
		CommandInput,
		CommandItem,
		CommandList,
	} from "$lib/components/ui/command";
	import SearchInput from "./SearchInput.svelte";
	import SortDropdown, { type SortOption } from "./SortDropdown.svelte";
	import Tags from "@lucide/svelte/icons/tags";

	// ── Types ────────────────────────────────────────────────────────────

	export interface FilterTag {
		/** Unique tag ID */
		id: string;
		/** Tag display name */
		name: string;
		/** Optional tag color (hex) */
		color?: string;
	}

	export interface FilterBarProps {
		/** Search query value (two-way bindable) */
		searchValue?: string;
		/** Debounced search value (two-way bindable) */
		debouncedSearchValue?: string;
		/** Search debounce delay in ms */
		searchDebounceMs?: number;
		/** Search input placeholder */
		searchPlaceholder?: string;
		/** Enable Cmd+K shortcut for search focus */
		enableSearchShortcut?: boolean;
		/** Whether to show the search input (default true) */
		showSearch?: boolean;
		/** Available tags for filtering */
		tags?: FilterTag[];
		/** Currently selected tag IDs (two-way bindable) */
		selectedTags?: string[];
		/** Whether to show the tag filter (default true if tags provided) */
		showTagFilter?: boolean;
		/** Tag filter placeholder */
		tagPlaceholder?: string;
		/** Sort value (two-way bindable) */
		sortValue?: string;
		/** Sort options */
		sortOptions?: SortOption[];
		/** Sort placeholder */
		sortPlaceholder?: string;
		/** Whether to show sort dropdown (default true if sortOptions provided) */
		showSort?: boolean;
		/** Additional CSS class for the entire bar */
		class?: string;
	}

	let {
		searchValue = $bindable(""),
		debouncedSearchValue = $bindable(""),
		searchDebounceMs = 500,
		searchPlaceholder = "Filter...",
		enableSearchShortcut = true,
		showSearch = true,
		tags = [],
		selectedTags = $bindable([]) as string[],
		showTagFilter = true,
		tagPlaceholder = "Search tags...",
		sortValue = $bindable(""),
		sortOptions = [] as SortOption[],
		sortPlaceholder = "Sort by...",
		showSort = true,
		class: className,
	}: FilterBarProps = $props();

	// ── Tag filter popover state ─────────────────────────────────────────

	let tagPopoverOpen = $state(false);

	function toggleTag(tagId: string) {
		if (selectedTags.includes(tagId)) {
			selectedTags = selectedTags.filter((id) => id !== tagId);
		} else {
			selectedTags = [...selectedTags, tagId];
		}
	}

	function clearAllTags(e: MouseEvent) {
		e.stopPropagation();
		selectedTags = [];
	}

	// ── Derived: should we show tag filter? ──────────────────────────────

	let hasTags = $derived(tags.length > 0);
	let shouldShowTagFilter = $derived(showTagFilter && hasTags);
	let shouldShowSort = $derived(showSort && sortOptions.length > 0);
	let hasFilterControls = $derived(shouldShowTagFilter || shouldShowSort);
</script>

<!--
  Visual parity: matches Dokploy's projects/show.tsx filter bar exactly.
  Same "flex max-sm:flex-col gap-4 items-center w-full" container,
  same search (flex-1 relative max-sm:w-full),
  same filter controls (flex items-center gap-2).
-->
<div class={cn("flex max-sm:flex-col gap-4 items-center w-full", className)}>
	{#if showSearch}
		<div class="flex-1 relative max-sm:w-full">
			<SearchInput
				bind:value={searchValue}
				bind:debouncedValue={debouncedSearchValue}
				debounceMs={searchDebounceMs}
				placeholder={searchPlaceholder}
				enableShortcut={enableSearchShortcut}
			/>
		</div>
	{/if}

	{#if hasFilterControls}
		<div class="flex items-center gap-2">
			{#if shouldShowTagFilter}
				<!--
				  Visual parity: matches Dokploy's TagFilter component exactly.
				  Same Popover + Button + Badge pattern, same "gap-2" + "border-primary" when selected.
				-->
				<div class="flex items-center gap-2">
					<Popover bind:open={tagPopoverOpen}>
						<PopoverTrigger>
							<Button
								variant="outline"
								size="sm"
								class={cn("gap-2", selectedTags.length > 0 && "border-primary")}
							>
								<Tags class="h-4 w-4" />
								<span>Tags</span>
								{#if selectedTags.length > 0}
									<Badge variant="secondary" class="ml-1 px-1 py-0">
										{selectedTags.length}
									</Badge>
								{/if}
							</Button>
						</PopoverTrigger>
						<PopoverContent class="w-64 p-0" align="start">
							<Command>
								<div class="flex items-center border-b px-3">
									<CommandInput
										placeholder={tagPlaceholder}
										class="h-9 focus-visible:ring-0"
									/>
									{#if selectedTags.length > 0}
										<Button
											variant="ghost"
											size="sm"
											onclick={clearAllTags}
											class="h-8 px-2 text-xs"
										>
											Clear
										</Button>
									{/if}
								</div>
								<CommandList>
									<CommandEmpty>
										<div class="flex flex-col items-center gap-2 py-1">
											<span class="text-sm text-muted-foreground">
												No tags found.
											</span>
										</div>
									</CommandEmpty>
									<CommandGroup>
										{#each tags as tag (tag.id)}
											{@const isSelected = selectedTags.includes(tag.id)}
											<CommandItem
												onclick={() => toggleTag(tag.id)}
												class="cursor-pointer"
											>
												<Checkbox
													checked={isSelected}
													class="mr-2"
													onCheckedChange={() => toggleTag(tag.id)}
												/>
												{#if tag.color}
													<Badge
														style={{
															backgroundColor: `${tag.color}33`,
															color: tag.color,
															borderColor: `${tag.color}66`,
														}}
														class="border"
													>
														{tag.name}
													</Badge>
												{:else}
													<Badge variant="secondary">
														{tag.name}
													</Badge>
												{/if}
											</CommandItem>
										{/each}
									</CommandGroup>
								</CommandList>
							</Command>
						</PopoverContent>
					</Popover>
				</div>
			{/if}

			{#if shouldShowSort}
				<SortDropdown
					bind:value={sortValue}
					options={sortOptions}
					placeholder={sortPlaceholder}
				/>
			{/if}
		</div>
	{/if}
</div>
