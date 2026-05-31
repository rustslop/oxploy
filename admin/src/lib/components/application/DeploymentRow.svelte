<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/deployments/show-deployments.tsx (individual deployment row)
  //! Also references: dokploy/apps/dokploy/components/shared/status-tooltip.tsx, date-tooltip.tsx
  //! Used in: DeploymentHistory list, deployment tab on application detail page

  Individual deployment entry row showing status indicator, deployment number,
  title/commit message, description hash, relative timestamp, duration badge,
  and action buttons (View, Kill Process, Delete, Rollback).
  Visual parity: matches Dokploy's deployment row exactly — same flex layout
  (flex-col sm:flex-row sm:items-center sm:justify-between), same status dot
  (StatusTooltip with size-2.5), same truncated title with show more/less toggle,
  same description hash in mono font, same date tooltip + duration badge with Clock icon,
  same action button row (Kill Process destructive, View default, Delete destructive,
  Rollback secondary with RefreshCcw icon).

  Props:
    deployment — the deployment data object
    index — 1-based index for display numbering
    serverId — optional server ID for log viewing
    onView — callback when "View" is clicked (receives deployment)
    onKillProcess — callback when "Kill Process" is clicked (receives deployment id)
    onDelete — callback when "Delete" is clicked (receives deployment id)
    onRollback — callback when "Rollback" is clicked (receives rollback id)
    isKilling — whether a kill request is in progress
    isDeleting — whether a delete request is in progress
    isRollingBack — whether a rollback request is in progress
    showRollback — whether to show rollback button (only for application type)
