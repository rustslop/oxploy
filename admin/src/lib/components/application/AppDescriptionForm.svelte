<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/update-application.tsx
  //! (description field portion extracted into its own inline-editable form)

  Inline-editable form for updating the application description.
  Visual parity: matches Dokploy's description field in UpdateApplication dialog —
  same Textarea with "resize-none" class, same placeholder text, same card-based
  layout pattern used throughout Dokploy's settings forms (e.g. show-environment.tsx,
  show-build-server.tsx).

  This component provides a lightweight inline editing experience rather than
  a full dialog, suitable for the application detail header area where the
  description is displayed.

  Props:
    applicationId — the application to update
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import PencilIcon from "@lucide/svelte/icons/pencil-line";
	import CheckIcon from "@lucide/svelte/icons/check";
	import XIcon from "@lucide/svelte/icons/x";
	import { Button } from "$lib/components/ui/button";
	import { Card, CardContent, CardHeader, CardTitle } from "$lib/components/ui/card";
	import { Textarea } from "$lib/components/ui/textarea";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import { useApplication } from "$lib/api/queries/applications";
	import { applicationsApi, type Application } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface AppDescriptionFormProps {
		/** Application ID to update */
		applicationId: string;
	}

	let { applicationId }: AppDescriptionFormProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let isEditing = $state(false);
	let description = $state("");
	let isSaving = $state(false);

	// ── Queries ──────────────────────────────────────────────────────────

	const { data, refetch } = useApplication(applicationId);

	// ── Effects ──────────────────────────────────────────────────────────

	// Sync description when data loads or editing mode is entered
	$effect(() => {
		if (data && isEditing) {
			description = data.description ?? "";
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function startEditing() {
		description = data?.description ?? "";
		isEditing = true;
	}

	function cancelEditing() {
		isEditing = false;
		description = "";
	}

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		isSaving = true;
		try {
			await applicationsApi.update(applicationId, {
				description: description.trim() || null,
			} as Partial<Application>);
			toast.success("Description updated successfully");
			await refetch();
			isEditing = false;
		} catch {
			toast.error("Error updating description");
		} finally {
			isSaving = false;
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's card-based settings form pattern.
  Card with "Description" header, inline textarea with save/cancel buttons.
  Uses the same Textarea styling as Dokploy's UpdateApplication dialog.
-->
<Card class="bg-background">
	<CardHeader class="flex flex-row items-center justify-between space-y-0 pb-2">
		<CardTitle class="text-sm font-medium">Description</CardTitle>
		{#if !isEditing}
			<Button
				variant="ghost"
				size="icon"
				class="h-8 w-8 group hover:bg-blue-500/10"
				onclick={startEditing}
			>
				<PencilIcon class="size-3.5 text-primary group-hover:text-blue-500" />
			</Button>
		{/if}
	</CardHeader>
	<CardContent>
		{#if isEditing}
			<form onsubmit={handleSubmit} class="space-y-3">
				<Textarea
					placeholder="Description about your project..."
					class="resize-none min-h-[80px]"
					bind:value={description}
				/>
				<div class="flex items-center gap-2 justify-end">
					<Button
						type="button"
						variant="ghost"
						size="sm"
						onclick={cancelEditing}
						disabled={isSaving}
					>
						<XIcon class="size-4 mr-1" />
						Cancel
					</Button>
					<Button
						type="submit"
						size="sm"
						disabled={isSaving}
					>
						{#if isSaving}
							<Spinner size="sm" />
						{/if}
						<CheckIcon class="size-4 mr-1" />
						Save
					</Button>
				</div>
			</form>
		{:else if data?.description}
			<p class="text-sm text-muted-foreground">{data.description}</p>
		{:else}
			<p class="text-sm text-muted-foreground italic">No description set</p>
		{/if}
	</CardContent>
</Card>
