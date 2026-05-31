<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/breadcrumb-sidebar.tsx
  //! (individual breadcrumb entry — extracted from the BreadcrumbSidebar component)

  A single breadcrumb link or dropdown entry. Used for composing breadcrumb
  navigation when Breadcrumb's declarative `list` prop doesn't fit the use case.
  Visual parity: matches Dokploy's breadcrumb entry rendering exactly — same
  link styling, same dropdown trigger pattern, same separator handling.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import {
		BreadcrumbItem as BreadcrumbItemPrimitive,
		BreadcrumbLink,
		BreadcrumbPage,
		BreadcrumbSeparator,
	} from "$lib/components/ui/breadcrumb";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import ChevronDown from "@lucide/svelte/icons/chevron-down";
	import { push } from "svelte-spa-router";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** A dropdown submenu item. */
	export interface BreadcrumbItemDropdownEntry {
		name: string;
		href: string;
	}

	export interface BreadcrumbItemProps {
		/** Display name */
		name: string;
		/** Navigation href — if omitted, renders as current page */
		href?: string;
		/** When true, shows a trailing separator after this item */
		showSeparator?: boolean;
		/** Dropdown menu items — if provided, renders a dropdown trigger instead of a link */
		dropdownItems?: BreadcrumbItemDropdownEntry[];
		/** Custom icon snippet rendered before the name */
		icon?: Snippet;
		/** Whether this is the active/current item (renders as BreadcrumbPage) */
		isCurrent?: boolean;
		/** Additional CSS class on the BreadcrumbItemPrimitive */
		class?: string;
	}

	let {
		name,
		href,
		showSeparator = false,
		dropdownItems,
		icon,
		isCurrent = false,
		class: className,
	}: BreadcrumbItemProps = $props();

	function navigate(targetHref: string) {
		push(targetHref);
	}
</script>

<!-- Single breadcrumb entry — matches Dokploy's breadcrumb-sidebar item pattern -->
<BreadcrumbItemPrimitive class={cn("block", className)}>
	{#if dropdownItems && dropdownItems.length > 0}
		<!-- Dropdown breadcrumb entry — matches Dokploy's DropdownMenu pattern -->
		<DropdownMenu>
			<DropdownMenuTrigger
				class="flex items-center gap-1 hover:text-foreground transition-colors outline-none"
			>
				{#if icon}
					{@render icon()}
				{/if}
				{name}
				<ChevronDown class="h-4 w-4 opacity-50" />
			</DropdownMenuTrigger>
			<DropdownMenuContent align="start">
				{#each dropdownItems as subItem}
					<DropdownMenuItem onclick={() => navigate(subItem.href)}>
						{subItem.name}
					</DropdownMenuItem>
				{/each}
			</DropdownMenuContent>
		</DropdownMenu>
	{:else if isCurrent || !href}
		<!-- Current page — no navigation -->
		<BreadcrumbPage>
			{#if icon}
				<span class="inline-flex items-center gap-1">
					{@render icon()}
					{name}
				</span>
			{:else}
				{name}
			{/if}
		</BreadcrumbPage>
	{:else}
		<!-- Clickable breadcrumb link -->
		<BreadcrumbLink href={href}>
			{#if icon}
				<span class="inline-flex items-center gap-1">
					{@render icon()}
					{name}
				</span>
			{:else}
				{name}
			{/if}
		</BreadcrumbLink>
	{/if}
</BreadcrumbItemPrimitive>

{#if showSeparator}
	<BreadcrumbSeparator class="block" />
{/if}
