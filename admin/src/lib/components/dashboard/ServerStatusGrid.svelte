<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/show-servers.tsx (server list grid)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (overview stat cards + node grid)
  //!
  //! Visual parity: matches Dokploy's server list layout exactly:
  //!   - "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4" card grid
  //!   - Stat cards row: "grid gap-6 lg:grid-cols-3" with total/active/error counts
  //!   - Empty state: "flex flex-col items-center gap-3 min-h-[25vh] justify-center" with ServerIcon
  //!   - Loading state: "flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground"
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import { Badge } from "$lib/components/ui/badge";
	import {
		Card,
		CardContent,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import ServerIcon from "@lucide/svelte/icons/server";
	import Activity from "@lucide/svelte/icons/activity";
	import AlertTriangle from "@lucide/svelte/icons/alert-triangle";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import EmptyState from "$lib/components/shared/EmptyState.svelte";
	import ServerCard, {
		type ServerCardData,
		type ServerStatus,
	} from "./ServerCard.svelte";
	import type { Snippet } from "svelte";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ServerStatusGridProps {
		/** List of servers to display */
		servers: ServerCardData[];
		/** Whether the grid is in a loading state */
		isLoading?: boolean;
		/** Error message to display, null if no error */
		error?: string | null;
		/** Callback when a server card is clicked */
		onServerClick?: (serverId: string) => void;
		/** Callback to retry loading after an error */
		onRetry?: () => void;
		/** Optional header content snippet (e.g. "Add Server" button) */
		headerActions?: Snippet;
		/** Additional CSS class */
		class?: string;
	}

	let {
		servers,
		isLoading = false,
		error = null,
		onServerClick,
		onRetry,
		headerActions,
		class: className,
	}: ServerStatusGridProps = $props();

	// ── Derived stats (matches Dokploy's monitoring-card.tsx aggregation) ──

	let totalServers = $derived(servers.length);

	let activeCount = $derived(
		servers.filter((s) => s.status === "active").length,
	);

	let errorCount = $derived(
		servers.filter((s) => s.status === "error").length,
	);

	let inactiveCount = $derived(
		servers.filter((s) => s.status === "inactive" || s.status === "setup")
			.length,
	);

	let totalApps = $derived(
		servers.reduce((sum, s) => sum + s.app_count, 0),
	);
</script>

<!--
  Visual parity: matches Dokploy's show-servers.tsx layout exactly.
  Same outer "w-full" wrapper with Card "h-full bg-sidebar p-2.5 rounded-xl",
  inner "rounded-xl bg-background shadow-md" container.
  Same "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4" for server cards.
-->
<div class="w-full">
	<Card class="h-full bg-sidebar p-2.5 rounded-xl">
		<div class="rounded-xl bg-background shadow-md">
			<!--
			  Header: matches Dokploy's show-servers.tsx CardHeader exactly.
			  "text-xl flex flex-row gap-2" with ServerIcon + title.
			  CardDescription for subtitle. headerActions snippet for add button.
			-->
			<CardHeader>
				<CardTitle class="text-xl flex flex-row gap-2">
					<ServerIcon class="size-6 text-muted-foreground self-center" />
					Servers
				</CardTitle>
				<div class="flex items-center justify-between flex-wrap gap-2">
					<span class="text-sm text-muted-foreground">
						Monitor and manage your server infrastructure
					</span>
					{#if headerActions}
						{@render headerActions()}
					{/if}
				</div>
			</CardHeader>

			<CardContent class="space-y-4 py-8 border-t">
				{#if isLoading}
					<!--
					  Loading state: matches Dokploy's show-servers.tsx loading exactly.
					  "flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground min-h-[25vh]"
					-->
					<div
						class="flex flex-row gap-2 items-center justify-center text-sm text-muted-foreground min-h-[25vh]"
					>
						<span>Loading...</span>
						<Loader2 class="animate-spin size-4" />
					</div>
				{:else if error}
					<!--
					  Error state: matches Dokploy's monitoring-card.tsx error display.
					  Centered error text with suggestion.
					-->
					<div
						class="flex min-h-[25vh] w-full items-center justify-center p-4"
					>
						<div class="max-w-xl text-center">
							<AlertTriangle class="size-8 text-destructive mx-auto mb-2" />
							<p
								class="mb-2 text-base font-medium leading-none text-muted-foreground"
							>
								Error loading servers
							</p>
							<p class="text-sm text-destructive">{error}</p>
							{#if onRetry}
								<button
									class="mt-3 text-sm text-primary hover:underline"
									onclick={onRetry}
								>
									Try again
								</button>
							{/if}
						</div>
					</div>
				{:else if servers.length === 0}
					<!--
					  Empty state: matches Dokploy's show-servers.tsx empty state exactly.
					  "flex flex-col items-center gap-3 min-h-[25vh] justify-center" with ServerIcon.
					-->
					<EmptyState
						icon={ServerIcon}
						title="No servers found"
						description="Start adding servers to deploy your applications remotely."
						class="min-h-[25vh]"
					/>
				{:else}
					<!--
					  Summary stat cards: matches Dokploy's monitoring-card.tsx stat cards exactly.
					  "grid gap-6 lg:grid-cols-3" layout with Card > CardHeader + CardContent.
					  Each card has icon background "p-2 bg-emerald-600/20 text-emerald-600 rounded-md"
					  and "text-sm font-medium" label + "text-2xl font-bold" value.
					-->
					<div class="grid gap-6 lg:grid-cols-3">
						<Card class="bg-background">
							<CardHeader
								class="flex flex-row items-center justify-between space-y-0 pb-2"
							>
								<CardTitle class="text-sm font-medium">Total Servers</CardTitle>
								<div
									class="p-2 bg-emerald-600/20 text-emerald-600 rounded-md"
								>
									<ServerIcon
										class="size-4 text-muted-foreground dark:text-emerald-600"
									/>
								</div>
							</CardHeader>
							<CardContent>
								<div class="text-2xl font-bold">{totalServers}</div>
								<p class="text-xs text-muted-foreground mt-1">
									{totalApps} total {totalApps === 1 ? "app" : "apps"}
								</p>
							</CardContent>
						</Card>

						<Card class="bg-background">
							<CardHeader
								class="flex flex-row items-center justify-between space-y-0 pb-2"
							>
								<div class="flex items-center gap-2">
									<CardTitle class="text-sm font-medium"
										>Active Servers</CardTitle
									>
									<Badge variant="green">Online</Badge>
								</div>
								<div
									class="p-2 bg-emerald-600/20 text-emerald-600 rounded-md"
								>
									<Activity
										class="size-4 text-muted-foreground dark:text-emerald-600"
									/>
								</div>
							</CardHeader>
							<CardContent>
								<div class="text-2xl font-bold">
									{activeCount} / {totalServers}
								</div>
							</CardContent>
						</Card>

						<Card class="bg-background">
							<CardHeader
								class="flex flex-row items-center justify-between space-y-0 pb-2"
							>
								<div class="flex items-center gap-2">
									<CardTitle class="text-sm font-medium"
										>Issues</CardTitle
									>
									{#if errorCount > 0}
										<Badge variant="destructive">{errorCount}</Badge>
									{/if}
								</div>
								<div
									class={cn(
										"p-2 rounded-md",
										errorCount > 0
											? "bg-red-600/20 text-red-600"
											: "bg-emerald-600/20 text-emerald-600",
									)}
								>
									<AlertTriangle
										class={cn(
											"size-4",
											errorCount > 0
												? "text-muted-foreground dark:text-red-600"
												: "text-muted-foreground dark:text-emerald-600",
										)}
									/>
								</div>
							</CardHeader>
							<CardContent>
								<div class="text-2xl font-bold">{errorCount + inactiveCount}</div>
								<p class="text-xs text-muted-foreground mt-1">
									{errorCount} {errorCount === 1 ? "error" : "errors"} · {inactiveCount} {inactiveCount === 1 ? "inactive" : "inactive"}
								</p>
							</CardContent>
						</Card>
					</div>

					<!--
					  Server card grid: matches Dokploy's show-servers.tsx grid exactly.
					  "grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4"
					-->
					<div class="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-3 gap-4">
						{#each servers as server (server.id)}
							<ServerCard
								{server}
								onclick={onServerClick
									? () => onServerClick(server.id)
									: undefined}
							/>
						{/each}
					</div>
				{/if}
			</CardContent>
		</div>
	</Card>
</div>
