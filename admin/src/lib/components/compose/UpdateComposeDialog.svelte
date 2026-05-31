<!--
  //! Maps to: dokploy/apps/dokploy/components/dashboard/compose/update-compose.tsx

  Dialog for editing compose name and description. Ghost icon button
  trigger, form inside with name input and description textarea.

  Visual parity: matches Dokploy's UpdateCompose exactly — same ghost
  button with PenBoxIcon, same sm:max-w-lg dialog, same form fields,
  same DialogFooter with Cancel/Update buttons.
-->
<script lang="ts">
	import { toast } from "svelte-sonner";
	import PenBox from "@lucide/svelte/icons/pen-box";
	import { Button } from "$lib/components/ui/button";
	import { Input } from "$lib/components/ui/input";
	import { Textarea } from "$lib/components/ui/textarea";
	import {
		Dialog,
		DialogContent,
		DialogDescription,
		DialogFooter,
		DialogHeader,
		DialogTitle,
		DialogTrigger,
	} from "$lib/components/ui/dialog";
	import AlertBlock from "$lib/components/shared/AlertBlock.svelte";
	import {
		useCompose,
		useUpdateCompose,
	} from "$lib/api/queries/composes";

	// ── Types ────────────────────────────────────────────────────────────

	export interface UpdateComposeDialogProps {
		/** Compose service ID */
		composeId: string;
	}

	let { composeId }: UpdateComposeDialogProps = $props();

	// ── State ────────────────────────────────────────────────────────────

	let isOpen = $state(false);
	let name = $state("");
	let description = $state("");

	// ── Queries & Mutations ──────────────────────────────────────────────

	const { data } = useCompose(composeId);
	const updateMutation = useUpdateCompose();

	// ── Effects ──────────────────────────────────────────────────────────

	$effect(() => {
		if (data) {
			name = data.name ?? "";
			description = data.description ?? "";
		}
	});

	// ── Handlers ─────────────────────────────────────────────────────────

	async function handleSubmit() {
		await updateMutation.mutate({
			compose_id: composeId,
			name,
			description: description || "",
		});
		if (updateMutation.isSuccess) {
			toast.success("Compose updated successfully");
			isOpen = false;
		} else if (updateMutation.isError) {
			toast.error("Error updating the Compose");
		}
	}
</script>

<!--
  Visual parity: matches Dokploy's UpdateCompose exactly.
  Ghost icon button trigger, sm:max-w-lg dialog with form.
-->
<Dialog bind:open={isOpen}>
	<DialogTrigger asChild>
		<Button
			variant="ghost"
			size="icon"
			class="group hover:bg-blue-500/10"
		>
			<PenBox class="size-3.5 text-primary group-hover:text-blue-500" />
		</Button>
	</DialogTrigger>
	<DialogContent class="sm:max-w-lg">
		<DialogHeader>
			<DialogTitle>Modify Compose</DialogTitle>
			<DialogDescription>Update the compose data</DialogDescription>
		</DialogHeader>

		{#if updateMutation.error}
			<AlertBlock type="error">{updateMutation.error}</AlertBlock>
		{/if}

		<div class="grid gap-4">
			<div class="grid items-center gap-4">
				<form
					onsubmit|preventDefault={handleSubmit}
					class="grid w-full gap-4"
				>
					<div class="flex flex-col gap-2">
						<label class="text-sm font-medium" for="compose-name">Name</label>
						<Input
							id="compose-name"
							placeholder="Vandelay Industries"
							bind:value={name}
							required
						/>
					</div>

					<div class="flex flex-col gap-2">
						<label class="text-sm font-medium" for="compose-desc">Description</label>
						<Textarea
							id="compose-desc"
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
								<span class="animate-spin mr-2">{"◌"}</span>
							{/if}
							Update
						</Button>
					</DialogFooter>
				</form>
			</div>
		</div>
	</DialogContent>
</Dialog>
