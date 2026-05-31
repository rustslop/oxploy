<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/general/actions.tsx

  Compose deployment action buttons — Deploy, Reload, Start/Stop, and
  Autodeploy toggle. Each action wrapped in a ConfirmDialog with tooltip.

  Visual parity: matches Dokploy's ComposeActions component exactly — same
  flex-row gap-4 flex-wrap layout, same button variants, same icon+text
  pattern, same tooltip placement, same autodeploy switch in bordered container.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Rocket from "@lucide/svelte/icons/rocket";
	import RefreshCcw from "@lucide/svelte/icons/refresh-ccw";
	import CheckCircle2 from "@lucide/svelte/icons/circle-check";
	import Ban from "@lucide/svelte/icons/ban";
	import Terminal from "@lucide/svelte/icons/terminal";
	import { Button } from "$lib/components/ui/button";
	import { Switch } from "$lib/components/ui/switch";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import {
		useCompose,
		useDeployCompose,
		useRedeployCompose,
		useStartCompose,
		useStopCompose,
		useUpdateCompose,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface ComposeActionsProps {
		/** Compose service ID */
		composeId: string;
		/** Whether user has deployment permission */
		canDeploy?: boolean;
		/** Whether user has service update permission */
		canUpdateService?: boolean;
	}

	let {
		composeId,
		canDeploy = true,
		canUpdateService = true,
	}: ComposeActionsProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useCompose(composeId);
	const deployMutation = useDeployCompose();
	const redeployMutation = useRedeployCompose();
	const startMutation = useStartCompose();
	const stopMutation = useStopCompose();
	const updateMutation = useUpdateCompose();

	// ── Derived ──────────────────────────────────────────────────────────

	let composeStatus = $derived(data?.compose_status ?? "idle");
	let isIdle = $derived(composeStatus === "idle");
	let composeType = $derived(data?.compose_type ?? "docker-compose");

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleDeploy() {
		await deployMutation.mutate({ compose_id: composeId });
		if (deployMutation.isSuccess) {
			toast.success("Compose deployed successfully");
			await refetch();
		} else if (deployMutation.isError) {
			toast.error("Error deploying compose");
		}
	}

	async function handleReload() {
		await redeployMutation.mutate({ compose_id: composeId });
		if (redeployMutation.isSuccess) {
			toast.success("Compose reloaded successfully");
			await refetch();
		} else if (redeployMutation.isError) {
			toast.error("Error reloading compose");
		}
	}

	async function handleStart() {
		await startMutation.mutate({ compose_id: composeId });
		if (startMutation.isSuccess) {
			toast.success("Compose started successfully");
			await refetch();
		} else if (startMutation.isError) {
			toast.error("Error starting compose");
		}
	}

	async function handleStop() {
		await stopMutation.mutate({ compose_id: composeId });
		if (stopMutation.isSuccess) {
			toast.success("Compose stopped successfully");
			await refetch();
		} else if (stopMutation.isError) {
			toast.error("Error stopping compose");
		}
	}

	async function handleToggleAutodeploy(checked: boolean) {
		await updateMutation.mutate({
			compose_id: composeId,
			auto_deploy: checked,
		});
		if (updateMutation.isSuccess) {
			toast.success("Auto Deploy Updated");
			await refetch();
		} else if (updateMutation.isError) {
			toast.error("Error updating Auto Deploy");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ComposeActions exactly.
  flex flex-row gap-4 w-full flex-wrap — TooltipProvider wrapping all buttons.
-->
<div class="flex flex-row gap-4 w-full flex-wrap">
	<TooltipProvider delayDuration={0}>
		<!-- Deploy -->
		{#if canDeploy}
			<ConfirmDialog
				title="Deploy Compose"
				description="Are you sure you want to deploy this compose?"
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
		{/if}

		<!-- Reload -->
		{#if canDeploy}
			<ConfirmDialog
				title="Reload Compose"
				description="Are you sure you want to reload this compose?"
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
							<p>Reload the compose without rebuilding it</p>
						</TooltipContent>
					</Tooltip>
				</Button>
			</ConfirmDialog>
		{/if}

		<!-- Start / Stop -->
		{#if canDeploy}
			{#if composeType === "docker-compose" && isIdle}
				<ConfirmDialog
					title="Start Compose"
					description="Are you sure you want to start this compose?"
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
								<p>Start the compose (requires a previous successful build)</p>
							</TooltipContent>
						</Tooltip>
					</Button>
				</ConfirmDialog>
			{:else}
				<ConfirmDialog
					title="Stop Compose"
					description="Are you sure you want to stop this compose?"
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
								<p>Stop the currently running compose</p>
							</TooltipContent>
						</Tooltip>
					</Button>
				</ConfirmDialog>
			{/if}
		{/if}

		<!-- Terminal -->
		<Button
			variant="outline"
			class="flex items-center gap-1.5 focus-visible:ring-2 focus-visible:ring-offset-2"
		>
			<Terminal class="size-4 mr-1" />
			Open Terminal
		</Button>

		<!-- Autodeploy toggle -->
		{#if canUpdateService}
			<div class="flex flex-row items-center gap-2 rounded-md px-4 py-2 border">
				<span class="text-sm font-medium">Autodeploy</span>
				<Switch
					aria-label="Toggle autodeploy"
					checked={data?.auto_deploy ?? false}
					onCheckedChange={handleToggleAutodeploy}
					class="flex flex-row gap-2 items-center data-[state=checked]:bg-primary"
				/>
			</div>
		{/if}
	</TooltipProvider>
</div>
