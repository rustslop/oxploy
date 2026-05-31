<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/home/show-home.tsx (recentDeployments list items)
  //! Also references: dokploy/apps/dokploy/components/dashboard/application/deployments/show-deployments.tsx (deployment card rows)
  //! Used in: RecentDeployments list, dashboard home, deployment detail views

  Individual deployment entry card showing status indicator, service name,
  project/environment info, server name, status badge, and relative timestamp.
  Visual parity: matches Dokploy's home page deployment list items exactly —
  same status dot (size-2 rounded-full), same service name layout with project/environment
  subtitle, same server name with Server icon, same status text, same relative time display,
  same "logs →" link, same hover:bg-muted/40 transition.
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import DeployStatus from "$lib/components/shared/DeployStatus.svelte";
	import type { DeployStatusValue } from "$lib/components/shared/StatusTooltip.svelte";
	import Server from "@lucide/svelte/icons/server";
	import Rocket from "@lucide/svelte/icons/rocket";
	import Boxes from "@lucide/svelte/icons/boxes";
	import GitBranch from "@lucide/svelte/icons/git-branch";
	import Hash from "@lucide/svelte/icons/hash";
	import type { DeploymentWithService } from "$lib/api/queries/dashboard";

	// ── Types ────────────────────────────────────────────────────────────

	export type DeploymentServiceInfo = {
		type: "Application" | "Compose";
		name: string;
		projectId: string;
		environmentId: string;
		projectName: string;
		environmentName: string;
		serverName: string;
		href: string;
		branch?: string | null;
		commitHash?: string | null;
	};

	export interface DeploymentCardProps {
		/** The deployment data */
		deployment: DeploymentWithService;
		/** Resolved service info (application or compose details) */
		serviceInfo: DeploymentServiceInfo | null;
		/** Sequential index number (1-based, for display) */
		index?: number;
		/** Navigate callback when the card or "logs" link is clicked */
		onNavigate?: (href: string) => void;
		/** Additional CSS class */
		class?: string;
	}

	let {
		deployment,
		serviceInfo,
		index = 1,
		onNavigate,
		class: className,
	}: DeploymentCardProps = $props();

	// ── Status dot colors (matches Dokploy's statusDotClass exactly) ──

	const statusDotClass: Record<string, string> = {
		done: "bg-emerald-500",
		running: "bg-amber-500",
		error: "bg-red-500",
		idle: "bg-muted-foreground/40",
		cancelled: "bg-muted-foreground/40",
	};

	// ── Derived ──────────────────────────────────────────────────────────

	let status = $derived((deployment.status ?? "idle") as DeployStatusValue);
	let dotClass = $derived(statusDotClass[status ?? ""] ?? statusDotClass.idle);
	let relativeTime = $derived(formatDistanceToNow(new Date(deployment.created_at)));

	// ── Helpers ──────────────────────────────────────────────────────────

	/**
	 * Simple relative time formatter (replaces date-fns formatDistanceToNow).
	 * Produces strings like "3 seconds ago", "5 minutes ago", "2 hours ago",
	 * "3 days ago", matching Dokploy's formatDistanceToNow({ addSuffix: true }) output.
	 */
	function formatDistanceToNow(date: Date): string {
		const now = Date.now();
		const then = date.getTime();
		const diffMs = now - then;

		if (diffMs < 0) return "just now";

		const seconds = Math.floor(diffMs / 1000);
		const minutes = Math.floor(seconds / 60);
		const hours = Math.floor(minutes / 60);
		const days = Math.floor(hours / 24);
		const weeks = Math.floor(days / 7);
		const months = Math.floor(days / 30);
		const years = Math.floor(days / 365);

		if (seconds < 5) return "less than a minute ago";
		if (seconds < 60) return `${seconds} seconds ago`;
		if (minutes === 1) return "1 minute ago";
		if (minutes < 60) return `${minutes} minutes ago`;
		if (hours === 1) return "about 1 hour ago";
		if (hours < 24) return `about ${hours} hours ago`;
		if (days === 1) return "1 day ago";
		if (days < 7) return `${days} days ago`;
		if (weeks === 1) return "1 week ago";
		if (weeks < 5) return `${weeks} weeks ago`;
		if (months === 1) return "about 1 month ago";
		if (months < 12) return `about ${months} months ago`;
		if (years === 1) return "about 1 year ago";
		return `over ${years} years ago`;
	}

	function handleClick(): void {
		if (serviceInfo && onNavigate) {
			onNavigate(serviceInfo.href);
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's show-home.tsx recent deployment list item exactly.
  Same <li> with <Link> pattern, same flex items-center gap-4 px-5 py-4,
  same hover:bg-muted/40 transition-colors, same status dot, service name,
  project/environment subtitle, server with icon, status text, relative time, and "logs →" link.
-->
<li class={cn("list-none", className)}>
	<button
		type="button"
		class="flex w-full items-center gap-4 px-5 py-4 hover:bg-muted/40 transition-colors text-left rounded-lg"
		onclick={handleClick}
	>
		<!-- Status dot — matches Dokploy's size-2 rounded-full exactly -->
		<span
			class={cn("size-2 rounded-full shrink-0", dotClass)}
			aria-hidden="true"
		></span>

		<!-- Service icon + name + type badge -->
		<div class="flex items-center gap-2 min-w-0 flex-1">
			{#if serviceInfo}
				{#if serviceInfo.type === "Application"}
					<Rocket class="size-4 text-muted-foreground shrink-0"></Rocket>
				{:else}
					<Boxes class="size-4 text-muted-foreground shrink-0"></Boxes>
				{/if}
				<div class="flex flex-col min-w-0">
					<span class="text-sm font-medium truncate">{serviceInfo.name}</span>
					<span class="text-xs text-muted-foreground truncate">
						{serviceInfo.projectName} &middot; {serviceInfo.environmentName}
					</span>
				</div>
			{:else}
				<div class="flex flex-col min-w-0">
					<span class="text-sm text-muted-foreground">Unknown service</span>
				</div>
			{/if}
		</div>

		<!-- Branch + commit info (hidden on small screens) -->
		{#if serviceInfo && (serviceInfo.branch || serviceInfo.commitHash)}
			<span class="text-xs text-muted-foreground hidden lg:flex items-center gap-1 truncate max-w-48">
				{#if serviceInfo.branch}
					<GitBranch class="size-3 shrink-0"></GitBranch>
					<span class="truncate">{serviceInfo.branch}</span>
				{/if}
				{#if serviceInfo.commitHash}
					<Hash class="size-3 shrink-0"></Hash>
					<span class="font-mono truncate">{serviceInfo.commitHash.slice(0, 7)}</span>
				{/if}
			</span>
		{/if}

		<!-- Server name with icon (hidden on small screens) -->
		{#if serviceInfo}
			<span class="text-xs text-muted-foreground w-36 hidden lg:flex items-center justify-end gap-1.5 truncate">
				<Server class="size-3 shrink-0"></Server>
				<span class="truncate">{serviceInfo.serverName}</span>
			</span>
		{/if}

		<!-- Status badge (hidden on small screens) -->
		<span class="text-xs text-muted-foreground w-20 text-right hidden sm:inline">
			<DeployStatus status={status} mode="badge"></DeployStatus>
		</span>

		<!-- Relative time (hidden on medium-and-down) -->
		<span class="text-xs text-muted-foreground w-24 text-right hidden md:inline">
			{relativeTime}
		</span>

		<!-- "logs →" link -->
		<span class="text-xs text-muted-foreground hover:text-foreground transition-colors">
			logs &rarr;
		</span>
	</button>
</li>
