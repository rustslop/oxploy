<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/general/show.tsx

  Deploy Settings card for the application General tab.
  Visual parity: matches Dokploy's ShowGeneralApplication component exactly —
  same Card layout, same grid of deploy/reload/rebuild/start/stop buttons with
  tooltips, same autodeploy and clean-cache toggle switches, same Tailwind classes.

  Props:
    applicationId — the application to manage
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Rocket from "@lucide/svelte/icons/rocket";
	import RefreshCcw from "@lucide/svelte/icons/refresh-ccw";
	import Hammer from "@lucide/svelte/icons/hammer";
	import CheckCircle2 from "@lucide/svelte/icons/circle-check";
	import Ban from "@lucide/svelte/icons/ban";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Switch } from "$lib/components/ui/switch";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import { useApplication } from "$lib/api/queries/applications";
	import { applicationsApi, type Application } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface GeneralSettingsProps {
		/** Application ID */
		applicationId: string;
	}

	let { applicationId }: GeneralSettingsProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useApplication(applicationId);

	// ── Derived ──────────────────────────────────────────────────────────

	let appStatus = $derived(data?.application_status ?? "idle");
	let isIdle = $derived(appStatus === "idle");

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleDeploy() {
		try {
			await applicationsApi.deploy(applicationId);
			toast.success("Application deployed successfully");
			await refetch();
		} catch {
			toast.error("Error deploying application");
		}
	}

	async function handleReload() {
		try {
			await applicationsApi.reload(applicationId);
			toast.success("Application reloaded successfully");
			await refetch();
		} catch {
			toast.error("Error reloading application");
		}
	}

	async function handleRebuild() {
		try {
			await applicationsApi.redeploy(applicationId);
			toast.success("Application rebuilt successfully");
			await refetch();
		} catch {
			toast.error("Error rebuilding application");
		}
	}

	async function handleStart() {
		try {
			await applicationsApi.start(applicationId);
			toast.success("Application started successfully");
			await refetch();
		} catch {
			toast.error("Error starting application");
		}
	}

	async function handleStop() {
		try {
			await applicationsApi.stop(applicationId);
			toast.success("Application stopped successfully");
			await refetch();
		} catch {
			toast.error("Error stopping application");
		}
	}

	async function handleToggleAutodeploy(checked: boolean) {
		try {
			await applicationsApi.update(applicationId, { auto_deploy: checked } as Partial<Application>);
			toast.success("Auto Deploy Updated");
			await refetch();
		} catch {
			toast.error("Error updating Auto Deploy");
		}
	}

	async function handleToggleCleanCache(checked: boolean) {
		try {
			await applicationsApi.update(applicationId, { clean_cache: checked } as Partial<Application>);
			toast.success("Clean Cache Updated");
			await refetch();
		} catch {
			toast.error("Error updating Clean Cache");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowGeneralApplication exactly.
  Card with "Deploy Settings" header.
  CardContent: grid-cols-2 lg:flex lg:flex-row lg:flex-wrap gap-4 for buttons.
  Each button in a ConfirmDialog with tooltip.
  Two switches for autodeploy and clean-cache in bordered containers.
-->
<Card class="bg-background">
	<CardHeader>
		<CardTitle class="text-xl">Deploy Settings</CardTitle>
	</CardHeader>
	<CardContent class="grid grid-cols-2 lg:flex lg:flex-row lg:flex-wrap gap-4">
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
					class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
				>
					<Tooltip>
						<TooltipTrigger>
							<div class="flex items-center">
								<Rocket class="size-4 mr-1" />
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
					class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
				>
					<Tooltip>
						<TooltipTrigger>
							<div class="flex items-center">
								<RefreshCcw class="size-4 mr-1" />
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
					class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
				>
					<Tooltip>
						<TooltipTrigger>
							<div class="flex items-center">
								<Hammer class="size-4 mr-1" />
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
						class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
					>
						<Tooltip>
							<TooltipTrigger>
								<div class="flex items-center">
									<CheckCircle2 class="size-4 mr-1" />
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
						class="flex items-center gap-1.5 group focus-visible:ring-2 focus-visible:ring-offset-2"
					>
						<Tooltip>
							<TooltipTrigger>
								<div class="flex items-center">
									<Ban class="size-4 mr-1" />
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

		<!-- Autodeploy toggle -->
		<div class="flex flex-row items-center gap-2 justify-between rounded-md px-4 py-2 border col-span-2 md:col-span-1">
			<span class="text-sm font-medium">Autodeploy</span>
			<Switch
				aria-label="Toggle autodeploy"
				checked={data?.auto_deploy ?? false}
				onCheckedChange={handleToggleAutodeploy}
				class="flex flex-row gap-2 items-center data-[state=checked]:bg-primary"
			/>
		</div>

		<!-- Clean Cache toggle -->
		<div class="flex flex-row items-center gap-2 justify-between rounded-md px-4 py-2 border col-span-2 md:col-span-1">
			<span class="text-sm font-medium">Clean Cache</span>
			<Switch
				aria-label="Toggle clean cache"
				checked={data?.clean_cache ?? false}
				onCheckedChange={handleToggleCleanCache}
				class="flex flex-row gap-2 items-center data-[state=checked]:bg-primary"
			/>
		</div>
	</CardContent>
</Card>
