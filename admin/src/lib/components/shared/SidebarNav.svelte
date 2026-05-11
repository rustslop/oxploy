<script lang="ts">
	import { push } from "svelte-spa-router";
	import {
		House,
		Folder,
		Rocket,
		Blocks,
		BarChart3,
		User,
		Server,
		Users,
		KeyRound,
		GitBranch,
		Package,
		Bell,
		ShieldCheck,
	} from "lucide-svelte";
	import {
		SidebarGroup,
		SidebarGroupLabel,
		SidebarMenu,
		SidebarMenuButton,
		SidebarMenuItem,
	} from "$lib/components/ui/sidebar";
	import { cn } from "$lib/utils.js";

	type NavItem = {
		title: string;
		url: string;
		icon: typeof House;
	};

	let { currentPath = "" }: { currentPath?: string } = $props();

	const homeItems: NavItem[] = [
		{ title: "Home", url: "/dashboard", icon: House },
		{ title: "Projects", url: "/dashboard/projects", icon: Folder },
		{ title: "Deployments", url: "/dashboard/deployments", icon: Rocket },
		{ title: "Docker", url: "/dashboard/docker", icon: Blocks },
		{ title: "Monitoring", url: "/dashboard/monitoring", icon: BarChart3 },
	];

	const settingsItems: NavItem[] = [
		{ title: "Profile", url: "/dashboard/settings/profile", icon: User },
		{ title: "Servers", url: "/dashboard/settings/servers", icon: Server },
		{ title: "Users", url: "/dashboard/settings/users", icon: Users },
		{ title: "SSH Keys", url: "/dashboard/settings/ssh-keys", icon: KeyRound },
		{ title: "Git Providers", url: "/dashboard/settings/git-providers", icon: GitBranch },
		{ title: "Registry", url: "/dashboard/settings/registry", icon: Package },
		{ title: "Notifications", url: "/dashboard/settings/notifications", icon: Bell },
		{ title: "Certificates", url: "/dashboard/settings/certificates", icon: ShieldCheck },
	];

	function isActive(itemUrl: string): boolean {
		if (!currentPath) return false;
		if (itemUrl === "/dashboard" && currentPath === "/dashboard") return true;
		if (itemUrl === "/dashboard" && currentPath.startsWith("/dashboard")) {
			return currentPath === "/dashboard";
		}
		if (currentPath === itemUrl) return true;
		if (currentPath.startsWith(itemUrl)) {
			const nextChar = currentPath.charAt(itemUrl.length);
			return nextChar === "/";
		}
		return false;
	}

	function handleNav(url: string) {
		push(url);
	}
</script>

<SidebarGroup>
	<SidebarGroupLabel>Home</SidebarGroupLabel>
	<SidebarMenu>
		{#each homeItems as item (item.url)}
			<SidebarMenuItem>
				<SidebarMenuButton
					tooltipContent={item.title}
					class={cn(isActive(item.url) && "bg-border")}
					onclick={() => handleNav(item.url)}
				>
					{@const Icon = item.icon}
					<Icon class={cn(isActive(item.url) && "text-primary")} />
					<span>{item.title}</span>
				</SidebarMenuButton>
			</SidebarMenuItem>
		{/each}
	</SidebarMenu>
</SidebarGroup>

<SidebarGroup>
	<SidebarGroupLabel>Settings</SidebarGroupLabel>
	<SidebarMenu class="gap-1">
		{#each settingsItems as item (item.url)}
			<SidebarMenuItem>
				<SidebarMenuButton
					tooltipContent={item.title}
					class={cn(isActive(item.url) && "bg-border")}
					onclick={() => handleNav(item.url)}
				>
					{@const Icon = item.icon}
					<Icon class={cn(isActive(item.url) && "text-primary")} />
					<span>{item.title}</span>
				</SidebarMenuButton>
			</SidebarMenuItem>
		{/each}
	</SidebarMenu>
</SidebarGroup>
