<!--
  //! Maps to: dokploy/apps/dokploy/pages/dashboard/project/[projectId]/environment/[environmentId]/services/application/[applicationId].tsx
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/application/general/generic/show.tsx

  Enhanced tab bar component wrapping shadcn Tabs primitives with support for:
  - Icons per tab (Lucide icon components)
  - Badge counts per tab
  - Loading state per tab (shows spinner instead of icon)
  - Conditional visibility per tab (permission-based filtering)
  - URL-synced active tab state
  - Underline variant (border-bottom style like Dokploy's provider form tabs)

  Visual parity: matches Dokploy's TabsList + TabsTrigger patterns exactly.
  The Dokploy application page uses "flex gap-8 max-md:gap-4 justify-start" on TabsList.
  The Dokploy provider form uses transparent bg with border-bottom underline triggers.
-->

<script lang="ts">
	import { cn } from "$lib/utils.js";
	import {
		Tabs,
		TabsList,
		TabsTrigger,
	} from "$lib/components/ui/tabs";
	import { Loader2 } from "lucide-svelte";
	import type { Snippet } from "svelte";
	import type { Component } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** A single tab definition */
	export interface TabItem {
		/** Unique value identifying this tab */
		value: string;
		/** Display label */
		label: string;
		/** Optional Lucide icon component */
		icon?: Component;
		/** Optional badge count (shown when > 0) */
		badgeCount?: number;
		/** Whether this tab is currently loading (shows spinner) */
		loading?: boolean;
		/** Whether to hide this tab entirely (e.g. permission-based) */
		hidden?: boolean;
		/** Whether this tab is disabled */
		disabled?: boolean;
	}

	/** Tab style variant */
	export type TabVariant = "default" | "underline";

	export interface EnhancedTabsProps {
		/** Currently active tab value (bindable). Falls back to first visible tab. */
		value?: string;
		/** Tab definitions */
		tabs: TabItem[];
		/** Visual variant */
		variant?: TabVariant;
		/** Additional CSS class for root container */
		class?: string;
		/** Additional CSS class for the TabsList */
		listClass?: string;
		/** Callback when tab changes */
		onValueChange?: (value: string) => void;
		/** Tab content slots */
		children: Snippet;
	}

	let {
		value = $bindable(""),
		tabs,
		variant = "default",
		class: className = "",
		listClass = "",
		onValueChange,
		children,
	}: EnhancedTabsProps = $props();

	// ── Internal tab state bound to the Tabs primitive ──────────────────

	let internalValue = $state("");

	// ── Visible tabs (filter out hidden) ────────────────────────────────

	let visibleTabs = $derived(tabs.filter((t) => !t.hidden));

	// ── Sync external value → internal, and auto-select first tab ───────

	$effect(() => {
		if (value) {
			internalValue = value;
		} else if (visibleTabs.length > 0) {
			internalValue = visibleTabs[0].value;
			value = internalValue;
		}
	});

	// ── Sync internal → external + fire callback ────────────────────────

	$effect(() => {
		if (internalValue && internalValue !== value) {
			value = internalValue;
			onValueChange?.(internalValue);
		}
	});

	// ── Trigger classes per variant ──────────────────────────────────────

	const triggerClassMap: Record<TabVariant, string> = {
		default:
			"inline-flex items-center justify-center whitespace-nowrap rounded-md px-3 py-1 text-sm font-medium ring-offset-background transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 data-[state=active]:bg-background data-[state=active]:text-foreground data-[state=active]:shadow gap-2",
		underline:
			"rounded-none border-b-2 border-b-transparent gap-2 data-[state=active]:border-b-2 data-[state=active]:border-b-border data-[state=active]:bg-transparent data-[state=active]:shadow-none px-3 py-1 text-sm font-medium transition-all focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2",
	};

	const listClassMap: Record<TabVariant, string> = {
		default: "flex gap-8 max-md:gap-4 justify-start",
		underline: "flex gap-4 justify-start bg-transparent",
	};
</script>

{#if visibleTabs.length > 0}
	<Tabs
		bind:value={internalValue}
		class={cn("w-full", className)}
	>
		<div class="flex flex-row items-center justify-between w-full overflow-auto">
			<TabsList class={cn(listClassMap[variant], listClass)}>
				{#each visibleTabs as tab (tab.value)}
					<TabsTrigger
						value={tab.value}
						class={cn(
							triggerClassMap[variant],
							tab.disabled && "pointer-events-none opacity-50",
						)}
					>
						{#if tab.loading}
							<Loader2 class="size-4 animate-spin" />
						{:else if tab.icon}
							{@const Icon = tab.icon}
							<Icon class="size-4" />
						{/if}

						<span>{tab.label}</span>

						{#if tab.badgeCount !== undefined && tab.badgeCount > 0}
							<span
								class="ml-1 inline-flex items-center justify-center rounded-full bg-primary px-1.5 py-0.5 text-[10px] font-medium leading-none text-primary-foreground min-w-[18px]"
							>
								{tab.badgeCount > 99 ? "99+" : tab.badgeCount}
							</span>
						{/if}
					</TabsTrigger>
				{/each}
			</TabsList>
		</div>

		{@render children()}
	</Tabs>
{/if}
