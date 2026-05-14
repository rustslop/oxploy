<script lang="ts">
	import { router, push } from "svelte-spa-router";
	import { LogOut, Moon, Sun, Monitor, User } from "lucide-svelte";
	import Logo from "$lib/components/shared/Logo.svelte";
	import SidebarNav from "$lib/components/shared/SidebarNav.svelte";
	import {
		SidebarProvider,
		Sidebar,
		SidebarContent,
		SidebarFooter,
		SidebarHeader,
		SidebarInset,
		SidebarMenu,
		SidebarMenuButton,
		SidebarMenuItem,
		SidebarRail,
		SidebarTrigger,
	} from "$lib/components/ui/sidebar";
	import {
		Breadcrumb,
		BreadcrumbItem,
		BreadcrumbLink,
		BreadcrumbList,
	} from "$lib/components/ui/breadcrumb";
	import {
		DropdownMenu,
		DropdownMenuContent,
		DropdownMenuItem,
		DropdownMenuLabel,
		DropdownMenuRadioGroup,
		DropdownMenuRadioItem,
		DropdownMenuSeparator,
		DropdownMenuTrigger,
	} from "$lib/components/ui/dropdown-menu";
	import { Separator } from "$lib/components/ui/separator";
	import { Button } from "$lib/components/ui/button";
	import { getTheme, setTheme, resolvedTheme, type Theme } from "$lib/stores/theme.svelte";
	import { usersApi, type User as UserType } from "$lib/api/client";

	let { children }: { children: import("svelte").Snippet } = $props();

	// Fetch current user from API
	let currentUser = $state<UserType | null>(null);
	let userDisplayName = $derived(currentUser ? (currentUser.first_name || currentUser.email.split("@")[0]) : "...");
	let userEmail = $derived(currentUser?.email ?? "...");

	async function fetchUser() {
		try {
			currentUser = await usersApi.me();
		} catch {
			// If fetch fails (e.g. not logged in), redirect to login
			push("/");
		}
	}

	$effect(() => {
		fetchUser();
	});

	const allNavItems = [
		{ title: "Home", url: "/dashboard" },
		{ title: "Projects", url: "/dashboard/projects" },
		{ title: "Deployments", url: "/dashboard/deployments" },
		{ title: "Docker", url: "/dashboard/docker" },
		{ title: "Monitoring", url: "/dashboard/monitoring" },
		{ title: "Schedules", url: "/dashboard/schedules" },
		{ title: "Swarm", url: "/dashboard/swarm" },
		{ title: "Access Logs", url: "/dashboard/access-logs" },
		{ title: "Web Server", url: "/dashboard/settings/server" },
		{ title: "Profile", url: "/dashboard/settings/profile" },
		{ title: "Servers", url: "/dashboard/settings/servers" },
		{ title: "Users", url: "/dashboard/settings/users" },
		{ title: "SSH Keys", url: "/dashboard/settings/ssh-keys" },
		{ title: "AI", url: "/dashboard/settings/ai" },
		{ title: "Tags", url: "/dashboard/settings/tags" },
		{ title: "Git Providers", url: "/dashboard/settings/git-providers" },
		{ title: "Registry", url: "/dashboard/settings/registry" },
		{ title: "S3 Destinations", url: "/dashboard/settings/destinations" },
		{ title: "Certificates", url: "/dashboard/settings/certificates" },
		{ title: "Cluster", url: "/dashboard/settings/cluster" },
		{ title: "Notifications", url: "/dashboard/settings/notifications" },
	];

	function findActiveLabel(path: string): string {
		// Handle deep project routes
		if (path.includes("/project/") && path.includes("/environment/")) {
			const parts = path.split("/");
			if (path.includes("/application/") || path.includes("/compose/")) {
				return "Service Detail";
			}
			return "Environment";
		}

		for (const item of allNavItems) {
			if (path === item.url) return item.title;
		}

		let bestMatch = allNavItems[0];
		let bestLength = 0;

		for (const item of allNavItems) {
			if (path.startsWith(item.url + "/") && item.url.length > bestLength) {
				bestMatch = item;
				bestLength = item.url.length;
			}
		}

		return bestMatch.title;
	}

	function handleLogout() {
		push("/");
	}
</script>

<SidebarProvider
	style="--sidebar-width: 19.5rem; --sidebar-width-mobile: 19.5rem;"
