<!--
  //! Maps to: dokploy/apps/dokploy/components/shared/breadcrumb-sidebar.tsx

  Path-based navigation breadcrumb with sidebar trigger and separator.
  Visual parity: matches Dokploy's breadcrumb-sidebar exactly — same header
  layout, same SidebarTrigger, same Separator, same shadcn Breadcrumb primitives.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import {
		Breadcrumb as BreadcrumbRoot,
		BreadcrumbList,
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
	import { SidebarTrigger } from "$lib/components/ui/sidebar";
	import { Separator } from "$lib/components/ui/separator";
	import ChevronDown from "@lucide/svelte/icons/chevron-down";
	import { push } from "svelte-spa-router";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	/** A dropdown submenu item within a breadcrumb entry. */
	export interface BreadcrumbDropdownItem {
		name: string;
		href: string;
	}

	/** A single breadcrumb entry in the path. */
	export interface BreadcrumbEntry {
		/** Display name */
		name: string;
		/** Navigation href (optional — last item typically has no href) */
		href?: string;
		/** Dropdown menu items (renders as dropdown trigger instead of link) */
		dropdownItems?: BreadcrumbDropdownItem[];
	}

	export interface BreadcrumbProps {
		/** Ordered list of breadcrumb entries (left to right) */
		list: BreadcrumbEntry[];
		/** Optional right-side content snippet (e.g. TimeBadge) */
		rightContent?: Snippet;
		/** Additional CSS class on the header element */
		class?: string;
	}

	let {
		list,
		rightContent,
		class: className,
	}: BreadcrumbProps = $props();

	function navigate(href: string) {
		push(href);
	}
</script>

<!-- Matches Dokploy breadcrumb-sidebar header exactly -->
<header
	class={cn(
		"flex h-16 shrink-0 items-center gap-2 transition-[width,height] ease-linear group-has-[[data-collapsible=icon]]/sidebar-wrapper:h-12",
		className,
	)}
>
	<div class="flex items-center justify-between w-full px-4">
		<div class="flex items-center gap-2">
			<SidebarTrigger class="-ml-1" />
			<Separator orientation="vertical" class="mr-2 h-4" />
			<BreadcrumbRoot>
				<BreadcrumbList>
					{#each list as item, index}
						<BreadcrumbItemPrimitive class="block">
							{#if item.dropdownItems && item.dropdownItems.length > 0}
								<!-- Dropdown breadcrumb entry — matches Dokploy's DropdownMenu pattern -->
								<DropdownMenu>
									<DropdownMenuTrigger
										class="flex items-center gap-1 hover:text-foreground transition-colors outline-none"
									>
										{item.name}
										<ChevronDown class="h-4 w-4 opacity-50" />
									</DropdownMenuTrigger>
									<DropdownMenuContent align="start">
										{#each item.dropdownItems as subItem}
											<DropdownMenuItem
												onclick={() => navigate(subItem.href)}
											>
												{subItem.name}
											</DropdownMenuItem>
										{/each}
									</DropdownMenuContent>
								</DropdownMenu>
							{:else if item.href}
								<!-- Clickable breadcrumb link -->
								<BreadcrumbLink href={item.href}>
									{item.name}
								</BreadcrumbLink>
							{:else}
								<!-- Current page (last item, no href) -->
								<BreadcrumbPage>{item.name}</BreadcrumbPage>
							{/if}
						</BreadcrumbItemPrimitive>
						{#if index + 1 < list.length}
							<BreadcrumbSeparator class="block" />
						{/if}
					{/each}
				</BreadcrumbList>
			</BreadcrumbRoot>
		</div>
		{#if rightContent}
			<div>
				{@render rightContent()}
			</div>
		{/if}
	</div>
</header>