-->
<script lang="ts">
	import { cn } from "$lib/utils.js";
	import type { Deployment } from "$lib/api/client";
	import type { DeployStatusValue } from "$lib/components/shared/StatusTooltip.svelte";
	import StatusTooltip from "$lib/components/shared/StatusTooltip.svelte";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import Clock from "@lucide/svelte/icons/clock";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import RefreshCcw from "@lucide/svelte/icons/refresh-ccw";
	import ChevronDown from "@lucide/svelte/icons/chevron-down";
	import ChevronUp from "@lucide/svelte/icons/chevron-up";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DeploymentRowProps {
		/** The deployment data */
		deployment: Deployment;
		/** 1-based index for display numbering */
		index: number;
		/** Optional server ID for the build server */
		serverId?: string;
		/** Callback when "View" button is clicked */
		onView: (deployment: Deployment) => void;
		/** Callback when "Kill Process" is clicked */
		onKillProcess?: (deploymentId: string) => void;
		/** Callback when "Delete" is clicked */
		onDelete?: (deploymentId: string) => void;
		/** Callback when "Rollback" is clicked */
		onRollback?: (rollbackId: string) => void;
		/** Whether a kill request is in progress */
		isKilling?: boolean;
		/** Whether a delete request is in progress */
		isDeleting?: boolean;
		/** Whether a rollback request is in progress */
		isRollingBack?: boolean;
		/** Whether to show the rollback button */
		showRollback?: boolean;
	}

	let {
		deployment,
		index,
		serverId,
		onView,
		onKillProcess,
		onDelete,
		onRollback,
		isKilling = false,
		isDeleting = false,
		isRollingBack = false,
		showRollback = false,
	}: DeploymentRowProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let isExpanded = $state(false);

	// ── Constants ────────────────────────────────────────────────────────

	const MAX_DESCRIPTION_LENGTH = 200;

	// ── Derived ──────────────────────────────────────────────────────────

	let status = $derived((deployment.status ?? "idle") as DeployStatusValue);

	let titleText = $derived(deployment?.title?.trim() || "");

	let needsTruncation = $derived(titleText.length > MAX_DESCRIPTION_LENGTH);

	let canDelete = $derived(
		deployment.status === "done" || deployment.status === "error",
	);

	let showKillProcess = $derived(
		deployment.pid !== null && deployment.pid !== undefined && deployment.status === "running",
	);

	let durationSeconds = $derived(() => {
		if (!deployment.started_at || !deployment.finished_at) return null;
		const start = new Date(deployment.started_at).getTime();
		const finish = new Date(deployment.finished_at).getTime();
		return Math.floor((finish - start) / 1000);
	});

	let durationText = $derived(() => {
		const seconds = durationSeconds();
		if (seconds === null) return null;
		return formatDuration(seconds);
	});

	let displayTitle = $derived(
		isExpanded || !needsTruncation ? titleText : truncateDescription(titleText),
	);

	// ── Helpers ──────────────────────────────────────────────────────────

	function formatDuration(seconds: number): string {
		if (seconds < 60) return `${seconds}s`;
		const minutes = Math.floor(seconds / 60);
		const remainingSeconds = seconds % 60;
		return `${minutes}m ${remainingSeconds}s`;
	}

	function truncateDescription(description: string): string {
		if (description.length <= MAX_DESCRIPTION_LENGTH) {
			return description;
		}
		const truncated = description.slice(0, MAX_DESCRIPTION_LENGTH);
		const lastSpace = truncated.lastIndexOf(" ");
		if (lastSpace > MAX_DESCRIPTION_LENGTH - 20 && lastSpace > 0) {
			return `${truncated.slice(0, lastSpace)}...`;
		}
		return `${truncated}...`;
	}

	function formatRelativeTime(dateStr: string): string {
		const now = Date.now();
		const then = new Date(dateStr).getTime();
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

	function formatFullDate(dateStr: string): string {
		return new Date(dateStr).toLocaleString(undefined, {
			dateStyle: "long",
			timeStyle: "medium",
		});
	}

	function toggleExpanded() {
		isExpanded = !isExpanded;
	}

	function handleView() {
		onView(deployment);
	}
</script>

<!--
  Visual parity: matches Dokploy's show-deployments.tsx deployment row exactly.
  Same flex-col gap-4 rounded-lg border p-4 sm:flex-row sm:items-center sm:justify-between.
  Same left section with status dot + index + status text, title with truncation,
  and description hash. Same right section with date + duration, and action buttons.
-->
<div class="flex flex-col gap-4 rounded-lg border p-4 sm:flex-row sm:items-center sm:justify-between">
	<!-- Left: status, title, description -->
	<div class="flex flex-1 flex-col min-w-0">
		<span class="flex items-center gap-4 font-medium capitalize text-foreground">
			{index}. {deployment.status}
			<StatusTooltip status={status} class="size-2.5" />
		</span>

		<div class="flex flex-col gap-1">
			{#if titleText}
				<span class="break-words text-sm text-muted-foreground whitespace-pre-wrap">
					{displayTitle}
				</span>
			{/if}
			{#if needsTruncation}
				<button
					type="button"
					onclick={toggleExpanded}
					class="flex items-center gap-1 text-xs text-muted-foreground hover:text-foreground transition-colors w-fit mt-1 cursor-pointer"
					aria-label={isExpanded ? "Collapse commit message" : "Expand commit message"}
				>
					{#if isExpanded}
						<ChevronUp class="size-3" />
						Show less
					{:else}
						<ChevronDown class="size-3" />
						Show more
					{/if}
				</button>
			{/if}
			{#if deployment.description?.trim()}
				<span class="text-xs text-muted-foreground font-mono">
					{deployment.description}
				</span>
			{/if}
		</div>
	</div>

	<!-- Right: date, duration, actions -->
	<div class="flex w-full flex-col items-start gap-2 sm:w-auto sm:max-w-[300px] sm:items-end sm:justify-start">
		<!-- Date + Duration -->
		<div class="text-sm capitalize text-muted-foreground flex flex-wrap items-center gap-2">
			<span
				class="flex items-center text-muted-foreground text-sm"
				title={formatFullDate(deployment.created_at)}
			>
				{formatRelativeTime(deployment.created_at)}
			</span>
			{#if durationText}
				<Badge variant="outline" class="text-[10px] gap-1 flex items-center">
					<Clock class="size-3" />
					{durationText}
				</Badge>
			{/if}
		</div>

		<!-- Action buttons -->
		<div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:items-center sm:justify-end">
			{#if showKillProcess}
				<ConfirmDialog
					title="Kill Process"
					description="Are you sure you want to kill the process?"
					variant="destructive"
					confirmLabel="Kill Process"
					onconfirm={() => onKillProcess?.(deployment.id)}
				>
					<Button
						variant="destructive"
						size="sm"
						disabled={isKilling}
						class="w-full sm:w-auto"
					>
						{#if isKilling}
							<Spinner size="sm" class="mr-1" />
						{/if}
						Kill Process
					</Button>
				</ConfirmDialog>
			{/if}

			<Button
				onclick={handleView}
				class="w-full sm:w-auto"
			>
				View
			</Button>

			{#if canDelete && onDelete}
				<ConfirmDialog
					title="Delete Deployment"
					description="Are you sure you want to delete this deployment? This action cannot be undone."
					variant="destructive"
					confirmLabel="Delete"
					onconfirm={() => onDelete(deployment.id)}
				>
					<Button
						variant="destructive"
						size="sm"
						disabled={isDeleting}
					>
						{#if isDeleting}
							<Spinner size="sm" class="mr-1" />
						{/if}
						Delete
						<Trash2 class="size-4" />
					</Button>
				</ConfirmDialog>
			{/if}

			{#if deployment.rollback && deployment.status === "done" && showRollback && onRollback}
				<ConfirmDialog
					title="Rollback to this deployment"
					description="Are you sure you want to rollback to this deployment? Please wait a few seconds while the image is pulled from the registry."
					variant="default"
					confirmLabel="Rollback"
					onconfirm={() => onRollback(deployment.rollback!.rollback_id)}
				>
					<Button
						variant="secondary"
						size="sm"
						disabled={isRollingBack}
						class="w-full sm:w-auto"
					>
						{#if isRollingBack}
							<Spinner size="sm" class="mr-1" />
						{:else}
							<RefreshCcw class="size-4 text-primary group-hover:text-red-500" />
						{/if}
						Rollback
					</Button>
				</ConfirmDialog>
			{/if}
		</div>
	</div>
</div>
