<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/deployments/show-deployments.tsx
  //! Also references: dokploy/apps/dokploy/components/dashboard/application/deployments/clear-deployments.tsx
  //!   kill-build.tsx, cancel-queues.tsx, refresh-token.tsx
  //! Used in: application detail page deployments tab

  Deployment history card showing a list of recent deployments with header actions
  (Clear Deployments, Kill Build, Cancel Queues) and a webhook URL display.
  Visual parity: matches Dokploy's ShowDeployments component exactly —
  same Card with bg-background border-none, same CardHeader with flex-row items-center
  justify-between flex-wrap gap-2, same CardTitle text-xl + CardDescription, same
  header button row with outline buttons, same webhook URL display with Badge + Copy + RefreshCcw,
  same loading state with Loader2 spinner, same empty state with RocketIcon, same
  deployment list rendering DeploymentRow for each item.

  Props:
    applicationId — the application ID to fetch deployments for
    refreshToken — optional webhook refresh token for re-deploy URL display
    serverId — optional server ID for build log viewing
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { toast } from "svelte-sonner";
	import { cn } from "$lib/utils.js";
	import type { Deployment } from "$lib/api/client";
	import { applicationsApi, deploymentsApi, rollbackApi } from "$lib/api/client";
	import DeploymentRow from "./DeploymentRow.svelte";
	import { Card, CardContent, CardDescription, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Button } from "$lib/components/ui/button";
	import { Badge } from "$lib/components/ui/badge";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import Rocket from "@lucide/svelte/icons/rocket";
	import Paintbrush from "@lucide/svelte/icons/paintbrush";
	import Scissors from "@lucide/svelte/icons/scissors";
	import Ban from "@lucide/svelte/icons/ban";
	import Copy from "@lucide/svelte/icons/copy";
	import RefreshCcw from "@lucide/svelte/icons/refresh-ccw";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DeploymentHistoryProps {
		/** Application ID to fetch deployments for */
		applicationId: string;
		/** Service type — determines which API endpoints to call */
		serviceType?: "application" | "compose";
		/** Optional webhook refresh token */
		refreshToken?: string;
		/** Optional server ID for build log viewing */
		serverId?: string;
		/** Additional CSS class */
		class?: string;
	}

	let {
		applicationId,
		serviceType = "application",
		refreshToken,
		serverId,
		class: className,
	}: DeploymentHistoryProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let deployments = $state<Deployment[]>([]);
	let isLoading = $state(true);
	let activeLog = $state<Deployment | null>(null);

	let isClearing = $state(false);
	let isKillingBuild = $state(false);
	let isCancellingQueues = $state(false);
	let isRefreshingToken = $state(false);
	let isKillingProcess = $state(false);
	let isDeletingDeployment = $state(false);
	let isRollingBack = $state(false);

	let webhookOrigin = $state("");

	// ── Derived ──────────────────────────────────────────────────────────

	let webhookUrl = $derived.by(() => {
		if (!refreshToken) return "";
		const prefix = serviceType === "compose" ? "/api/deploy/compose" : "/api/deploy";
		return `${webhookOrigin}${prefix}/${refreshToken}`;
	});

	// ── Data fetching ────────────────────────────────────────────────────

	async function fetchDeployments() {
		try {
			if (serviceType === "compose") {
				deployments = await deploymentsApi.listByCompose(applicationId);
			} else {
				deployments = await deploymentsApi.listByApp(applicationId);
			}
		} catch {
			// Silently fail — will retry on next poll
		} finally {
			isLoading = false;
		}
	}

	let pollInterval: ReturnType<typeof setInterval> | undefined;

	onMount(() => {
		webhookOrigin = window.location.origin;
		fetchDeployments();
		pollInterval = setInterval(fetchDeployments, 1000);
		return () => {
			if (pollInterval) clearInterval(pollInterval);
		};
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleClearDeployments() {
		isClearing = true;
		try {
			await applicationsApi.clearDeployments(applicationId);
			toast.success("Old deployments cleared successfully");
			await fetchDeployments();
		} catch (e: unknown) {
			toast.error(e instanceof Error ? e.message : "Failed to clear deployments");
		} finally {
			isClearing = false;
		}
	}

	async function handleKillBuild() {
		isKillingBuild = true;
		try {
			await applicationsApi.killBuild(applicationId);
			toast.success("Build killed successfully");
		} catch (e: unknown) {
			toast.error(e instanceof Error ? e.message : "Failed to kill build");
		} finally {
			isKillingBuild = false;
		}
	}

	async function handleCancelQueues() {
		isCancellingQueues = true;
		try {
			await applicationsApi.cancelDeployment(applicationId);
			toast.success("Queues are being cleaned");
		} catch (e: unknown) {
			toast.error(e instanceof Error ? e.message : "Failed to cancel queues");
		} finally {
			isCancellingQueues = false;
		}
	}

	async function handleRefreshToken() {
		isRefreshingToken = true;
		try {
			await applicationsApi.refreshToken(applicationId);
			toast.success("Refresh token updated");
		} catch {
			toast.error("Error updating the refresh token");
		} finally {
			isRefreshingToken = false;
		}
	}

	async function handleKillProcess(deploymentId: string) {
		isKillingProcess = true;
		try {
			await deploymentsApi.killProcess(deploymentId);
			toast.success("Process killed successfully");
		} catch {
			toast.error("Error killing process");
		} finally {
			isKillingProcess = false;
		}
	}

	async function handleDeleteDeployment(deploymentId: string) {
		isDeletingDeployment = true;
		try {
			await deploymentsApi.delete(deploymentId);
			toast.success("Deployment deleted successfully");
			await fetchDeployments();
		} catch {
			toast.error("Error deleting deployment");
		} finally {
			isDeletingDeployment = false;
		}
	}

	async function handleRollback(rollbackId: string) {
		isRollingBack = true;
		try {
			await rollbackApi.restore(rollbackId);
			toast.success("Rollback initiated successfully");
		} catch {
			toast.error("Error initiating rollback");
		} finally {
			isRollingBack = false;
		}
	}

	function handleViewDeployment(deployment: Deployment) {
		activeLog = deployment;
	}

	function copyToClipboard(text: string) {
		navigator.clipboard.writeText(text).then(
			() => toast.success("Copied to clipboard."),
			() => toast.error("Failed to copy to clipboard"),
		);
	}

	function handleWebhookKeyDown(e: KeyboardEvent) {
		if (e.key === "Enter" || e.key === " ") {
			e.preventDefault();
			copyToClipboard(webhookUrl);
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowDeployments component exactly.
  Same Card bg-background border-none, same CardHeader flex-row layout,
  same header action buttons, same webhook URL display, same loading/empty/list states.
-->
<Card class={cn("bg-background border-none", className)}>
	<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
		<div class="flex flex-col gap-2">
			<CardTitle class="text-xl">Deployments</CardTitle>
			<CardDescription>
				See the last 10 deployments for this {serviceType}
			</CardDescription>
		</div>
		<div class="flex flex-row items-center flex-wrap gap-2">
			<!-- Clear Deployments -->
			<ConfirmDialog
				title="Are you sure you want to clear old deployments?"
				description="This will delete all old deployment records and logs, keeping only the active deployment (the most recent successful one)."
				variant="destructive"
				confirmLabel="Confirm"
				onconfirm={handleClearDeployments}
			>
				<Button variant="outline" class="w-fit" disabled={isClearing}>
					{#if isClearing}
						<Spinner size="sm" class="mr-1" />
					{/if}
					Clear deployments
					<Paintbrush class="size-4" />
				</Button>
			</ConfirmDialog>

			<!-- Kill Build -->
			<ConfirmDialog
				title="Are you sure to kill the build?"
				description="This will kill the build process"
				variant="destructive"
				confirmLabel="Confirm"
				onconfirm={handleKillBuild}
			>
				<Button variant="outline" class="w-fit" disabled={isKillingBuild}>
					{#if isKillingBuild}
						<Spinner size="sm" class="mr-1" />
					{/if}
					Kill Build
					<Scissors class="size-4" />
				</Button>
			</ConfirmDialog>

			<!-- Cancel Queues -->
			<ConfirmDialog
				title="Are you sure to cancel the incoming deployments?"
				description="This will cancel all the incoming deployments"
				variant="destructive"
				confirmLabel="Confirm"
				onconfirm={handleCancelQueues}
			>
				<Button variant="destructive" class="w-fit" disabled={isCancellingQueues}>
					{#if isCancellingQueues}
						<Spinner size="sm" class="mr-1" />
					{/if}
					Cancel Queues
					<Ban class="size-4" />
				</Button>
			</ConfirmDialog>
		</div>
	</CardHeader>

	<CardContent class="flex flex-col gap-4">
		<!-- Webhook URL display -->
		{#if refreshToken}
			<div class="flex flex-col gap-2 text-sm">
				<span>
					If you want to re-deploy this application use this URL in the
					config of your git provider or docker
				</span>
				<div class="flex flex-row items-center gap-2 flex-wrap">
					<span>Webhook URL: </span>
					<div class="flex flex-row items-center gap-2">
						<!-- Webhook URL badge with copy — uses span wrapper for a11y since Badge doesn't support role -->
						<span
							role="button"
							tabindex={0}
							aria-label="Copy webhook URL to clipboard"
							class="inline-flex cursor-pointer"
							onclick={() => copyToClipboard(webhookUrl)}
							onkeydown={handleWebhookKeyDown}
						>
							<Badge
								variant="outline"
								class="p-2 rounded-md ml-1 mr-1 hover:border-primary hover:text-primary-foreground hover:bg-primary hover:cursor-pointer whitespace-normal break-all"
							>
								{webhookUrl}
								<Copy class="h-4 w-4 ml-2" />
							</Badge>
						</span>
						<!-- Refresh Token -->
						<ConfirmDialog
							title="Are you absolutely sure?"
							description="This action cannot be undone. This will change the refresh token and other tokens will be invalidated."
							variant="destructive"
							confirmLabel="Confirm"
							onconfirm={handleRefreshToken}
						>
							<button
								type="button"
								class="cursor-pointer"
								disabled={isRefreshingToken}
								aria-label="Refresh webhook token"
							>
								{#if isRefreshingToken}
									<Spinner size="sm" />
								{:else}
									<RefreshCcw class="h-4 w-4 text-muted-foreground" />
								{/if}
							</button>
						</ConfirmDialog>
					</div>
				</div>
			</div>
		{/if}

		<!-- Loading state -->
		{#if isLoading}
			<div class="flex w-full flex-row items-center justify-center gap-3 pt-10 min-h-[25vh]">
				<Spinner size="lg" class="text-muted-foreground" />
				<span class="text-base text-muted-foreground">
					Loading deployments...
				</span>
			</div>
		{:else if deployments.length === 0}
			<!-- Empty state -->
			<div class="flex w-full flex-col items-center justify-center gap-3 pt-10 min-h-[25vh]">
				<Rocket class="size-8 text-muted-foreground" />
				<span class="text-base text-muted-foreground">
					No deployments found
				</span>
			</div>
		{:else}
			<!-- Deployment list -->
			<div class="flex flex-col gap-4">
				{#each deployments as deployment, i (deployment.id)}
					<DeploymentRow
						deployment={deployment}
						index={i + 1}
						{serverId}
						onView={handleViewDeployment}
						onKillProcess={handleKillProcess}
						onDelete={handleDeleteDeployment}
						onRollback={handleRollback}
						isKilling={isKillingProcess}
						isDeleting={isDeletingDeployment}
						isRollingBack={isRollingBack}
						showRollback={serviceType === "application"}
					/>
				{/each}
			</div>
		{/if}
	</CardContent>
</Card>
