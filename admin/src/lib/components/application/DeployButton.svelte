<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/general/show.tsx (button bar)

  Standalone deploy/stop/restart action buttons with loading states.
  Visual parity: matches Dokploy's deploy action buttons exactly —
  same button variants (default for Deploy, secondary for Reload/Rebuild/Start,
  destructive for Stop), same icons (Rocket, RefreshCcw, Hammer, CheckCircle2, Ban),
  same tooltip text, same loading indicator pattern, same Tailwind classes
  (flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2).

  Props:
    applicationId — the application to control
    applicationStatus — current status ("idle" | "running" | "deploying" | etc.)
    onAction — callback after an action completes (for parent refetch)
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Rocket from "@lucide/svelte/icons/rocket";
	import RefreshCcw from "@lucide/svelte/icons/refresh-ccw";
	import Hammer from "@lucide/svelte/icons/hammer";
	import CheckCircle2 from "@lucide/svelte/icons/circle-check";
	import Ban from "@lucide/svelte/icons/ban";
	import { Button } from "$lib/components/ui/button";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import { applicationsApi } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface DeployButtonProps {
		/** Application ID */
		applicationId: string;
		/** Current application status */
		applicationStatus: string;
		/** Callback after any action completes successfully */
		onAction?: () => void;
	}

	let { applicationId, applicationStatus = "idle", onAction }: DeployButtonProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let isDeploying = $state(false);
	let isReloading = $state(false);
	let isRebuilding = $state(false);
	let isStarting = $state(false);
	let isStopping = $state(false);

	// ── Derived ──────────────────────────────────────────────────────────

	let isIdle = $derived(applicationStatus === "idle");

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleDeploy() {
		isDeploying = true;
		try {
			await applicationsApi.deploy(applicationId);
			toast.success("Application deployed successfully");
			onAction?.();
		} catch {
			toast.error("Error deploying application");
		} finally {
			isDeploying = false;
		}
	}

	async function handleReload() {
		isReloading = true;
		try {
			await applicationsApi.reload(applicationId);
			toast.success("Application reloaded successfully");
			onAction?.();
		} catch {
			toast.error("Error reloading application");
		} finally {
			isReloading = false;
		}
	}

	async function handleRebuild() {
		isRebuilding = true;
		try {
			await applicationsApi.redeploy(applicationId);
			toast.success("Application rebuilt successfully");
			onAction?.();
		} catch {
			toast.error("Error rebuilding application");
		} finally {
			isRebuilding = false;
		}
	}

	async function handleStart() {
		isStarting = true;
		try {
			await applicationsApi.start(applicationId);
			toast.success("Application started successfully");
			onAction?.();
		} catch {
			toast.error("Error starting application");
		} finally {
			isStarting = false;
		}
	}

	async function handleStop() {
		isStopping = true;
		try {
			await applicationsApi.stop(applicationId);
			toast.success("Application stopped successfully");
			onAction?.();
		} catch {
			toast.error("Error stopping application");
		} finally {
			isStopping = false;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's deploy action buttons exactly.
  Each button wrapped in a ConfirmDialog for destructive/important actions.
  TooltipProvider wraps all buttons for consistent tooltip behavior.
  Same Tailwind classes as GeneralSettings: flex items-center gap-1.5
  group focus-visible:ring-2 focus-visible:ring-offset-2.
-->
<TooltipProvider delayDuration={0}>
	<!-- Deploy -->
	<ConfirmDialog
		title="Deploy Application"
		description="Are you sure you want to deploy this application?"
		variant="default"
		confirmLabel="Deploy"
		onconfirm={handleDeploy}
	>
		<Button
			variant="default"
			disabled={isDeploying}
			class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
		>
			<Tooltip>
				<TooltipTrigger>
					<div class="flex items-center">
						{#if isDeploying}
							<Spinner size="sm" class="mr-1" />
						{:else}
							<Rocket class="size-4 mr-1" />
						{/if}
						Deploy
					</div>
				</TooltipTrigger>
				<TooltipContent sideOffset={5} class="z-[60]">
					<p>Downloads the source code and performs a complete build</p>
				</TooltipContent>
			</Tooltip>
		</Button>
	</ConfirmDialog>

	<!-- Reload -->
	<ConfirmDialog
		title="Reload Application"
		description="Are you sure you want to reload this application?"
		variant="default"
		confirmLabel="Reload"
		onconfirm={handleReload}
	>
		<Button
			variant="secondary"
			disabled={isReloading}
			class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
		>
			<Tooltip>
				<TooltipTrigger>
					<div class="flex items-center">
						{#if isReloading}
							<Spinner size="sm" class="mr-1" />
						{:else}
							<RefreshCcw class="size-4 mr-1" />
						{/if}
						Reload
					</div>
				</TooltipTrigger>
				<TooltipContent sideOffset={5} class="z-[60]">
					<p>Reload the application without rebuilding it</p>
				</TooltipContent>
			</Tooltip>
		</Button>
	</ConfirmDialog>

	<!-- Rebuild -->
	<ConfirmDialog
		title="Rebuild Application"
		description="Are you sure you want to rebuild this application?"
		variant="default"
		confirmLabel="Rebuild"
		onconfirm={handleRebuild}
	>
		<Button
			variant="secondary"
			disabled={isRebuilding}
			class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
		>
			<Tooltip>
				<TooltipTrigger>
					<div class="flex items-center">
						{#if isRebuilding}
							<Spinner size="sm" class="mr-1" />
						{:else}
							<Hammer class="size-4 mr-1" />
						{/if}
						Rebuild
					</div>
				</TooltipTrigger>
				<TooltipContent sideOffset={5} class="z-[60]">
					<p>Only rebuilds the application without downloading new code</p>
				</TooltipContent>
			</Tooltip>
		</Button>
	</ConfirmDialog>

	<!-- Start (shown when idle) / Stop (shown when running) -->
	{#if isIdle}
		<ConfirmDialog
			title="Start Application"
			description="Are you sure you want to start this application?"
			variant="default"
			confirmLabel="Start"
			onconfirm={handleStart}
		>
			<Button
				variant="secondary"
				disabled={isStarting}
				class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
			>
				<Tooltip>
					<TooltipTrigger>
						<div class="flex items-center">
							{#if isStarting}
								<Spinner size="sm" class="mr-1" />
							{:else}
								<CheckCircle2 class="size-4 mr-1" />
							{/if}
							Start
						</div>
					</TooltipTrigger>
					<TooltipContent sideOffset={5} class="z-[60]">
						<p>Start the application (requires a previous successful build)</p>
					</TooltipContent>
				</Tooltip>
			</Button>
		</ConfirmDialog>
	{:else}
		<ConfirmDialog
			title="Stop Application"
			description="Are you sure you want to stop this application?"
			variant="destructive"
			confirmLabel="Stop"
			onconfirm={handleStop}
		>
			<Button
				variant="destructive"
				disabled={isStopping}
				class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
			>
				<Tooltip>
					<TooltipTrigger>
						<div class="flex items-center">
							{#if isStopping}
								<Spinner size="sm" class="mr-1" />
							{:else}
								<Ban class="size-4 mr-1" />
							{/if}
							Stop
						</div>
					</TooltipTrigger>
					<TooltipContent sideOffset={5} class="z-[60]">
						<p>Stop the currently running application</p>
					</TooltipContent>
				</Tooltip>
			</Button>
		</ConfirmDialog>
	{/if}
</TooltipProvider>
