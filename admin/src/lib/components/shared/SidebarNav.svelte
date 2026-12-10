<script lang="ts">
	import { push } from "svelte-spa-router";
	import {
		SidebarGroup,
		SidebarGroupLabel,
		SidebarMenu,
		SidebarMenuButton,
		SidebarMenuItem,
	} from "$lib/components/ui/sidebar";
	import { navGroups } from "$lib/nav";
	import { cn } from "$lib/utils.js";

	let { currentPath = "" }: { currentPath?: string } = $props();

	function isActive(itemUrl: string): boolean {
		if (!currentPath) return false;
		// Every page is under "/dashboard", so Home is active on that path alone.
		if (itemUrl === "/dashboard") return currentPath === "/dashboard";
		if (currentPath === itemUrl) return true;
		if (currentPath.startsWith(itemUrl)) {
			const nextChar = currentPath.charAt(itemUrl.length);
			return nextChar === "/";
		}
		return false;
	}
</script>

{#each navGroups as group (group.label)}
	<SidebarGroup>
		<SidebarGroupLabel>{group.label}</SidebarGroupLabel>
		<SidebarMenu>
			{#each group.items as item (item.url)}
				<SidebarMenuItem>
					<SidebarMenuButton
						tooltipContent={item.title}
						class={cn(isActive(item.url) && "bg-border")}
						onclick={() => push(item.url)}
					>
						{@const Icon = item.icon}
						<Icon class={cn(isActive(item.url) && "text-primary")} />
						<span>{item.title}</span>
					</SidebarMenuButton>
				</SidebarMenuItem>
			{/each}
		</SidebarMenu>
	</SidebarGroup>
{/each}
