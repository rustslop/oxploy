<!--
  //! Maps to: dokploy/apps/dokploy/components/ui/file-tree.tsx
  //!
  //! Directory tree component for browsing remote file systems.
  //! Uses Accordion primitives to build an expandable tree with folder/file items.
  //!
  //! Visual parity: matches Dokploy's file-tree.tsx exactly:
  //!   - ScrollArea wrapper with overflow-y-auto
  //!   - Accordion-based expand/collapse with chevron indicators
  //!   - Selected item highlight with bg-accent + border-l-2
  //!   - Hover highlight with before:bg-muted/80
  //!   - Font-mono item names, folder/file icons from lucide
  //!   - Same padding, spacing, and animation classes
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import Folder from "@lucide/svelte/icons/folder";
	import FileIcon from "@lucide/svelte/icons/file";
	import ChevronRight from "@lucide/svelte/icons/chevron-right";
	import Workflow from "@lucide/svelte/icons/workflow";
	import type { Component, Snippet } from "svelte";
	import {
		Accordion,
		AccordionItem,
		AccordionContent,
	} from "$lib/components/ui/accordion";
	import { ScrollArea } from "$lib/components/ui/scroll-area";

	// ── Types ────────────────────────────────────────────────────────────

	/** A single item in the file tree (file or directory) */
	export interface TreeDataItem {
		/** Unique identifier — typically the full file path */
		id: string;
		/** Display name */
		name: string;
		/** Custom icon override */
		icon?: Component;
		/** Item type: file or directory */
		type: "file" | "directory";
		/** Child items (only for directories) */
		children?: TreeDataItem[];
	}

	export interface FileTreeProps {
		/** Tree data — single root item or array of items */
		data: TreeDataItem[] | TreeDataItem;
		/** Initially selected item ID */
		initialSelectedItemId?: string;
		/** Called when a file item is selected */
		onSelectChange?: (item: TreeDataItem | undefined) => void;
		/** Whether to expand all folders by default */
		expandAll?: boolean;
		/** Icon to use for folder items (default: Folder) */
		folderIcon?: Component;
		/** Icon to use for file items (default: Workflow) */
		itemIcon?: Component;
		/** Additional CSS class */
		class?: string;
	}

	let {
		data,
		initialSelectedItemId,
		onSelectChange,
		expandAll = false,
		folderIcon = Folder,
		itemIcon = Workflow,
		class: className = "",
	}: FileTreeProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	// Use a local snapshot of the initial ID to avoid reactive capture warning
	let initialId = $derived(initialSelectedItemId);
	let selectedItemId = $state<string | undefined>(undefined);

	// Initialize selected ID once from prop
	$effect(() => {
		if (initialId !== undefined && selectedItemId === undefined) {
			selectedItemId = initialId;
		}
	});

	// ── Computed expanded IDs for initial selection ──────────────────────

	let expandedItemIds = $derived.by(() => {
		const targetId = initialSelectedItemId;
		if (!targetId) return [] as string[];

		const ids: string[] = [];

		function walkTreeItems(
			items: TreeDataItem[] | TreeDataItem,
			tid: string,
		): boolean {
			if (Array.isArray(items)) {
				for (let i = 0; i < items.length; i++) {
					ids.push(items[i]!.id);
					if (walkTreeItems(items[i]!, tid) && !expandAll) {
						return true;
					}
					if (!expandAll) ids.pop();
				}
			} else if (!expandAll && items.id === tid) {
				return true;
			} else if (items.children) {
				return walkTreeItems(items.children, tid);
			}
			return false;
		}

		walkTreeItems(data, targetId);
		return ids;
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function handleSelectChange(item: TreeDataItem | undefined) {
		selectedItemId = item?.id;
		if (onSelectChange && item?.type === "file") {
			onSelectChange(item);
		}
	}

	// ── Icon rendering helper ────────────────────────────────────────────

	/** Resolves the correct icon component for a tree item */
	function getIcon(itemIcon: Component | undefined, defaultIcon: Component): Component {
		return itemIcon ?? defaultIcon;
	}
</script>

<!--
  Visual parity: matches Dokploy's Tree component exactly.
  Same overflow-y-auto wrapper, same ScrollArea, same p-2 padding.
-->
<div class={cn("overflow-y-auto", className)}>
	<ScrollArea>
		<div class="relative p-2">
			{#if Array.isArray(data)}
				<ul role="tree">
					{#each data as item (item.id)}
						<li>
							{#if item.children}
								{@render folderNode(item)}
							{:else}
								{@render leafNode(item, selectedItemId === item.id)}
							{/if}
						</li>
					{/each}
				</ul>
			{:else}
				<ul role="tree">
					<li>
						{@render leafNode(data, selectedItemId === data.id)}
					</li>
				</ul>
			{/if}
		</div>
	</ScrollArea>
</div>

<!-- Folder node: accordion with expand/collapse -->
{#snippet folderNode(item: TreeDataItem)}
	{@const ResolvedIcon = getIcon(item.icon, folderIcon)}
	<Accordion type="multiple" value={expandAll ? [item.id] : expandedItemIds}>
		<AccordionItem value={item.id} class="border-b-0">
			<button
				type="button"
				class={cn(
					"flex flex-1 w-full items-center py-2 px-2 transition-all last:[&[data-state=open]>svg]:rotate-90 relative",
					"hover:before:opacity-100 before:absolute before:left-0 before:w-full before:opacity-0 before:bg-muted/80 before:h-[1.75rem] before:-z-10",
					"focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
					selectedItemId === item.id &&
						"before:opacity-100 before:bg-accent text-accent-foreground before:border-l-2 before:border-l-accent-foreground/50 dark:before:border-0",
				)}
				onclick={() => handleSelectChange(item)}
			>
				<ResolvedIcon
					class="h-4 w-4 shrink-0 mr-2 text-accent-foreground/50"
					aria-hidden="true"
				/>
				<span class="text-sm truncate font-mono">{item.name}</span>
				<ChevronRight class="h-4 w-4 shrink-0 transition-transform duration-200 text-accent-foreground/50 ml-auto" />
			</button>
			<AccordionContent class="pl-6 border-b-0">
				{#if item.children && item.children.length === 0}
					<div class="text-sm text-muted-foreground pl-6">
						No items
					</div>
				{:else if item.children}
					<ul>
						{#each item.children as child (child.id)}
							<li>
								{#if child.children}
									{@render folderNode(child)}
								{:else}
									{@render leafNode(child, selectedItemId === child.id)}
								{/if}
							</li>
						{/each}
					</ul>
				{/if}
			</AccordionContent>
		</AccordionItem>
	</Accordion>
{/snippet}

<!-- Leaf node: clickable file item -->
{#snippet leafNode(item: TreeDataItem, isSelected: boolean)}
	{@const ResolvedIcon = getIcon(item.icon, itemIcon)}
	<button
		type="button"
		class={cn(
			"flex items-center py-2 px-2 cursor-pointer w-full relative",
			"hover:before:opacity-100 before:absolute before:left-0 before:right-1 before:w-full transition-colors before:opacity-0 before:bg-muted/80 before:h-[1.75rem] before:-z-10 rounded-lg",
			"focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring focus-visible:ring-offset-1 focus-visible:z-10",
			isSelected &&
				"before:opacity-100 before:bg-accent bg-border rounded-lg text-accent-foreground before:border-l-2 before:border-l-accent-foreground/50 dark:before:border-0",
		)}
		onclick={() => handleSelectChange(item)}
	>
		<ResolvedIcon
			class="h-4 w-4 shrink-0 mr-2 text-accent-foreground/50"
			aria-hidden="true"
		/>
		<p class="text-sm whitespace-normal font-mono text-left">{item.name}</p>
	</button>
{/snippet}
