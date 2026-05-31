<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/settings/servers/show-servers.tsx (individual server card)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/details/details-card.tsx (NodeCard)
  //! Also maps to: dokploy/apps/dokploy/components/dashboard/swarm/monitoring-card.tsx (stat cards)
  //!
  //! Visual parity: matches Dokploy's server card exactly:
  //!   - "relative hover:shadow-lg transition-shadow flex flex-col bg-transparent" card
  //!   - "flex items-center gap-2" header with ServerIcon + CardTitle
  //!   - Badge variant="default"/"secondary"/"destructive" for status/type
  //!   - "flex items-center gap-2 text-sm" detail rows with icon + muted label + value
  //!   - Status dot: "size-2 rounded-full" with bg-green-500/bg-red-500/bg-muted-foreground/40
  //!   - CPU/Memory summary: "text-2xl font-bold" value + "text-sm font-medium text-muted-foreground" label
  //!   - App count badge in header area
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
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import ServerIcon from "@lucide/svelte/icons/server";
	import Cpu from "@lucide/svelte/icons/cpu";
	import MemoryStick from "@lucide/svelte/icons/memory-stick";
	import Box from "@lucide/svelte/icons/box";
	import Network from "@lucide/svelte/icons/network";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import { Skeleton } from "$lib/components/ui/skeleton";

	// ── Types ────────────────────────────────────────────────────────────

	/** Server status values matching Dokploy's serverStatus field */
	export type ServerStatus = "active" | "inactive" | "error" | "setup";

	export interface ServerCardData {
		/** Unique server identifier */
		id: string;
		/** Display name of the server */
		name: string;
		/** Server status */
		status: ServerStatus;
		/** Server type (e.g. "default" or "build") */
		server_type: string;
		/** IP address */
		ip_address: string;
		/** SSH port */
		port: number;
		/** Username for SSH */
		username: string;
		/** CPU usage percentage (0-100), null if unavailable */
		cpu_percent: number | null;
		/** Memory usage percentage (0-100), null if unavailable */
		memory_percent: number | null;
		/** Memory used in MB, null if unavailable */
		memory_used_mb: number | null;
		/** Total memory in MB, null if unavailable */
		memory_total_mb: number | null;
		/** Number of applications running on this server */
		app_count: number;
		/** Whether the server has an SSH key configured */
		has_ssh_key: boolean;
		/** Docker version string, null if unknown */
		docker_version: string | null;
	}

	export interface ServerCardProps {
		/** Server data to display */
		server: ServerCardData;
		/** Whether the card is in a loading state */
		loading?: boolean;
		/** Optional click handler for the card */
		onclick?: () => void;
		/** Additional CSS class */
		class?: string;
	}

	let {
		server,
		loading = false,
		onclick,
		class: className,
	}: ServerCardProps = $props();

	// ── Status configuration (matches Dokploy exactly) ──────────────────

	type StatusConfig = {
		dotClass: string;
		badgeVariant: "default" | "destructive" | "secondary" | "outline";
		label: string;
	};

	const statusConfig: Record<ServerStatus, StatusConfig> = {
		active: {
			dotClass: "bg-green-500",
			badgeVariant: "default",
			label: "active",
		},
		inactive: {
			dotClass: "bg-muted-foreground/40",
			badgeVariant: "secondary",
			label: "inactive",
		},
		error: {
			dotClass: "bg-red-500",
			badgeVariant: "destructive",
			label: "error",
		},
		setup: {
			dotClass: "bg-amber-500",
			badgeVariant: "outline",
			label: "setup",
		},
	};

	let config = $derived(statusConfig[server.status] ?? statusConfig.inactive);

	// ── CPU/Memory formatted values ────────────────────────────────────

	let cpuDisplay = $derived(
		server.cpu_percent !== null ? `${Math.round(server.cpu_percent)}%` : "--",
	);

	let memoryDisplay = $derived(
		server.memory_percent !== null
			? `${Math.round(server.memory_percent)}%`
			: "--",
	);

	let memoryDetail = $derived(
		server.memory_used_mb !== null && server.memory_total_mb !== null
			? `${server.memory_used_mb.toFixed(1)} / ${server.memory_total_mb.toFixed(0)} MB`
			: null,
	);
</script>

<!--
  Visual parity: matches Dokploy's server card in show-servers.tsx exactly.
  Same Card with "relative hover:shadow-lg transition-shadow flex flex-col bg-transparent".
  Same CardHeader with "flex items-center gap-2" and ServerIcon.
  Same Badge for status and type. Same detail rows with icon + muted label + value.
