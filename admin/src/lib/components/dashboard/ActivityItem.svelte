<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (recent deployments list items)
  //! Also references: dokploy/apps/dokploy/components/dashboard/deployments/show-deployments-table.tsx (row cells)
  //!
  //! Visual parity: matches Dokploy's deployment list item exactly:
  //!   - Status dot: "size-2 rounded-full shrink-0" with color class per status
  //!   - Name/secondary row: "flex flex-col min-w-0 flex-1" with "text-sm truncate" and "text-xs text-muted-foreground truncate"
  //!   - Server: "text-xs text-muted-foreground w-36 hidden lg:flex items-center justify-end gap-1.5 truncate"
  //!   - Status text: "text-xs text-muted-foreground w-20 text-right hidden sm:inline"
  //!   - Timestamp: "text-xs text-muted-foreground w-24 text-right hidden md:inline"
  //!   - Action link: "text-xs text-muted-foreground hover:text-foreground transition-colors"
-->
<script lang="ts">
	import { Server } from "lucide-svelte";
	import { cn } from "$lib/utils.js";

	// ── Status dot color map (matches Dokploy exactly) ────────────────────
	const STATUS_DOT_CLASS: Record<string, string> = {
		done: "bg-emerald-500",
		running: "bg-amber-500",
		error: "bg-red-500",
		cancelled: "bg-muted-foreground/40",
		idle: "bg-muted-foreground/40",
	};

	export interface ActivityItemProps {
		/** Unique identifier for the activity entry */
		id: string;
		/** Primary label (e.g. service name, deployment title) */
		title: string;
		/** Secondary label shown below the title (e.g. "project-name · environment") */
		subtitle?: string;
		/** Activity status — determines the dot color */
		status?: "done" | "running" | "error" | "cancelled" | "idle";
		/** Server name shown on larger screens */
		serverName?: string;
		/** Formatted timestamp (e.g. "5 minutes ago") */
		timeAgo?: string;
		/** Action link text (e.g. "logs →") */
		actionLabel?: string;
		/** Whether this item is in a loading/skeleton state */
		loading?: boolean;
		/** Click handler — navigates to the activity detail */
		onclick?: () => void;
		/** Additional CSS class for the outer element */
		class?: string;
	}

	let {
		id,
		title,
		subtitle,
		status = "idle",
		serverName,
		timeAgo,
		actionLabel = "logs →",
		loading = false,
		onclick,
		class: className,
	}: ActivityItemProps = $props();

	let dotClass = $derived(STATUS_DOT_CLASS[status] ?? STATUS_DOT_CLASS.idle);
</script>

<li class={cn("divide-y", className)}>
	{#if loading}
		<div class="flex items-center gap-4 px-5 py-4">
			<span class="size-2 rounded-full shrink-0 bg-muted-foreground/20"></span>
			<div class="flex flex-col gap-1 flex-1 min-w-0">
				<div class="h-4 w-40 rounded bg-muted-foreground/10 animate-pulse"></div>
				<div class="h-3 w-24 rounded bg-muted-foreground/10 animate-pulse"></div>
			</div>
			<div class="h-3 w-20 rounded bg-muted-foreground/10 animate-pulse hidden sm:block"></div>
			<div class="h-3 w-16 rounded bg-muted-foreground/10 animate-pulse hidden md:block"></div>
		</div>
	{:else}
		<button
			class="flex items-center gap-4 px-5 py-4 hover:bg-muted/40 transition-colors w-full text-left"
			{onclick}
		>
			<!-- Status dot -->
			<span
				class={cn("size-2 rounded-full shrink-0", dotClass)}
				aria-hidden="true"
			></span>

			<!-- Title + subtitle -->
			<div class="flex flex-col min-w-0 flex-1">
				<span class="text-sm truncate">{title}</span>
				{#if subtitle}
					<span class="text-xs text-muted-foreground truncate">{subtitle}</span>
				{/if}
			</div>

			<!-- Server name (visible on lg+) -->
			{#if serverName}
				<span class="text-xs text-muted-foreground w-36 hidden lg:flex items-center justify-end gap-1.5 truncate">
					<Server class="size-3 shrink-0" />
					<span class="truncate">{serverName}</span>
				</span>
			{/if}

			<!-- Status text (visible on sm+) -->
			<span class="text-xs text-muted-foreground w-20 text-right hidden sm:inline">
				{status}
			</span>

			<!-- Timestamp (visible on md+) -->
			{#if timeAgo}
				<span class="text-xs text-muted-foreground w-24 text-right hidden md:inline">
					{timeAgo}
				</span>
			{/if}

			<!-- Action link -->
			<span class="text-xs text-muted-foreground hover:text-foreground transition-colors">
				{actionLabel}
			</span>
		</button>
	{/if}
</li>