>
	<Sidebar collapsible="icon" variant="floating">
		<SidebarHeader>
			<SidebarMenu>
				<SidebarMenuItem>
					<SidebarMenuButton size="lg" class="group-data-[collapsible=icon]:!p-0" onclick={() => push("/dashboard")}>
						<div class="flex aspect-square size-8 items-center justify-center rounded-lg bg-primary text-primary-foreground">
							<Logo class="size-4" />
						</div>
						<div class="grid flex-1 text-left text-sm leading-tight">
							<span class="truncate font-semibold">Oxploy</span>
							<span class="truncate text-xs text-muted-foreground">Deployment Platform</span>
						</div>
					</SidebarMenuButton>
				</SidebarMenuItem>
			</SidebarMenu>
		</SidebarHeader>

		<SidebarContent>
			<SidebarNav currentPath={router.location} />
		</SidebarContent>

		<SidebarFooter>
			<SidebarMenu>
				<SidebarMenuItem>
					<DropdownMenu>
						<DropdownMenuTrigger>
							<SidebarMenuButton size="lg">
								<div class="flex aspect-square size-8 items-center justify-center rounded-lg bg-muted text-muted-foreground">
									<User class="size-4" />
								</div>
								<div class="grid flex-1 text-left text-sm leading-tight">
									<span class="truncate font-semibold">{userDisplayName}</span>
									<span class="truncate text-xs text-muted-foreground">{userEmail}</span>
								</div>
							</SidebarMenuButton>
						</DropdownMenuTrigger>
						<DropdownMenuContent
							class="w-[--reka-popper-anchor-width] min-w-56 rounded-lg"
							side="bottom"
							align="end"
							sideOffset={4}
						>
							<DropdownMenuLabel class="p-0 font-normal">
								<div class="flex items-center gap-2 px-1 py-1.5 text-left text-sm">
									<div class="flex aspect-square size-8 items-center justify-center rounded-lg bg-muted text-muted-foreground">
										<User class="size-4" />
									</div>
									<div class="grid flex-1 text-left text-sm leading-tight">
										<span class="truncate font-semibold">{userDisplayName}</span>
										<span class="truncate text-xs text-muted-foreground">{userEmail}</span>
									</div>
								</div>
							</DropdownMenuLabel>
							<DropdownMenuSeparator />
							<DropdownMenuItem onclick={() => push("/dashboard/settings/profile")}>
								Profile
							</DropdownMenuItem>
							<DropdownMenuSeparator />
							<DropdownMenuItem variant="destructive" onclick={handleLogout}>
								<LogOut class="mr-2 size-4" />
								Log out
							</DropdownMenuItem>
						</DropdownMenuContent>
					</DropdownMenu>
				</SidebarMenuItem>
				<SidebarMenuItem>
					<div class="px-3 text-xs text-muted-foreground text-center group-data-[collapsible=icon]:hidden">
						Version 0.1.0
					</div>
				</SidebarMenuItem>
			</SidebarMenu>
		</SidebarFooter>

		<SidebarRail />
	</Sidebar>

	<SidebarInset>
		<header class="flex h-16 shrink-0 items-center gap-2 transition-[width,height] ease-linear group-has-[[data-collapsible=icon]]/sidebar-wrapper:h-12">
			<div class="flex items-center justify-between w-full px-4">
				<div class="flex items-center gap-2">
					<SidebarTrigger class="-ml-1" />
					<Separator orientation="vertical" class="mr-2 h-4" />
					<Breadcrumb>
						<BreadcrumbList>
							{#if router.location.includes("/project/")}
								<BreadcrumbItem>
									<BreadcrumbLink href="/dashboard/projects" onclick={(e) => { e.preventDefault(); push("/dashboard/projects"); }}>
										Projects
									</BreadcrumbLink>
								</BreadcrumbItem>
								{#if router.location.includes("/environment/")}
									<BreadcrumbItem>
										<BreadcrumbLink onclick={(e) => {
											e.preventDefault();
											const base = router.location.split("/application/")[0] || router.location.split("/compose/")[0] || router.location;
											push(base);
										}}>
											Environment
										</BreadcrumbLink>
									</BreadcrumbItem>
									{#if router.location.includes("/application/") || router.location.includes("/compose/")}
										<BreadcrumbItem>
											<span class="text-muted-foreground">Service</span>
										</BreadcrumbItem>
									{/if}
								{/if}
							{:else}
								<BreadcrumbItem class="block">
									<BreadcrumbLink href="/dashboard" onclick={(e) => { e.preventDefault(); push("/dashboard"); }}>
										{findActiveLabel(router.location)}
									</BreadcrumbLink>
								</BreadcrumbItem>
							{/if}
						</BreadcrumbList>
					</Breadcrumb>
				</div>
				<div class="flex items-center gap-2">
					<DropdownMenu>
						<DropdownMenuTrigger>
							<Button variant="ghost" size="icon">
								{#if resolvedTheme() === "dark"}
									<Moon class="size-4" />
								{:else}
									<Sun class="size-4" />
								{/if}
								<span class="sr-only">Toggle theme</span>
							</Button>
						</DropdownMenuTrigger>
						<DropdownMenuContent align="end">
							<DropdownMenuLabel>Theme</DropdownMenuLabel>
							<DropdownMenuSeparator />
							<DropdownMenuRadioGroup value={getTheme()} onValueChange={(v) => setTheme(v as Theme)}>
								<DropdownMenuRadioItem value="light">
									<Sun class="mr-2 size-4" />
									Light
								</DropdownMenuRadioItem>
								<DropdownMenuRadioItem value="dark">
									<Moon class="mr-2 size-4" />
									Dark
								</DropdownMenuRadioItem>
								<DropdownMenuRadioItem value="system">
									<Monitor class="mr-2 size-4" />
									System
								</DropdownMenuRadioItem>
							</DropdownMenuRadioGroup>
						</DropdownMenuContent>
					</DropdownMenu>
				</div>
			</div>
		</header>

		<div class="flex flex-col w-full p-4 pt-0">
			{@render children()}
		</div>
	</SidebarInset>
</SidebarProvider>