-->
{#if loading}
	<!--
	  Loading state: matches Dokploy's card skeleton pattern with Skeleton placeholders.
	-->
	<Card class="relative flex flex-col bg-transparent">
		<CardHeader class="pb-3">
			<div class="flex items-center justify-between">
				<div class="flex items-center gap-2">
					<Skeleton class="size-5 rounded" />
					<Skeleton class="h-5 w-28 rounded" />
				</div>
				<Skeleton class="h-5 w-16 rounded-full" />
			</div>
			<div class="flex gap-2 mt-2">
				<Skeleton class="h-5 w-14 rounded-full" />
				<Skeleton class="h-5 w-14 rounded-full" />
			</div>
		</CardHeader>
		<CardContent class="space-y-3 flex-1 flex flex-col">
			<Skeleton class="h-4 w-full rounded" />
			<Skeleton class="h-4 w-3/4 rounded" />
			<div class="grid grid-cols-2 gap-3 pt-2 border-t">
				<div class="space-y-1">
					<Skeleton class="h-3 w-10 rounded" />
					<Skeleton class="h-6 w-12 rounded" />
				</div>
				<div class="space-y-1">
					<Skeleton class="h-3 w-12 rounded" />
					<Skeleton class="h-6 w-12 rounded" />
				</div>
			</div>
		</CardContent>
	</Card>
{:else}
	<Card
		class={cn(
			"relative hover:shadow-lg transition-shadow flex flex-col bg-transparent",
			onclick && "cursor-pointer",
			className,
		)}
		role={onclick ? "button" : undefined}
		tabindex={onclick ? 0 : undefined}
		{onclick}
		onkeydown={(e) => {
			if (onclick && (e.key === "Enter" || e.key === " ")) {
				e.preventDefault();
				onclick();
			}
		}}
	>
		<!--
		  CardHeader: matches Dokploy's show-servers.tsx exactly.
		  "flex items-start justify-between" layout with ServerIcon + CardTitle,
		  status Badge, and type Badge. App count shown as a tooltip icon badge.
		-->
		<CardHeader class="pb-3">
			<div class="flex items-start justify-between">
				<div class="flex items-center gap-2">
					<ServerIcon class="size-5 text-muted-foreground" />
					<CardTitle class="text-lg">{server.name}</CardTitle>
				</div>
				<TooltipProvider>
					<Tooltip>
						<TooltipTrigger>
							<Badge variant="outline" class="gap-1">
								<Box class="size-3" />
								{server.app_count}
							</Badge>
						</TooltipTrigger>
						<TooltipContent side="bottom">
							<p class="text-sm">
								{server.app_count} {server.app_count === 1 ? "app" : "apps"} running
							</p>
						</TooltipContent>
					</Tooltip>
				</TooltipProvider>
			</div>
			<div class="flex gap-2 mt-2 flex-wrap">
				<Badge variant={config.badgeVariant}>
					<span
						class={cn("size-2 rounded-full shrink-0", config.dotClass)}
						aria-hidden="true"></span>
					{config.label}
				</Badge>
				<Badge
					variant={server.server_type === "build" ? "secondary" : "default"}
				>
					{server.server_type}
				</Badge>
			</div>
		</CardHeader>

		<!--
		  CardContent: matches Dokploy's server card detail rows exactly.
		  "flex items-center gap-2 text-sm" with icon + muted label + value.
		  CPU/Memory summary grid at the bottom with border-t separator.
		-->
		<CardContent class="space-y-3 flex-1 flex flex-col">
			<div class="flex items-center gap-2 text-sm">
				<Network class="size-4 text-muted-foreground" />
				<span class="text-muted-foreground">IP:</span>
				<Badge variant="outline">{server.ip_address}</Badge>
				<span class="text-muted-foreground">Port:</span>
				<span class="font-medium">{server.port}</span>
			</div>

			{#if server.docker_version}
				<div class="flex items-center gap-2 text-sm">
					<Box class="size-4 text-muted-foreground" />
					<span class="text-muted-foreground">Docker:</span>
					<span class="font-medium">{server.docker_version}</span>
				</div>
			{/if}

			<!--
			  CPU/Memory summary: matches Dokploy's monitoring stat cards.
			  "grid grid-cols-2 gap-4" layout with icon + value + label pattern
			  from show-paid-monitoring.tsx exactly.
			-->
			<div class="grid grid-cols-2 gap-3 pt-3 border-t mt-auto">
				<div class="space-y-1">
					<div class="flex items-center gap-1.5">
						<Cpu class="size-3.5 text-muted-foreground" />
						<span class="text-xs text-muted-foreground">CPU</span>
					</div>
					<span class="text-xl font-bold">{cpuDisplay}</span>
				</div>
				<div class="space-y-1">
					<div class="flex items-center gap-1.5">
						<MemoryStick class="size-3.5 text-muted-foreground" />
						<span class="text-xs text-muted-foreground">Memory</span>
					</div>
					<span class="text-xl font-bold">{memoryDisplay}</span>
					{#if memoryDetail}
						<span class="text-xs text-muted-foreground block">{memoryDetail}</span>
					{/if}
				</div>
			</div>
		</CardContent>
	</Card>
{/if}
