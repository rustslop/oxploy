<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/preview-deployments/show-preview-deployments.tsx

  Preview deployments list card showing all preview deployments for an
  application with status indicators, action buttons (rebuild, delete, view
  logs, view PR), and domain links.
  Visual parity: matches Dokploy's ShowPreviewDeployments exactly — same Card
  layout with "Preview Deployments" header, same status-colored left border,
  same deployment card layout with PR title/branch, same URL input with
  external link icon, same action buttons row with ghost/outline variants,
  same empty state with RocketIcon, same Tailwind classes throughout.

  Props:
    applicationId — the application to display preview deployments for
-->

<script lang="ts">
	import { toast } from "svelte-sonner";
	import GitPullRequest from "@lucide/svelte/icons/git-pull-request";
	import Rocket from "@lucide/svelte/icons/rocket";
	import ExternalLink from "@lucide/svelte/icons/external-link";
	import FileText from "@lucide/svelte/icons/file-text";
	import Hammer from "@lucide/svelte/icons/hammer";
	import Trash2 from "@lucide/svelte/icons/trash-2";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import { Badge } from "$lib/components/ui/badge";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import {
		Tooltip,
		TooltipContent,
		TooltipProvider,
		TooltipTrigger,
	} from "$lib/components/ui/tooltip";
	import StatusTooltip from "$lib/components/shared/StatusTooltip.svelte";
	import type { DeployStatusValue } from "$lib/components/shared/StatusTooltip.svelte";
	import ConfirmDialog from "$lib/components/shared/ConfirmDialog.svelte";
	import EmptyState from "$lib/components/shared/EmptyState.svelte";
	import PreviewConfig from "$lib/components/application/PreviewConfig.svelte";
	import { useApplication } from "$lib/api/queries/applications";
	import {
		usePreviewDeployments,
		useDeletePreviewDeployment,
		useRedeployPreviewDeployment,
	} from "$lib/api/queries/preview-deployments";
	import type { PreviewDeployment as PreviewDeploymentType } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface PreviewDeploymentProps {
		/** Application ID to display preview deployments for */
		applicationId: string;
	}

	let { applicationId }: PreviewDeploymentProps = $props();

	// ── Queries ──────────────────────────────────────────────────────────

	const { data: application } = useApplication(applicationId);
	const {
		data: previewDeployments,
		isLoading: isLoadingPreviewDeployments,
		refetch: refetchPreviewDeployments,
	} = usePreviewDeployments(applicationId);

	// ── Mutations ────────────────────────────────────────────────────────

	const deleteMutation = useDeletePreviewDeployment();
	const redeployMutation = useRedeployPreviewDeployment();

	// ── Derived ──────────────────────────────────────────────────────────

	let isActive = $derived(
		(application as Record<string, unknown> | null)?.is_preview_deployments_active ?? false,
	);

	// ── Helpers ──────────────────────────────────────────────────────────

	function getDeploymentUrl(deployment: PreviewDeploymentType): string {
		const protocol = deployment.domain?.https ? "https" : "http";
		const host = deployment.domain?.host || "";
		const path = deployment.domain?.path || "/";
		return `${protocol}://${host}${path}`;
	}

	function getStatusBorderColor(status: string): string {
		switch (status) {
			case "done":
				return "bg-green-500";
			case "running":
				return "bg-yellow-500";
			default:
				return "bg-red-500";
		}
	}

	function toDeployStatus(status: string): DeployStatusValue {
		if (["running", "done", "error", "idle", "cancelled"].includes(status)) {
			return status as DeployStatusValue;
		}
		return undefined;
	}

	function formatDate(dateStr: string): string {
		try {
			const d = new Date(dateStr);
			return d.toLocaleDateString(undefined, {
				month: "short",
				day: "numeric",
				year: "numeric",
				hour: "2-digit",
				minute: "2-digit",
			});
		} catch {
			return dateStr;
		}
	}

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleDelete(previewDeploymentId: string) {
		try {
			await deleteMutation.mutate(previewDeploymentId);
			refetchPreviewDeployments();
			toast.success("Preview deployment deleted");
		} catch (e: unknown) {
			const msg = e instanceof Error ? e.message : String(e);
			toast.error(msg);
		}
	}

	async function handleRedeploy(previewDeploymentId: string) {
		try {
			await redeployMutation.mutate(previewDeploymentId);
			toast.success("Preview deployment rebuild started");
			refetchPreviewDeployments();
		} catch {
			toast.error("Error rebuilding preview deployment");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's ShowPreviewDeployments card exactly.
  Card with "Preview Deployments" header + description, same bg-background,
  same flex-row items-center justify-between CardHeader, same gap-4 CardContent.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row items-center justify-between flex-wrap gap-2">
		<div class="flex flex-col gap-2">
			<CardTitle class="text-xl">Preview Deployments</CardTitle>
			<CardDescription>See all the preview deployments</CardDescription>
		</div>
		{#if isActive}
			<PreviewConfig {applicationId} />
		{/if}
	</CardHeader>
	<CardContent class="flex flex-col gap-4">
		{#if isActive}
			<div class="flex flex-col gap-2 text-sm">
				<span>
					Preview deployments are a way to test your application before it
					is deployed to production. It will create a new deployment for
					each pull request you create.
				</span>
			</div>

			{#if isLoadingPreviewDeployments}
				<div class="flex w-full flex-row items-center justify-center gap-3 min-h-[35vh]">
					<Loader2 class="size-5 text-muted-foreground animate-spin" />
					<span class="text-base text-muted-foreground">
						Loading preview deployments...
					</span>
				</div>
			{:else if !previewDeployments?.length}
				<EmptyState
					icon={Rocket}
					title="No preview deployments found"
					class="min-h-[35vh]"
				/>
			{:else}
				<div class="flex flex-col gap-4">
					{#each previewDeployments as deployment (deployment.id)}
						{@const deploymentUrl = getDeploymentUrl(deployment)}
						{@const rawStatus = deployment.preview_status || deployment.status}
						{@const status = toDeployStatus(rawStatus)}
						<div class="group relative overflow-hidden border rounded-lg transition-colors">
							<!-- Status-colored left border -->
							<div
								class="absolute left-0 top-0 w-1 h-full {getStatusBorderColor(rawStatus)}"
							></div>

							<div class="p-4">
								<!-- PR title + status row -->
								<div class="flex items-start justify-between mb-3">
									<div class="flex items-start gap-3">
										<GitPullRequest class="size-5 text-muted-foreground mt-1 flex-shrink-0" />
										<div>
											<div class="font-medium text-sm">
												{deployment.pull_request_title}
											</div>
											<div class="text-sm text-muted-foreground mt-1">
												{deployment.branch}
											</div>
										</div>
									</div>
									<Badge variant="outline" class="gap-2">
										<StatusTooltip {status} class="size-2" />
										{formatDate(deployment.created_at)}
									</Badge>
								</div>

								<!-- Actions area -->
								<div class="pl-8 space-y-3">
									<!-- Deployment URL input -->
									{#if deployment.domain?.host}
										<div class="relative flex-grow">
											<Input
												value={deploymentUrl}
												readonly
												class="pr-8 text-sm text-blue-500 hover:text-blue-600 cursor-pointer"
												onclick={() => window.open(deploymentUrl, "_blank")}
											/>
											<ExternalLink class="absolute right-3 top-1/2 -translate-y-1/2 size-4 text-gray-400" />
										</div>
									{/if}

									<!-- Action buttons -->
									<div class="flex gap-2 opacity-80 group-hover:opacity-100 transition-opacity">
										<!-- View Pull Request -->
										<Button
											variant="outline"
											size="sm"
											class="gap-2"
											onclick={() => window.open(deployment.pull_request_url, "_blank")}
										>
											<svg class="size-4" viewBox="0 0 24 24" fill="currentColor">
												<path d="M12 0c-6.626 0-12 5.373-12 12 0 5.302 3.438 9.8 8.207 11.387.599.111.793-.261.793-.577v-2.234c-3.338.726-4.033-1.416-4.033-1.416-.546-1.387-1.333-1.756-1.333-1.756-1.089-.745.083-.729.083-.729 1.205.084 1.839 1.237 1.839 1.237 1.07 1.834 2.807 1.304 3.492.997.107-.775.418-1.305.762-1.604-2.665-.305-5.467-1.334-5.467-5.931 0-1.311.469-2.381 1.236-3.221-.124-.303-.535-1.524.117-3.176 0 0 1.008-.322 3.301 1.23.957-.266 1.983-.399 3.003-.404 1.02.005 2.047.138 3.006.404 2.291-1.552 3.297-1.23 3.297-1.23.653 1.653.242 2.874.118 3.176.77.84 1.235 1.911 1.235 3.221 0 4.609-2.807 5.624-5.479 5.921.43.372.823 1.102.823 2.222v3.293c0 .319.192.694.801.576 4.765-1.589 8.199-6.086 8.199-11.386 0-6.627-5.373-12-12-12z"/>
											</svg>
											Pull Request
										</Button>

										<!-- View Logs -->
										<Button
											variant="outline"
											size="sm"
											class="gap-2"
										>
											<FileText class="size-4" />
											Logs
										</Button>

										<!-- View Deployments -->
										<Button
											variant="outline"
											size="sm"
											class="gap-2"
										>
											<Rocket class="size-4" />
											Deployments
										</Button>

										<!-- Rebuild -->
										<ConfirmDialog
											title="Rebuild Preview Deployment"
											description="Are you sure you want to rebuild this preview deployment?"
											variant="default"
											confirmLabel="Rebuild"
											onconfirm={() => handleRedeploy(deployment.id)}
										>
											<Button
												variant="outline"
												size="sm"
												disabled={rawStatus === "running"}
												class="gap-2"
											>
												<TooltipProvider>
													<Tooltip>
														<TooltipTrigger>
															<div class="flex items-center gap-2">
																<Hammer class="size-4" />
																Rebuild
															</div>
														</TooltipTrigger>
														<TooltipContent sideOffset={5} class="z-[60]">
															<p>
																Rebuild the preview deployment without
																downloading new code
															</p>
														</TooltipContent>
													</Tooltip>
												</TooltipProvider>
											</Button>
										</ConfirmDialog>

										<!-- Delete -->
										<ConfirmDialog
											title="Delete Preview"
											description="Are you sure you want to delete this preview?"
											onconfirm={() => handleDelete(deployment.id)}
										>
											<Button
												variant="ghost"
												size="sm"
												disabled={deleteMutation.isPending}
												class="text-red-600 hover:text-red-700 hover:bg-red-50"
											>
												<Trash2 class="size-4" />
											</Button>
										</ConfirmDialog>
									</div>
								</div>
							</div>
						</div>
					{/each}
				</div>
			{/if}
		{:else}
			<!-- Preview deployments disabled -->
			<div class="flex w-full flex-col items-center justify-center gap-3 pt-10">
				<Rocket class="size-8 text-muted-foreground" />
				<span class="text-base text-muted-foreground">
					Preview deployments are disabled for this application, please
					enable it
				</span>
				<PreviewConfig {applicationId} />
			</div>
		{/if}
	</CardContent>
</Card>
