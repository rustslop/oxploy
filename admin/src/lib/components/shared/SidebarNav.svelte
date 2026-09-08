<script lang="ts">
	import { push } from "svelte-spa-router";
	import {
		House,
		LayoutDashboard,
		Folder,
		Rocket,
		Blocks,
		BarChart3,
		Clock,
		PieChart,
		User,
		Server,
		Users,
		KeyRound,
		KeySquare,
		GitBranch,
		Package,
		Bell,
		ShieldCheck,
		Shield,
		Tag,
		Database,
		Boxes,
		Bot,
		Activity,
		FileText,
		Globe,
		FileCode2,
		ClipboardList,
		MonitorSmartphone,
		Gauge,
		Earth,
		Vault,
		Network,
		ArrowLeftRight,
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
		{ title: "Overview", url: "/dashboard/overview", icon: LayoutDashboard },
		{ title: "Projects", url: "/dashboard/projects", icon: Folder },
		{ title: "Deployments", url: "/dashboard/deployments", icon: Rocket },
		{ title: "Docker", url: "/dashboard/docker", icon: Blocks },
		{ title: "Monitoring", url: "/dashboard/monitoring", icon: BarChart3 },
		{ title: "Schedules", url: "/dashboard/schedules", icon: Clock },
		{ title: "Swarm", url: "/dashboard/swarm", icon: PieChart },
		{ title: "Access Logs", url: "/dashboard/access-logs", icon: FileText },
		{ title: "Requests", url: "/dashboard/requests", icon: Globe },
		{ title: "Traefik", url: "/dashboard/traefik", icon: FileCode2 },
	];

	const settingsItems: NavItem[] = [
		{ title: "Web Server", url: "/dashboard/settings/server", icon: Activity },
		{ title: "Profile", url: "/dashboard/settings/profile", icon: User },
		{ title: "Servers", url: "/dashboard/settings/servers", icon: Server },
		{ title: "Users", url: "/dashboard/settings/users", icon: Users },
		{ title: "SSH Keys", url: "/dashboard/settings/ssh-keys", icon: KeyRound },
		{ title: "AI", url: "/dashboard/settings/ai", icon: Bot },
		{ title: "Tags", url: "/dashboard/settings/tags", icon: Tag },
		{ title: "Git Providers", url: "/dashboard/settings/git-providers", icon: GitBranch },
		{ title: "Registry", url: "/dashboard/settings/registry", icon: Package },
		{ title: "S3 Destinations", url: "/dashboard/settings/destinations", icon: Database },
		{ title: "Certificates", url: "/dashboard/settings/certificates", icon: ShieldCheck },
		{ title: "Cluster", url: "/dashboard/settings/cluster", icon: Boxes },
		{ title: "Notifications", url: "/dashboard/settings/notifications", icon: Bell },
		{ title: "Two-Factor Auth", url: "/dashboard/settings/2fa", icon: Shield },
		{ title: "Audit Logs", url: "/dashboard/settings/audit-logs", icon: ClipboardList },
		{ title: "Sessions", url: "/dashboard/settings/sessions", icon: MonitorSmartphone },
		{ title: "API Keys", url: "/dashboard/settings/api-keys", icon: KeySquare },
		{ title: "Deployments", url: "/dashboard/settings/deployments", icon: Gauge },
		{ title: "DNS Providers", url: "/dashboard/settings/dns", icon: Earth },
		{ title: "Secrets", url: "/dashboard/settings/secrets", icon: Vault },
		{ title: "Networks", url: "/dashboard/settings/networks", icon: Network },
		{ title: "Redirects", url: "/dashboard/settings/redirects", icon: ArrowLeftRight },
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
