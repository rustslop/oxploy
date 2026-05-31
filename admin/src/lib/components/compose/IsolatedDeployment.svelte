<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/advanced/add-isolation.tsx

  Enable isolated deployment for a compose service. Creates a dedicated
  network based on the compose file name, preventing conflicts when
  running multiple instances of the same template.

  Visual parity: matches Dokploy's IsolatedDeploymentTab exactly — same
  Card with title, same description text about isolation, same Switch
  toggle in bordered container, same Save and Preview Compose buttons,
  same Dialog with read-only CodeEditor preview.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import Loader2 from "@lucide/svelte/icons/loader-2";
	import { Button } from "$lib/components/ui/button";
	import { Switch } from "$lib/components/ui/switch";
	import {
		Card,
		CardContent,
		CardDescription,
		CardHeader,
		CardTitle,
	} from "$lib/components/ui/card";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogHeader,
		DialogTitle,
	} from "$lib/components/ui/dialog";
	import CodeEditor from "$lib/components/shared/CodeEditor.svelte";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import {
		useCompose,
		useUpdateCompose,
		useIsolatedDeployment,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface IsolatedDeploymentProps {
		/** Compose service ID */
		composeId: string;
	}

	let { composeId }: IsolatedDeploymentProps = $props();

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useCompose(composeId);
	const updateMutation = useUpdateCompose();
	const isolatedMutation = useIsolatedDeployment();

	// ── State ────────────────────────────────────────────────────────────

	let isolatedDeployment = $state(false);
	let previewCompose = $state("");
	let isOpenPreview = $state(false);
	let isPreviewLoading = $state(false);

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data) {
			isolatedDeployment = data.isolated_deployment || false;
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit() {
		await updateMutation.mutate({
			compose_id: composeId,
			isolated_deployment: isolatedDeployment,
		});
		if (updateMutation.isSuccess) {
			await refetch();
			toast.success("Compose updated");
		} else if (updateMutation.isError) {
			toast.error("Error updating the compose");
		}
	}

	async function generatePreview() {
		isOpenPreview = true;
		isPreviewLoading = true;
		try {
			await isolatedMutation.mutate({
				compose_id: composeId,
				suffix: data?.app_name || "",
			});
			if (isolatedMutation.data !== undefined) {
				previewCompose = isolatedMutation.data as unknown as string;
			}
		} catch {
			toast.error("Error generating preview");
			isOpenPreview = false;
		} finally {
			isPreviewLoading = false;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's IsolatedDeploymentTab exactly.
  Card with Enable Isolated Deployment title, description text, Switch
  toggle in bordered container, Save + Preview Compose buttons, preview Dialog.
-->
<Card class="bg-background">
	<CardHeader>
		<CardTitle class="text-xl">Enable Isolated Deployment</CardTitle>
		<CardDescription>
			Configure isolated deployment to the compose file.
			<div class="text-sm text-muted-foreground flex flex-col gap-2">
				<span>
					This feature creates an isolated environment for your deployment
					by adding unique prefixes to all resources. It establishes a
					dedicated network based on your compose file's name, ensuring your
					services run in isolation. This prevents conflicts when running
					multiple instances of the same template or services with identical
					names.
				</span>
				<div class="space-y-4">
					<div>
						<h4 class="font-medium mb-2">
							Resources that will be isolated:
						</h4>
						<ul class="list-disc list-inside">
							<li>Docker networks</li>
						</ul>
					</div>
				</div>
			</div>
		</CardDescription>
	</CardHeader>
	<CardContent>
		<div class="space-y-4">
			{#if isolatedMutation.error}
				<AlertBlock type="error">{isolatedMutation.error}</AlertBlock>
			{/if}

			<form
				onsubmit|preventDefault={handleSubmit}
				class="grid w-full gap-4"
			>
				{#if isolatedMutation.error}
					<div class="flex flex-row gap-4 rounded-lg items-center bg-red-50 p-2 dark:bg-red-950">
						<span class="text-sm text-red-600 dark:text-red-400">
							{isolatedMutation.error}
						</span>
					</div>
				{/if}

				<div class="flex flex-col lg:flex-col gap-4 w-full">
					<div>
						<div class="mt-4 flex flex-row items-center justify-between rounded-lg border p-3 shadow-sm">
							<div class="space-y-0.5">
								<label class="text-sm font-medium">
									Enable Isolated Deployment ({data?.app_name})
								</label>
								<p class="text-sm text-muted-foreground">
									Enable isolated deployment to the compose file.
								</p>
							</div>
							<Switch bind:checked={isolatedDeployment} />
						</div>
					</div>

					<div class="flex flex-col lg:flex-row gap-4 w-full items-end justify-end">
						<Button
							type="submit"
							class="lg:w-fit"
							disabled={updateMutation.isPending}
						>
							{#if updateMutation.isPending}
								<span class="animate-spin mr-2">{"◌"}</span>
							{/if}
							Save
						</Button>
					</div>
				</div>

				<div class="flex flex-col lg:flex-row gap-4 w-full items-end justify-end">
					<Button
						onclick={generatePreview}
						variant="secondary"
						class="lg:w-fit"
						disabled={isPreviewLoading}
					>
						{#if isPreviewLoading}
							<Loader2 class="h-4 w-4 animate-spin mr-2" />
						{/if}
						Preview Compose
					</Button>

					<Dialog bind:open={isOpenPreview}>
						<DialogContent class="sm:max-w-6xl max-h-[80vh]">
							<DialogHeader>
								<DialogTitle>Isolated Deployment Preview</DialogTitle>
								<DialogDescription>
									Preview of the compose file with isolated deployment configuration
								</DialogDescription>
							</DialogHeader>
							<div class="flex flex-col gap-4 overflow-auto">
								{#if isPreviewLoading}
									<div class="flex flex-col items-center justify-center py-12 gap-4">
										<Loader2 class="w-8 h-8 animate-spin text-muted-foreground" />
										<p class="text-muted-foreground">
											Generating compose preview...
										</p>
									</div>
								{:else}
									<pre>
										<CodeEditor
											value={previewCompose || ""}
											language="yaml"
											readonly={true}
											minHeight="60vh"
										/>
									</pre>
								{/if}
							</div>
						</DialogContent>
					</Dialog>
				</div>
			</form>
		</div>
	</CardContent>
</Card>
