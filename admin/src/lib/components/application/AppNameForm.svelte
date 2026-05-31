<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/application/update-application.tsx

  Dialog form to update the application name (and optionally description).
  Visual parity: matches Dokploy's UpdateApplication component exactly —
  same ghost icon trigger button, same Dialog layout, same form fields
  (Name input + Description textarea + Update submit button), same
  error handling with AlertBlock, same Tailwind classes.

  Props:
    applicationId — the application to update
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import PencilIcon from "@lucide/svelte/icons/pencil-line";
	import { cn } from "$lib/utils.js";
	import { Button } from "$lib/components/ui/button";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import { Input } from "$lib/components/ui/input";
	import { Textarea } from "$lib/components/ui/textarea";
	import { Label } from "$lib/components/ui/label";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import Spinner from "$lib/components/shared/Spinner.svelte";
	import { useApplication, useUpdateApplication } from "$lib/api/queries/applications";
	import { applicationsApi, type Application } from "$lib/api/client";

	// ── Types ────────────────────────────────────────────────────────────

	export interface AppNameFormProps {
		/** Application ID to update */
		applicationId: string;
	}

	let { applicationId }: AppNameFormProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let isOpen = $state(false);
	let name = $state("");
	let description = $state("");
	let nameError = $state<string | null>(null);

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data, refetch } = useApplication(applicationId);
	const updateMutation = useUpdateApplication();

	// ── Effects ──────────────────────────────────────────────────────────

	// Sync form fields when application data loads or dialog opens
	$effect(() => {
		if (data && isOpen) {
			name = data.name ?? "";
			description = data.description ?? "";
			nameError = null;
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	function validate(): boolean {
		if (!name.trim()) {
			nameError = "Name is required";
			return false;
		}
		nameError = null;
		return true;
	}

	async function handleSubmit(e: SubmitEvent) {
		e.preventDefault();
		if (!validate()) return;

		try {
			await applicationsApi.update(applicationId, {
				name: name.trim(),
				description: description.trim() || null,
			} as Partial<Application>);
			toast.success("Application updated successfully");
			await refetch();
			isOpen = false;
		} catch {
			toast.error("Error updating the Application");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's UpdateApplication exactly.
  Ghost icon trigger button with PenBoxIcon.
  Dialog with "Modify Application" title and "Update the application data" description.
  Form with Name input and Description textarea in grid gap-4 layout.
  Footer with Update button (isLoading from mutation pending state).
-->
<Dialog bind:open={isOpen}>
	<DialogTrigger>
		<Button
			variant="ghost"
			size="icon"
			class="group hover:bg-blue-500/10"
		>
			<PencilIcon class="size-3.5 text-primary group-hover:text-blue-500" />
		</Button>
	</DialogTrigger>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Modify Application</DialogTitle>
			<DialogDescription>Update the application data</DialogDescription>
		</DialogHeader>

		{#if updateMutation.isError}
			<AlertBlock type="error">{updateMutation.error}</AlertBlock>
		{/if}

		<div class="grid gap-4">
			<div class="grid items-center gap-4">
				<form
					onsubmit={handleSubmit}
					class="grid w-full gap-4"
				>
					<div class="space-y-2">
						<Label for="app-name">Name</Label>
						<Input
							id="app-name"
							placeholder="Vandelay Industries"
							bind:value={name}
							aria-invalid={!!nameError || undefined}
							class={cn(nameError && "border-destructive focus-visible:ring-destructive/30")}
						/>
						{#if nameError}
							<p class="text-sm font-medium text-destructive">{nameError}</p>
						{/if}
					</div>

					<div class="space-y-2">
						<Label for="app-description">Description</Label>
						<Textarea
							id="app-description"
							placeholder="Description about your project..."
							class="resize-none"
							bind:value={description}
						/>
					</div>

					<DialogFooter>
						<Button
							type="submit"
							disabled={updateMutation.isPending}
						>
							{#if updateMutation.isPending}
								<Spinner size="sm" />
							{/if}
							Update
						</Button>
					</DialogFooter>
				</form>
			</div>
		</div>
	</DialogContent>
</Dialog>
